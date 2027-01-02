use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use capsule_audio::mixer::Levels;
use capsule_content::definition::common::DefinitionId;
use capsule_content::modification::{CarriedModification, ContentChoices};
use capsule_network::party::PartyPass;
use capsule_render::model::ModelStore;
use capsule_render::renderer::DrawTarget;
use capsule_screen::input::PORT_COUNT;
use egui::Ui;
use glam::Vec2;
use tracing::{info, warn};
use wgpu::CommandEncoder;

use super::disc_check::{DiscWarning, WaitingDisc};
use super::faulty_mods::load_without_faulty_mods;
use super::playing::{Overlay, Playing};
use super::{
    CarriedChange, FileQuestion, Loading, LoadingPurpose, OnlinePlaying, OnlineStep, PlayingRequest,
    ProgramSetup, SessionLoader, SessionSource, Trial,
};
use crate::activity::{ContentChange, ContentTrial, GameSession, SessionSetup};
use crate::background::Pending;
use crate::drawing::{FULL_RESOLUTION, PictureArea, PictureLayout, PictureOptions, PicturePainter};
use crate::free_view::ViewKey;
use crate::input::bindings::{BattleControl, BindingChange, Control};
use crate::input::{ControlPorts, ControlSheet};
use crate::interface::{InterfaceTexts, KeyLabels, NoticePlace, show_notice_lines};
use crate::launcher::{Launcher, LauncherContent, StartProblem};
use crate::online::{DeskNotice, OnlineDesk, RoomEnd, RoomStart};
use crate::presence::PresenceTeller;
use crate::screen::ScreenView;
use crate::settings::{DisplaySettings, PlayerSettings};
use crate::workshop::{EditorPlace, Workshop};

mod disc_selection;
mod launching;

use disc_selection::DiscSelection;

/// Time what comes from the friends of the player is shown for.
const NOTICE_TIME: Duration = Duration::from_secs(8);
/// Name of the thread that reads the disc.
const LOADER: &str = "disc";

/// What the program needs from what shows it.
#[derive(Debug, Clone, PartialEq)]
pub enum ProgramRequest {
    /// Let the player choose a file or a folder.
    ChooseFile(FileQuestion),
    /// Change the keys.
    ChangeControls(BindingChange),
    /// Leave, for this program to start.
    Restart(PathBuf),
    /// Leave.
    Quit,
}

/// What the player sees.
#[derive(Debug)]
enum Stage {
    /// What comes before the game.
    Launcher,
    /// The game.
    Playing(Box<Playing>),
    /// A game that other computers play too.
    Online(Box<OnlinePlaying>),
}

/// The game from what comes before it to its end.
#[derive(Debug)]
pub struct Program {
    setup: ProgramSetup,
    /// The settings as their file has them.
    written: PlayerSettings,
    /// Where the models go.
    store: ModelStore,
    /// Numbers of samples per pixel the graphics card has.
    samples: Vec<u32>,
    /// Width and height of the window, in pixels.
    window: [u32; 2],
    stage: Stage,
    /// What comes before the game.
    launcher: Launcher,
    /// The game that waits there for the player.
    ready: Option<Box<GameSession>>,
    loading: Option<Loading>,
    /// What the program goes back to, while the player tries something.
    trial: Option<Trial>,
    /// The file the player is choosing.
    choice: Option<Choice>,
    /// The discs found together in a folder or archive.
    discs: Option<DiscSelection>,
    /// An image whose checksum the player has not accepted yet.
    waiting_disc: Option<WaitingDisc>,
    /// What keeps the player online.
    desk: OnlineDesk,
    /// The mods in memory that the content could not be read with the last time, if it could not.
    refused_prizes: Option<Vec<Arc<CarriedModification>>>,
    /// What the friends of the player have just done, and when.
    notices: Vec<(DeskNotice, Instant)>,
    presence: PresenceTeller,
    /// What lets the player into the party of somebody, until nothing keeps them from it.
    pass: Option<PartyPass>,
}

/// The files the player is choosing.
#[derive(Debug)]
struct Choice {
    question: FileQuestion,
    paths: Pending<Vec<PathBuf>>,
}

impl Program {
    /// Starts with the disc, or with its choice when it is not known.
    pub fn new(setup: ProgramSetup, painter: &PicturePainter, window: [u32; 2]) -> Self {
        let mut program = Self {
            written: setup.settings.clone(),
            store: painter.scenes.models().clone(),
            samples: painter.graphics.sample_counts(painter.scenes.format().colour),
            window,
            stage: Stage::Launcher,
            launcher: Launcher::new(setup.launcher.clone()),
            ready: None,
            loading: None,
            trial: None,
            choice: None,
            discs: None,
            waiting_disc: None,
            desk: OnlineDesk::new(setup.online.clone(), setup.folder.as_ref()),
            refused_prizes: None,
            notices: Vec::new(),
            presence: PresenceTeller::new(SystemTime::now()),
            pass: None,
            setup,
        };
        if let Some(disc) = program.setup.disc.clone() {
            let verify = program.setup.settings.disc.as_ref() != Some(&disc);
            program.load_with(disc, program.wanted_content().clone(), verify);
        }
        program
    }

    /// How the game is shown.
    pub const fn display(&self) -> &DisplaySettings {
        &self.setup.settings.display
    }

    /// How the game is shown, to change it.
    pub const fn display_mut(&mut self) -> &mut DisplaySettings {
        &mut self.setup.settings.display
    }

    /// Whether the keyboard and the mouse go to a page or a menu, and not to the game.
    pub const fn has_menu(&self) -> bool {
        match &self.stage {
            Stage::Launcher => true,
            Stage::Playing(playing) => playing.has_menu(),
            Stage::Online(online) => online.has_menu(),
        }
    }

