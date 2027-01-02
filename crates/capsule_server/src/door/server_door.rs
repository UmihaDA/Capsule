use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use capsule_network::account::PublicKey;
use capsule_network::link::{HouseGuest, HouseKeeper};
use capsule_network::message::SignInRefusal;
use capsule_network::service::{ServerMessage, ServerSignIn};
use iroh::Endpoint;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use tokio::sync::mpsc::{Receiver, Sender, UnboundedReceiver, channel};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tracing::{info, warn};

use super::DoorError;
use super::door_event::DoorEvent;
use super::player_line::PlayerLine;
use super::usher::{hand_out, listen, player, send_files, welcome_all};
use crate::console::ConsoleOrder;
use crate::hall::{Moment, ServerHall};
use crate::update::UpdateDesk;

/// Longest time between two looks at what is to be done.
const REST: Duration = Duration::from_millis(500);
/// Most things that wait to be heard, those who say them waiting too.
const WAITING_EVENTS: usize = 256;
/// Most players who wait to be let in where the parties are kept, the next ones coming back later.
const WAITING_GUESTS: usize = 64;
/// Longest time spent to tell the players that the server stops.
const FAREWELL_TIME: Duration = Duration::from_secs(2);

/// What lets the players in and passes what they say to the hall.
#[derive(Debug)]
pub struct ServerDoor {
    hall: ServerHall,
    endpoint: Endpoint,
    /// The players who are there.
    lines: BTreeMap<PublicKey, PlayerLine>,
    events: Receiver<DoorEvent>,
    /// What the events are told to.
    told: Sender<DoorEvent>,
    /// What lets the players in where the parties are kept, which does not wait for the hall.
    guests: Sender<HouseGuest>,
    house: JoinHandle<()>,
    started_at: Instant,
}

impl ServerDoor {
    /// Lets the players in who come to an endpoint, the server having started at a moment.
    ///
    /// Those who only want the last release do not go through the hall.
    #[must_use]
    pub fn open(hall: ServerHall, updates: Arc<UpdateDesk>, endpoint: Endpoint, started_at: Instant) -> Self {
        let (told, events) = channel(WAITING_EVENTS);
        tokio::spawn(welcome_all(endpoint.clone(), updates, told.clone()));
        let (guests, waiting) = channel(WAITING_GUESTS);
        let house = HouseKeeper::new(PublicKey::new(*endpoint.id().as_bytes()), waiting);
        let house = tokio::spawn(house.run());
        Self {
            hall,
            endpoint,
            lines: BTreeMap::new(),
            events,
            told,
            guests,
            house,
            started_at,
        }
    }

    /// Goes on until the owner of the server stops it.
    ///
    /// # Errors
    /// Fails when the players cannot be remembered.
    pub async fn run(mut self, orders: UnboundedReceiver<ConsoleOrder>) -> Result<(), DoorError> {
        let result = self.serve(orders).await;
        info!("the server stops");
        self.lines.clear();
        drop(self.guests);
        if timeout(FAREWELL_TIME, self.house).await.is_err() {
            warn!("the house did not stop in time");
        }
        self.endpoint.close().await;
        result
    }

    async fn serve(&mut self, mut orders: UnboundedReceiver<ConsoleOrder>) -> Result<(), DoorError> {
        let mut has_owner = true;
        loop {
            tokio::select! {
                event = self.events.recv() => {
                    if let Some(event) = event {
                        self.hear(event)?;
                    }
                }
                order = orders.recv(), if has_owner => match order {
                    Some(ConsoleOrder::Stop) => break,
                    Some(order) => self.obey(&order),
                    None => has_owner = false,
                },
                () = sleep(REST) => {}
            }
            self.hall.follow_time(&self.moment())?;
            self.deliver()?;
        }
        Ok(())
    }

    fn moment(&self) -> Moment {
        Moment::since(self.started_at)
    }

