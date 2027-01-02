//! The campaigns that the modes change, with the mod that brings them.

use capsule_rehearsal::campaign::{CampaignPlan, CampaignPlayer, LossPlan};
use capsule_rehearsal::game::RehearsedGame as _;
use capsule_rehearsal::game::memory::{list, number, part};
use capsule_screen::input::ScreenButton;
use capsule_screen::saved::PlayerSaves;
use rhai::{Dynamic, Engine, INT, Map};

use super::mode_library::{change_mode, library_of_modes, make_frail, opened_at_once};
use super::played_session::PlayedSession;
use super::warning_log;
use crate::tested_discs::discs;

/// The list of the modes of the story.
const CHOICE: &str = "mode_stories";
/// The screen that tells how a campaign has ended.
const END: &str = "mode_end";
/// Battles that go past the one after which the player makes forces.
const BATTLES: u32 = 10;
/// Ticks after which a battle that does not end is cut short.
const LONG_BATTLE: u32 = 20_000;
/// Ticks after which a screen never comes.
const PATIENCE: u32 = 10_000;
/// Two borgs of a player who makes forces.
const KEPT: &str = r#"#{
    name: "TEST", level: 0, is_begun: true, builds_force: true, next_number: 3,
    owned: [
        #{ number: 1, place: 0, borg: "pl0000", colour: "normal", level: 0, experience: 0, is_new: false },
        #{ number: 2, place: 1, borg: "pl0001", colour: "normal", level: 0, experience: 0, is_new: false },
    ],
}"#;

/// The first battles of the campaign of a mode, which leaves the one of the player alone. Gives the opened screens.
fn play_mode(mode: &str) {
    let log = warning_log::listen();
    for disc in discs() {
        let mut library = library_of_modes(&disc);
        make_frail(&mut library);
        change_mode(&mut library, mode, opened_at_once());
        let game = PlayedSession::watched(library, "title", 1);
        let mut game = game.unwrap_or_else(|error| panic!("{error:?}"));
        let chosen = Map::from([("mode".into(), Dynamic::from(mode.to_owned()))]);
        game.open(CHOICE, chosen)
            .unwrap_or_else(|error| panic!("{error:?}"));
        let saves = game.saves();
        let plan = CampaignPlan {
            campaigns: 1,
            battle_ticks: LONG_BATTLE,
            patience: u32::MAX,
            losses: LossPlan::First(0),
            seed: 1,
        };
        let mut player = CampaignPlayer::new(game, plan);
        let result = player.play_battles(BATTLES);
        let warnings = log.take();
        println!("{mode}:\n{}\n{}", player.record(), warnings.join("\n"));
        result.unwrap_or_else(|error| panic!("{mode}: {error:?}"));
        assert!(warnings.is_empty());
        assert!(
            !has_campaign(&saves, "campaign"),
            "{mode} has changed the campaign of the player"
        );
        let has_ended = player.record().screens.contains(END);
        assert!(has_ended || has_campaign(&saves, mode), "{mode} has kept nothing");
    }
}

fn has_campaign(saves: &PlayerSaves, name: &str) -> bool {
    saves
        .chosen()
        .get(name)
        .is_some_and(|campaign| !campaign.is_unit())
}

#[test]
fn a_hardcore_campaign_is_apart() {
    play_mode("mode_hardcore");
}

#[test]
fn a_randomized_campaign_is_apart() {
    play_mode("mode_randomizer");
}

/// What the map of the campaign is told of a battle that is lost, which has left hit points to some borgs.
fn lost_battle(hurt: &str) -> Map {
    let told = format!(
        r#"#{{
            mode: "after", mission: "mission_004", is_won: false, ally: 0, fought: [], defeated: [], seen: [],
            beside: [], against: [], hurt: [{hurt}],
        }}"#
    );
    Engine::new().eval(&told).expect("a valid battle")
}

/// Accepts everything until a screen comes, or until the map can be used again.
fn answer_until(game: &mut PlayedSession, is_over: impl Fn(&PlayedSession) -> bool) {
    for tick in 0..PATIENCE {
        if is_over(game) {
            return;
        }
        let button = (tick % 2 == 0).then_some(ScreenButton::Confirm);
        let result = game.advance(button.as_slice());
        result.unwrap_or_else(|error| panic!("{error:?}"));
    }
    panic!("{} never ends", game.screen());
}

#[test]
fn a_hardcore_campaign_loses_its_borgs_until_none_is_left() {
    const MODE: &str = "mode_hardcore";
    for disc in discs() {
        let game = PlayedSession::watched(library_of_modes(&disc), "title", 1);
        let mut game = game.unwrap_or_else(|error| panic!("{error:?}"));
        let saves = game.saves();
        let kept: Map = Engine::new().eval(KEPT).expect("a valid campaign");
        saves.chosen().set(MODE.to_owned(), kept.into());
        saves.replace_part("campaign".to_owned(), MODE.to_owned());

        let battle = lost_battle("#{ number: 1, health: 0 }, #{ number: 2, health: 7 }");
        game.open("campaign", battle)
            .unwrap_or_else(|error| panic!("{error:?}"));
        answer_until(&mut game, |game| {
            number(game.memory(), &["campaign", "battles"]) == 1
        });
        let owned = list(game.memory(), &["campaign", "owned"]);
        let left: Vec<INT> = owned.iter().map(|unit| number(unit, &["number"])).collect();
        assert_eq!(left, [2]);
        assert_eq!(number(&owned[0], &["health"]), 7);

        let campaign = part(game.memory(), &["campaign"]);
        saves.chosen().set(MODE.to_owned(), campaign);
        let battle = lost_battle("#{ number: 2, health: 0 }");
        game.open("campaign", battle)
            .unwrap_or_else(|error| panic!("{error:?}"));
        answer_until(&mut game, |game| game.screen() == END);
        assert!(!has_campaign(&saves, MODE));
    }
}
