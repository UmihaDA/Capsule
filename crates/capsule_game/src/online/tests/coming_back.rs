//! A player who leaves a game and comes into it again while it goes on.

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use capsule_rehearsal::game::memory::word;
use capsule_screen::saved::SavedData;
use rhai::{Dynamic, Engine};

use super::computer::{Computer, ComputerStart, PATIENCE, REST, SharedSide, VERSUS, starts};
use super::pilot::{Hand, NAMES, Part, meet};
use super::same_game::{FORCES, plays};
use super::tested_meeting::TestedMeeting;
use super::tested_server::TestedServer;
use crate::activity::{SessionSetup, TickOutcome};
use crate::input::ControlState;
use crate::online::RoomNotice;
use crate::tested_discs::discs;

/// Most ticks whoever stays plays before the other one is back.
const LONGEST_ABSENCE: u32 = 30_000;
/// Time whoever stays plays a tick in while the other one goes through the menus, which leaves less to play again.
const ALONE_REST: Duration = Duration::from_millis(12);
/// Seconds of the battles that the server gives, which nobody asks for here.
const BATTLE_SECONDS: u32 = 60;
/// Ticks both of them play afterwards.
const TICKS_TOGETHER: u32 = 3_000;

/// What the players go through.
#[derive(Debug, Clone, Copy)]
struct Stay<'a> {
    /// The game that the first player has chosen.
    game: &'a str,
    /// Ticks before one of them leaves.
    ticks: u32,
    /// Whether they leave during a battle.
    is_in_battle: bool,
    /// The place of the one who leaves, which can be the first one when a server keeps the party.
    leaving: usize,
}

const BATTLE: Stay = Stay {
    game: VERSUS,
    ticks: 6_000,
    is_in_battle: true,
    leaving: 1,
};
const CAMPAIGN: Stay = Stay {
    game: "story",
    ticks: 9_000,
    is_in_battle: false,
    leaving: 1,
};
const MENU: Stay = Stay {
    game: VERSUS,
    ticks: 60,
    is_in_battle: false,
    leaving: 1,
};
/// The first player leaves the server the party.
const MENU_OF_THE_SERVER: Stay = Stay { leaving: 0, ..MENU };
const BATTLE_OF_THE_SERVER: Stay = Stay { leaving: 0, ..BATTLE };
/// The machine plays for whoever leaves this one, and for the fourteen others.
const GIANT_BATTLE: Stay = Stay {
    game: "giant_battle",
    ticks: 1_500,
    is_in_battle: true,
    leaving: 1,
};

