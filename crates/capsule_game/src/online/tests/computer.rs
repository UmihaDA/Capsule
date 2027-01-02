//! A computer whose player goes through the menus, without being drawn nor heard.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use capsule_content::library::ContentLibrary;
use capsule_content::modification::{CarriedModification, ContentChoices};
use capsule_screen::saved::{SavedData, SavedSlots};
use capsule_simulation::battle::UnitThreads;
use glam::Vec2;
use rhai::{Dynamic, Map};

use super::pilot::Action;
use crate::activity::{FirstActivity, GameSession, SessionSetup, TickOutcome};
use crate::audio::GameSounds;
use crate::battle::BattleSetup;
use crate::drawing::PicturePainter;
use crate::input::{ControlPorts, ControlState};
use crate::online::{OnlineDesk, RoomEnd, RoomNotice, RoomOrigin, RoomStart, SharedPlay};
use crate::screen::ScreenView;
use crate::settings::{OnlineSettings, UserFolder};
use crate::tested_discs::{discs, library_among};
use crate::tested_graphics::{drawn, painter};

/// The screen where they do, and the part of the save where it keeps what the player has chosen.
const SCREEN: &str = "online";
const CHOICES: &str = "online";
/// What the party plays when nothing else is chosen.
pub const VERSUS: &str = "versus";
/// Longest time to wait for another computer.
pub const PATIENCE: Duration = Duration::from_secs(600);
/// Time between two looks at what another computer has sent.
pub const REST: Duration = Duration::from_micros(200);

/// What a computer is.
#[derive(Debug, Clone, Copy)]
pub struct ComputerStart<'a> {
    /// The disc of the player.
    pub disc: &'a Path,
    /// The languages of the player.
    pub languages: &'a [&'a str],
    /// The size of the window.
    pub window: [u32; 2],
    /// The mods that the player has turned on.
    pub modifications: &'a [&'a str],
    /// What the party plays when the player is the first one of it.
    pub game: &'a str,
    /// Where the player meets the others, if they do.
    pub meeting: Option<&'a OnlineSettings>,
    /// Where the units think.
    pub threads: UnitThreads,
}

/// Two computers with nothing in common but the content, each one with its disc.
pub fn starts<'a>([disc, other_disc]: [&'a Path; 2], meeting: &'a OnlineSettings) -> [ComputerStart<'a>; 2] {
    let first = ComputerStart {
        disc,
        languages: &["fr"],
        window: [1920, 1080],
        modifications: &[],
        game: VERSUS,
        meeting: Some(meeting),
        threads: UnitThreads::One,
    };
    let second = ComputerStart {
        disc: other_disc,
        languages: &["en"],
        window: [600, 1000],
        threads: UnitThreads::Several,
        ..first
    };
    [first, second]
}

/// A computer and what is on it.
pub struct Computer {
    own: GameSession,
    desk: OnlineDesk,
    shared: Option<SharedSide>,
    window: [u32; 2],
    painter: PicturePainter,
}

/// The game that the others play too.
pub struct SharedSide {
    session: GameSession,
    play: SharedPlay,
    sounds: GameSounds,
    notices: Vec<RoomNotice>,
}

