use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use iroh::Endpoint;
use tokio::runtime;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::oneshot;
use tokio::time::sleep;
use tracing::{debug, info, warn};

use super::update_order::UpdateOrder;
use super::{UpdateNews, UpdateStep};
use crate::download::{NeededFile, UpdateCall, UpdateFault, UpdateSource};
use crate::placing::{GameFolder, UpdateLock, UpdatePlan};
use crate::release::{PlatformName, Release, VERSION_FILE, VersionNumber, write_whole};

/// Time allowed for remaining runtime tasks after the endpoint has closed.
const SHUTDOWN_TIME: Duration = Duration::from_secs(5);
/// Time between two tries to remove the former program, which may still be ending.
const TIDY_REST: Duration = Duration::from_millis(250);
/// Most tries, the next start of the game having others.
const MOST_TIDYINGS: u32 = 20;

/// What looks for the next release.
#[derive(Debug)]
pub struct UpdateThread {
    pub game: GameFolder,
    pub source: UpdateSource,
    pub orders: UnboundedReceiver<UpdateOrder>,
    pub news: Arc<Mutex<Option<UpdateNews>>>,
}

impl UpdateThread {
    /// Obeys the player until they go.
    pub fn follow(self, gone: oneshot::Receiver<()>) {
        let runtime = runtime::Builder::new_current_thread().enable_all().build();
        match runtime {
            Ok(runtime) => {
                runtime.block_on(self.live(gone));
                runtime.shutdown_timeout(SHUTDOWN_TIME);
            }
            Err(error) => warn!("nothing can look for the next release: {error}"),
        }
    }

    async fn live(mut self, gone: oneshot::Receiver<()>) {
        let own = match self.game.release() {
            Ok(Some(own)) => own,
            Ok(None) => return debug!("this copy of the game is not a release"),
            Err(error) => return warn!("this copy of the game does not know its release: {error}"),
        };
        let endpoint = match self.source.endpoint().await {
            Ok(endpoint) => endpoint,
            Err(error) => return debug!("nobody can be asked for the next release: {error}"),
        };
        tokio::select! {
            () = self.serve(&endpoint, &own) => {}
            _ = gone => {}
        }
        endpoint.close().await;
    }

