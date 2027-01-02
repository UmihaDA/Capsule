//! Borgs that come down on their feet, and others that come down on their place.

use std::collections::BTreeSet;

use capsule_content::library::ContentLibrary;
use capsule_simulation::battle::UnitSpawn;
use capsule_simulation::input::UnitCommand;
use glam::{Vec2, Vec3};

use crate::edges::ledge;
use crate::support::{Spawner, battle_in, libraries};

/// A borg that walks on legs, whose feet have a height of their own in a boost.
const NINJA: &str = "pl0000";
/// One whose boost goes on for some ticks once its feet touch the floor.
const HERO: &str = "pl0601";
/// One that walks on legs too, and comes down on its place all the same.
const ROBOT: &str = "pl0500";
/// Longest time it takes to stand once it appears.
const STAND_TICKS: u32 = 300;
/// Ticks for which it holds the button to jump.
const JUMP_HOLD: u32 = 20;
/// Ticks for which it holds the button again to boost.
const BOOST_HOLD: u32 = 35;
/// Ticks between two presses.
const RELEASE_TICKS: u32 = 5;
/// Ticks between the presses of the boosts that start low enough to skim the floor.
const LATE_JUMPS: std::ops::Range<u32> = 46..56;
/// Ticks enough for the longest fall.
const TICKS: u32 = 400;
/// Height of the feet above the place of a borg in a boost, for a model that has the size it is stored at.
const BOOSTING_FEET: f32 = 55.0;
const NEARLY: f32 = 1e-3;

/// What a borg does in the air.
#[derive(Default)]
struct Flight {
    /// How high its place goes.
    highest_place: f32,
    /// How high its feet are above its place at each tick, for a model that has the size it is stored at.
    feet: Vec<f32>,
    /// Heights of its place and of its feet when it lands.
    landing: Option<[f32; 2]>,
    /// The same a tick later.
    standing: Option<[f32; 2]>,
    /// What it does then.
    action: String,
}

/// Makes a borg that stands on a floor at the height 0 jump, then boost ahead some ticks later if it does.
fn jump(library: &ContentLibrary, borg: &str, boost: Option<u32>) -> Flight {
    let mut battle = battle_in(library, ledge([0.0; 2]));
    let spawn = Spawner::new(library).spawn(&mut battle, &borg.parse().expect("a valid name"));
    let start = UnitSpawn {
        position: Vec3::Y,
        ..spawn
    };
    let unit = battle.spawn(start).expect("a borg");
    // A press does not make a borg that still lands jump, unless it lasts until it stands.
    let stands = (0..STAND_TICKS).any(|_| {
        battle
            .advance(|_| UnitCommand::default())
            .expect("no script fails");
        let state = battle.unit(unit).expect("the unit").state();
        state.grounded && state.body.action == "idle"
    });
    assert!(stands, "{borg} never stands");
    let mut flight = Flight::default();
    for tick in 0..TICKS {
        let boosting = boost.and_then(|release| tick.checked_sub(JUMP_HOLD + release));
        let command = UnitCommand {
            jump: tick < JUMP_HOLD || boosting.is_some_and(|ticks| ticks < BOOST_HOLD),
            stick: if boosting.is_some() { Vec2::Y } else { Vec2::ZERO },
            ..UnitCommand::default()
        };
        battle.advance(|_| command).expect("no script fails");
        let state = battle.unit(unit).expect("the unit").state();
        let heights = [state.position.y, state.feet().y];
        if flight.landing.is_some() {
            flight.standing = Some(heights);
            flight.action = state.body.action.as_str().to_owned();
            break;
        }
        flight.highest_place = flight.highest_place.max(state.position.y);
        flight.feet.push(state.feet_lift / state.size);
        let has_landed = state.grounded && flight.highest_place > Vec3::Y.y;
        flight.landing = has_landed.then_some(heights);
    }
    flight
}

#[test]
fn a_borg_lands_as_soon_as_its_feet_touch_the_floor() {
    for library in libraries() {
        let flight = jump(library, NINJA, None);
        let [place, feet] = flight.landing.expect("it lands");
        assert!(feet.abs() < NEARLY && place < -1.0, "{place} {feet}");
        let [place, feet] = flight.standing.expect("it stands");
        assert!(feet.abs() < NEARLY && place.abs() < NEARLY, "{place} {feet}");
    }
}

#[test]
fn a_boost_that_touches_the_floor_does_not_raise_the_borg() {
    for library in libraries() {
        let mut flights: Vec<_> = LATE_JUMPS
            .map(|release| jump(library, HERO, Some(release)))
            .collect();
        let actions: BTreeSet<_> = flights.iter().map(|flight| flight.action.clone()).collect();
        flights.retain(|flight| flight.action == "boost");
        assert!(!flights.is_empty(), "none goes on: {actions:?}");
        for flight in flights {
            let touching = flight.landing.expect("it touches the floor");
            let [place, feet] = touching;
            assert!(feet.abs() < NEARLY && place < -1.0, "{place} {feet}");
            let going_on = flight.standing.expect("it goes on");
            let mut rises = touching
                .iter()
                .zip(going_on)
                .map(|(before, after)| after - before);
            assert!(rises.all(|rise| rise.abs() < NEARLY), "{touching:?} {going_on:?}");
        }
    }
}

#[test]
fn the_feet_have_a_height_of_their_own_in_a_boost() {
    for library in libraries() {
        let flight = jump(library, NINJA, Some(RELEASE_TICKS));
        let mut feet = flight.feet.iter();
        assert!(
            feet.any(|feet| (feet - BOOSTING_FEET).abs() < NEARLY),
            "{:?}",
            flight.feet
        );
    }
}

#[test]
fn some_borgs_come_down_on_their_place() {
    for library in libraries() {
        let flight = jump(library, ROBOT, None);
        assert!(flight.highest_place > BOOSTING_FEET);
        assert!(flight.feet.iter().all(|&feet| feet == 0.0));
        let [place, _] = flight.landing.expect("it lands");
        assert!(place.abs() < NEARLY, "{place}");
    }
}