    /// Whether the next key is for the menu, whatever it does elsewhere.
    pub const fn is_waiting_for_key(&self) -> bool {
        match &self.stage {
            Stage::Launcher | Stage::Online(_) => false,
            Stage::Playing(playing) => playing.is_waiting_for_key(),
        }
    }

    /// Whether the player tries other scripts, during which the gamepads are for the game.
    pub fn is_trying(&self) -> bool {
        match &self.stage {
            Stage::Launcher | Stage::Online(_) => false,
            Stage::Playing(playing) => playing.is_trying(),
        }
    }

    /// The editors, while they are open.
    const fn workshop(&self) -> Option<&Workshop> {
        match &self.stage {
            Stage::Launcher | Stage::Online(_) => None,
            Stage::Playing(playing) => playing.workshop(),
        }
    }

    /// The editors, while they are open, to give them something.
    const fn workshop_mut(&mut self) -> Option<&mut Workshop> {
        match &mut self.stage {
            Stage::Launcher | Stage::Online(_) => None,
            Stage::Playing(playing) => playing.workshop_mut(),
        }
    }

    /// Whether the editor that is shown takes the keys of the keypad.
    pub fn takes_keypad(&self) -> bool {
        self.workshop().is_some_and(Workshop::takes_keypad)
    }

    /// Whether the letters of the keyboard are for the screen of the player.
    pub fn is_writing(&self) -> bool {
        !self.has_menu() && self.written_screen().is_some_and(ScreenView::is_writing)
    }

    /// Tells the screen of the player where the mouse is in the window, in pixels, or that it is elsewhere.
    pub fn point(&self, pixel: Option<Vec2>) {
        let layout = PictureLayout::new(self.picture());
        if let Some(screen) = self.written_screen() {
            screen.point(pixel.and_then(|pixel| layout.share(pixel)));
        }
    }

    /// Whether the main button of the mouse is for the screen of the player.
    pub fn follows_pointer(&self) -> bool {
        self.written_screen().is_some_and(ScreenView::follows_pointer)
    }

    /// Tells the screen of the player that the main button of the mouse is pressed or released.
    pub fn press_pointer(&self, is_down: bool) {
        if let Some(screen) = self.written_screen().filter(|_| !(is_down && self.has_menu())) {
            screen.press_pointer(is_down);
        }
    }

    /// Gives the screen of the player what the player writes.
    pub fn write(&self, text: &str) {
        if let Some(screen) = self.written_screen() {
            screen.write(text);
        }
    }

    /// The screen that can be given a text, which nothing else than the player reads.
    fn written_screen(&self) -> Option<&ScreenView> {
        match &self.stage {
            // What only one of the players writes would not be known by the others.
            Stage::Launcher | Stage::Online(_) => None,
            Stage::Playing(playing) => playing.session().played_screen(),
        }
    }

    /// Gives the editor that is shown what a key of the keypad asks.
    pub fn press(&mut self, key: ViewKey) {
        if let Some(workshop) = self.workshop_mut() {
            workshop.press(key);
        }
    }

    /// Asks the player what becomes of what is not written before the end, and tells whether nothing is.
    pub fn quit(&mut self) -> bool {
        self.end_trial(None);
        self.end_online(None, &ControlPorts::default());
        match &mut self.stage {
            Stage::Launcher | Stage::Online(_) => true,
            Stage::Playing(playing) => playing.quit(),
        }
    }

    /// Opens the editors on something, over the game that is there.
    pub fn open_editors(&mut self, place: EditorPlace) {
        if let Stage::Playing(playing) = &mut self.stage {
            playing.open_editors(place);
        }
    }

    /// Whether another thread makes something that the player waits for.
    pub fn is_busy(&self) -> bool {
        self.loading.is_some()
            || self.discs.as_ref().is_some_and(DiscSelection::scanning)
            || (self.launcher.is_furnishing() && !self.discs.as_ref().is_some_and(|s| s.visible))
            || self.choice.is_some()
            || self.desk.is_busy()
            || self.workshop().is_some_and(Workshop::is_busy)
    }

    /// Whether a file that is dropped on the window is the image of a disc.
    pub const fn takes_disc(&self) -> bool {
        match &self.stage {
            Stage::Launcher => true,
            Stage::Playing(playing) => playing.has_menu() && !playing.is_edited(),
            Stage::Online(_) => false,
        }
    }

    /// Shows in the menu why what the player has asked is impossible.
    pub fn report(&mut self, failure: String) {
        if let Stage::Playing(playing) = &mut self.stage {
            playing.report(failure);
        }
    }

    /// The controllers that vibrate.
    pub fn shaken(&self) -> [bool; PORT_COUNT] {
        match &self.stage {
            Stage::Launcher => [false; PORT_COUNT],
            Stage::Playing(playing) => playing.shaken(),
            Stage::Online(online) => online.shaken(),
        }
    }

    /// Whether the game has ended by itself.
    pub const fn is_over(&self) -> bool {
        match &self.stage {
            // The player goes back to their own game.
            Stage::Launcher | Stage::Online(_) => false,
            Stage::Playing(playing) => playing.session().is_over(),
        }
    }

    /// Reads a disc, while what is there goes on.
    pub fn load(&mut self, disc: PathBuf) {
        // A newly chosen file may have replaced an earlier one at the same path.
        self.discs = None;
        self.load_with(disc, self.wanted_content().clone(), true);
    }

