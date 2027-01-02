use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use iroh::endpoint::Incoming;
use iroh::{Endpoint, EndpointAddr, EndpointId, SecretKey};
use tokio::runtime;
use tokio::sync::{Notify, Semaphore, mpsc};
use tokio::time::{sleep, timeout};
use tracing::{debug, info, warn};

use super::dialler::Dialler;
use super::farewell::Farewell;
use super::name_keeper::NameKeeper;
use super::own_endpoint::{self, EndpointPlan, PROTOCOL, SILENCE_TIME};
use super::peer_event::{Heard, Opening, PeerEvent};
use super::peer_line::PeerLine;
use super::public_names::PublicNames;
use super::server_line::ServerLine;
use super::{LIVELY_REST, LinkEnd, LinkEntry, LinkError, LinkNews, MEASURE_TIME, QUIET_REST};
use crate::account::PublicKey;
use crate::friend::BookFile;
use crate::hub::{OwnPlayer, PlayerHub, PlayerOrder};
use crate::service::{PlayerRequest, ServerAddress, ServerMessage};

/// Longest time another computer takes to answer.
const CALL_TIME: Duration = Duration::from_secs(10);
/// Time allowed for remaining runtime tasks after the endpoint has closed.
const SHUTDOWN_TIME: Duration = Duration::from_millis(300);
/// Most things that wait to be heard, the computers that say them waiting too.
const WAITING_EVENTS: usize = 256;
/// Most computers that are there at once.
const MOST_COMPUTERS: usize = 160;
/// Most computers that come in at once, the next ones waiting for their turn.
const MOST_ARRIVALS: usize = 32;

/// What talks to the other computers for the game.
#[derive(Debug)]
pub struct LinkThread<'a> {
    hub: PlayerHub,
    endpoint: Endpoint,
    lines: BTreeMap<PublicKey, PeerLine>,
    dialler: Dialler,
    names: NameKeeper,
    /// Where the server that keeps the parties is, if there is one.
    house: Option<ServerAddress>,
    friends: Option<BookFile>,
    events: mpsc::Receiver<PeerEvent>,
    /// What the events are told to.
    told: mpsc::Sender<PeerEvent>,
    /// Wakes the thread when the player or the game asks for something.
    call: Arc<Notify>,
    news: &'a Sender<LinkNews>,
    started_at: Instant,
    measured_at: Duration,
}

impl<'a> LinkThread<'a> {
    /// Obeys the player and tells them the news until either of them has nothing to say.
    pub fn follow(
        entry: LinkEntry,
        orders: &Receiver<PlayerOrder>,
        call: Arc<Notify>,
        news: &'a Sender<LinkNews>,
    ) {
        let runtime = runtime::Builder::new_current_thread().enable_all().build();
        let end = match runtime {
            Ok(runtime) => {
                let end = runtime.block_on(Self::live(entry, orders, call, news));
                runtime.shutdown_timeout(SHUTDOWN_TIME);
                end
            }
            Err(error) => Some(LinkEnd::Unreachable(LinkError::Thread(error))),
        };
        if let Some(end) = end {
            info!(?end, "the player is not online any more");
            // Nobody listens any more when the game has left.
            let _ = news.send(LinkNews::Ended(end));
        }
    }

    /// Goes on until the end, and gives why unless the player has left.
    async fn live(
        entry: LinkEntry,
        orders: &Receiver<PlayerOrder>,
        call: Arc<Notify>,
        news: &'a Sender<LinkNews>,
    ) -> Option<LinkEnd> {
        let endpoint = own_endpoint::open(EndpointPlan {
            key: SecretKey::from_bytes(&entry.account.key.to_bytes()),
            meeting: &entry.meeting,
            protocols: &[PROTOCOL],
            silence: SILENCE_TIME,
            port: None,
            is_listed: true,
        });
        let endpoint = match endpoint.await {
            Ok(endpoint) => endpoint,
            Err(error) => return Some(LinkEnd::Unreachable(error)),
        };
        Self::session(entry, endpoint, orders, call, news).await
    }

