use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use capsule_content::definition::common::DefinitionId;
use capsule_content::modification::Modification;
use capsule_render::canvas::{Canvas, CanvasPicture};
use capsule_render::model::ModelStore;
use capsule_render::renderer::DrawTarget;
use capsule_update::release::VersionNumber;
use egui::Ui;
use glam::Vec4;
use rhai::INT;
use tracing::warn;
use wgpu::CommandEncoder;

use super::drawing::{Brush, LauncherPictures, draw_backdrop};
use super::look::LetterFonts;
use super::pages::{HomeAct, HomeButton, HomeContent, HomePage, ModSwitches, ModsPage, draw_waiting};
use super::{
    DiscState, LauncherInput, LauncherLook, LauncherRequest, LauncherRoom, LauncherSetup, StartProblem,
    UpdateWatch,
};
use crate::activity::{ActivityError, GameSession};
use crate::background::Pending;
use crate::drawing::PicturePainter;
use crate::interface::InterfaceTexts;

/// Colour behind the pages, until they are drawn.
const BACKGROUND: Vec4 = Vec4::W;

/// What the player sees before the game.
#[derive(Debug)]
pub struct Launcher {
    look: LauncherLook,
    pictures: LauncherPictures,
    /// What is behind the pages, once a disc is read.
    room: Option<LauncherRoom>,
    /// The room that is being made.
    next_room: Option<Pending<Result<GameSession, ActivityError>>>,
    /// Ticks from which it goes on.
    next_ticks: INT,
    /// What lets several computers play together, whose modes are among the mods.
    multiplayer: PathBuf,
    /// Folders of the mods.
    folders: Vec<PathBuf>,
    version: Option<VersionNumber>,
    updates: UpdateWatch,
    is_skipped: bool,
    /// Whether the game starts as soon as it can.
    starts: bool,
    /// Whether it does without leaving the room first.
    is_hurried: bool,
    /// Whether the player has seen that the game comes, instead of the page they have left.
    is_waited_for: bool,
    /// Why the last disc could not be used.
    problem: Option<StartProblem>,
    home: HomePage,
    /// The page of the mods, while it is open.
    mods: Option<ModsPage>,
}

/// What the pages before the game are about.
#[derive(Debug, Clone, Copy)]
pub struct LauncherContent<'a> {
    /// The texts.
    pub texts: &'a InterfaceTexts,
    /// What becomes of the disc.
    pub disc: &'a DiscState,
    /// The mods the player has turned on or off.
    pub mods: &'a BTreeMap<DefinitionId, bool>,
    /// How loud the game is, in percent.
    pub volume: u8,
}

impl Launcher {
    /// Waits for the player, unless the game starts at once.
    pub fn new(setup: LauncherSetup) -> Self {
        let LauncherSetup {
            is_skipped,
            look,
            multiplayer,
            mods,
            version,
            updates,
        } = setup;
        Self {
            pictures: LauncherPictures::new(LetterFonts::new(look.assets.clone())),
            look,
            room: None,
            next_room: None,
            next_ticks: 0,
            multiplayer,
            folders: mods,
            version,
            updates: UpdateWatch::new(updates.filter(|_| !is_skipped)),
            is_skipped,
            starts: is_skipped,
            is_hurried: is_skipped,
            is_waited_for: false,
            problem: None,
            home: HomePage::default(),
            mods: None,
        }
    }

    /// Whether the game that is read follows what the player sees here, instead of coming by itself.
    pub const fn precedes(&self) -> bool {
        !self.is_skipped
    }

    /// Starts the game as soon as it can.
    pub const fn start(&mut self) {
        self.starts = true;
    }

    /// Starts the game as soon as it is read, whatever is on the screen.
    pub const fn hurry(&mut self) {
        self.starts = true;
        self.is_hurried = true;
    }