    /// Reads a disc with some mods and additions.
    fn load_with(&mut self, disc: PathBuf, choices: ContentChoices, verify: bool) {
        self.waiting_disc = None;
        self.setup.disc = Some(disc.clone());
        self.launcher.forget_problem();
        let source = SessionSource {
            disc: disc.clone(),
            settings: PlayerSettings {
                content: choices.clone(),
                ..self.setup.settings.clone()
            },
            carried: self.desk.prizes().to_vec(),
        };
        let follows = matches!(self.stage, Stage::Launcher) && self.launcher.precedes();
        // The game starts with what can be read, as the player has no menu yet where a mod can be turned off.
        let (notice, warning) = std::sync::mpsc::channel();
        let load = move |loader: &SessionLoader, source: SessionSource| {
            let setup = load_without_faulty_mods(source, |source| load_whatever_is_carried(loader, source))?;
            if verify && let Some(check) = DiscWarning::check(&setup.library.assets.disc().image)? {
                // A new file choice may have superseded this load.
                let _ = notice.send(check);
            }
            Ok(setup)
        };
        let session = self.make(source, load, move |setup| {
            if follows {
                launching::follow_room(setup);
            }
        });
        match session {
            Ok(session) => {
                self.loading = Some(Loading {
                    purpose: LoadingPurpose::Disc {
                        disc,
                        choices,
                        warning,
                    },
                    session,
                });
            }
            Err(error) => self.refuse(&error.into()),
        }
    }

    /// Reads the disc again with other mods and additions, which are remembered once they can be used.
    fn change_content(&mut self, change: ContentChange) {
        let Some(disc) = self.setup.disc.clone() else {
            return;
        };
        let source = SessionSource {
            disc,
            settings: PlayerSettings {
                content: change.choices.clone(),
                ..self.setup.settings.clone()
            },
            carried: self.desk.prizes().to_vec(),
        };
        let first = change.first;
        match self.read_whatever_is_carried(source, |setup| setup.first = first) {
            Ok(session) => {
                self.loading = Some(Loading {
                    purpose: LoadingPurpose::Content(change.choices),
                    session,
                });
            }
            Err(error) => self.refuse_content(&error.into()),
        }
    }

    /// Reads the content again when the mods in memory are not those that the player has online, as soon as nothing is
    /// lost by it.
    fn follow_prizes(&mut self) {
        let prizes = self.desk.prizes();
        let Stage::Playing(playing) = &self.stage else {
            return;
        };
        let is_known = playing.session().library().paths.carried == prizes
            || self.refused_prizes.as_deref() == Some(prizes);
        if is_known || self.loading.is_some() || !self.is_quiet() {
            return;
        }
        self.carry(prizes.to_vec());
    }

    /// Reads the content again with some mods in memory, for the screen that is there to be opened again.
    fn carry(&mut self, carried: Vec<Arc<CarriedModification>>) {
        let (Stage::Playing(playing), Some(disc)) = (&self.stage, self.setup.disc.clone()) else {
            return;
        };
        let session = playing.session();
        let (Some(first), Some(screen)) = (session.place(), session.played_screen()) else {
            return;
        };
        let source = SessionSource {
            disc,
            settings: self.setup.settings.clone(),
            carried: carried.clone(),
        };
        let change = CarriedChange {
            carried,
            screen: screen.id().clone(),
            stay: written_stay(screen),
        };
        // The player goes on meanwhile, and what they keep must not go back to what the disk has now.
        let saved = session.own_saves().clone();
        let session = self.read(source, |setup| {
            setup.first = first;
            setup.saved = saved;
        });
        match session {
            Ok(session) => {
                self.loading = Some(Loading {
                    purpose: LoadingPurpose::Carried(change),
                    session,
                });
            }
            Err(error) => self.refuse_prizes(change.carried, &error.into()),
        }
    }

    /// Goes on without some mods in memory, which are not tried again.
    fn refuse_prizes(&mut self, carried: Vec<Arc<CarriedModification>>, error: &anyhow::Error) {
        warn!("the mods in memory cannot be used: {error:?}");
        self.refused_prizes = Some(carried);
    }

    /// Whether the player is on a screen that the service lets be opened again, and does nothing there.
    fn is_quiet(&self) -> bool {
        let Stage::Playing(playing) = &self.stage else {
            return false;
        };
        let session = playing.session();
        let is_calm = |screen: &ScreenView| {
            let mut services = session.library().services.values();
            services.any(|service| service.quiet.contains(screen.id()))
                && !screen.is_writing()
                && !screen.is_fading()
                && screen.stay().is_some()
        };
        !playing.has_menu()
            && self.trial.is_none()
            && self.choice.is_none()
            && !self.desk.is_busy()
            && !session.is_loading()
            && session.played_screen().is_some_and(is_calm)
    }

    /// Whether the screen would still be opened again in the same way.
    fn still_stays(&self, stay: &str) -> bool {
        let Stage::Playing(playing) = &self.stage else {
            return false;
        };
        let played = playing.session().played_screen();
        played.is_some_and(|played| written_stay(played) == stay)
    }

    /// Whether the player is still on a screen.
    fn is_on(&self, screen: &DefinitionId) -> bool {
        match &self.stage {
            Stage::Playing(playing) => {
                let played = playing.session().played_screen();
                played.is_some_and(|played| played.id() == screen)
            }
            Stage::Launcher | Stage::Online(_) => false,
        }
    }

    /// What is being read, once it is ready and unless the player has to be waited for.
    fn take_loaded(&mut self) -> Option<(LoadingPurpose, anyhow::Result<GameSession>)> {
        let loading = self.loading.as_ref()?;
        if let LoadingPurpose::Carried(change) = &loading.purpose
            && self.is_on(&change.screen)
            && !self.is_quiet()
        {
            return None;
        }
        let session = loading.session.poll()?;
        let purpose = self.loading.take()?.purpose;
        Some((purpose, session.map_err(anyhow::Error::from).flatten()))
    }