    fn hear(&mut self, event: DoorEvent) -> Result<(), DoorError> {
        match event {
            DoorEvent::Arrived {
                sign_in,
                connection,
                sending,
                receiving,
            } => self.welcome(sign_in, connection, sending, receiving)?,
            DoorEvent::Visited {
                connection,
                sending,
                receiving,
            } => {
                // Whoever has no account is not listened to, and whoever finds no room comes back later.
                if let Some(name) = self.hall.account_name(&player(&connection)).cloned() {
                    let guest = HouseGuest {
                        name,
                        connection,
                        sending,
                        receiving,
                    };
                    let _ = self.guests.try_send(guest);
                }
            }
            DoorEvent::Asked {
                player,
                line,
                request,
            } => {
                if self.is_current(&player, line) && !self.hall.hear(player, request, &self.moment())? {
                    info!(%player, "a player is not listened to any more");
                    self.end(&player)?;
                }
            }
            DoorEvent::Wanted {
                player,
                request,
                sending,
            } => {
                let files = self.hall.prize(&player, &request);
                tokio::spawn(send_files(sending, files));
            }
            DoorEvent::Left { player, line } => {
                if self.is_current(&player, line) {
                    self.end(&player)?;
                }
            }
        }
        Ok(())
    }

    /// Whether something comes from the computer that a player is on.
    fn is_current(&self, player: &PublicKey, line: usize) -> bool {
        self.lines.get(player).is_some_and(|known| known.number() == line)
    }

    fn end(&mut self, player: &PublicKey) -> Result<(), DoorError> {
        self.lines.remove(player);
        Ok(self.hall.leave(player)?)
    }

    /// Lets a player in, or tells them why they cannot come.
    fn welcome(
        &mut self,
        sign_in: ServerSignIn,
        connection: Connection,
        sending: SendStream,
        receiving: RecvStream,
    ) -> Result<(), DoorError> {
        let key = player(&connection);
        let name = sign_in.name.clone();
        let line = PlayerLine::open(connection.clone(), sending);
        if let Some(refusal) = self.hall.enter(key, sign_in, &self.moment())? {
            info!(%name, ?refusal, "a player cannot come in");
            line.say(&ServerMessage::TurnedAway(refusal));
            return Ok(());
        }
        info!(%name, "a player is there");
        tokio::spawn(listen(connection.clone(), receiving, self.told.clone()));
        tokio::spawn(hand_out(connection, self.told.clone()));
        if let Some(former) = self.lines.insert(key, line) {
            former.say(&ServerMessage::TurnedAway(SignInRefusal::UsedElsewhere));
        }
        Ok(())
    }

    /// Tells the players everything that the hall has for them.
    fn deliver(&mut self) -> Result<(), DoorError> {
        for (player, message) in self.hall.take_letters() {
            let is_last = matches!(message, ServerMessage::TurnedAway(_));
            let listens = self.lines.get(&player).is_some_and(|line| line.say(&message));
            if is_last || !listens {
                self.end(&player)?;
            }
        }
        Ok(())
    }

    /// Does what the owner asks, and tells them how it goes.
    fn obey(&mut self, order: &ConsoleOrder) {
        let done = match order {
            ConsoleOrder::Stop => Ok(()),
            ConsoleOrder::Help => {
                info!("{}", ConsoleOrder::HELP);
                Ok(())
            }
            ConsoleOrder::Players => {
                let names: Vec<_> = self.hall.present().map(ToString::to_string).collect();
                let count = self.hall.account_count();
                info!("{} online of {count} accounts: {}", names.len(), names.join(", "));
                Ok(())
            }
            ConsoleOrder::Release(name) => self.hall.release(name),
            ConsoleOrder::Give { prize, name } => self.hall.give(prize, name),
            ConsoleOrder::Take { prize, name } => self.hall.take(prize, name),
            ConsoleOrder::Maintenance(minutes) => {
                self.hall.plan_maintenance(*minutes, &self.moment());
                Ok(())
            }
        };
        match done {
            Ok(()) => info!("done"),
            Err(error) => warn!("{error}"),
        }
    }
}
