use std::net::{Ipv4Addr, SocketAddr};
use std::sync::mpsc::channel;
use std::thread::{self, JoinHandle};

use iroh_relay::server::{RelayConfig, Server, ServerConfig};
use tokio::runtime;
use tokio::sync::oneshot;
use tracing::warn;

use crate::MeetingError;
use crate::directory_server::DirectoryServer;

/// Name of the thread of the relay.
const THREAD: &str = "relay";
/// Where the directory is on its server.
const DIRECTORY_PATH: &str = "pkarr";

/// A relay and a directory that only this computer finds, as long as they are kept.
#[derive(Debug)]
pub struct LocalMeeting {
    relay: SocketAddr,
    directory: DirectoryServer,
    /// Taken away to stop the relay.
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl LocalMeeting {
    /// Starts them on ports that are free.
    ///
    /// # Errors
    /// Fails when the system refuses the ports or the threads.
    pub fn open() -> Result<Self, MeetingError> {
        let directory = DirectoryServer::open().map_err(MeetingError::Directory)?;
        let runtime = runtime::Builder::new_current_thread().enable_all().build();
        let runtime = runtime.map_err(MeetingError::Thread)?;
        let (told, opened) = channel();
        let (stop, stopped) = oneshot::channel();
        let log = tracing::dispatcher::get_default(Clone::clone);
        let thread = thread::Builder::new().name(THREAD.to_owned()).spawn(move || {
            let _guard = tracing::dispatcher::set_default(&log);
            runtime.block_on(async {
                let relay = match relay().await {
                    Ok(relay) => relay,
                    Err(error) => return drop(told.send(Err(error))),
                };
                // Whoever opens it waits for the address.
                let _ = told.send(relay.http_addr().ok_or(MeetingError::Unheard));
                // Nothing is ever sent: the relay stops once nobody keeps it.
                let _ = stopped.await;
                if let Err(error) = relay.shutdown().await {
                    warn!(%error, "the relay has not stopped as it should");
                }
            });
        });
        let thread = thread.map_err(MeetingError::Thread)?;
        let relay = opened.recv().map_err(|_| MeetingError::Unheard)??;
        Ok(Self {
            relay,
            directory,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    /// Address of the relay.
    #[must_use]
    pub fn relay(&self) -> String {
        format!("http://{}", self.relay)
    }

    /// Address of the directory of the names.
    #[must_use]
    pub fn directory(&self) -> String {
        format!("http://{}/{DIRECTORY_PATH}", self.directory.address())
    }
}

impl Drop for LocalMeeting {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            warn!("the relay has failed");
        }
    }
}

async fn relay() -> Result<Server, MeetingError> {
    let mut config = ServerConfig::default();
    config.relay = Some(RelayConfig::new((Ipv4Addr::LOCALHOST, 0)));
    let server = Server::spawn(config).await;
    server.map_err(|error| MeetingError::Relay(Box::new(error)))
}