    /// Makes a game of a content that is not written, which changes nothing the player keeps.
    fn try_content(&mut self, trial: ContentTrial) {
        let Stage::Playing(playing) = &self.stage else {
            return;
        };
        if self.loading.is_some() || self.trial.is_some() {
            return;
        }
        let setup = playing
            .session()
            .apart(trial.library, trial.first, self.framed(self.window));
        let store = self.store.clone();
        match Pending::start(LOADER, move || Ok(GameSession::new(setup, store)?)) {
            Ok(session) => {
                self.loading = Some(Loading {
                    purpose: LoadingPurpose::Trial(trial.ends_at),
                    session,
                });
            }
            Err(error) => self.report(format!("{:#}", anyhow::Error::from(error))),
        }
    }

    /// Goes back to the game as it was before the trial, and tells what has prevented it from going on.
    fn end_trial(&mut self, failure: Option<String>) {
        let Some(trial) = self.trial.take() else {
            return;
        };
        self.stage = Stage::Playing(trial.kept);
        if let Some(failure) = failure {
            self.report(failure);
        }
    }

    /// Starts the game of the party, that of the player going on until it is there.
    fn load_online(&mut self, start: RoomStart) {
        let Stage::Playing(playing) = &self.stage else {
            return;
        };
        let store = self.store.clone();
        let session = start.setup(playing.session(), self.framed(self.window));
        let session = session.and_then(|setup| {
            let session = Pending::start(LOADER, move || setup.start(store));
            session.map_err(anyhow::Error::from)
        });
        match session {
            Ok(session) => {
                self.loading = Some(Loading {
                    purpose: LoadingPurpose::Online(Box::new(start)),
                    session,
                });
            }
            Err(error) => self.desk.come_back(Some(RoomEnd::Failed(error))),
        }
    }

    /// Plays with those of the other computers from now on.
    fn play_online(&mut self, start: RoomStart, session: GameSession, now: Instant) {
        let stage = std::mem::replace(&mut self.stage, Stage::Launcher);
        self.stage = match stage {
            Stage::Playing(kept) => match OnlinePlaying::new(kept, session, start, now) {
                Ok(online) => Stage::Online(Box::new(online)),
                Err((kept, error)) => {
                    self.desk.come_back(Some(RoomEnd::Failed(error)));
                    Stage::Playing(kept)
                }
            },
            stage => stage,
        };
    }

    /// Goes back from a game that other computers play too to the one of the player, and tells there what has ended it.
    fn end_online(&mut self, end: Option<RoomEnd>, controls: &ControlPorts) {
        let stage = std::mem::replace(&mut self.stage, Stage::Launcher);
        self.stage = match stage {
            Stage::Online(online) => {
                let kept = online.leave(controls);
                self.desk.come_back(end);
                Stage::Playing(kept)
            }
            stage => stage,
        };
    }

    /// Whether what is tried is over.
    fn is_tried(&self) -> bool {
        let (Stage::Playing(playing), Some(trial)) = (&self.stage, &self.trial) else {
            return false;
        };
        let session = playing.session();
        let ends = |screen: &ScreenView| trial.ends_at.contains(screen.id());
        session.is_over() || session.screen().is_some_and(ends)
    }

    /// Makes a game in another thread, what it starts with being changed by a function.
    fn read(
        &self,
        source: SessionSource,
        change: impl FnOnce(&mut SessionSetup) + Send + 'static,
    ) -> io::Result<Pending<anyhow::Result<GameSession>>> {
        self.make(source, SessionLoader::load, change)
    }

    /// Makes a game in the same way, without the mods in memory when they are what prevents it, since the player has not asked for them.
    fn read_whatever_is_carried(
        &self,
        source: SessionSource,
        change: impl FnOnce(&mut SessionSetup) + Send + 'static,
    ) -> io::Result<Pending<anyhow::Result<GameSession>>> {
        self.make(source, load_whatever_is_carried, change)
    }

    fn make(
        &self,
        source: SessionSource,
        load: impl FnOnce(&SessionLoader, SessionSource) -> anyhow::Result<SessionSetup> + Send + 'static,
        change: impl FnOnce(&mut SessionSetup) + Send + 'static,
    ) -> io::Result<Pending<anyhow::Result<GameSession>>> {
        let (loader, store, window) = (
            self.setup.loader.clone(),
            self.store.clone(),
            self.framed(self.window),
        );
        Pending::start(LOADER, move || {
            let mut setup = load(&loader, source)?;
            change(&mut setup);
            setup.window = window;
            Ok(GameSession::new(setup, store)?)
        })
    }

    /// Uses the files the player is choosing, unless another choice is not finished.
    pub fn follow_choice(
        &mut self,
        question: FileQuestion,
        choose: impl FnOnce(&FileQuestion) -> anyhow::Result<Pending<Vec<PathBuf>>>,
    ) {
        // Another disc can be chosen before the first one is read.
        let is_reading = self.loading.is_some() && !matches!(self.stage, Stage::Launcher);
        if self.choice.is_some() || is_reading {
            return;
        }
        match choose(&question) {
            Ok(paths) => self.choice = Some(Choice { question, paths }),
            Err(error) => self.refuse(&error),
        }
    }

    /// Uses every selected disc or the one file requested by an editor.
    fn receive(&mut self, question: FileQuestion, paths: Vec<PathBuf>) {
        let Some(path) = paths.first() else {
            return;
        };
        let workshop = match question {
            FileQuestion::Disc => return self.add_discs(paths),
            FileQuestion::Content(_) | FileQuestion::Editor(_) | FileQuestion::Model(_) => {
                self.workshop_mut()
            }
        };
        match (question, workshop) {
            (FileQuestion::Content(question), Some(workshop)) => workshop.answer_content(&question, path),
            (FileQuestion::Editor(question), Some(workshop)) => workshop.answer_screens(question, path),
            (FileQuestion::Model(question), Some(workshop)) => workshop.answer_models(question, path),
            _ => {}
        }
    }