    /// Leaves the room when the player has asked for the game, which is ready, and tells whether it comes now.
    pub fn leave(&mut self) -> bool {
        if !self.starts || self.updates.is_placing() {
            return false;
        }
        if self.is_hurried {
            return true;
        }
        if self.is_furnishing() {
            return false;
        }
        // Nothing has to be left when the room could not be made.
        let Some(room) = &mut self.room else {
            return true;
        };
        room.leave();
        self.departure().is_none_or(|share| share >= 1.0)
    }

    /// Share of the way out that is done, from 0 to 1, once the room is being left.
    fn departure(&self) -> Option<f32> {
        let ticks = self.room.as_ref()?.departed()?;
        Some((ticks / self.look.sizes.departure as f32).min(1.0))
    }

    /// Whether the room is being left, during which the player asks for nothing.
    pub fn is_leaving(&self) -> bool {
        self.departure().is_some()
    }

    /// Goes back to the page before this one, and gives the mods that the player has turned on or off there.
    pub fn go_back(&mut self) -> Option<BTreeMap<DefinitionId, bool>> {
        self.starts = false;
        self.is_waited_for = false;
        let changes = self.mods.take()?.switches().changes();
        (!changes.is_empty()).then_some(changes)
    }

    /// Forgets why the last disc could not be used, while another one is read.
    pub fn forget_problem(&mut self) {
        self.problem = None;
    }

    /// Tells why the game cannot start.
    pub fn refuse(&mut self, problem: StartProblem) {
        self.problem = Some(problem);
        // The player chooses again before anything starts, unless they have never been asked.
        self.starts = self.is_skipped;
    }

    /// Why the game cannot start.
    #[cfg(test)]
    pub const fn problem(&self) -> Option<&StartProblem> {
        self.problem.as_ref()
    }

    /// Nothing is asked any more of the next version and nothing is behind the pages, the game having started.
    pub fn rest(&mut self) {
        self.updates = UpdateWatch::Off;
        self.room = None;
        self.next_room = None;
    }

    /// Makes the room that is behind the pages with a game that is ready, unless the player does not see it.
    pub fn furnish(&mut self, game: &GameSession, store: ModelStore, window: [u32; 2]) {
        if self.is_hurried {
            return;
        }
        let ticks = self.room.as_ref().map_or(0, LauncherRoom::ticks);
        self.next_ticks = ticks;
        match LauncherRoom::make(game, &self.look.sizes.room, store, window, ticks) {
            Ok(room) => self.next_room = Some(room),
            Err(error) => warn!("the room cannot be made: {error}"),
        }
    }

    /// Whether a room is being made.
    pub const fn is_furnishing(&self) -> bool {
        self.next_room.is_some()
    }

    /// Makes what is behind the pages go on until a moment.
    pub fn advance(&mut self, now: Instant) {
        let made = self.next_room.as_ref().and_then(Pending::poll);
        if let Some(made) = made {
            self.next_room = None;
            let ticks = self.room.as_ref().map_or(0, LauncherRoom::ticks);
            let made = made.map_err(anyhow::Error::from).and_then(|made| {
                let mut room = LauncherRoom::new(made?, now, self.next_ticks);
                room.catch_up(ticks)?;
                Ok(room)
            });
            match made {
                Ok(room) => self.room = Some(room),
                Err(error) => warn!("the room cannot be used: {error:#}"),
            }
        }
        let outcome = self.room.as_mut().map(|room| room.advance(now));
        if let Some(Err(error)) = outcome {
            warn!("the room cannot go on: {:#}", anyhow::Error::from(error));
            self.room = None;
        }
    }

    /// Tells the width and the height of the window, in pixels.
    pub fn fit_window(&mut self, window: [u32; 2]) {
        if let Some(room) = &mut self.room {
            room.fit_window(window);
        }
    }

    /// Width and height of the shape of the picture that is behind the pages, if there is one.
    pub fn shape(&self) -> Option<[u32; 2]> {
        self.room.as_ref().map(LauncherRoom::shape)
    }

    /// Waits until the pictures of the models that have been drawn are as large as they can be.
    pub fn finish_pictures(&self) {
        if let Some(room) = &self.room {
            room.finish_pictures();
        }
    }

