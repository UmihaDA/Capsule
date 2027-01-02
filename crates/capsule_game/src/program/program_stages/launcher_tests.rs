//! What becomes of the disc and of the mods while the player has not started the game.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

use capsule_network::account::PublicKey;
use capsule_network::party::PartyWord;
use capsule_screen::input::ScreenButton;

use super::online_tests::{SHAPE, setup_of, start};
use super::tests::{program, settle};
use super::*;
use crate::activity::FirstActivity;
use crate::launcher::{DiscState, LauncherRequest, LauncherSetup};
use crate::program::SessionLoader;
use crate::settings::OnlineSettings;
use crate::tested_discs::discs;
use crate::tested_graphics::painter;

/// Time of a tick, and a little more for none to be missed.
const TICK_TIME: Duration = Duration::from_micros(16_700);

/// Lets the room and what follows it go on for some ticks, with what the player holds.
fn tick(program: &mut Program, now: &mut Instant, ticks: u32, held: &ControlPorts) {
    for _ in 0..ticks {
        *now += TICK_TIME;
        program.advance(*now, held, false);
    }
}

/// Lets the player play, once the room is there, and gives how many ticks it takes for the game to come.
fn leave(program: &mut Program, held: &ControlPorts) -> (u32, Instant) {
    let mut now = Instant::now();
    while program.is_busy() {
        program.advance(now, held, false);
        std::thread::sleep(Duration::from_millis(1));
        now = Instant::now();
    }
    assert_eq!(program.follow_launcher(LauncherRequest::Play), None);
    let mut ticks = 0;
    while matches!(program.stage, Stage::Launcher) {
        tick(program, &mut now, 1, held);
        ticks += 1;
        assert!(ticks < 1000, "the game does not come");
    }
    (ticks, now)
}

/// The screen of the game that the player plays, and what it was told.
fn place(program: &Program) -> (String, bool) {
    let session = match &program.stage {
        Stage::Playing(playing) => playing.session(),
        _ => program.ready.as_ref().expect("a game"),
    };
    match session.place() {
        Some(FirstActivity::Screen { screen, arguments }) => {
            let follows = arguments
                .get("follows_launcher")
                .is_some_and(|told| told.is::<bool>());
            (screen.as_str().to_owned(), follows)
        }
        _ => panic!("the game has no screen"),
    }
}

fn go_on(program: &mut Program) {
    program.advance(Instant::now(), &ControlPorts::default(), false);
}

/// A program that waits for the player with a disc.
fn waiting(disc: &Path) -> Program {
    started(disc, false)
}

/// A program that starts as the game does, after what comes before it or not.
fn started(disc: &Path, is_skipped: bool) -> Program {
    let mut setup = launcher_setup(disc, is_skipped);
    setup.settings.disc = Some(disc.to_path_buf());
    Program::new(setup, &painter().expect("a graphics card"), SHAPE)
}

/// A new disc still needs to pass the checksum check before the launcher can remember it.
fn adding(disc: &Path) -> Program {
    let setup = launcher_setup(disc, false);
    Program::new(setup, &painter().expect("a graphics card"), SHAPE)
}

fn launcher_setup(disc: &Path, is_skipped: bool) -> ProgramSetup {
    // The player meets nobody.
    let meeting = OnlineSettings {
        relays: Some(Vec::new()),
        ..OnlineSettings::default()
    };
    let choice = meeting.clone();
    let loader = SessionLoader::new(move |source| {
        let start = start(&source.disc, &choice);
        Ok(SessionSetup {
            first: FirstActivity::screen("opening".parse()?),
            ..start.initial_setup()
        })
    });
    ProgramSetup {
        launcher: LauncherSetup::tested(is_skipped),
        ..setup_of(disc, &meeting, loader)
    }
}

#[test]
fn an_unrecognised_disc_is_remembered_only_after_consent() {
    for disc in discs() {
        let mut program = adding(&disc);
        settle(&mut program);
        if program.waiting_disc.is_none() {
            assert_eq!(program.setup.settings.disc.as_ref(), Some(&disc));
            continue;
        }
        assert!(program.ready.is_none());
        assert!(program.setup.settings.disc.is_none());
        program.answer_warning(false);
        assert!(program.waiting_disc.is_none());
        assert!(program.setup.disc.is_none());
        assert!(program.setup.settings.disc.is_none());
        program.load(disc.clone());
        settle(&mut program);
        assert!(program.waiting_disc.is_some());
        program.answer_warning(true);
        assert_eq!(program.setup.settings.disc.as_ref(), Some(&disc));
        assert!(program.ready.is_some());
        program.load(disc.clone());
        settle(&mut program);
        assert!(program.waiting_disc.is_some());
        program.answer_warning(false);
        assert_eq!(program.setup.settings.disc.as_ref(), Some(&disc));
        assert!(program.ready.is_some());
    }
}

#[test]
fn the_game_waits_for_the_player() {
    for disc in discs() {
        let mut program = adding(&disc);
        assert_eq!(program.disc_state(), DiscState::Loading);
        settle(&mut program);
        if program.waiting_disc.is_some() {
            program.answer_warning(true);
        }
        go_on(&mut program);
        assert!(matches!(program.disc_state(), DiscState::Ready { .. }));
        assert!(matches!(program.stage, Stage::Launcher) && program.has_menu());
        // The disc is remembered as soon as it is known to be the right one.
        assert_eq!(program.setup.settings.disc.as_deref(), Some(disc.as_path()));
        leave(&mut program, &ControlPorts::default());
        assert!(program.ready.is_none());
        assert!(!program.launcher.is_furnishing() && program.launcher.shape().is_none());
    }
}

