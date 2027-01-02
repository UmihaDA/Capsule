use std::fs;
use std::path::Path;

use capsule_rehearsal::game::memory::word;

use super::computer::{Computer, ComputerStart, SharedSide, starts};
use super::pilot::{Hand, NAMES, go_through_menus, meet};
use super::same_game::plays;
use super::tested_meeting::TestedMeeting;
use crate::input::ControlState;
use crate::online::{RoomEnd, RoomNotice};
use crate::tested_discs::discs;

/// Ticks everybody plays before something happens.
const SHARED_TICKS: u32 = 200;
/// Ticks whoever stays plays alone.
const LONELY_TICKS: u32 = 400;
/// Ticks in which computers that differ have to notice it.
const LONGEST_DIFFERENCE: u32 = 4_000;

fn side(computer: &mut Computer) -> &mut SharedSide {
    computer.shared().expect("the shared game")
}

/// Two computers whose players play for a while.
fn playing(disc: &Path, meeting: &TestedMeeting) -> [Computer; 2] {
    let mut computers = starts([disc; 2], meeting.choice()).map(|start| start.turned_on());
    meet(&mut computers);
    for _ in 0..SHARED_TICKS {
        for computer in &mut computers {
            side(computer).run(ControlState::default()).expect("a tick");
        }
    }
    computers
}

/// The other player is told, then plays alone.
fn goes_on_alone(computer: &mut Computer, notice: &RoomNotice) {
    let mut hand = Hand::new(5);
    for _ in 0..LONELY_TICKS {
        side(computer).run(hand.prepares()).expect("a tick alone");
    }
    assert_eq!(side(computer).notices(), std::slice::from_ref(notice));
}

#[test]
fn whoever_stays_goes_on_alone() {
    for disc in discs() {
        // The computer of the first player keeps the party.
        for leaving in [1, 0] {
            let meeting = TestedMeeting::new();
            let mut computers = playing(&disc, &meeting);
            computers[leaving].leave(None);
            let name = NAMES[leaving].parse().expect("a name");
            goes_on_alone(&mut computers[1 - leaving], &RoomNotice::Left(name));
        }
    }
}

#[test]
fn everybody_goes_on_alone_without_whoever_keeps_the_party() {
    for disc in discs() {
        let meeting = TestedMeeting::new();
        let [first, mut second] = playing(&disc, &meeting);
        drop(first);
        goes_on_alone(&mut second, &RoomNotice::Lost);
    }
}

#[test]
fn the_players_do_not_need_the_meeting_place_any_more_once_they_play() {
    for disc in discs() {
        let meeting = TestedMeeting::new();
        let mut computers = playing(&disc, &meeting);
        drop(meeting);
        for _ in 0..LONELY_TICKS {
            for computer in &mut computers {
                side(computer).run(ControlState::default()).expect("a tick");
            }
        }
        for computer in &mut computers {
            assert!(side(computer).notices().is_empty());
        }
    }
}

/// What somebody adds to the content of their game, where a borg costs nothing.
const WEAK_BORG: (&str, &str) = ("definitions/borgs/pl0615.toml", "energy_cost = { normal = 1 }");

/// A mod that comes among those of a computer once the others have let it in, and that the game of the party reads.
const LATE_MOD: [(&str, &str); 2] = [
    ("mod.toml", "id = 'late'\nname = 'Late'\nversion = '1.0'"),
    (
        "content/rules/battle.toml",
        "jump_wait_ticks = 30\nstick_directions = 2",
    ),
];

fn write_mod(files: [(&str, &str); 2], folder: &Path) {
    for (name, content) in files {
        let path = folder.join("mod").join(name);
        fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        fs::write(path, content).expect("a file");
    }
}

/// Copies the content of a game, with something that somebody has changed in it.
fn change_content(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).expect("the content of the game") {
        let (from, to) = entry
            .map(|entry| (entry.path(), to.join(entry.file_name())))
            .expect("a file");
        if from.is_dir() {
            fs::create_dir_all(&to).expect("a folder");
            change_content(&from, &to);
        } else {
            fs::copy(from, to).expect("a file");
        }
    }
}