    /// Draws what is behind the pages.
    pub fn draw(&self, painter: &mut PicturePainter, encoder: &mut CommandEncoder, target: DrawTarget) {
        if let Some(room) = &self.room {
            return room.draw(painter, encoder, target);
        }
        let canvas = Canvas {
            size: glam::Vec2::ONE,
            pictures: vec![CanvasPicture::shade(BACKGROUND)],
        };
        painter.canvas.draw(&painter.graphics, encoder, target, &canvas);
    }

    /// The disc pages cover the room just as the mod list does.
    pub fn disc_page<'a>(&'a self, ui: &'a Ui) -> Brush<'a> {
        let brush = Brush::new(ui, &self.look, &self.pictures);
        draw_backdrop(brush);
        brush
    }

    /// Draws the page the player is on, and gives what they ask.
    pub fn show(&mut self, ui: &Ui, content: LauncherContent) -> Option<LauncherRequest> {
        if let Some(program) = self.updates.placed() {
            return Some(LauncherRequest::Restart(program));
        }
        let LauncherContent {
            texts,
            disc,
            mods,
            volume,
        } = content;
        let input = LauncherInput::read(ui);
        let brush = Brush::new(ui, &self.look, &self.pictures);
        // The gears go away once there is a room, and come back over it for the mods.
        let shown = |name, is_shown, seconds| brush.eased(name, f32::from(u8::from(is_shown)), seconds);
        let bare = shown("backdrop", self.room.is_none(), self.look.sizes.appearance);
        let covered = shown("cover", self.mods.is_some(), self.look.sizes.mods.cover);
        let hidden = bare.max(covered);
        let departure = self.departure();
        // It goes slowly at first.
        let gone = departure.map_or(0.0, |share| share * share);
        let hidden = hidden * (1.0 - gone);
        if hidden > 0.0 {
            draw_backdrop(brush.faded(hidden));
        }
        let is_awaited = self.starts && self.problem.is_none() && disc.is_playable();
        if is_awaited && (departure.is_none() || self.is_waited_for) {
            self.is_waited_for = true;
            draw_waiting(brush.faded(1.0 - gone), texts);
            return None;
        }
        if let Some(page) = &mut self.mods {
            let is_left = page.show(brush, input, texts);
            let changes = if is_left { self.go_back() } else { None };
            return changes.map(LauncherRequest::ChangeMods);
        }
        let news = self.updates.news();
        let content = HomeContent {
            texts,
            disc,
            problem: self.problem.as_ref(),
            news: news.as_ref(),
            version: self.version,
            volume,
            logo: hidden,
            gone,
        };
        if departure.is_some() {
            self.home.show(brush, LauncherInput::default(), content);
            return None;
        }
        let button = match self.home.show(brush, input, content)? {
            HomeAct::Use(button) => button,
            HomeAct::TurnVolume(steps) => return Some(LauncherRequest::TurnVolume(steps)),
        };
        match button {
            HomeButton::Play => return Some(LauncherRequest::Play),
            HomeButton::Disc => return Some(LauncherRequest::ChooseDisc),
            HomeButton::Retry => return Some(LauncherRequest::Retry),
            HomeButton::Quit => return Some(LauncherRequest::Quit),
            HomeButton::Volume => {}
            HomeButton::Mods => self.mods = Some(ModsPage::new(self.find_mods(mods, texts))),
            HomeButton::Download => self.updates.download(),
            HomeButton::Restart => self.updates.place(),
        }
        None
    }

    /// The mods of the player, none being there when one of them cannot be read.
    fn find_mods(&self, choices: &BTreeMap<DefinitionId, bool>, texts: &InterfaceTexts) -> ModSwitches {
        let found = Modification::find_all(&self.multiplayer, &self.folders);
        let found = found.unwrap_or_else(|error| {
            warn!("the mods cannot be listed: {:#}", anyhow::Error::from(error));
            Vec::new()
        });
        ModSwitches::new(found, choices, texts.languages())
    }
}