/// What the player who comes back has, whose only force has a name of its own.
const CAMPAIGN_OF_ITS_OWN: &str = r#"#{
    name: "A",
    owned: [#{ number: 1, borg: "pl0000", colour: "normal", level: 2, experience: 40, is_new: false }],
    stored: [],
    crystals: [],
    next_number: 2,
    forces: [#{ name: "Mine", units: [1] }],
    force: 0,
}"#;

/// The players with what they have done since they are both there.
struct Pair {
    computers: [Computer; 2],
    hands: [Hand; 2],
    tick: u32,
    digests: [Vec<u64>; 2],
}

impl Pair {
    fn side(&mut self, place: usize) -> &mut SharedSide {
        self.computers[place].shared().expect("the shared game")
    }

    /// Whether both of them play.
    fn is_together(&mut self) -> bool {
        let mut computers = self.computers.iter_mut();
        computers.all(|computer| computer.shared().is_some_and(|side| !side.is_late()))
    }

    /// Runs the next tick of a player unless they wait for the other one, or as many as there are when they come late.
    fn runs(&mut self, place: usize) {
        let tick = self.tick;
        let computer = &mut self.computers[place];
        if computer.shared().is_none() {
            computer.acts(Part::new(place), tick);
            return;
        }
        let side = self.side(place);
        if side.is_late() {
            while side.is_late() {
                let outcome = side.try_run(ControlState::default());
                if outcome.expect("a tick that the others have played") == TickOutcome::Awaited {
                    return;
                }
            }
        } else {
            let side = self.computers[place].shared().expect("the shared game");
            let state = plays(side, place, &mut self.hands[place], tick);
            let outcome = side.try_run(state);
            let outcome =
                outcome.unwrap_or_else(|end| panic!("tick {tick} of {place} on {}: {end:?}", side.screen()));
            if outcome == TickOutcome::Awaited {
                return;
            }
        }
        let side = self.side(place);
        let digest = side.session().digest();
        self.digests[place].push(digest);
    }

    /// Runs a tick for both, or for one of them when the other one waits.
    ///
    /// The one who comes back may be ahead, and nobody stops the other computer when a player waits for it.
    fn run(&mut self) {
        let start = Instant::now();
        let played = self.played();
        loop {
            (0..self.computers.len()).for_each(|place| self.runs(place));
            if self.played() > played {
                break;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "nobody answers on {}",
                self.side(0).screen()
            );
            thread::sleep(REST);
        }
        self.tick += 1;
    }

    /// Ticks both of them have played.
    fn played(&self) -> usize {
        self.digests.iter().map(Vec::len).sum()
    }
}

/// Makes a player leave and come back, a server keeping the party when it is the first one.
fn come_back(discs: [&Path; 2], stay: Stay<'_>) {
    let meeting = TestedMeeting::new();
    let leaving = stay.leaving;
    let server = (leaving == 0).then(|| {
        // The stays go on at the same time, each one with a server of its own.
        let name = format!("coming_back_{}", stay.ticks);
        TestedServer::new(&name, &meeting, BATTLE_SECONDS)
    });
    let choice = server.as_ref().map_or(meeting.choice(), TestedServer::choice);
    let [first, second] = starts(discs, choice);
    let campaign: Dynamic = Engine::new().eval(CAMPAIGN_OF_ITS_OWN).expect("a valid value");
    let saved = SavedData::default();
    saved.set("campaign".to_owned(), campaign);
    let setup = SessionSetup {
        saved: saved.into(),
        ..second.initial_setup()
    };
    let first = ComputerStart {
        game: stay.game,
        ..first
    };
    let mut computers = [first.turned_on(), second.with_setup(setup)];
    meet(&mut computers);
    let mut pair = Pair {
        computers,
        hands: [Hand::new(3), Hand::new(4)],
        tick: 0,
        digests: Default::default(),
    };
    while pair.tick < stay.ticks || stay.is_in_battle && pair.side(0).session().battle().is_none() {
        pair.run();
    }
    if pair.side(1).screen() == FORCES {
        assert_eq!(word(pair.side(1).memory(), &["choices", "0", "name"]), NAMES[0]);
    }
    pair.computers[leaving].leave(None);
    pair.digests = Default::default();
    let gone = pair.tick;
    while !pair.is_together() {
        pair.run();
        if pair.computers[leaving].shared().is_none() {
            thread::sleep(ALONE_REST);
        }
        let absence = pair.tick - gone;
        let memory = pair.computers[leaving].memory();
        assert!(absence < LONGEST_ABSENCE, "{memory:#?}");
    }
    println!(
        "back after {} ticks on {}",
        pair.tick - gone,
        pair.side(1 - leaving).screen()
    );
    for _ in 0..TICKS_TOGETHER {
        pair.run();
    }
    let brought = pair.computers.each_mut().map(|computer| {
        let brought = computer.shared().expect("the shared game").session().brought();
        let campaigns = brought.slots().map(|slot| brought.slot(slot).get("campaign"));
        campaigns
            .map(|campaign| format!("{campaign:?}"))
            .collect::<Vec<_>>()
    });
    assert!(brought[0][1].contains("Mine"), "{}", brought[0][1]);
    assert_eq!(brought[0], brought[1]);
    let name = NAMES[leaving]
        .parse::<capsule_network::account::PlayerName>()
        .expect("a name");
    let notices = [RoomNotice::Left(name.clone()), RoomNotice::Entered(name)];
    assert_eq!(pair.side(1 - leaving).notices(), notices);
    assert!(pair.side(leaving).notices().is_empty());
    let (stayed, back) = (&pair.digests[1 - leaving], &pair.digests[leaving]);
    let start = stayed.iter().position(|digest| *digest == back[0]);
    let start = start.expect("a tick where both games are the same");
    let shared = back.len().min(stayed.len() - start);
    assert!(shared > TICKS_TOGETHER as usize / 2, "{shared} ticks");
    assert_eq!(stayed[start..start + shared], back[..shared]);
}

/// Each disc of the tests with the next one, which is the same when there is only one.
fn come_back_with_all(stay: Stay<'_>) {
    let discs = discs();
    for (index, first) in discs.iter().enumerate() {
        let second = &discs[(index + 1) % discs.len()];
        come_back([first, second], stay);
    }
}

#[test]
fn a_player_comes_back_into_a_versus() {
    come_back_with_all(BATTLE);
}

#[test]
fn a_player_comes_back_into_a_campaign() {
    come_back_with_all(CAMPAIGN);
}

#[test]
fn a_player_comes_back_before_anything_is_chosen() {
    come_back_with_all(MENU);
}

#[test]
fn a_player_comes_back_into_a_giant_battle() {
    come_back_with_all(GIANT_BATTLE);
}

#[test]
fn whoever_has_gathered_the_party_comes_back_before_anything_is_chosen() {
    come_back_with_all(MENU_OF_THE_SERVER);
}

#[test]
fn whoever_has_gathered_the_party_comes_back_into_a_versus() {
    come_back_with_all(BATTLE_OF_THE_SERVER);
}