/// Turns a computer on, whose player has another folder of mods.
fn with_folder(start: &ComputerStart, folder: &Path) -> Computer {
    let mut library = start.library();
    library.paths.modifications.push(folder.to_path_buf());
    start.with(library)
}

#[test]
fn a_computer_whose_game_is_changed_does_not_come_in() {
    for disc in discs() {
        let meeting = TestedMeeting::new();
        let [first, second] = starts([&disc; 2], meeting.choice());
        let mut library = second.library();
        let content = meeting.folder("content");
        change_content(&library.paths.content, &content);
        let (name, changed) = WEAK_BORG;
        assert!(!content.join(name).exists());
        fs::write(content.join(name), changed).expect("a file");
        library.paths.content = content;
        let mut computers = [first.turned_on(), second.with(library)];
        go_through_menus(&mut computers, |computers| {
            let reason = word(computers[1].memory(), &["known", "trouble", "reason"]);
            if reason.starts_with("other_") {
                assert_eq!(reason, "other_content");
                return true;
            }
            false
        });
    }
}

#[test]
fn computers_that_do_not_play_the_same_stop() {
    for disc in discs() {
        let meeting = TestedMeeting::new();
        let [first, second] = starts([&disc; 2], meeting.choice());
        let folder = meeting.folder("late");
        let mut computers = [first.turned_on(), with_folder(&second, &folder)];
        go_through_menus(&mut computers, |computers| {
            let is_online = |computer: &Computer| word(computer.memory(), &["known", "step"]) == "online";
            computers.iter().all(is_online)
        });
        write_mod(LATE_MOD, &folder);
        meet(&mut computers);
        let mut hands = [Hand::new(6), Hand::new(7)];
        let mut ends = [None, None];
        for tick in 0..LONGEST_DIFFERENCE {
            for (place, (computer, end)) in computers.iter_mut().zip(&mut ends).enumerate() {
                let side = side(computer);
                let state = plays(side, place, &mut hands[place], tick);
                *end = side.run(state).err();
            }
            if ends.iter().any(Option::is_some) {
                break;
            }
        }
        for (computer, end) in computers.iter_mut().zip(ends) {
            // The other one hears it a little later.
            let hears = |computer: &mut Computer| {
                (0..LONGEST_DIFFERENCE).find_map(|_| side(computer).run(ControlState::default()).err())
            };
            let end = end.or_else(|| hears(computer));
            assert!(matches!(end, Some(RoomEnd::StatesDiffer(_))), "{end:?}");
            computer.leave(end);
            computer.run_own(None);
            computer.run_own(None);
            assert_eq!(
                word(computer.memory(), &["known", "trouble", "reason"]),
                "states_differ"
            );
        }
    }
}

#[test]
fn the_mods_of_a_player_do_not_count() {
    for disc in discs() {
        let meeting = TestedMeeting::new();
        let [first, second] = starts([&disc; 2], meeting.choice());
        let second = ComputerStart {
            modifications: &["g_blue", "campaign_coop"],
            ..second
        };
        let mut computers = [first.turned_on(), second.turned_on()];
        meet(&mut computers);
        for _ in 0..SHARED_TICKS {
            let digests = computers.each_mut().map(|computer| {
                let side = side(computer);
                side.run(ControlState::default()).expect("a tick");
                side.session().digest()
            });
            assert_eq!(digests[0], digests[1]);
        }
        let known = computers.each_mut().map(|computer| {
            let library = side(computer).session().library();
            let loaded = library.modifications.loaded.iter();
            loaded.map(|one| one.manifest.id.to_string()).collect::<Vec<_>>()
        });
        assert_eq!(known[0], known[1]);
        assert!(!known[1].iter().any(|id| id == "g_blue"));
    }
}