    async fn session(
        entry: LinkEntry,
        endpoint: Endpoint,
        orders: &Receiver<PlayerOrder>,
        call: Arc<Notify>,
        news: &'a Sender<LinkNews>,
    ) -> Option<LinkEnd> {
        let mut early = Vec::new();
        // The player can leave during sign-in. Keep the endpoint outside the cancelled future.
        let opened = tokio::select! {
            opened = Self::open(entry, endpoint.clone(), Arc::clone(&call), news) => Some(opened),
            () = gone(orders, &call, &mut early) => None,
        };
        let end = match opened {
            Some(Ok(mut link)) => {
                for order in early {
                    link.hub.obey(order, link.now());
                }
                let end = link.run(orders).await;
                for line in link.lines.values() {
                    line.close(Farewell::Gone);
                }
                end
            }
            Some(Err(end)) => Some(end),
            None => None,
        };
        endpoint.close().await;
        end
    }

    /// Reaches the others, unless the account cannot be used.
    async fn open(
        entry: LinkEntry,
        endpoint: Endpoint,
        call: Arc<Notify>,
        news: &'a Sender<LinkNews>,
    ) -> Result<Self, LinkEnd> {
        let LinkEntry {
            meeting,
            server,
            mut account,
            friends,
            fingerprint,
            occupation,
            note,
        } = entry;
        let started_at = Instant::now();
        let id = account.key.public();
        let friends = friends.map(|folder| BookFile::new(&folder, &id));
        let book = friends.as_ref().map(BookFile::read).transpose();
        let book = book
            .map_err(|error| LinkEnd::Unreachable(error.into()))?
            .flatten();
        account.is_known |= book.is_some();
        let (told, events) = mpsc::channel(WAITING_EVENTS);
        let house = server.clone();
        let entered = match server {
            Some(address) => {
                let entered = ServerLine::enter(&endpoint, address, &account, book.clone(), &told).await;
                entered.map(|(line, welcome)| (NameKeeper::Server(Box::new(line)), welcome))
            }
            None => {
                let entered = PublicNames::enter(&endpoint, &meeting, &account).await;
                entered.map(|names| (NameKeeper::Directory(names), None))
            }
        };
        let (names, welcome) = entered?;
        // The friends follow the account from one computer to another.
        let friends_there = welcome.as_ref().map(|welcome| welcome.friends.clone());
        let book = friends_there.or(book).unwrap_or_default();
        info!(waited = ?started_at.elapsed(), "the player is online");
        if let Some(welcome) = welcome.clone() {
            // Nobody listens any more when the game has left.
            let _ = news.send(LinkNews::Told(Box::new(ServerMessage::Welcome(welcome))));
        }
        let own = OwnPlayer {
            name: welcome
                .as_ref()
                .map_or(account.name, |welcome| welcome.name.clone()),
            key: account.key,
            id,
            fingerprint,
            occupation,
            note,
        };
        tokio::spawn(welcome_all(endpoint.clone(), told.clone()));
        let house_key = house.as_ref().map(|house| house.key);
        Ok(Self {
            hub: PlayerHub::new(own, book, house_key, Arc::clone(&call)),
            endpoint,
            lines: BTreeMap::new(),
            dialler: Dialler::default(),
            names,
            house,
            friends,
            events,
            told,
            call,
            news,
            started_at,
            measured_at: Duration::ZERO,
        })
    }

    fn now(&self) -> Duration {
        self.started_at.elapsed()
    }

    /// Goes on until the end, and gives why unless the player has left.
    async fn run(&mut self, orders: &Receiver<PlayerOrder>) -> Option<LinkEnd> {
        loop {
            loop {
                match orders.try_recv() {
                    Ok(order) => self.hub.obey(order, self.now()),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return None,
                }
            }
            self.advance();
            let rest = if self.hub.is_playing() {
                LIVELY_REST
            } else {
                QUIET_REST
            };
            let event = tokio::select! {
                event = self.events.recv() => event,
                () = self.call.notified() => None,
                () = sleep(rest) => None,
            };
            let mut next = event;
            while let Some(event) = next {
                if let Some(end) = self.hear(event) {
                    return Some(end);
                }
                next = self.events.try_recv().ok();
            }
        }
    }