    /// Makes everything go on until a moment.
    pub fn advance(&mut self, now: Instant, controls: &ControlPorts, asks_menu: bool) {
        let told = self.desk.take_notices().into_iter();
        self.notices.extend(told.map(|notice| (notice, now)));
        self.notices
            .retain(|(_, since)| now.saturating_duration_since(*since) < NOTICE_TIME);
        let chosen = self.choice.as_ref().and_then(|choice| choice.paths.poll());
        if let Some((choice, chosen)) = self.choice.take_if(|_| chosen.is_some()).zip(chosen) {
            match chosen {
                Ok(paths) => self.receive(choice.question, paths),
                Err(error) => self.refuse(&error.into()),
            }
        }
        if let Some((purpose, session)) = self.take_loaded() {
            self.receive_session(purpose, session, now);
        }
        if self.waiting_disc.is_some() {
            if asks_menu {
                self.answer_warning(false);
            }
            return;
        }
        if let Some(selection) = self.discs.as_mut().filter(|s| s.visible) {
            if asks_menu {
                self.discs = None;
            } else if let Err(error) = selection.poll(&self.setup.texts) {
                self.discs = None;
                self.refuse(&error);
            }
            return;
        }
        if self.trial.is_some() {
            self.advance_trial(now, controls, asks_menu);
            return;
        }
        self.follow_pass(now, controls);
        if matches!(self.stage, Stage::Launcher) {
            self.advance_launcher(now, controls, asks_menu);
            if matches!(self.stage, Stage::Launcher) {
                return;
            }
        }
        if let Stage::Online(online) = &mut self.stage {
            let step = online.advance(now, controls, asks_menu);
            self.presence.follow(online.session(), self.desk.party());
            self.desk.hear_winner(online.session());
            self.desk.watch(online.session(), now);
            match step {
                // The player still sees how a battle ends when the other one leaves after it.
                Ok(OnlineStep::IsDeserted) if self.desk.awaits_winner() => {
                    self.end_online(Some(RoomEnd::Deserted), controls);
                }
                Ok(OnlineStep::GoesOn | OnlineStep::IsDeserted) => {}
                Ok(OnlineStep::IsOver) => self.end_online(None, controls),
                Err(end) => self.end_online(Some(end), controls),
            }
            return;
        }
        if let Stage::Playing(playing) = &self.stage {
            let session = playing.session();
            // The player does not know that the mods in memory are being read, and still asks for things.
            let is_awaited = |loading: &Loading| !matches!(loading.purpose, LoadingPurpose::Carried(_));
            if self.loading.as_ref().is_some_and(is_awaited) {
                self.desk.watch(session, now);
            } else if let Some(start) = self.desk.follow(session, now) {
                self.load_online(start);
            }
        }
        self.follow_prizes();
        let mut content_change = None;
        if let Stage::Playing(playing) = &mut self.stage {
            playing.advance(now, controls, asks_menu);
            self.presence.follow(playing.session(), self.desk.party());
            if let Some(battle) = playing.take_chosen() {
                self.setup.settings.battle = battle;
            }
            content_change = playing.take_content_change();
            self.setup.settings.save = playing.session().save_number();
            if !playing.has_menu() {
                self.remember();
            }
        }
        if let Some(change) = content_change {
            self.change_content(change);
        }
    }

    /// Goes to somebody whose pass Discord has given, whatever the player does.
    fn follow_pass(&mut self, now: Instant, controls: &ControlPorts) {
        if let Some(pass) = self.presence.take_pass() {
            self.pass = Some(pass);
        }
        let Some(pass) = self.pass else {
            return;
        };
        if self.desk.party().is_some_and(|party| party.pass == Some(pass)) {
            self.pass = None;
            return;
        }
        self.end_online(None, controls);
        let Stage::Playing(playing) = &mut self.stage else {
            return;
        };
        let service = playing.session().library().services.values().next();
        let Some(place) = service.map(|service| service.screen.clone()) else {
            self.pass = None;
            self.notices.push((DeskNotice::NoService, now));
            return;
        };
        if self.loading.is_none() && playing.meet_others(&place) {
            self.pass = None;
            self.desk.use_pass(pass);
        }
    }

    /// Makes what is tried go on until a moment, or until its end.
    fn advance_trial(&mut self, now: Instant, controls: &ControlPorts, asks_menu: bool) {
        let mut failure = None;
        if let Stage::Playing(playing) = &mut self.stage {
            playing.advance(now, controls, false);
            failure = playing.take_failure();
        }
        if asks_menu || failure.is_some() || self.is_tried() {
            self.end_trial(failure);
        }
    }

