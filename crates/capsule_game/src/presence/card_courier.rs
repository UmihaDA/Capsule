use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use std::{io, thread};

use discord_rich_presence::{DiscordIpc, DiscordIpcClient};

use super::{PresenceCard, PresenceLink};

/// Name of the thread that waits for Discord.
const THREAD: &str = "discord";

/// Times between what is told to Discord.
#[derive(Debug, Clone, Copy)]
struct CourierPace {
    /// Time after a card, as Discord only takes five of them in twenty seconds.
    pause: Duration,
    /// Time after which Discord is looked for again.
    retry: Duration,
    /// Time after which the same card is told again, as Discord can have been started again meanwhile.
    renewal: Duration,
    /// Time after which Discord is listened to again.
    beat: Duration,
}

impl CourierPace {
    const USUAL: Self = Self {
        pause: Duration::from_secs(4),
        retry: Duration::from_secs(15),
        renewal: Duration::from_secs(60),
        beat: Duration::from_secs(1),
    };
}

/// Brings cards to Discord, and what Discord gives to the player, without making the game wait.
#[derive(Debug)]
pub(super) struct CardCourier {
    cards: Sender<PresenceCard>,
    passes: Receiver<String>,
}

impl CardCourier {
    /// Starts for an application of Discord, which shows nothing any more once the courier is dropped.
    ///
    /// # Errors
    /// Fails when the system refuses another thread.
    pub(super) fn start(application: &str) -> io::Result<Self> {
        let (sender, cards) = mpsc::channel();
        let (given, passes) = mpsc::channel();
        let link = PresenceLink::new(DiscordIpcClient::new(application));
        let application = application.to_owned();
        let work = move || {
            let arrive = || let_discord_start(&application);
            deliver(link, &cards, &given, arrive, CourierPace::USUAL);
        };
        thread::Builder::new().name(THREAD.to_owned()).spawn(work)?;
        Ok(Self {
            cards: sender,
            passes,
        })
    }

    /// Takes a card that replaces the ones that have not been told yet.
    pub(super) fn take(&self, card: PresenceCard) {
        // Nothing listens any more only when the thread has failed, which the log tells.
        let _ = self.cards.send(card);
    }

    /// The last pass that Discord has given to the player since the last call.
    pub(super) fn pass(&self) -> Option<String> {
        self.passes.try_iter().last()
    }
}

/// Lets Discord start the game for whoever goes to a friend from there.
#[cfg(windows)]
fn let_discord_start(application: &str) {
    use std::env;

    use tracing::warn;

    let registered = env::current_exe().and_then(|program| {
        super::launch_command::register(windows_registry::CURRENT_USER, application, &program)
    });
    if let Err(error) = registered {
        warn!("Discord cannot start the game: {error}");
    }
}

/// Only Windows is told how to start the game.
#[cfg(not(windows))]
const fn let_discord_start(_application: &str) {}