    /// Does what the moment asks for, and says everything that has to be.
    fn advance(&mut self) {
        let now = self.now();
        self.hub.follow_time(now);
        let silent = self.lines.iter().filter(|(peer, line)| {
            // Nothing is known of who does not greet.
            !self.hub.knows(peer) && now.saturating_sub(line.opened_at) > CALL_TIME
        });
        let silent: Vec<_> = silent.map(|(peer, _)| *peer).collect();
        for peer in silent.into_iter().chain(self.hub.outstayed(now)) {
            debug!(%peer, "a computer has stayed for too long");
            self.hang_up(&peer, Farewell::Gone);
        }
        if now.saturating_sub(self.measured_at) >= MEASURE_TIME {
            self.measured_at = now;
            for (peer, line) in &self.lines {
                if let Some(round_trip) = line.round_trip() {
                    self.hub.measure(peer, round_trip);
                }
            }
        }
        match &mut self.names {
            NameKeeper::Directory(names) => names.follow_time(now, &self.told),
            NameKeeper::Server(line) => {
                if let Some(news) = line.follow_time(now, &self.told) {
                    // The player has gone when nobody listens, which the orders tell too.
                    let _ = self.news.send(news);
                }
            }
        }
        for (peer, update) in self.hub.play(now) {
            if let Some(line) = self.lines.get(&peer) {
                line.repeat(&update);
            }
        }
        for lookup in self.hub.take_lookups() {
            match &mut self.names {
                NameKeeper::Directory(names) => names.look_up(lookup, self.told.clone()),
                NameKeeper::Server(line) => line.look_up(lookup, &mut self.hub),
            }
        }
        for (peer, message) in self.hub.take_letters() {
            if self.lines.get(&peer).is_some_and(|line| !line.say(&message)) {
                info!(%peer, "a computer does not listen any more");
                self.hang_up(&peer, Farewell::Fault);
            }
        }
        let hub = &self.hub;
        let mut sought = hub.sought();
        // Somebody who is there may not have greeted yet.
        sought.retain(|peer| !self.lines.contains_key(peer));
        let due = self.dialler.due(&sought, |peer| hub.is_urgent(peer), now);
        for peer in due {
            let house = self.house.as_ref().filter(|house| house.key == peer);
            let places = house.map(|house| house.places.clone()).unwrap_or_default();
            tokio::spawn(reach(self.endpoint.clone(), peer, places, self.told.clone()));
        }
        if let Some(book) = self.hub.take_book().cloned() {
            if let Some(Err(error)) = self.friends.as_ref().map(|file| file.write(&book)) {
                warn!("the friends are not remembered: {error}");
            }
            if let NameKeeper::Server(line) = &mut self.names {
                line.request(PlayerRequest::KeepFriends(book));
            }
        }
        let (requests, fetches) = (self.hub.take_requests(), self.hub.take_fetches());
        if let NameKeeper::Server(line) = &mut self.names {
            requests.into_iter().for_each(|request| line.request(request));
            fetches
                .into_iter()
                .for_each(|request| line.fetch(request, &self.told));
        }
        for news in self.hub.take_news() {
            // The player has gone when nobody listens, which the orders tell too.
            let _ = self.news.send(news);
        }
    }

