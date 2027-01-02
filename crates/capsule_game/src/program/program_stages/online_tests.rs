//! Two programs whose players meet, play, then go back to their menus.

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use capsule_rehearsal::game::memory::{list, part, word};
use capsule_screen::input::ScreenButton;
use capsule_simulation::battle::UnitThreads;
use rhai::Dynamic;
use tracing::Level;

use super::*;
use crate::activity::FirstActivity;
use crate::editor::{DefinitionFolder, EditorFolders};
use crate::launcher::LauncherSetup;
use crate::online::tests::computer::{ComputerStart, VERSUS};
use crate::online::tests::pilot::{Action, Part};
use crate::online::tests::tested_meeting::TestedMeeting;
use crate::program::SessionLoader;
use crate::settings::OnlineSettings;
use crate::tested_discs::discs;
use crate::tested_graphics::painter;

/// Time between two pictures.
pub(super) const PICTURE_TIME: Duration = Duration::from_millis(16);
/// Pictures between two presses of a button in the menus of the player.
const PRESS_PICTURES: u32 = 5;
/// Pictures between two presses in a shared menu, for each one to be seen before the next one whatever the delay is.
const SHARED_PRESS_PICTURES: u32 = 60;
/// Pictures of the longest wait for something.
const LONGEST_WAIT: u32 = 20_000;
/// Width and height of both windows, in pixels.
pub(super) const SHAPE: [u32; 2] = [640, 480];

pub(super) fn start<'a>(disc: &'a Path, meeting: &'a OnlineSettings) -> ComputerStart<'a> {
    ComputerStart {
        disc,
        languages: &["fr"],
        window: SHAPE,
        modifications: &[],
        game: VERSUS,
        meeting: Some(meeting),
        threads: UnitThreads::One,
    }
}

/// A program that starts where the player meets the others, or on another screen.
fn program(disc: &Path, meeting: &OnlineSettings, screen: Option<&'static str>) -> Program {
    let online = meeting.clone();
    let loader = SessionLoader::new(move |source| {
        let start = start(&source.disc, &online);
        let mut setup = start.initial_setup();
        if let Some(screen) = screen {
            setup.first = FirstActivity::screen(screen.parse()?);
        }
        Ok(setup)
    });
    program_of(disc, meeting, loader)
}

/// A program that makes its games in some way, whose player keeps nothing on the disk.
pub(super) fn program_of(disc: &Path, meeting: &OnlineSettings, loader: SessionLoader) -> Program {
    let mut setup = setup_of(disc, meeting, loader);
    // These players have already added their disc. The launcher tests exercise verification.
    setup.settings.disc = Some(disc.to_path_buf());
    Program::new(setup, &painter().expect("a graphics card"), SHAPE)
}

/// What such a program starts with.
pub(super) fn setup_of(disc: &Path, meeting: &OnlineSettings, loader: SessionLoader) -> ProgramSetup {
    let folder = std::env::temp_dir().join("capsule_online_test");
    ProgramSetup {
        loader,
        disc: Some(disc.to_path_buf()),
        title: "title".parse().expect("an identifier"),
        texts: InterfaceTexts::new(Default::default(), Vec::new()),
        settings: PlayerSettings::default(),
        folder: None,
        editor: EditorFolders {
            game: DefinitionFolder(folder.clone()),
            mods: folder,
        },
        levels: None,
        online: meeting.clone(),
        launcher: LauncherSetup::tested(true),
    }
}

/// What the script of the screen of a player holds.
fn memory(program: &Program) -> Dynamic {
    let session = match &program.stage {
        Stage::Launcher => return Dynamic::UNIT,
        Stage::Playing(playing) => playing.session(),
        Stage::Online(online) => online.session(),
    };
    let screen = session.screen();
    screen.map_or(Dynamic::UNIT, |screen| screen.memory().clone())
}