/// Goes on until nobody gives cards any more, `arrive` being called the first time that Discord is there.
fn deliver(
    mut link: PresenceLink<impl DiscordIpc>,
    cards: &Receiver<PresenceCard>,
    passes: &Sender<String>,
    arrive: impl FnOnce(),
    pace: CourierPace,
) {
    let Ok(mut card) = cards.recv() else {
        return;
    };
    let mut arrive = Some(arrive);
    let (mut is_new, mut told_at) = (true, None::<Instant>);
    loop {
        if let Some(next) = cards.try_iter().last() {
            (card, is_new) = (next, true);
        }
        let period = if link.is_connected() {
            pace.renewal
        } else {
            pace.retry
        };
        let is_due = told_at.is_none_or(|told_at| {
            let since = told_at.elapsed();
            since >= period || (is_new && since >= pace.pause)
        });
        if is_due {
            link.show(&card);
            (is_new, told_at) = (false, Some(Instant::now()));
        } else if link.is_connected() {
            link.listen();
        }
        if link.is_connected()
            && let Some(arrive) = arrive.take()
        {
            arrive();
        }
        for pass in link.take_passes() {
            // The game listens as long as it gives cards.
            let _ = passes.send(pass);
        }
        match cards.recv_timeout(pace.beat) {
            Ok(next) => (card, is_new) = (next, true),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use capsule_network::account::PublicKey;
    use capsule_network::party::{PartyPass, PartyWord};
    use discord_rich_presence::error::Error;
    use serde_json::{Value, json};

    use super::*;
    use crate::presence::{CardParty, CardPicture};

    const PACE: CourierPace = CourierPace {
        pause: Duration::from_millis(5),
        retry: Duration::from_millis(5),
        renewal: Duration::from_secs(60),
        beat: Duration::from_millis(5),
    };
    /// Time after which nothing more is expected.
    const PATIENCE: Duration = Duration::from_secs(10);
    /// Bytes of the kind and of the length of a message.
    const HEADER_LENGTH: usize = 8;
    /// Kinds of the messages.
    const FRAME: u32 = 1;
    const PING: u8 = 3;
    const PONG: u32 = 4;
    /// What somebody who goes to a friend is given.
    const PASS: &str = "a pass";

    /// A program of Discord that is not there at first, then refuses the names it is told to and gives a pass each time it is listened to.
    struct FakeDiscord {
        absences: u32,
        refused: &'static str,
        told: Sender<Value>,
        answers: VecDeque<u8>,
        /// The kind of what is being told.
        kind: u8,
        is_closed: Arc<Mutex<bool>>,
    }

    impl FakeDiscord {
        fn answer(&mut self, kind: u32, answer: &Value) {
            let answer = answer.to_string();
            let length = u32::try_from(answer.len()).expect("a short answer");
            self.answers.extend(kind.to_le_bytes());
            self.answers.extend(length.to_le_bytes());
            self.answers.extend(answer.into_bytes());
        }
    }

    impl DiscordIpc for FakeDiscord {
        fn get_client_id(&self) -> &str {
            "1"
        }

        fn connect_ipc(&mut self) -> Result<(), Error> {
            if self.absences > 0 {
                self.absences -= 1;
                return Err(Error::IPCConnectionFailed);
            }
            Ok(())
        }

        fn write(&mut self, data: &[u8]) -> Result<(), Error> {
            let Ok(message) = serde_json::from_slice::<Value>(data) else {
                assert_eq!(data.len(), HEADER_LENGTH);
                self.kind = data[0];
                return Ok(());
            };
            if self.kind == PING {
                self.answer(
                    FRAME,
                    &json!({ "cmd": "DISPATCH", "evt": "ACTIVITY_JOIN", "data": { "secret": PASS } }),
                );
                self.answer(PONG, &message);
                return Ok(());
            }
            let is_refused = message.to_string().contains(self.refused);
            self.answer(
                FRAME,
                &if is_refused {
                    json!({ "evt": "ERROR", "data": { "message": "not like that" } })
                } else {
                    json!({ "evt": null })
                },
            );
            self.told.send(message).expect("a test that listens");
            Ok(())
        }

        fn read(&mut self, buffer: &mut [u8]) -> Result<(), Error> {
            buffer.fill_with(|| self.answers.pop_front().expect("an answer"));
            Ok(())
        }

        fn close(&mut self) -> Result<(), Error> {
            *self.is_closed.lock().expect("a lock") = true;
            Ok(())
        }
    }

    fn card(line: &str) -> PresenceCard {
        PresenceCard {
            lines: [Some(line.to_owned()), None],
            picture: Some(picture("gear", Some("A gear"))),
            badge: Some(picture("robot", None)),
            party: CardParty::here("the party", 2, 4),
            start: 7,
        }
    }

    fn picture(name: &str, text: Option<&str>) -> CardPicture {
        CardPicture {
            name: name.to_owned(),
            text: text.map(str::to_owned),
        }
    }

    #[test]
    fn a_card_waits_for_discord_and_another_one_follows_a_refused_one() {
        let (told, messages) = mpsc::channel();
        let is_closed = Arc::new(Mutex::new(false));
        let discord = FakeDiscord {
            absences: 2,
            refused: "wrong",
            told,
            answers: VecDeque::new(),
            kind: 0,
            is_closed: Arc::clone(&is_closed),
        };
        let (sender, cards) = mpsc::channel();
        let (given, passes) = mpsc::channel();
        let (arrival, arrivals) = mpsc::channel();
        let arrive = move || arrival.send(()).expect("a test that listens");
        let link = PresenceLink::new(discord);
        let courier = thread::spawn(move || deliver(link, &cards, &given, arrive, PACE));
        let next = || messages.recv_timeout(PATIENCE).expect("a message");

        sender.send(card("wrong")).expect("a courier");
        assert_eq!(next(), json!({ "v": 1, "client_id": "1" }));
        let subscription = next();
        assert_eq!(subscription["cmd"], "SUBSCRIBE");
        assert_eq!(subscription["evt"], "ACTIVITY_JOIN");
        let activity = |message: Value| message["args"]["activity"].clone();
        let assets = json!({ "large_image": "gear", "large_text": "A gear", "small_image": "robot" });
        let party = json!({ "id": "the party", "size": [2, 4] });
        let shown = |line: &str| {
            let start = json!({ "start": 7 });
            json!({ "details": line, "assets": assets, "party": party, "timestamps": start })
        };
        assert_eq!(activity(next()), shown("wrong"));
        sender.send(card("right")).expect("a courier");
        assert_eq!(activity(next()), shown("right"));

        assert_eq!(passes.recv_timeout(PATIENCE).as_deref(), Ok(PASS));
        assert_eq!(arrivals.recv_timeout(PATIENCE), Ok(()));

        assert!(!*is_closed.lock().expect("a lock"));
        drop(sender);
        courier.join().expect("a courier that ends");
        assert!(*is_closed.lock().expect("a lock"));
        assert!(arrivals.recv().is_err(), "Discord comes once");
    }

    #[test]
    fn discord_is_given_what_lets_others_come() {
        let pass = PartyPass {
            host: PublicKey::new([7; PublicKey::BYTES]),
            word: PartyWord::draw(),
        };
        let party = CardParty {
            most: 16,
            pass: Some(pass),
            ..CardParty::here("the party", 2, 4).expect("a party")
        };
        let card = PresenceCard {
            party: Some(party),
            ..PresenceCard::default()
        };
        let activity = card.activity().expect("a card that can be written");
        assert_eq!(
            activity["party"],
            json!({ "id": "the party", "size": [2, 16], "privacy": 1 })
        );
        assert_eq!(activity["secrets"], json!({ "join": pass.written() }));
    }
}
