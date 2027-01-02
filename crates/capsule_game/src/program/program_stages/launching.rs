//! What the player does before the game.

use std::collections::BTreeMap;
use std::time::Instant;

use capsule_content::definition::common::DefinitionId;
use capsule_content::modification::ContentChoices;

use super::{Program, ProgramRequest, Stage};
use crate::activity::{FirstActivity, SessionSetup};
use crate::input::ControlPorts;
use crate::launcher::{DiscState, LauncherRequest};
use crate::program::LoadingPurpose;

/// What the first screen of a game is told when it follows what the player saw before the game.
const FOLLOWS_LAUNCHER: &str = "follows_launcher";

impl Program {
    /// Starts the game once it is read, the player has asked for it and the room has been left.
    pub(super) fn advance_launcher(&mut self, now: Instant, controls: &ControlPorts, asks_menu: bool) {
        if asks_menu
            && !self.launcher.is_leaving()
            && let Some(changes) = self.launcher.go_back()
        {
            self.change_mods(changes);
        }
        self.launcher.advance(now);
        if let Some(session) = &self.ready {
            self.presence.follow(session, None);
        }
        // The player has asked for the game from Discord.
        if self.pass.is_some() {
            self.launcher.hurry();
        }
        if self.loading.is_some() || self.ready.is_none() || !self.launcher.leave() {
            return;
        }
        let Some(session) = self.ready.take() else {
            return;
        };
        match self.play(*session, now) {
            Ok(()) => {
                if let Stage::Playing(playing) = &mut self.stage {
                    // The button that asked for the game does nothing in it until it is pressed again.
                    playing.wake(now, controls);
                }
                self.launcher.rest();
                self.fit_window(self.window);
            }
            Err(error) => self.refuse(&error),
        }
    }

    /// What becomes of the disc before the game.
    pub(super) fn disc_state(&self) -> DiscState {
        match &self.ready {
            _ if self.loading.is_some() => DiscState::Loading,
            None => DiscState::Unknown,
            Some(session) => DiscState::Ready {
                game_id: session.library().assets.disc().image.game_id().to_owned(),
            },
        }
    }

    /// Does what the player asks before the game, or asks it of what shows the program.
    pub(super) fn follow_launcher(&mut self, request: LauncherRequest) -> Option<ProgramRequest> {
        match request {
            LauncherRequest::Play => self.launcher.start(),
            LauncherRequest::ChooseDisc => return self.choose_disc(),
            LauncherRequest::Retry => {
                if let Some(disc) = self.setup.disc.clone() {
                    self.load(disc);
                }
            }
            LauncherRequest::TurnVolume(steps) => {
                self.setup.settings.sound.turn(steps);
                self.remember();
            }
            LauncherRequest::ChangeMods(changes) => self.change_mods(changes),
            LauncherRequest::Restart(program) => return Some(ProgramRequest::Restart(program)),
            LauncherRequest::Quit => return Some(ProgramRequest::Quit),
        }
        None
    }

    /// The mods and the additions the player has asked for last, even if the disc is still being read with them.
    pub(super) fn wanted_content(&self) -> &ContentChoices {
        match self.loading.as_ref().map(|loading| &loading.purpose) {
            Some(LoadingPurpose::Disc { choices, .. }) => choices,
            _ => &self.setup.settings.content,
        }
    }

    /// Turns mods on or off before the game, for which the disc is read again.
    fn change_mods(&mut self, changes: BTreeMap<DefinitionId, bool>) {
        let mut choices = self.wanted_content().clone();
        choices.modifications.extend(changes);
        if let Some(disc) = self.setup.disc.clone() {
            let verify = self.setup.settings.disc.as_ref() != Some(&disc);
            self.load_with(disc, choices, verify);
        } else {
            self.setup.settings.content = choices;
            self.remember();
        }
    }
}

/// Tells the first screen of a game that it goes on from the room that the player leaves.
pub(super) fn follow_room(setup: &mut SessionSetup) {
    if let FirstActivity::Screen { arguments, .. } = &mut setup.first {
        arguments.insert(FOLLOWS_LAUNCHER.into(), true.into());
    }
}