/// Lets both programs go on until something happens, each player doing what a function tells every few pictures.
fn go_on(
    programs: &mut [Program; 2],
    now: &mut Instant,
    pictures: u32,
    acts: impl Fn(usize, &[Dynamic; 2]) -> Option<Action>,
    is_done: impl Fn(&[Program; 2]) -> bool,
) {
    for picture in 0..LONGEST_WAIT {
        *now += PICTURE_TIME;
        let memories = programs.each_ref().map(memory);
        for (place, program) in programs.iter_mut().enumerate() {
            let mut ports = ControlPorts::default();
            let state = ports.plug(0).expect("a controller");
            let action = acts(place, &memories).filter(|_| picture.is_multiple_of(pictures));
            match action {
                Some(Action::Presses(button)) => state.buttons.extend([button]),
                Some(Action::Writes(text)) => {
                    assert!(program.is_writing(), "nothing reads `{text}`");
                    program.write(&text);
                }
                None => {}
            }
            program.advance(*now, &ports, false);
        }
        if is_done(programs) {
            return;
        }
        thread::sleep(Duration::from_millis(1));
    }
    panic!("nothing happens: {:#?}", programs.each_ref().map(memory));
}

/// Keep diagnostics with the program under test, even when other sessions run in parallel.
pub(super) fn program_log() -> tracing::dispatcher::DefaultGuard {
    let log = tracing_subscriber::fmt()
        .with_max_level(Level::WARN)
        .with_test_writer()
        .finish();
    tracing::subscriber::set_default(log)
}

#[test]
fn two_programs_play_together_then_go_back_to_their_menus() {
    let _log = program_log();
    for disc in discs() {
        let meeting = TestedMeeting::new();
        let mut programs = [(); 2].map(|()| program(&disc, meeting.choice(), None));
        let mut now = Instant::now();
        let is_online = |program: &Program| matches!(program.stage, Stage::Online(_));
        go_on(
            &mut programs,
            &mut now,
            PRESS_PICTURES,
            |place, memories| Part::new(place).action(&memories[place]),
            |programs| programs.iter().all(is_online),
        );
        assert!(!programs.iter().any(Program::has_menu));
        go_on(
            &mut programs,
            &mut now,
            SHARED_PRESS_PICTURES,
            // The first player takes everybody back before any battle.
            |place, _| (place == 0).then_some(Action::Presses(ScreenButton::Cancel)),
            |programs| !programs.iter().any(is_online),
        );
        go_on(
            &mut programs,
            &mut now,
            PRESS_PICTURES,
            |_, _| None,
            |programs| {
                let memories = programs.each_ref().map(memory);
                memories.iter().all(|memory| {
                    word(memory, &["page"]) == "lobby" && part(memory, &["known", "trouble"]).is_unit()
                })
            },
        );
        drop(meeting);
    }
}

#[test]
fn whoever_comes_from_discord_goes_to_the_party_without_being_a_friend() {
    let _log = program_log();
    for disc in discs() {
        let meeting = TestedMeeting::new();
        let mut programs = [None, Some("title")].map(|screen| program(&disc, meeting.choice(), screen));
        let mut now = Instant::now();
        let pass = |program: &Program| program.desk.party().and_then(|party| party.pass);
        go_on(
            &mut programs,
            &mut now,
            PRESS_PICTURES,
            |place, memories| Part::new(place).action(&memories[place]).filter(|_| place == 0),
            |programs| pass(&programs[0]).is_some() && matches!(programs[1].stage, Stage::Playing(_)),
        );
        // Discord gives it to whoever chooses to go to the first player there.
        programs[1].pass = pass(&programs[0]);
        go_on(
            &mut programs,
            &mut now,
            PRESS_PICTURES,
            // The other player makes an account, then does nothing.
            |place, memories| {
                let is_asked = ["door", "form"].contains(&word(&memories[place], &["page"]).as_str());
                Part::new(place)
                    .action(&memories[place])
                    .filter(|_| place == 1 && is_asked)
            },
            |programs| {
                let is_there = |program: &Program| {
                    let party = program.desk.party();
                    let memory = memory(program);
                    party.is_some_and(|party| party.members.len() == 2)
                        && list(&memory, &["known", "party"]).len() == 2
                        && list(&memory, &["known", "friends"]).is_empty()
                };
                programs.iter().all(is_there)
            },
        );
        assert_eq!(pass(&programs[0]), pass(&programs[1]));
        assert_eq!(programs[1].pass, None);
        drop(meeting);
    }
}
