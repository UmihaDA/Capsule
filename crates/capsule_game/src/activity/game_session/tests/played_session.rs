//! The whole game, played without being drawn nor heard.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use capsule_content::definition::PictureDefinition;
use capsule_content::library::ContentLibrary;
use capsule_rehearsal::game::memory::word;
use capsule_rehearsal::game::{BattleGlance, RehearsedGame, SeenBorg};
use capsule_render::device::PictureTarget;
use capsule_render::model::ModelStore;
use capsule_screen::input::ScreenButton;
use capsule_screen::player::ScreenOpening;
use capsule_screen::saved::{PlayerSaves, SavedSlots};
use capsule_simulation::battle::UnitThreads;
use rhai::{Dynamic, Engine, Map};

use super::super::{Arrival, GameSession};
use crate::activity::loading::ActivityOrder;
use crate::activity::{FirstActivity, SessionSetup};
use crate::audio::{GameSounds, HeardVoice};
use crate::battle::{BattleSetup, BattleView, PLAYER_TEAM, TickInputs};
use crate::drawing::PicturePainter;
use crate::input::ControlPorts;
use crate::tested_discs::library;
use crate::tested_graphics::{drawn, painter};

/// Width and height of the pictures that only have to be drawn, in pixels.
const PICTURE_SIZE: [u32; 2] = [160, 120];
/// How well the machine plays for the player, the best it can.
const PLAYER_SKILL: u32 = 15;
/// What starts a battle of the campaign.
const BATTLE: &str = "campaign_versus";
/// What the script of a screen without any holds.
static NOTHING: Dynamic = Dynamic::UNIT;

/// How a game starts.
struct PlayedStart {
    first: FirstActivity,
    battle: BattleSetup,
    seed: u64,
    threads: UnitThreads,
}

/// A game that goes on tick by tick.
pub struct PlayedSession {
    session: GameSession,
    sounds: GameSounds,
    saved: SavedSlots,
    painter: PicturePainter,
}

impl PlayedSession {
    /// Starts the game on a screen, the machine playing the borgs of the player.
    pub fn new(disc: &Path, screen: &str, seed: u64) -> anyhow::Result<Self> {
        Self::watched(library(disc)?, screen, seed)
    }

    /// Starts the game on a screen with what is known, the machine playing the borgs of the player.
    pub fn watched(mut library: ContentLibrary, screen: &str, seed: u64) -> anyhow::Result<Self> {
        let start = PlayedStart {
            first: FirstActivity::screen(screen.parse()?),
            battle: BattleSetup {
                is_watched: true,
                ..BattleSetup::first(&library)?
            },
            seed,
            threads: UnitThreads::One,
        };
        for rules in library.rules.values_mut() {
            rules.force.machine_skill = PLAYER_SKILL;
        }
        Self::start(library, start)
    }

    /// Starts the game on its first screen, the players playing their borgs.
    pub fn played(library: ContentLibrary, threads: UnitThreads) -> anyhow::Result<Self> {
        let start = PlayedStart {
            first: FirstActivity::screen("title".parse()?),
            battle: BattleSetup::first(&library)?,
            seed: 1,
            threads,
        };
        Self::start(library, start)
    }

    /// Starts the game on a battle chosen in the menu.
    pub fn chosen(library: impl Into<Arc<ContentLibrary>>, battle: BattleSetup) -> anyhow::Result<Self> {
        let start = PlayedStart {
            first: FirstActivity::Battle { is_bare: false },
            battle,
            seed: 1,
            threads: UnitThreads::One,
        };
        Self::start(library, start)
    }

    fn start(library: impl Into<Arc<ContentLibrary>>, start: PlayedStart) -> anyhow::Result<Self> {
        let PlayedStart {
            first,
            battle,
            seed,
            threads,
        } = start;
        let saved = SavedSlots::default();
        let setup = SessionSetup {
            battle,
            first,
            saved: saved.clone(),
            save_files: None,
            seed,
            threads,
            window: PictureDefinition::ORIGINAL_SHAPE,
            shared: None,
            library: library.into(),
        };
        let painter = painter()?;
        let session = GameSession::new(setup, painter.scenes.models().clone())?;
        let library = Arc::clone(session.library());
        let sounds = GameSounds::unheard(library, session.tick_rate(), seed)?;
        Ok(Self {
            session,
            sounds,
            saved,
            painter,
        })
    }

    /// Opens a battle of the campaign, whose request is written as in a script.
    pub fn open_battle(&mut self, request: &str) -> anyhow::Result<()> {
        self.open_with(BATTLE, request)
    }

    /// Opens a screen, whose arguments are written as in a script.
    pub fn open_with(&mut self, screen: &str, arguments: &str) -> anyhow::Result<()> {
        let arguments = Engine::new().eval::<Map>(arguments)?;
        self.open(screen, arguments)
            .map_err(|error| anyhow::anyhow!(error.to_string()))
    }

    /// Everything the game knows.
    pub fn library(&self) -> &ContentLibrary {
        self.session.library()
    }