    /// Uses the game that another thread has made.
    fn receive_session(
        &mut self,
        purpose: LoadingPurpose,
        session: anyhow::Result<GameSession>,
        now: Instant,
    ) {
        match purpose {
            LoadingPurpose::Disc {
                disc,
                choices,
                warning,
            } => {
                match session {
                    Ok(session) => {
                        if let Ok(warning) = warning.try_recv() {
                            self.setup.disc.clone_from(&self.setup.settings.disc);
                            self.waiting_disc = Some(WaitingDisc {
                                disc,
                                choices,
                                session: Box::new(session),
                                warning,
                            });
                        } else {
                            self.accept_disc(disc, choices, session, now);
                        }
                    }
                    Err(error) => {
                        if let Some(selection) = DiscSelection::of(&error, disc, &choices) {
                            self.setup.disc.clone_from(&self.setup.settings.disc);
                            match selection {
                                Ok(selection) => self.discs = Some(selection),
                                Err(error) => self.refuse(&error.into()),
                            }
                            return;
                        }
                        // The mods the player has asked for are not what is wrong with the disc.
                        if matches!(StartProblem::of(&error), StartProblem::Disc(_)) {
                            self.setup.settings.content = choices;
                        }
                        self.refuse(&error);
                    }
                }
            }
            LoadingPurpose::Content(choices) => {
                let outcome = session.and_then(|session| self.play(session, now));
                match outcome {
                    Ok(()) => {
                        info!("content read");
                        self.setup.settings.content = choices;
                        self.remember();
                    }
                    Err(error) => self.refuse_content(&error),
                }
            }
            LoadingPurpose::Carried(CarriedChange {
                carried,
                screen,
                stay,
            }) => {
                // The player has gone elsewhere, and the content is read once more when they come back.
                if !self.is_on(&screen) || session.is_ok() && !self.still_stays(&stay) {
                    return;
                }
                let outcome = session.and_then(|session| self.play(session, now));
                match outcome {
                    Ok(()) => {
                        info!(mods = carried.len(), "mods in memory read");
                        self.refused_prizes = None;
                    }
                    Err(error) => self.refuse_prizes(carried, &error),
                }
            }
            LoadingPurpose::Trial(ends_at) => {
                let playing = session.and_then(|session| self.playing(session, now));
                match (playing, &mut self.stage) {
                    (Ok(playing), Stage::Playing(kept)) => {
                        kept.rest();
                        let kept = std::mem::replace(kept, Box::new(playing));
                        self.trial = Some(Trial { kept, ends_at });
                    }
                    (Ok(_), Stage::Launcher | Stage::Online(_)) => {}
                    (Err(error), _) => {
                        warn!("the content cannot be tried: {error:?}");
                        self.report(format!("{error:#}"));
                    }
                }
            }
            LoadingPurpose::Online(start) => match (session, &self.stage) {
                (Ok(session), _) => self.play_online(*start, session, now),
                (Err(error), Stage::Playing(_)) => self.desk.come_back(Some(RoomEnd::Failed(error))),
                (Err(_), Stage::Launcher | Stage::Online(_)) => {}
            },
        }
    }

    fn playing(&self, session: GameSession, now: Instant) -> anyhow::Result<Playing> {
        let share = self.setup.settings.sound.share();
        let levels = self.setup.levels.map(|levels| Levels {
            master: levels.master * share,
            ..levels
        });
        Playing::new(session, self.setup.title.clone(), levels, now)
    }

    /// Only remember a checked disc or one the player has explicitly accepted.
    fn accept_disc(&mut self, disc: PathBuf, choices: ContentChoices, session: GameSession, now: Instant) {
        self.setup.disc = Some(disc.clone());
        if let Err(error) = self.receive_game(session, now) {
            self.refuse(&error);
            return;
        }
        info!(disc = %disc.display(), "disc read");
        self.remember_sources();
        self.setup.settings.disc = Some(disc);
        self.setup.settings.content = choices;
        self.remember();
    }

    fn answer_warning(&mut self, accepted: bool) {
        if let Some(waiting) = self.waiting_disc.take()
            && accepted
        {
            self.accept_disc(waiting.disc, waiting.choices, *waiting.session, Instant::now());
        } else if let Some(selection) = &mut self.discs {
            selection.visible = true;
        }
    }

    /// Plays with the game of a disc, or keeps it until the player asks for it.
    fn receive_game(&mut self, session: GameSession, now: Instant) -> anyhow::Result<()> {
        if matches!(self.stage, Stage::Launcher) {
            self.launcher.furnish(&session, self.store.clone(), self.window);
            self.ready = Some(Box::new(session));
            return Ok(());
        }
        self.play(session, now)
    }

    /// Plays from now on with a game, whose editors are those of the one that was there.
    fn play(&mut self, session: GameSession, now: Instant) -> anyhow::Result<()> {
        let languages = self.setup.settings.preferred_languages();
        let texts = InterfaceTexts::new(session.library().texts.clone(), languages);
        let mut playing = self.playing(session, now)?;
        if let Stage::Playing(former) = &mut self.stage {
            playing.take_over(former);
        }
        self.setup.texts = texts;
        self.stage = Stage::Playing(Box::new(playing));
        self.trial = None;
        Ok(())
    }

    /// Tells why a disc cannot be used, the game that is there going on.
    fn refuse(&mut self, error: &anyhow::Error) {
        warn!("the disc cannot be used: {error:?}");
        let problem = StartProblem::of(error);
        match &mut self.stage {
            Stage::Launcher => {
                // The game of the disc before still waits for the player.
                if self.ready.is_some() {
                    self.setup.disc.clone_from(&self.setup.settings.disc);
                }
                self.launcher.refuse(problem);
            }
            Stage::Playing(playing) => {
                self.setup.disc.clone_from(&self.setup.settings.disc);
                playing.report(problem.message(&self.setup.texts));
            }
            // Nothing reads a disc meanwhile.
            Stage::Online(_) => {}
        }
    }

    /// Tells why the mods and the additions the player has asked for cannot be used, those before being kept.
    fn refuse_content(&mut self, error: &anyhow::Error) {
        warn!("the content cannot be used: {error:?}");
        if let Stage::Playing(playing) = &mut self.stage {
            let failure = format!("{error:#}");
            if playing.is_edited() {
                playing.report(failure);
            } else {
                playing.stop(failure);
            }
        }
    }

