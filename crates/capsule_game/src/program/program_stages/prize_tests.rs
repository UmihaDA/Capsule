//! The mods in memory come and go while the player is in the menus.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use capsule_content::library::ContentLibrary;
use capsule_content::modification::CarriedReach;
use capsule_rehearsal::game::memory::{list, word};
use capsule_screen::input::ScreenButton;

use super::online_tests::{PICTURE_TIME, program_log, program_of, start};
use super::*;
use crate::activity::FirstActivity;
use crate::online::tests::tested_meeting::TestedMeeting;
use crate::program::SessionLoader;
use crate::settings::UserFolder;
use crate::tested_discs::discs;
use crate::tested_prize::{DYE, PRIZE, carrying, prize};

const TITLE: &str = "title";
const ONLINE: &str = "online";
const GARAGE: &str = "garage";
const CAMPAIGN: &str = "campaign";
/// Time between two pictures, for the other threads to give what they have made.
const REST: Duration = Duration::from_millis(2);
/// Longest time to wait for something, on a computer that does much else.
const PATIENCE: Duration = Duration::from_secs(180);
/// Pictures a button is held for, at least one of which has a tick of the game.
const PRESS: u32 = 3;
/// Pictures the player goes on for while the content is read.
const MEANWHILE: u32 = 60;
/// Pictures after which a screen that is opened again has to be as it was.
const AT_ONCE: u32 = 5;
/// Pictures the player stays on a screen for.
const STAY: u32 = 600;

/// A program that starts on a screen with the prize, whatever the player has online.
fn program(
    disc: &Path,
    meeting: &TestedMeeting,
    screen: &'static str,
    folder: Option<UserFolder>,
) -> Program {
    let online = meeting.choice().clone();
    let has_started = AtomicBool::new(false);
    let loader = SessionLoader::new(move |source| {
        let start = start(&source.disc, &online);
        let carried = if has_started.swap(true, Ordering::SeqCst) {
            source.carried
        } else {
            vec![prize()]
        };
        let setup = start.setup(carrying(&start.library(), &carried));
        Ok(SessionSetup {
            first: FirstActivity::screen(screen.parse().expect("a valid name")),
            save_files: folder.as_ref().map(UserFolder::saves),
            ..setup
        })
    });
    program_of(disc, meeting.choice(), loader)
}

/// The screen of the player, and whether the prize is there.
fn state(program: &Program) -> (String, bool) {
    let Stage::Playing(playing) = &program.stage else {
        return Default::default();
    };
    let session = playing.session();
    let screen = session.played_screen().map(|screen| screen.id().to_string());
    let has_prize = session.library().added_borgs().next().is_some();
    (screen.unwrap_or_default(), has_prize)
}

/// The borgs that the campaign of the player has at hand.
fn owned(program: &Program) -> Vec<String> {
    let Stage::Playing(playing) = &program.stage else {
        return Vec::new();
    };
    let campaign = playing.session().own_saves().player.chosen().get(CAMPAIGN);
    let units = campaign
        .map(|campaign| list(&campaign, &["owned"]))
        .unwrap_or_default();
    units.iter().map(|unit| word(unit, &["borg"])).collect()
}

/// A program and the time of its player.
struct Visit {
    program: Program,
    now: Instant,
    /// Pictures shown with the content that is there while another one is being read.
    waited: u32,
}

impl Visit {
    fn new(program: Program) -> Self {
        Self {
            program,
            now: Instant::now(),
            waited: 0,
        }
    }

    /// Shows one more picture, a button being pressed or not.
    ///
    /// The player goes on for a moment while each content is read, then their time stands still, however long it takes
    /// on this computer: the main menu leaves by itself when nobody does anything.
    fn show_picture(&mut self, button: Option<ScreenButton>) {
        self.waited = if self.program.loading.is_some() {
            self.waited + 1
        } else {
            0
        };
        if self.waited <= MEANWHILE {
            self.now += PICTURE_TIME;
        }
        let mut ports = ControlPorts::default();
        let state = ports.plug(0).expect("a controller");
        state.buttons.extend(button);
        let before = content(&self.program);
        self.program.advance(self.now, &ports, false);
        if content(&self.program) != before {
            // Another one may already be read, and the screen has to live before it is there.
            self.waited = 0;
        }
        thread::sleep(REST);
    }

    /// Goes on until something happens.
    fn wait_until(&mut self, is_done: impl Fn(&Program) -> bool) {
        let start = Instant::now();
        while !is_done(&self.program) {
            self.show_picture(None);
            let problem = self.program.launcher.problem();
            let reading = self.program.loading.as_ref().map(|loading| &loading.purpose);
            assert!(
                start.elapsed() < PATIENCE,
                "nothing happens on {:?}, the launcher telling {problem:?} and {reading:?} being read",
                state(&self.program),
            );
        }
    }

