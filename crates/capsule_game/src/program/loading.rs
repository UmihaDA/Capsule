use std::path::PathBuf;

use capsule_content::definition::common::DefinitionId;
use capsule_content::modification::ContentChoices;

use super::CarriedChange;
use crate::activity::GameSession;
use crate::background::Pending;
use crate::online::RoomStart;

/// A game that another thread is making.
#[derive(Debug)]
pub(super) struct Loading {
    /// What it is for.
    pub(super) purpose: LoadingPurpose,
    /// The game.
    pub(super) session: Pending<anyhow::Result<GameSession>>,
}

/// What a game that is being made is for.
#[derive(Debug)]
pub(super) enum LoadingPurpose {
    /// To play with a disc and with some mods and additions, which are remembered once they can be used.
    Disc {
        /// Sent before the background loader finishes, only when confirmation is needed.
        warning: std::sync::mpsc::Receiver<super::disc_check::DiscWarning>,
        /// The disc.
        disc: PathBuf,
        /// The mods and the additions.
        choices: ContentChoices,
    },
    /// To play with other mods and additions, which are remembered once they can be used.
    Content(ContentChoices),
    /// To play for a while with a content that is not written, until one of these screens.
    Trial(Vec<DefinitionId>),
    /// To go on with other mods that are only in memory.
    Carried(CarriedChange),
    /// To play with those of other computers.
    Online(Box<RoomStart>),
}