    /// What is being said.
    pub fn voices(&self) -> Vec<HeardVoice> {
        self.sounds.voices()
    }

    /// Where the models go.
    pub fn models(&self) -> ModelStore {
        self.painter.scenes.models().clone()
    }

    /// The game itself.
    pub fn session_mut(&mut self) -> &mut GameSession {
        &mut self.session
    }

    /// Whether a battle chosen in the menu goes on.
    pub fn is_chosen(&self) -> bool {
        self.session.is_chosen_battle()
    }

    /// The battle, if there is one.
    pub fn view(&self) -> Option<&BattleView> {
        self.session.battle()
    }

    /// Plays a tick with what each player asks for.
    pub fn play(&mut self, ports: &ControlPorts) -> anyhow::Result<()> {
        let inputs = self.inputs(ports)?;
        self.play_with(&inputs)
    }

    /// What the players give for the next tick.
    pub fn inputs(&mut self, ports: &ControlPorts) -> anyhow::Result<TickInputs> {
        Ok(self.session.inputs(ports)?)
    }

    /// The channels of the pixels of a picture, one after the other.
    pub fn pixels(&self, picture: &PictureTarget) -> Vec<u8> {
        picture.read(&self.painter.graphics).expect("a picture").pixels
    }

    /// The brightness of a picture, from 0 to 1.
    pub fn brightness(&self, picture: &PictureTarget) -> f32 {
        let pixels = self.pixels(picture);
        let channels = pixels.as_chunks::<4>().0.iter().flat_map(|pixel| &pixel[..3]);
        let (sum, count) = channels.fold((0.0, 0_u32), |(sum, count), &channel| {
            (sum + f64::from(channel) / f64::from(u8::MAX), count + 1)
        });
        (sum / f64::from(count)) as f32
    }

    /// Draws a small picture between the last two ticks.
    pub fn draw(&mut self, share: f32) -> PictureTarget {
        self.draw_in(PICTURE_SIZE, share)
    }

    /// Draws a picture of some size between the last two ticks.
    pub fn draw_in(&mut self, size: [u32; 2], share: f32) -> PictureTarget {
        drawn(&self.session, &mut self.painter, size, share)
    }

    /// Plays a tick with what the players give for it.
    pub fn play_with(&mut self, inputs: &TickInputs) -> anyhow::Result<()> {
        self.session.advance(inputs)?;
        self.session.settle()?;
        let orders = self.session.take_sounds();
        self.session.take_rumbles();
        self.sounds.advance(orders, self.session.tick_rate())?;
        self.session.tell_voices(&self.sounds.voices())?;
        Ok(())
    }
}

impl RehearsedGame for PlayedSession {
    fn library(&self) -> &ContentLibrary {
        self.session.library()
    }

    fn saves(&self) -> PlayerSaves {
        self.saved.player.clone()
    }

    fn screen(&self) -> String {
        let screen = self.session.activity.screen();
        screen.map(|screen| screen.id().to_string()).unwrap_or_default()
    }

    fn memory(&self) -> &Dynamic {
        let screen = self.session.activity.screen();
        screen.map_or(&NOTHING, |screen| screen.memory())
    }

    fn battle(&self) -> Option<BattleGlance> {
        let battle = self.view()?.report();
        let opponents = battle.units.iter().filter(|unit| unit.team != PLAYER_TEAM);
        Some(BattleGlance {
            is_running: word(self.memory(), &["lead", "state"]) == "playing",
            outcome: battle.is_over.then_some(battle.winner == Some(PLAYER_TEAM)),
            opponents: opponents
                .map(|unit| SeenBorg {
                    borg: unit.base_borg.to_string(),
                    colour: unit.colour.clone(),
                })
                .collect(),
            health: battle.units.iter().map(|unit| unit.health).sum(),
        })
    }

    fn told_battle(&self) -> String {
        let Some(battle) = self.view().map(BattleView::report) else {
            return String::new();
        };
        let units = battle.units.iter().enumerate().filter(|(_, unit)| unit.is_there);
        let units = units.map(|(number, unit)| {
            format!(
                "{number}: {} of team {}, {:.0} of {:.0} at {:.0?}, {}, aims at {:?}, {} wait",
                unit.borg,
                unit.team,
                unit.health,
                unit.maximum_health,
                unit.position,
                unit.stance,
                unit.target,
                unit.waiting.len()
            )
        });
        units.collect::<Vec<_>>().join("; ")
    }

    fn advance(&mut self, buttons: &[ScreenButton]) -> Result<(), Box<dyn Error + Send + Sync>> {
        let mut ports = ControlPorts::default();
        if let Some(state) = ports.plug(0) {
            state.buttons.extend(buttons.iter().copied());
        }
        Ok(self.play(&ports)?)
    }

    fn open(&mut self, screen: &str, arguments: Map) -> Result<(), Box<dyn Error + Send + Sync>> {
        let opening = ScreenOpening {
            arguments,
            ..self.session.opening(screen.parse()?)
        };
        let order = ActivityOrder::screen(opening);
        self.session.load(order, Arrival::Next)?;
        self.session.settle()?;
        Ok(())
    }
}