    /// Writes what the player has changed before the end.
    pub fn close(&mut self) {
        self.end_trial(None);
        self.end_online(None, &ControlPorts::default());
        if let Stage::Playing(playing) = &mut self.stage {
            playing.close(&self.setup.editor, &self.setup.texts);
        }
        self.remember();
    }

    /// Writes the choices of the player when they have changed.
    pub fn remember(&mut self) {
        if self.setup.settings == self.written {
            return;
        }
        self.written = self.setup.settings.clone();
        let Some(folder) = &self.setup.folder else {
            return;
        };
        if let Err(error) = self.setup.settings.write(&folder.settings()) {
            let error = anyhow::Error::from(error);
            warn!("the choices are not remembered: {error:#}");
        }
    }

    /// Tells the width and the height of the window, in pixels.
    pub fn fit_window(&mut self, window: [u32; 2]) {
        self.window = window;
        let top = self.workshop().map_or(0, Workshop::top);
        let [width, height] = window;
        let under_top = self.framed([width, height.saturating_sub(top).max(1)]);
        match &mut self.stage {
            Stage::Launcher => self.launcher.fit_window(window),
            Stage::Playing(playing) => playing.fit_window(under_top),
            Stage::Online(online) => online.fit_window(under_top),
        }
    }

    /// Width and height that the picture of the game follows in a part of the window, as the player has chosen.
    fn framed(&self, room: [u32; 2]) -> [u32; 2] {
        self.setup.settings.display.shape_in(room)
    }

    /// Waits until the pictures of the models that have been drawn are as large as they can be.
    pub fn finish_pictures(&self) {
        match &self.stage {
            Stage::Launcher => self.launcher.finish_pictures(),
            Stage::Playing(playing) => playing.session().finish_pictures(),
            Stage::Online(online) => online.session().finish_pictures(),
        }
    }

    /// How the picture of the game is put in the window.
    pub fn picture(&self) -> PictureOptions {
        let workshop = self.workshop();
        if workshop.is_some_and(Workshop::is_modelling) {
            return PictureOptions {
                shape: self.window,
                resolution: FULL_RESOLUTION,
                area: PictureArea::whole(self.window),
            };
        }
        let resolution = self.display().drawn_resolution();
        if let Some(picture) = workshop.and_then(|workshop| workshop.picture(resolution)) {
            return picture;
        }
        PictureOptions {
            shape: match &self.stage {
                Stage::Launcher => self.launcher.shape().unwrap_or(self.window),
                Stage::Playing(playing) => playing.session().shape(),
                Stage::Online(online) => online.session().shape(),
            },
            resolution,
            area: PictureArea::under(self.window, workshop.map_or(0, Workshop::top)),
        }
    }

    /// Draws the game, or what is behind the page that comes before it.
    pub fn draw(&self, painter: &mut PicturePainter, encoder: &mut CommandEncoder, target: DrawTarget) {
        match &self.stage {
            Stage::Playing(playing) => playing.draw(painter, encoder, target),
            Stage::Online(online) => online.draw(painter, encoder, target),
            Stage::Launcher => self.launcher.draw(painter, encoder, target),
        }
    }

    /// Draws the menus and what is over the game, and gives what the player asks.
    pub fn show(&mut self, ui: &Ui, controls: ControlSheet) -> Option<ProgramRequest> {
        if let Some(waiting) = &mut self.waiting_disc {
            if let Some(accepted) = waiting.warning.show(&self.launcher, ui, &self.setup.texts) {
                self.answer_warning(accepted);
            }
            return None;
        }
        if self.discs.as_ref().is_some_and(|selection| selection.visible) {
            return self.show_discs(ui);
        }
        self.show_notices(ui, controls);
        let layout = PictureLayout::new(self.picture());
        let texts = &self.setup.texts;
        let invitations = self.desk.invitations();
        let summoned = self.desk.opponent();
        match &mut self.stage {
            Stage::Launcher => {
                let disc = self.disc_state();
                let mods = self.wanted_content().modifications.clone();
                let content = LauncherContent {
                    texts: &self.setup.texts,
                    disc: &disc,
                    mods: &mods,
                    volume: self.setup.settings.sound.volume,
                };
                let request = self.launcher.show(ui, content)?;
                return self.follow_launcher(request);
            }
            Stage::Playing(playing) => {
                if self.trial.is_some() && playing.session().is_loading() {
                    Trial::show_loading(ui);
                }
                let overlay = Overlay {
                    texts,
                    samples: &self.samples,
                    controls,
                    invitations: &invitations,
                    summoned: summoned.as_ref(),
                    is_loading: self.loading.is_some(),
                    layout,
                    editor: &self.setup.editor,
                    models: &self.store,
                };
                match playing.show(ui, overlay, &mut self.setup.settings.display)? {
                    PlayingRequest::Choose(FileQuestion::Disc) => return self.choose_disc(),
                    PlayingRequest::Choose(question) => return Some(ProgramRequest::ChooseFile(question)),
                    PlayingRequest::Quit => return Some(ProgramRequest::Quit),
                    PlayingRequest::ChangeControls(change) => {
                        return Some(ProgramRequest::ChangeControls(change));
                    }
                    PlayingRequest::Join(name) => self.desk.join(name),
                    PlayingRequest::Try(trial) => self.try_content(trial),
                }
            }
            Stage::Online(online) => {
                if online.show(ui, texts) {
                    self.end_online(None, &ControlPorts::default());
                }
            }
        }
        None
    }