    /// Uses what comes from the network, and gives why the player is not online any more if it tells it.
    fn hear(&mut self, event: PeerEvent) -> Option<LinkEnd> {
        match event {
            PeerEvent::Opened(opening) => self.welcome(opening),
            PeerEvent::Unreached(peer) => {
                let now = self.now();
                self.dialler.fail(peer, now);
            }
            PeerEvent::Heard { peer, line, said } => {
                let known = self.lines.get_mut(&peer);
                if known.is_some_and(|known| known.take(line)) {
                    self.listen(peer, said);
                }
            }
            PeerEvent::Answered { lookup, answer } => self.hub.learn_name(lookup, answer),
            PeerEvent::Watched(answer) => {
                let now = self.now();
                if let NameKeeper::Directory(names) = &mut self.names {
                    return names.check(answer, self.lines.is_empty(), now);
                }
            }
            PeerEvent::Server(event) => {
                let now = self.now();
                if let NameKeeper::Server(line) = &mut self.names {
                    match line.hear(event, &mut self.hub, &self.told, now) {
                        Ok(Some(news)) => drop(self.news.send(news)),
                        Ok(None) => {}
                        Err(end) => return Some(end),
                    }
                }
            }
        }
        None
    }

    /// Uses what another computer says.
    fn listen(&mut self, peer: PublicKey, said: Heard) {
        let now = self.now();
        let heard = match said {
            Heard::Message(message) => self.hub.hear(peer, message, now),
            Heard::Update(update) => self.hub.follow(&peer, update),
            Heard::Nonsense => {
                info!(%peer, "a computer says something that means nothing");
                self.hang_up(&peer, Farewell::Fault);
                return;
            }
            Heard::End(farewell) => {
                debug!(%peer, ?farewell, "a computer has gone");
                self.end_line(&peer, Farewell::Gone);
                match farewell {
                    // The player looks for this computer when they come back.
                    Some(Farewell::Gone | Farewell::Fault) => self.dialler.rest(peer, now),
                    Some(Farewell::Elsewhere) => {
                        if let NameKeeper::Directory(names) = &self.names {
                            names.watch(self.told.clone());
                        }
                    }
                    Some(Farewell::Twice) | None => {}
                }
                return;
            }
        };
        if let Err(fault) = heard {
            info!(%peer, %fault, "a computer is not listened to any more");
            self.hang_up(&peer, Farewell::Fault);
        }
    }

    /// Ends the connection with another computer.
    fn hang_up(&mut self, peer: &PublicKey, farewell: Farewell) {
        self.end_line(peer, farewell);
        self.dialler.rest(*peer, self.now());
    }

    fn end_line(&mut self, peer: &PublicKey, farewell: Farewell) {
        if let Some(line) = self.lines.remove(peer) {
            line.close(farewell);
        }
        self.hub.lose(peer, self.now());
    }

    /// Greets a computer that has come, or that this one has reached.
    fn welcome(&mut self, opening: Opening) {
        let now = self.now();
        let peer = opening.peer;
        self.dialler.reach(&peer);
        let is_full = self.lines.len() >= MOST_COMPUTERS;
        match self.lines.get_mut(&peer) {
            // The other computer has come meanwhile, and nobody has said anything on this connection.
            Some(_) if opening.is_own => {
                opening.connection.close(Farewell::Twice.code(), &[]);
                return;
            }
            Some(line) if line.is_unheard() => {
                line.hear_on(opening, self.told.clone());
                return;
            }
            Some(_) => self.end_line(&peer, Farewell::Elsewhere),
            None if is_full => {
                opening.connection.close(Farewell::Gone.code(), &[]);
                return;
            }
            None => {}
        }
        debug!(%peer, is_own = opening.is_own, "a computer is there");
        let line = PeerLine::open(opening, now, self.told.clone());
        line.say(&self.hub.greeting(&peer));
        self.lines.insert(peer, line);
    }
}

/// Waits until the player goes, and keeps what they ask meanwhile.
async fn gone(orders: &Receiver<PlayerOrder>, call: &Notify, early: &mut Vec<PlayerOrder>) {
    loop {
        match orders.try_recv() {
            Ok(order) => early.push(order),
            Err(TryRecvError::Empty) => call.notified().await,
            Err(TryRecvError::Disconnected) => return,
        }
    }
}

