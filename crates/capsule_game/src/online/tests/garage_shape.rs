use capsule_content::definition::PictureDefinition;

use super::computer::{ComputerStart, starts};
use crate::activity::{FirstActivity, GameSession, SessionSetup, SharedGame};
use crate::settings::OnlineSettings;
use crate::tested_discs::discs;
use crate::tested_graphics::painter;

/// The screen where the picture holds more borgs as it gets wider.
const SCREEN: &str = "garage";
const WINDOW: [u32; 2] = [1000, 1000];

#[test]
fn the_garage_has_the_shape_of_the_original_when_others_play_too() {
    for disc in discs() {
        let nowhere = OnlineSettings::default();
        let [start, _] = starts([&disc; 2], &nowhere);
        let start = ComputerStart {
            window: WINDOW,
            ..start
        };
        let models = painter().expect("a graphics card").scenes.models().clone();
        let shapes = [None, Some(SharedGame::default())].map(|shared| {
            let setup = SessionSetup {
                first: FirstActivity::screen(SCREEN.parse().expect("a valid name")),
                shared,
                ..start.initial_setup()
            };
            let session = GameSession::new(setup, models.clone());
            session.unwrap_or_else(|error| panic!("{error:?}")).shape()
        });
        assert_eq!(shapes, [WINDOW, PictureDefinition::ORIGINAL_SHAPE]);
    }
}
