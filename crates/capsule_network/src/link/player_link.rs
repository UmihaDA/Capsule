use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use tokio::sync::Notify;

use super::link_thread::LinkThread;
use super::{LinkEntry, LinkError, LinkNews};
use crate::account::PlayerName;
use crate::friend::Occupation;
use crate::hub::PlayerOrder;
use crate::party::{MemberNote, PartyPass};
use crate::service::{Contest, PlayerRequest, PrizeRequest};

/// Name of the thread of a link.
const THREAD: &str = "link";
/// Longest time spent to tell the others that the player goes.
const FAREWELL_TIME: Duration = Duration::from_millis(500);

/// What keeps a player online, who is not any more once this is dropped.
///
/// It has its own thread, so that the others still hear from a computer that is reading its disc.
#[derive(Debug)]
pub struct PlayerLink {
    /// Taken away to tell the thread that the player goes.
    orders: Option<Sender<PlayerOrder>>,
    /// Tells the thread that there is an order.
    call: Arc<Notify>,
    news: Receiver<LinkNews>,
}

impl PlayerLink {
    /// Goes online, which the news tell once it is done.
    ///
    /// # Errors
    /// Fails when the system refuses the thread.
    pub fn open(entry: LinkEntry) -> Result<Self, LinkError> {
        let (orders, obeyed) = channel();
        let (told, news) = channel();
        let call = Arc::new(Notify::new());
        let called = Arc::clone(&call);
        let log = tracing::dispatcher::get_default(Clone::clone);
        let thread = thread::Builder::new().name(THREAD.to_owned());
        let thread = thread.spawn(move || {
            let _guard = tracing::dispatcher::set_default(&log);
            LinkThread::follow(entry, &obeyed, called, &told);
        });
        thread.map_err(LinkError::Thread)?;
        Ok(Self {
            orders: Some(orders),
            call,
            news,
        })
    }

    /// Asks somebody to be a friend, or agrees to it.
    pub fn befriend(&self, name: PlayerName) {
        self.ask(PlayerOrder::Befriend(name));
    }

    /// Stops being the friend of somebody, or refuses it.
    pub fn unfriend(&self, name: PlayerName) {
        self.ask(PlayerOrder::Unfriend(name));
    }

    /// Asks a friend to come into the party.
    pub fn invite(&self, name: PlayerName) {
        self.ask(PlayerOrder::Invite(name));
    }

    /// Does not go into the party of a friend who has asked for it.
    pub fn decline(&self, name: PlayerName) {
        self.ask(PlayerOrder::Decline(name));
    }

    /// Goes into the party of a friend.
    pub fn join(&self, name: PlayerName) {
        self.ask(PlayerOrder::Join(name));
    }

    /// Goes into the party that a pass is for.
    pub fn use_pass(&self, pass: PartyPass) {
        self.ask(PlayerOrder::UsePass(pass));
    }

    /// Shows something to the others of the party, and to those of every party the player comes into.
    pub fn show_note(&self, note: MemberNote) {
        self.ask(PlayerOrder::ShowNote(note));
    }

    /// Tells whether everybody may come into the party, which only the first one of it can do and only the server follows.
    pub fn show_party(&self, is_public: bool) {
        self.ask(PlayerOrder::ShowParty(is_public));
    }

    /// Asks the server which parties everybody may come into.
    pub fn ask_parties(&self) {
        self.ask(PlayerOrder::AskParties);
    }

    /// Sends somebody away from the party, which only the first one of it can do.
    pub fn expel(&self, name: PlayerName) {
        self.ask(PlayerOrder::Expel(name));
    }

    /// Leaves the party.
    pub fn leave_party(&self) {
        self.ask(PlayerOrder::LeaveParty);
    }

    /// Tells what the player does.
    pub fn occupy(&self, occupation: Occupation) {
        self.ask(PlayerOrder::Occupy(occupation));
    }

    /// Starts to play with everybody who is in the party, which only the first one of it can do.
    pub fn start(&self) {
        self.ask(PlayerOrder::Start);
    }

    /// Comes into the game that the party plays as soon as there is a place, or does not want to any more.
    pub fn enter(&self, wants: bool) {
        self.ask(PlayerOrder::Enter(wants));
    }

    /// Goes and plays a battle that the server has given, which starts by itself once both players are there.
    pub fn meet(&self, contest: Contest) {
        self.ask(PlayerOrder::Meet(Box::new(contest)));
    }

    /// Asks something to the server, or tells it something.
    pub fn request(&self, request: PlayerRequest) {
        self.ask(PlayerOrder::Request(request));
    }

    /// Asks the server for the files of a prize.
    pub fn fetch(&self, request: PrizeRequest) {
        self.ask(PlayerOrder::Fetch(request));
    }

    fn ask(&self, order: PlayerOrder) {
        if let Some(orders) = &self.orders {
            // The thread has told why it is over when nobody takes the order.
            let _ = orders.send(order);
            self.call.notify_one();
        }
    }

    /// Takes the oldest thing the player has not learnt yet.
    #[must_use]
    pub fn poll(&self) -> Option<LinkNews> {
        self.news.try_recv().ok()
    }
}

impl Drop for PlayerLink {
    fn drop(&mut self) {
        self.orders = None;
        self.call.notify_one();
        // The thread closes the channel once it has told the others.
        while self.news.recv_timeout(FAREWELL_TIME).is_ok() {}
    }
}