/// Opens to every computer that comes.
async fn welcome_all(endpoint: Endpoint, told: mpsc::Sender<PeerEvent>) {
    let doors = Arc::new(Semaphore::new(MOST_ARRIVALS));
    while let Ok(door) = Arc::clone(&doors).acquire_owned().await
        && let Some(incoming) = endpoint.accept().await
    {
        let told = told.clone();
        tokio::spawn(async move {
            let _door = door;
            if let Ok(Some(opening)) = timeout(CALL_TIME, accepted(incoming)).await {
                // Nobody waits for it when the player has gone.
                let _ = told.send(PeerEvent::Opened(opening)).await;
            }
        });
    }
}

async fn accepted(incoming: Incoming) -> Option<Opening> {
    let connection = incoming.await;
    let connection = connection.inspect_err(|error| debug!(%error, "a computer does not come in"));
    let connection = connection.ok()?;
    let (sending, receiving) = connection.accept_bi().await.ok()?;
    Some(Opening {
        peer: PublicKey::new(*connection.remote_id().as_bytes()),
        is_own: false,
        connection,
        sending,
        receiving,
    })
}

/// Looks for another computer, which may be known to be somewhere.
async fn reach(endpoint: Endpoint, peer: PublicKey, places: Vec<SocketAddr>, told: mpsc::Sender<PeerEvent>) {
    let opening = async {
        let id = EndpointId::from_bytes(peer.as_bytes()).ok()?;
        let places = places.into_iter();
        let place = places.fold(EndpointAddr::new(id), EndpointAddr::with_ip_addr);
        let connection = endpoint.connect(place, PROTOCOL).await;
        let connection = connection.inspect_err(|error| debug!(%peer, %error, "a computer is not there"));
        let connection = connection.ok()?;
        let (sending, receiving) = connection.open_bi().await.ok()?;
        Some(Opening {
            peer,
            is_own: true,
            connection,
            sending,
            receiving,
        })
    };
    let event = match timeout(CALL_TIME, opening).await {
        Ok(Some(opening)) => PeerEvent::Opened(opening),
        Ok(None) | Err(_) => PeerEvent::Unreached(peer),
    };
    // Nobody waits for it when the player has gone.
    let _ = told.send(event).await;
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use capsule_meeting::LocalMeeting;

    use super::*;
    use crate::account::AccountKey;
    use crate::fingerprint::Fingerprint;
    use crate::friend::Occupation;
    use crate::link::AccountChoice;
    use crate::meeting::MeetingPlace;
    use crate::party::MemberNote;

    #[tokio::test]
    async fn leaving_during_sign_in_closes_the_endpoint() {
        let local = LocalMeeting::open().expect("a local relay");
        let meeting = MeetingPlace::new(&[local.relay()], &local.directory()).expect("local addresses");
        let name = "Alice".parse().expect("a name");
        let password = "a password".parse().expect("a password");
        let key = AccountKey::new(&name, &password).expect("a test account");
        let endpoint = own_endpoint::open(EndpointPlan {
            key: SecretKey::from_bytes(&key.to_bytes()),
            meeting: &meeting,
            protocols: &[PROTOCOL],
            silence: SILENCE_TIME,
            port: None,
            is_listed: true,
        })
        .await
        .expect("an endpoint");
        let entry = LinkEntry {
            meeting,
            server: None,
            account: AccountChoice {
                name,
                key,
                is_new: true,
                is_known: false,
            },
            friends: None,
            fingerprint: Fingerprint {
                version: "0.1.0".parse().expect("a version"),
                sources: 1,
                disc: "1a2b3c4d".parse().expect("a disc"),
                content: 1,
            },
            occupation: Occupation {
                activity: "party".parse().expect("a label"),
                is_ready: true,
            },
            note: MemberNote::default(),
        };
        let (orders, receiver) = channel();
        let (news, _) = channel();
        drop(orders);
        let end =
            LinkThread::session(entry, endpoint.clone(), &receiver, Arc::new(Notify::new()), &news).await;
        assert!(end.is_none());
        assert!(endpoint.is_closed());
    }
}