impl ComputerStart<'_> {
    /// Everything the game knows on this computer.
    pub fn library(&self) -> ContentLibrary {
        let on = self
            .modifications
            .iter()
            .map(|name| (name.parse().expect("a valid name"), true));
        let choices = ContentChoices {
            modifications: on.collect::<BTreeMap<_, _>>(),
            ..ContentChoices::default()
        };
        let folders = ["mods", "server_mods"].map(Path::new);
        let library = library_among(self.disc, self.languages, &folders, choices);
        library.unwrap_or_else(|error| panic!("{error:?}"))
    }

    /// Only unchanged content is shared. Each computer keeps its own saves, session and controls.
    pub fn initial_setup(&self) -> SessionSetup {
        type Library = OnceLock<Arc<ContentLibrary>>;
        static INITIAL: OnceLock<BTreeMap<PathBuf, [Library; 2]>> = OnceLock::new();
        let initial = INITIAL.get_or_init(|| {
            discs()
                .into_iter()
                .map(|disc| (disc, Default::default()))
                .collect()
        });
        let language = match self.languages {
            ["fr"] => 0,
            ["en"] => 1,
            _ => return self.setup(self.library()),
        };
        if self.modifications.is_empty()
            && let Some(libraries) = initial.get(self.disc)
        {
            let library = libraries[language].get_or_init(|| Arc::new(self.library()));
            return self.setup(Arc::clone(library));
        }
        self.setup(self.library())
    }

    /// What the game of the player starts with, on the screen where the players meet.
    pub fn setup(&self, library: impl Into<Arc<ContentLibrary>>) -> SessionSetup {
        let library = library.into();
        SessionSetup {
            battle: BattleSetup::first(&library).expect("a battle"),
            first: FirstActivity::screen(SCREEN.parse().expect("a valid name")),
            saved: self.saved(),
            save_files: None,
            seed: 1,
            threads: self.threads,
            window: self.window,
            shared: None,
            library,
        }
    }

    /// The save of a player who has only chosen a game.
    fn saved(&self) -> SavedSlots {
        let rules = Map::from([("game".into(), self.game.into())]);
        let choices = Map::from([("rules".into(), rules.into())]);
        let saved = SavedData::default();
        saved.set(CHOICES.to_owned(), choices.into());
        saved.into()
    }

    /// Where the player meets the others, which is nowhere rather than where everybody does.
    pub fn choice(&self) -> OnlineSettings {
        self.meeting.cloned().unwrap_or_else(|| OnlineSettings {
            relays: Some(Vec::new()),
            directory: None,
            server: None,
        })
    }

    /// Turns the computer on with some content.
    pub fn with(&self, library: ContentLibrary) -> Computer {
        self.with_setup(self.setup(library))
    }

    /// Turns the computer on with what its game starts with.
    pub fn with_setup(&self, setup: SessionSetup) -> Computer {
        let painter = painter().expect("a graphics card");
        let own = GameSession::new(setup, painter.scenes.models().clone());
        Computer {
            own: own.unwrap_or_else(|error| panic!("{error:?}")),
            desk: OnlineDesk::new(self.choice(), None),
            shared: None,
            window: self.window,
            painter,
        }
    }

    /// Turns the computer on.
    pub fn turned_on(&self) -> Computer {
        self.with_setup(self.initial_setup())
    }
}

impl Computer {
    /// What the script of the menus of the player holds.
    pub fn memory(&self) -> &Dynamic {
        memory(&self.own)
    }

    /// Uses the account that a folder has, and remembers there the one the player signs in with.
    pub fn remembers(mut self, meeting: &OnlineSettings, folder: &UserFolder) -> Self {
        self.desk = OnlineDesk::new(meeting.clone(), Some(folder));
        self
    }

    /// The mods in memory of the player.
    pub fn prizes(&self) -> &[Arc<CarriedModification>] {
        self.desk.prizes()
    }

    /// Moves the mouse of the player over a place, by its shares of half of the picture.
    pub fn points(&self, place: Vec2) {
        let screen = self.own.played_screen().expect("the screen of the player");
        screen.point(Some(place));
    }

    /// Runs a tick of the menus of the player, until the game that everybody shares is there.
    pub fn run_own(&mut self, action: Option<Action>) {
        let mut ports = ControlPorts::default();
        let state = ports.plug(0).expect("a controller");
        match action {
            Some(Action::Presses(button)) => state.buttons.extend([button]),
            Some(Action::Writes(text)) => {
                let screen = self.own.played_screen().expect("the screen of the player");
                assert!(screen.is_writing(), "nothing reads `{text}`");
                screen.write(&text);
            }
            None => {}
        }
        let inputs = self.own.inputs(&ports).expect("what the player does");
        let result = self.own.advance(&inputs).and_then(|()| self.own.settle());
        result.unwrap_or_else(|error| panic!("{error:?}"));
        self.own.take_sounds();
        self.own.take_rumbles();
        if let Some(start) = self.desk.follow(&self.own, Instant::now()) {
            self.shared = Some(self.start(start));
        }
    }