#[test]
fn a_room_of_the_game_is_behind_the_pages() {
    for disc in discs() {
        let mut program = waiting(&disc);
        assert_eq!(program.picture().shape, SHAPE);
        settle(&mut program);
        while program.is_busy() {
            go_on(&mut program);
            std::thread::sleep(Duration::from_millis(1));
        }
        let room = program.launcher.shape().expect("a room");
        assert_eq!(program.picture().shape, room);
        // The game that waits is another one.
        go_on(&mut program);
        assert!(matches!(program.disc_state(), DiscState::Ready { .. }));
    }
}

#[test]
fn the_game_follows_the_room_that_is_left() {
    for disc in discs() {
        let mut program = waiting(&disc);
        settle(&mut program);
        assert_eq!(place(&program), ("opening".to_owned(), true));
        let departure = program.setup.launcher.look.sizes.departure;
        let (ticks, _) = leave(&mut program, &ControlPorts::default());
        // The first picture asks the room to leave.
        assert!(ticks.abs_diff(departure + 1) <= 1, "{ticks}");
        assert_eq!(place(&program), ("opening".to_owned(), true));
        // The logos of the game are only left out after the room.
        let mut program = started(&disc, true);
        settle(&mut program);
        go_on(&mut program);
        assert!(matches!(program.stage, Stage::Playing(_)));
        assert_eq!(place(&program), ("opening".to_owned(), false));
    }
}

#[test]
fn the_button_that_asks_for_the_game_does_nothing_in_it() {
    let mut held = ControlPorts::default();
    let state = held.plug(0).expect("a controller");
    state.buttons.extend([ScreenButton::Start, ScreenButton::Confirm]);
    let idle = ControlPorts::default();
    let is_leaving = |program: &Program| match &program.stage {
        Stage::Playing(playing) => playing.session().is_loading() || place(program).0 != "opening",
        _ => false,
    };
    for disc in discs() {
        let mut program = waiting(&disc);
        settle(&mut program);
        let (_, mut now) = leave(&mut program, &held);
        tick(&mut program, &mut now, 30, &held);
        assert!(!is_leaving(&program));
        // Pressed once more, it ends the opening.
        tick(&mut program, &mut now, 2, &idle);
        tick(&mut program, &mut now, 2, &held);
        for _ in 0..600 {
            tick(&mut program, &mut now, 1, &idle);
        }
        assert!(is_leaving(&program));
    }
}

#[test]
fn a_player_who_does_not_wait_plays_as_soon_as_the_disc_is_read() {
    for disc in discs() {
        let mut program = waiting(&disc);
        program.follow_launcher(LauncherRequest::Play);
        settle(&mut program);
        leave(&mut program, &ControlPorts::default());
        // Going back while it is read cancels it.
        let mut program = waiting(&disc);
        program.follow_launcher(LauncherRequest::Play);
        program.advance(Instant::now(), &ControlPorts::default(), true);
        settle(&mut program);
        assert!(matches!(program.stage, Stage::Launcher));
        // Somebody who is joined from Discord does not wait either.
        program.pass = Some(PartyPass {
            host: PublicKey::new([7; PublicKey::BYTES]),
            word: PartyWord::draw(),
        });
        go_on(&mut program);
        assert!(matches!(program.stage, Stage::Playing(_)));
    }
}

#[test]
fn a_disc_that_is_refused_leaves_the_one_that_is_ready() {
    for disc in discs() {
        let mut program = waiting(&disc);
        settle(&mut program);
        program.refuse(&anyhow::anyhow!("another disc"));
        assert!(program.launcher.problem().is_some());
        assert_eq!(program.setup.disc.as_deref(), Some(disc.as_path()));
        assert!(matches!(program.disc_state(), DiscState::Ready { .. }));
    }
}

#[test]
fn the_mods_are_kept_whatever_becomes_of_the_disc() {
    let changes =
        |is_on| LauncherRequest::ChangeMods([("wide".parse().expect("a valid name"), is_on)].into());
    let choice = |program: &Program| {
        let choices = &program.setup.settings.content.modifications;
        choices.values().copied().next()
    };
    // Without any disc, nothing is read.
    let Some((mut without, count)) = program(None, false) else {
        return;
    };
    without.follow_launcher(changes(true));
    assert!(without.loading.is_none());
    assert_eq!((choice(&without), count.load(Ordering::SeqCst)), (Some(true), 0));
    // The disc is what is wrong.
    let Some((mut refused, count)) = program(Some("disc.wbfs".into()), false) else {
        return;
    };
    refused.follow_launcher(changes(true));
    // Another change comes while the disc is read with the first one.
    assert_eq!(refused.wanted_content().modifications.len(), 1);
    refused.follow_launcher(changes(false));
    settle(&mut refused);
    assert_eq!(choice(&refused), Some(false));
    assert!(count.load(Ordering::SeqCst) >= 1);
    assert!(matches!(refused.launcher.problem(), Some(StartProblem::Disc(_))));
}
