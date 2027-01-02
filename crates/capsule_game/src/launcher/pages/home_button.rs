use capsule_update::link::{UpdateNews, UpdateStep};

use crate::interface::InterfaceTexts;
use crate::launcher::DiscState;

/// A button of the first page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HomeButton {
    /// Play.
    Play,
    /// Choose the image of a disc.
    Disc,
    /// Try the same disc again.
    Retry,
    /// Turn mods on or off.
    Mods,
    /// Make the game louder or quieter, by its sides.
    Volume,
    /// Leave the game.
    Quit,
    /// Have the next version come.
    Download,
    /// Use the next version.
    Restart,
}

impl HomeButton {
    /// Those that are always there, from the top to the bottom.
    pub fn own(disc: &DiscState, has_problem: bool) -> Vec<Self> {
        let first = if disc.is_playable() {
            [Some(Self::Play), Some(Self::Disc)]
        } else {
            [Some(Self::Disc), has_problem.then_some(Self::Retry)]
        };
        // Why a disc is refused takes the room of the volume.
        let volume = disc.is_playable().then_some(Self::Volume);
        let last = [Some(Self::Mods), volume, Some(Self::Quit)];
        first.into_iter().chain(last).flatten().collect()
    }

    /// Whether it can be used, the game being none that can start while a disc is read.
    pub fn is_usable(self, disc: &DiscState) -> bool {
        self != Self::Play || *disc != DiscState::Loading
    }

    /// The one of the next version, unless it is on its way.
    pub fn of_update(news: &UpdateNews) -> Option<Self> {
        match news.step {
            UpdateStep::Offered { .. } => Some(Self::Download),
            UpdateStep::Ready => Some(Self::Restart),
            UpdateStep::Downloading { .. } | UpdateStep::Placing | UpdateStep::Placed(_) => None,
        }
    }

    /// What it tells.
    pub fn text(self, texts: &InterfaceTexts, disc: &DiscState, has_failed: bool) -> String {
        let name = match self {
            Self::Play => "play",
            Self::Disc if disc.is_playable() => "choose_edition",
            Self::Disc => "pick_disc",
            Self::Retry => "retry",
            Self::Mods => "mods",
            Self::Volume => "volume",
            Self::Quit => "quit",
            Self::Download | Self::Restart if has_failed => "retry",
            Self::Download => "download",
            Self::Restart => "restart",
        };
        texts.interface(name).to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_that_has_no_disc_asks_for_one_first() {
        use HomeButton::{Disc, Mods, Play, Quit, Retry, Volume};
        assert_eq!(HomeButton::own(&DiscState::Unknown, false), [Disc, Mods, Quit]);
        assert_eq!(
            HomeButton::own(&DiscState::Unknown, true),
            [Disc, Retry, Mods, Quit]
        );
        // The game stays there while a disc is read, without starting.
        assert_eq!(
            HomeButton::own(&DiscState::Loading, false),
            [Play, Disc, Mods, Volume, Quit]
        );
        assert!(!Play.is_usable(&DiscState::Loading) && Disc.is_usable(&DiscState::Loading));
        let ready = DiscState::Ready {
            game_id: "GG4P08".to_owned(),
        };
        assert_eq!(HomeButton::own(&ready, true), [Play, Disc, Mods, Volume, Quit]);
        assert!(Play.is_usable(&ready));
    }

    #[test]
    fn a_version_on_its_way_has_no_button() {
        let button = |step| {
            HomeButton::of_update(&UpdateNews {
                number: "2026.12.30.2".parse().expect("a number"),
                step,
                has_failed: false,
            })
        };
        assert_eq!(
            button(UpdateStep::Offered { size: 1 }),
            Some(HomeButton::Download)
        );
        assert_eq!(button(UpdateStep::Ready), Some(HomeButton::Restart));
        assert_eq!(button(UpdateStep::Downloading { received: 0, size: 1 }), None);
    }
}