    fn start(&self, start: RoomStart) -> SharedSide {
        let setup = start.setup(&self.own, self.window);
        let setup = setup.unwrap_or_else(|error| panic!("{error:?}"));
        let session = setup.start(self.painter.scenes.models().clone());
        let session = session.unwrap_or_else(|error| panic!("{error:?}"));
        let library = Arc::clone(session.library());
        let sounds = GameSounds::unheard(library, session.tick_rate(), session.seed());
        let mut sounds = sounds.expect("the sounds");
        if let RoomOrigin::Past { sounds: past, .. } = &start.origin {
            sounds.take_up(past.clone());
        }
        SharedSide {
            play: SharedPlay::new(start, session.tick_rate()),
            sounds,
            session,
            notices: Vec::new(),
        }
    }

    /// The game that everybody shares, once it is there.
    pub fn shared(&mut self) -> Option<&mut SharedSide> {
        self.shared.as_mut()
    }

    /// The pixels the player sees of the game that everybody shares.
    pub fn pixels(&mut self) -> Vec<u8> {
        let side = self.shared.as_ref().expect("the shared game");
        let picture = drawn(&side.session, &mut self.painter, self.window, 1.0);
        picture.read(&self.painter.graphics).expect("a picture").pixels
    }

    /// Hears from the game that both players share who has won it.
    pub fn hear_winner(&mut self) {
        if let Some(side) = &self.shared {
            self.desk.hear_winner(&side.session);
        }
    }

    /// Leaves the game that everybody shares.
    pub fn leave(&mut self, end: Option<RoomEnd>) {
        self.shared = None;
        self.desk.come_back(end);
    }
}

impl SharedSide {
    /// Name of the screen everybody sees.
    pub fn screen(&self) -> String {
        let screen = self.session.screen();
        screen.map(|screen| screen.id().to_string()).unwrap_or_default()
    }

    /// What the script of this screen holds.
    pub fn memory(&self) -> &Dynamic {
        memory(&self.session)
    }

    /// What this script knows of what is being said.
    pub fn voices(&self) -> Dynamic {
        let screen = self.session.screen();
        screen.map(ScreenView::voices).unwrap_or_default()
    }

    /// The game itself.
    pub const fn session(&self) -> &GameSession {
        &self.session
    }

    /// What has happened to the others.
    pub fn notices(&self) -> &[RoomNotice] {
        &self.notices
    }

    /// Runs the next tick, once the others have told what they do during it.
    pub fn run(&mut self, state: ControlState) -> Result<(), RoomEnd> {
        let start = Instant::now();
        while self.try_run(state)? == TickOutcome::Awaited {
            assert!(start.elapsed() < PATIENCE, "nobody answers on {}", self.screen());
            thread::sleep(REST);
        }
        Ok(())
    }

    /// Runs the next tick if the others have already told what they do during it.
    pub fn try_run(&mut self, state: ControlState) -> Result<TickOutcome, RoomEnd> {
        self.play.follow()?;
        self.notices.extend(self.play.take_notices());
        if self.play.run(&mut self.session, state, Instant::now())? == TickOutcome::Awaited {
            return Ok(TickOutcome::Awaited);
        }
        let orders = self.session.take_sounds();
        self.session.take_rumbles();
        self.sounds
            .advance(orders, self.session.tick_rate())
            .expect("the sounds");
        self.session.tell_voices(&self.sounds.voices())?;
        self.play.tell_past(&mut self.session, &self.sounds);
        self.play.compare(&self.session)?;
        self.session.settle()?;
        Ok(TickOutcome::Run)
    }

    /// Whether the player still plays again what the others have played.
    pub fn is_late(&self) -> bool {
        self.play.progress().is_some()
    }
}

fn memory(session: &GameSession) -> &Dynamic {
    static NOTHING: Dynamic = Dynamic::UNIT;
    session.screen().map_or(&NOTHING, |screen| screen.memory())
}