    /// Lets the player stay where they are, where nothing is read.
    fn stay(&mut self) {
        let before = state(&self.program);
        for _ in 0..STAY {
            self.show_picture(None);
            assert!(self.program.loading.is_none());
        }
        assert_eq!(state(&self.program), before);
    }
}

/// Which content the player has, if any.
fn content(program: &Program) -> Option<*const ContentLibrary> {
    match &program.stage {
        Stage::Playing(playing) => Some(Arc::as_ptr(playing.session().library())),
        Stage::Launcher | Stage::Online(_) => None,
    }
}

/// Whether the player is on a screen, with the prize or without it.
fn is_at(screen: &str, has_prize: bool) -> impl Fn(&Program) -> bool {
    move |program| state(program) == (screen.to_owned(), has_prize)
}

/// Whether the screen could be opened again as it is.
fn has_arrived(program: &Program) -> bool {
    let Stage::Playing(playing) = &program.stage else {
        return false;
    };
    let screen = playing.session().played_screen();
    screen.is_some_and(|screen| screen.stay().is_some())
}

/// Every file of a folder, with what it holds.
fn files(folder: &Path) -> Vec<(String, String)> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let files = entries.flat_map(|entry| {
        let path = entry.expect("a file").path();
        if path.is_dir() {
            files(&path)
        } else {
            let content = fs::read(&path).expect("a readable file");
            vec![(
                path.display().to_string(),
                String::from_utf8_lossy(&content).into_owned(),
            )]
        }
    });
    files.collect()
}

#[test]
fn the_mods_in_memory_come_and_go_on_the_same_screen() {
    let _log = program_log();
    for (number, disc) in discs().iter().enumerate() {
        for screen in [TITLE, ONLINE] {
            let meeting = TestedMeeting::new();
            let folder = std::env::temp_dir().join(format!("capsule_prize_{}_{number}", std::process::id()));
            let user = UserFolder::new(Some(folder.clone())).expect("a folder");
            let mut visit = Visit::new(program(disc, &meeting, screen, Some(user)));
            visit.wait_until(is_at(screen, true));

            // The player is not online, and has nothing there.
            visit.wait_until(is_at(screen, false));
            visit.stay();

            visit.program.carry(vec![prize()]);
            assert!(visit.program.loading.is_some());
            visit.wait_until(is_at(screen, true));
            assert!(
                owned(&visit.program).contains(&PRIZE.to_owned()),
                "{:?}",
                owned(&visit.program)
            );
            // The screen goes on from where it was, without arriving once more.
            for _ in 0..AT_ONCE {
                visit.show_picture(None);
            }
            assert!(has_arrived(&visit.program));
            visit.wait_until(is_at(screen, false));

            // The campaign names the borg, and nothing tells what it is.
            let files = files(&folder);
            drop(meeting);
            let _ = fs::remove_dir_all(&folder);
            assert!(files.iter().any(|(_, content)| content.contains(PRIZE)));
            assert!(
                files
                    .iter()
                    .all(|(name, content)| !name.contains("prize_borg") && !content.contains(DYE)),
                "{files:?}"
            );
        }
    }
}

#[test]
fn nothing_is_read_while_the_player_is_elsewhere() {
    let _log = program_log();
    for disc in discs() {
        let meeting = TestedMeeting::new();
        let mut visit = Visit::new(program(&disc, &meeting, GARAGE, None));
        visit.wait_until(is_at(GARAGE, true));
        visit.stay();

        // The player leaves, and the prize goes away as soon as the main menu is there.
        for _ in 0..PRESS {
            visit.show_picture(Some(ScreenButton::Start));
        }
        visit.wait_until(is_at(TITLE, false));
        assert!(owned(&visit.program).contains(&PRIZE.to_owned()));
        drop(meeting);
    }
}

#[test]
fn mods_that_cannot_be_used_are_not_tried_again() {
    let _log = program_log();
    for disc in discs() {
        let meeting = TestedMeeting::new();
        let mut visit = Visit::new(program(&disc, &meeting, TITLE, None));
        visit.wait_until(is_at(TITLE, false));
        let broken = [
            ("mod.toml", "id = 'broken'\nname = 'Broken'\nversion = '1.0'"),
            (
                "content/borgs/broken.toml",
                "based_on = 'pl0615'\naffinity = 'nothing'",
            ),
        ];
        let broken = broken.map(|(path, content)| (path.to_owned(), content.as_bytes().to_owned()));
        let broken = Arc::new(
            CarriedModification::new(broken.into(), CarriedReach::Additions).expect("a valid manifest"),
        );
        visit.program.carry(vec![Arc::clone(&broken)]);
        visit.wait_until(|program| program.refused_prizes.is_some());
        assert_eq!(visit.program.refused_prizes, Some(vec![broken]));
        assert_eq!(state(&visit.program), (TITLE.to_owned(), false));
        drop(meeting);
    }
}
