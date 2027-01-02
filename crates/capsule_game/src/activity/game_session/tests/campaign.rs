//! The campaign with its battles, from the title to its end.

use capsule_content::library::ContentLibrary;
use capsule_rehearsal::campaign::{CampaignPlan, CampaignPlayer, LossPlan, MissionStart};
use capsule_rehearsal::game::RehearsedGame;
use capsule_screen::input::ScreenButton;

use super::mode_library::make_frail;
use super::played_session::PlayedSession;
use super::warning_log;
use crate::tested_discs::{discs, library};

/// Ticks after which a battle is cut short when only what surrounds it is looked at.
const CUT_BATTLE: u32 = 900;
/// Ticks after which a battle that does not end is cut short.
const LONG_BATTLE: u32 = 72_000;
/// Defeats of the machine after which it does not play a mission to its end any more.
const REAL_DEFEATS: u32 = 2;
/// Ticks after which a battle should have started.
const BEFORE_BATTLE: u32 = 6000;
/// Ticks of a battle that show that it has started.
const FIRST_TICKS: u32 = 300;

#[test]
#[ignore = "loads hundreds of battles"]
fn the_campaign_goes_through_every_battle() {
    play(CampaignPlan {
        campaigns: 1,
        battle_ticks: CUT_BATTLE,
        patience: u32::MAX,
        losses: LossPlan::First(0),
        seed: 1,
    });
}

#[test]
#[ignore = "fights hundreds of battles"]
fn every_battle_of_the_campaign_ends_by_itself() {
    let plan = CampaignPlan {
        campaigns: 1,
        battle_ticks: LONG_BATTLE,
        patience: REAL_DEFEATS,
        losses: LossPlan::First(0),
        seed: 1,
    };
    play_with(plan, make_frail);
}

#[test]
#[ignore = "fights hundreds of battles"]
fn the_machine_plays_the_whole_campaign() {
    play(CampaignPlan {
        campaigns: 1,
        battle_ticks: LONG_BATTLE,
        patience: REAL_DEFEATS,
        losses: LossPlan::First(0),
        seed: 1,
    });
}

#[test]
#[ignore = "loads hundreds of battles"]
fn every_battle_starts() {
    let log = warning_log::listen();
    for disc in discs() {
        let game = PlayedSession::new(&disc, "title", 1);
        let mut game = game.unwrap_or_else(|error| panic!("{error:?}"));
        for start in MissionStart::every(game.library()) {
            let opened = game.open("campaign_versus", start.battle());
            opened.unwrap_or_else(|error| panic!("{}: {error:?}", start.mission));
            let mut running = 0;
            for tick in 0..BEFORE_BATTLE {
                running += u32::from(game.battle().is_some_and(|battle| battle.is_running));
                if running > FIRST_TICKS {
                    break;
                }
                let is_pressed = running == 0 && tick % 2 == 0;
                let button = is_pressed.then_some(ScreenButton::Confirm);
                let result = game.advance(button.as_slice());
                result.unwrap_or_else(|error| panic!("{}: {error:?}", start.mission));
            }
            assert!(running > FIRST_TICKS, "{} never starts", start.mission);
            let warnings = log.take();
            assert!(warnings.is_empty(), "{}: {warnings:?}", start.mission);
        }
    }
}

fn play(plan: CampaignPlan) {
    play_with(plan, |_| {});
}

/// Plays the campaign on each disc, with what is changed in what the game knows.
fn play_with(plan: CampaignPlan, change: impl Fn(&mut ContentLibrary)) {
    let log = warning_log::listen();
    for disc in discs() {
        let mut library = library(&disc).unwrap_or_else(|error| panic!("{error:?}"));
        change(&mut library);
        let game = PlayedSession::watched(library, "title", plan.seed);
        let mut player = CampaignPlayer::new(game.unwrap_or_else(|error| panic!("{error:?}")), plan);
        let result = player.play();
        let warnings = log.take();
        println!("{}\n{}", player.record(), warnings.join("\n"));
        result.unwrap_or_else(|error| panic!("{error:?}"));
        assert!(warnings.is_empty());
    }
}