    /// Tells what the friends of the player have just done, with the key of the menu that answers an invitation.
    fn show_notices(&self, ui: &Ui, controls: ControlSheet) {
        let texts = &self.setup.texts;
        let labels = KeyLabels {
            texts,
            sheet: controls,
        };
        let menu = labels
            .control(Control::Battle(BattleControl::Menu))
            .unwrap_or_default();
        let lines = self.notices.iter().map(|(notice, _)| match notice {
            DeskNotice::Invited(name) => format!("{} [{menu}]", texts.about("online_invited", name.as_str())),
            DeskNotice::Asked(name) => texts.about("online_asked", name.as_str()),
            DeskNotice::Summoned(name) => {
                format!("{} [{menu}]", texts.about("online_summoned", name.as_str()))
            }
            DeskNotice::Maintenance(minutes) => texts.about("online_maintenance", &minutes.to_string()),
            DeskNotice::Joined(name) => texts.about("online_joined", name.as_str()),
            DeskNotice::NoService => texts.interface("online_off").to_owned(),
        });
        show_notice_lines(ui, NoticePlace::Friends, lines.collect());
    }
}

/// What a screen is given to be opened again as it is, written for it to be compared.
fn written_stay(screen: &ScreenView) -> String {
    format!("{:?}", screen.stay())
}

#[cfg(test)]
mod launcher_tests;
#[cfg(test)]
mod online_tests;
#[cfg(test)]
mod prize_tests;
/// Makes a game, without the mods in memory when they are what prevents it.
fn load_whatever_is_carried(loader: &SessionLoader, source: SessionSource) -> anyhow::Result<SessionSetup> {
    if source.carried.is_empty() {
        return loader.load(source);
    }
    let without = SessionSource {
        carried: Vec::new(),
        ..source.clone()
    };
    loader.load(source).or_else(|error| {
        warn!("the content is read without the mods in memory: {error:?}");
        loader.load(without)
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::Duration;

    use capsule_content::definition::PictureDefinition;
    use capsule_content::library::LibraryError;
    use capsule_disc::image::DiscImageError;

    use super::*;
    use crate::editor::{DefinitionFolder, EditorFolders};
    use crate::launcher::LauncherSetup;
    use crate::program::{DiscRefusal, SessionLoader};
    use crate::settings::OnlineSettings;
    use crate::tested_graphics::painter;

    /// A program whose discs are all of a format that cannot be read, with the number of discs it has read.
    pub(super) fn program(disc: Option<PathBuf>, is_skipped: bool) -> Option<(Program, Arc<AtomicUsize>)> {
        // A machine without any graphics card cannot run this test.
        let painter = painter().ok()?;
        let count = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&count);
        let setup = ProgramSetup {
            loader: SessionLoader::new(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                let error = DiscImageError::UnsupportedFormat { format: "WBFS" };
                Err(LibraryError::Disc(error).into())
            }),
            disc,
            title: "title".parse().expect("an identifier"),
            texts: InterfaceTexts::new(Default::default(), Vec::new()),
            settings: PlayerSettings::default(),
            folder: None,
            editor: EditorFolders {
                game: DefinitionFolder(std::env::temp_dir().join("capsule_program_test")),
                mods: std::env::temp_dir().join("capsule_program_test"),
            },
            levels: None,
            online: OnlineSettings::default(),
            launcher: LauncherSetup::tested(is_skipped),
        };
        Some((
            Program::new(setup, &painter, PictureDefinition::ORIGINAL_SHAPE),
            count,
        ))
    }

    pub(super) fn settle(program: &mut Program) {
        while program.loading.is_some() {
            program.advance(Instant::now(), &ControlPorts::default(), false);
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn an_unknown_disc_is_asked_for() {
        let Some((mut program, count)) = program(None, false) else {
            return;
        };
        settle(&mut program);
        assert!(matches!(program.stage, Stage::Launcher));
        assert_eq!(program.launcher.problem(), None);
        assert!(program.has_menu() && !program.is_over());
        assert_eq!(count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_collection_asks_for_a_disc_and_cancelling_keeps_the_saved_path() {
        let Some((mut program, _)) = program(None, false) else {
            return;
        };
        let previous = PathBuf::from("earlier.iso");
        program.setup.settings.disc = Some(previous.clone());
        let disc = PathBuf::from("collection.zip");
        program.setup.disc = Some(disc.clone());
        let selection = DiscImageError::MultipleDiscs {
            choices: vec![disc.join("JP/game.iso"), disc.join("US/game.rvz")],
        };
        let purpose = LoadingPurpose::Disc {
            disc,
            choices: ContentChoices::default(),
            warning: std::sync::mpsc::channel().1,
        };
        program.receive_session(purpose, Err(LibraryError::Disc(selection).into()), Instant::now());
        assert!(program.discs.is_some());
        assert!(program.launcher.problem().is_none());
        program.advance(Instant::now(), &ControlPorts::default(), true);
        assert!(program.discs.is_none());
        assert_eq!(program.setup.disc, Some(previous.clone()));
        assert_eq!(program.setup.settings.disc, Some(previous));
    }

    #[test]
    fn a_refused_disc_is_told_and_never_remembered() {
        let Some((mut program, count)) = program(Some(PathBuf::from("disc.wbfs")), true) else {
            return;
        };
        settle(&mut program);
        let Some(StartProblem::Disc(refusal)) = program.launcher.problem() else {
            panic!("{:?}", program.launcher.problem());
        };
        let expected = DiscRefusal {
            text: "disc_format",
            detail: "WBFS".to_owned(),
        };
        assert_eq!(*refusal, expected);
        assert_eq!(program.setup.settings.disc, None);
        program.load(PathBuf::from("other.wbfs"));
        settle(&mut program);
        assert_eq!(count.load(Ordering::SeqCst), 2);
        assert!(matches!(program.stage, Stage::Launcher) && program.launcher.problem().is_some());
    }
}