    /// Finds the next release, then does what the player asks with it.
    async fn serve(&mut self, endpoint: &Endpoint, own: &Release) {
        self.tidy(own).await;
        let waiting = self.waiting(own);
        let waiting = waiting
            .inspect_err(|fault| warn!("what waits cannot be used: {fault}"))
            .ok()
            .flatten();
        if let Some(waiting) = &waiting {
            self.tell(waiting.number, UpdateStep::Ready, false);
        }
        let known = waiting.as_ref().map_or(own.number, |waiting| waiting.number);
        let found = self.look(endpoint, own, known).await;
        let found = found
            .inspect_err(|fault| debug!("the server tells no release: {fault}"))
            .ok()
            .flatten();
        let Some(next) = found.or(waiting) else {
            return;
        };
        while let Some(order) = self.orders.recv().await {
            let step = self.step();
            match (order, step) {
                (UpdateOrder::Download, Some(UpdateStep::Offered { size })) => {
                    let fetched = self.download(endpoint, own, &next).await;
                    let (step, has_failed) = match fetched {
                        Ok(()) => (UpdateStep::Ready, false),
                        Err(fault) => {
                            warn!("the next release does not come: {fault}");
                            let size = self.left(own, &next).unwrap_or(size);
                            (UpdateStep::Offered { size }, true)
                        }
                    };
                    self.tell(next.number, step, has_failed);
                }
                (UpdateOrder::Place, Some(UpdateStep::Ready)) => {
                    self.tell(next.number, UpdateStep::Placing, false);
                    match self.place(own, &next) {
                        Ok(()) => {
                            info!(number = %next.number, "the next release is there");
                            let program = self.game.file(&next.program);
                            return self.tell(next.number, UpdateStep::Placed(program), false);
                        }
                        Err(fault) => {
                            warn!("the next release cannot be placed: {fault}");
                            self.tell(next.number, UpdateStep::Ready, true);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Removes what is left of the former release, which can still be ending.
    async fn tidy(&self, own: &Release) {
        for _ in 0..MOST_TIDYINGS {
            if !self.game.has_changed() {
                return;
            }
            match UpdateLock::take(&self.game) {
                Ok(lock) if self.game.tidy(&lock, own.number, &own.program) => return,
                Ok(_) => {}
                Err(error) => return debug!("the former release stays: {error}"),
            }
            sleep(TIDY_REST).await;
        }
    }

    /// The release that waits with all its files, if there is one.
    fn waiting(&self, own: &Release) -> Result<Option<Release>, UpdateFault> {
        let Some(waiting) = self.game.waiting_release()? else {
            return Ok(None);
        };
        let is_whole = waiting.number > own.number && self.needed(own, &waiting)?.is_empty();
        Ok(is_whole.then_some(waiting))
    }

    /// Asks the server for a release that is after the last one that is known, and tells the player.
    async fn look(
        &self,
        endpoint: &Endpoint,
        own: &Release,
        known: VersionNumber,
    ) -> Result<Option<Release>, UpdateFault> {
        let call = UpdateCall::open(endpoint, &self.source.server).await?;
        let last = call.release(PlatformName::own()).await?;
        let Some(next) = last.filter(|last| last.number > known) else {
            return Ok(None);
        };
        info!(number = %next.number, "there is a new release");
        let size = self.left(own, &next)?;
        self.tell(next.number, UpdateStep::Offered { size }, false);
        Ok(Some(next))
    }

    /// Has the files that are missing come, then lets the whole release wait.
    async fn download(&self, endpoint: &Endpoint, own: &Release, next: &Release) -> Result<(), UpdateFault> {
        let lock = UpdateLock::take(&self.game)?;
        let needed = self.needed(own, next)?;
        let size = needed.iter().map(NeededFile::left).sum();
        let mut received = 0;
        self.tell(next.number, UpdateStep::Downloading { received, size }, false);
        if !needed.is_empty() {
            let call = UpdateCall::open(endpoint, &self.source.server).await?;
            let came = |count: u64| {
                received += count;
                self.tell(next.number, UpdateStep::Downloading { received, size }, false);
            };
            call.fetch(&self.game, &lock, &needed, came).await?;
        }
        let list = self.game.waiting(VERSION_FILE);
        let written = write_whole(&list, next.written()?.as_bytes());
        written.map_err(|source| UpdateFault::Unkept { path: list, source })
    }

    fn place(&self, own: &Release, next: &Release) -> Result<(), UpdateFault> {
        let lock = UpdateLock::take(&self.game)?;
        let plan = UpdatePlan::between(&self.game, own, next)?;
        Ok(self.game.place(&lock, &plan)?)
    }

    /// The files that have still to come.
    fn needed(&self, own: &Release, next: &Release) -> Result<Vec<NeededFile>, UpdateFault> {
        let plan = UpdatePlan::between(&self.game, own, next)?;
        NeededFile::find(&self.game, &plan, next)
    }

    /// The bytes that have still to come.
    fn left(&self, own: &Release, next: &Release) -> Result<u64, UpdateFault> {
        Ok(self.needed(own, next)?.iter().map(NeededFile::left).sum())
    }

    fn step(&self) -> Option<UpdateStep> {
        let news = self.news.lock().unwrap_or_else(PoisonError::into_inner);
        news.as_ref().map(|news| news.step.clone())
    }

    fn tell(&self, number: VersionNumber, step: UpdateStep, has_failed: bool) {
        let news = UpdateNews {
            number,
            step,
            has_failed,
        };
        *self.news.lock().unwrap_or_else(PoisonError::into_inner) = Some(news);
    }
}
