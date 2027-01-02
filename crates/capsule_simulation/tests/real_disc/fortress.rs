//! The fortress that acts by itself: its towers, its fighters and its core.

use capsule_content::definition::borg::BorgDefinition;
use capsule_content::definition::borg::combat::ReactionStyle;
use capsule_content::definition::common::DefinitionId;
use capsule_content::library::ContentLibrary;
use capsule_simulation::angle::Heading;
use capsule_simulation::arena::Arena;
use capsule_simulation::battle::{Battle, BattleEvent, UnitSpawn, Viewer};
use capsule_simulation::input::UnitCommand;
use capsule_simulation::unit::{UnitSound, UnitWords};
use glam::{Vec2, Vec3, Vec3Swizzles};

use crate::duel::{Duel, attack_every};
use crate::shooting::{SHOOTER, SHOT, Shot, shooter_of};
use crate::support::{Spawner, battle_in, libraries};

const FORTRESS: &str = "pl0e04";
/// The stage it waits in.
const STAGE: &str = "st10";
/// What stands on the ground and does nothing.
const TARGET: &str = "pl0600";
const DISTANCE: f32 = 1800.0;
const TOWERS: usize = 8;
/// Ticks in which it sends several fighters and its towers shoot.
const WATCHED_TICKS: u32 = 1200;

/// A fortress in its stage and what it fights, both changed, before they start.
fn foes(library: &ContentLibrary, changes: [&dyn Fn(&mut BorgDefinition); 2]) -> (Battle, [UnitSpawn; 2]) {
    foes_of(library, TARGET, changes)
}

/// The same with another borg to fight.
fn foes_of(
    library: &ContentLibrary,
    name: &str,
    changes: [&dyn Fn(&mut BorgDefinition); 2],
) -> (Battle, [UnitSpawn; 2]) {
    let margins = library.rules.values().next().expect("rules").into();
    let stage = &library.stages[&STAGE.parse().expect("a valid name")];
    let arena = Arena::load(&library.assets, stage, margins).expect("a valid stage");
    let battle = battle_in(library, arena);
    let mut spawner = Spawner::new(library);
    let mut spawn = |name: &str, change: &dyn Fn(&mut BorgDefinition)| {
        let id: DefinitionId = name.parse().expect("a valid name");
        let mut borg = library.borgs[&id].clone();
        change(&mut borg);
        spawner.spawn_borg(&battle, &id, borg)
    };
    let [fortress, target] = changes;
    let spawns = [spawn(FORTRESS, fortress), spawn(name, target)];
    (battle, spawns)
}

/// A fortress some of which has been changed, and what it fights at a distance.
fn duel(library: &ContentLibrary, distance: f32, change: impl Fn(&mut BorgDefinition)) -> Duel {
    duel_from(library, |start| start + Vec3::Z * distance, change)
}

/// A fortress some of which has been changed, and what it fights, `place` giving where that starts instead of its usual place.
fn duel_from(
    library: &ContentLibrary,
    place: impl FnOnce(Vec3) -> Vec3,
    change: impl Fn(&mut BorgDefinition),
) -> Duel {
    let (battle, [fortress, target]) = foes(library, [&change, &|_| {}]);
    let target = UnitSpawn {
        position: place(target.position),
        ..target
    };
    Duel::against(battle, fortress, target, 0.0)
}

/// Takes away the towers that are high, or those that are low.
fn remove_towers(borg: &mut BorgDefinition, are_high: bool) {
    let towers = borg.extra["garrison"]["towers"].as_array_mut();
    let towers = towers.expect("a list of towers");
    towers.retain(|tower| tower["is_high"].as_bool() != Some(are_high));
}

/// How many of the things it has sent under a name are there.
fn count(duel: &Duel, name: &str) -> usize {
    let things = duel.battle.projectiles().iter();
    things.filter(|thing| thing.name.starts_with(name)).count()
}

#[test]
fn a_fortress_stays_behind_its_towers_and_sends_its_fighters() {
    for library in libraries() {
        let mut duel = duel(library, DISTANCE, |_| {});
        let place = duel.state(duel.fighter).position;
        let health = duel.state(duel.victim).health;
        duel.run(WATCHED_TICKS, |_| UnitCommand::default());
        assert_eq!(count(&duel, "towers"), TOWERS);
        assert_eq!(count(&duel, "barrier"), 1);
        assert!(count(&duel, "fighters") > 1);
        assert_eq!(duel.state(duel.fighter).position, place);
        assert_eq!(duel.state(duel.fighter).exposed_joints, Some(Vec::new()));
        assert!(duel.state(duel.victim).health < health);
    }
}

/// What a fortress whose core shows says once it has taken some steps, and when, and how many times it changes the music.
fn said(library: &ContentLibrary, steps: usize) -> (Vec<(u32, UnitWords)>, usize) {
    /// Share of the hit points it always has less than.
    const PASSED: f64 = 2.0;
    let shows_core = |borg: &mut BorgDefinition| {
        remove_towers(borg, true);
        let shares = borg.extra["garrison"]["steps"].as_array_mut();
        let shares = shares.expect("a list of shares");
        for share in shares.iter_mut().take(steps) {
            *share = PASSED.into();
        }
    };
    let (mut battle, [fortress, target]) = foes(library, [&shows_core, &|_| {}]);
    battle.spawn(fortress).expect("a borg that starts");
    battle
        .spawn(UnitSpawn { team: 1, ..target })
        .expect("a borg that starts");
    let (mut words, mut musics) = (Vec::new(), 0);
    for tick in 0..WATCHED_TICKS {
        battle
            .advance(|_| UnitCommand::default())
            .expect("no script fails");
        words.extend(battle.sounds().iter().filter_map(|heard| match &heard.sound {
            UnitSound::Words(words) => Some((tick, words.clone())),
            _ => None,
        }));
        let events = battle.events().iter();
        musics += events
            .filter(|event| matches!(event, BattleEvent::MusicCalled(_)))
            .count();
    }
    (words, musics)
}

#[test]
fn a_fortress_talks_first_then_speaks_as_its_step_says() {
    /// Ticks from one line to the next, unless it keeps silent between them.
    const LINE_TICKS: u32 = 240;
    for library in libraries() {
        let (words, musics) = said(library, 2);
        let talks = words.iter().filter(|(_, words)| words.is_talk);
        let talks: Vec<_> = talks
            .map(|(_, talk)| (talk.clips.len(), talk.delay_ticks > 0))
            .collect();
        assert_eq!((talks, musics), (vec![(6, true)], 0));
        let lines = words.iter().filter(|(_, words)| words.clips.len() == 1);
        let lines: Vec<_> = lines.map(|(tick, line)| (*tick, line.clips[0])).collect();
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|(_, clip)| (4..=6).contains(clip)));
        let follows_at_once = |pair: &&[(u32, i64)]| pair[1].0 - pair[0].0 <= LINE_TICKS;
        let mut pairs = lines.windows(2).filter(follows_at_once);
        assert!(pairs.all(|pair| pair[0].1 != pair[1].1));
    }
}

#[test]
fn a_fortress_at_its_last_step_changes_the_music_and_only_talks() {
    for library in libraries() {
        let (words, musics) = said(library, 7);
        assert_eq!(musics, 1);
        assert!(words.iter().filter(|(_, words)| words.is_talk).count() > 1);
        assert!(words.iter().all(|(_, words)| words.clips.len() != 1));
    }
}

#[test]
fn a_fortress_without_its_upper_towers_shows_its_core() {
    for library in libraries() {
        let duel = duel(library, DISTANCE, |borg| remove_towers(borg, true));
        let core = duel.state(duel.fighter).exposed_joints.as_deref();
        assert_eq!(core.map(<[usize]>::len), Some(1));
    }
}

#[test]
fn the_button_of_the_targets_goes_through_the_low_towers_of_a_fortress_and_its_core() {
    /// Ticks during which the button is held, and as many during which it is not.
    const PRESS_TICKS: u32 = 5;
    const LOW: [&str; 4] = ["towers", "towers_turn_1", "towers_turn_2", "towers_turn_3"];
    let press = |tick| UnitCommand {
        next_target: tick < PRESS_TICKS,
        ..UnitCommand::default()
    };
    for library in libraries() {
        let calm = |borg: &mut BorgDefinition| borg.resilience.reaction = ReactionStyle::Unmoved;
        let (battle, [fortress, target]) = foes(library, [&|_| {}, &calm]);
        let position = target.position + Vec3::Z * DISTANCE;
        let mut duel = Duel::against(battle, UnitSpawn { position, ..target }, fortress, 0.0);
        let mut aimed = Vec::new();
        for _ in 0..2 * (LOW.len() + 1) {
            duel.run(2 * PRESS_TICKS, press);
            let target = duel.state(duel.fighter).target.expect("a target");
            assert_eq!(target.unit, duel.victim);
            let thing = duel.battle.thing_aimed_at(duel.fighter);
            assert_eq!(thing.is_none(), target.as_unit().is_some());
            aimed.push(thing.map(|thing| thing.name.to_string()));
        }
        let (once, again) = aimed.split_at(LOW.len() + 1);
        assert_eq!(once, again, "it goes round");
        let mut once: Vec<_> = once.iter().map(Option::as_deref).collect();
        once.sort_unstable();
        let all: Vec<_> = [None].into_iter().chain(LOW.map(Some)).collect();
        assert_eq!(once, all);
    }
}

#[test]
fn an_ice_pillar_rises_under_the_tower_the_player_aims_at() {
    const SHOOTING_TICKS: u32 = 60;
    for library in libraries() {
        let give_pillar = |borg: &mut BorgDefinition| {
            *borg = shooter_of(library, Shot("pl0b01", "shot_charged"));
            borg.resilience.reaction = ReactionStyle::Unmoved;
            let pillar = borg.projectiles.get_mut(SHOT).expect("a pillar");
            pillar.follows_from_afar = true;
        };
        let (battle, [fortress, shooter]) = foes_of(library, SHOOTER, [&|_| {}, &give_pillar]);
        let position = shooter.position + Vec3::Z * DISTANCE;
        let mut duel = Duel::against(battle, UnitSpawn { position, ..shooter }, fortress, 0.0);
        if duel.battle.thing_aimed_at(duel.fighter).is_none() {
            duel.run(1, |_| UnitCommand {
                next_target: true,
                ..UnitCommand::default()
            });
            duel.run(1, |_| UnitCommand::default());
        }
        let arrival = (0..SHOOTING_TICKS).find_map(|tick| {
            let tower = duel.battle.thing_aimed_at(duel.fighter).expect("a tower");
            assert!(tower.name.starts_with("towers"));
            let place = tower.position.xz();
            duel.run(1, |_| attack_every(SHOOTING_TICKS)(tick));
            let mut things = duel.battle.projectiles().iter();
            let shot = things.find(|thing| thing.owner == duel.fighter && thing.name == SHOT)?;
            Some((place, shot.position.xz()))
        });
        let (tower, pillar) = arrival.expect("a pillar rises");
        assert_eq!(pillar, tower);
    }
}

#[test]
fn a_fortress_is_only_hurt_at_its_core_while_that_shows() {
    const GUNMAN: &str = "pl0604";
    /// Where it stands on the fortress, how long it shoots, and the ticks during which it holds the button for each shot.
    const PLACE: Vec3 = Vec3::new(1600.0, 5750.0, 1600.0);
    const SHOOTING_TICKS: u32 = 300;
    const SHOT_TICKS: u32 = 200;
    const HELD_TICKS: u32 = 130;
    for library in libraries() {
        for shows_core in [false, true] {
            let change = |borg: &mut BorgDefinition| {
                borg.projectiles.remove("fighters");
                if shows_core {
                    remove_towers(borg, true);
                }
            };
            let (battle, [fortress, gunman]) = foes_of(library, GUNMAN, [&change, &|_| {}]);
            let gunman = UnitSpawn {
                position: PLACE,
                ..gunman
            };
            let mut duel = Duel::against(battle, gunman, fortress, 0.0);
            let health = duel.state(duel.victim).health;
            let mut harmless = 0;
            for tick in 0..SHOOTING_TICKS {
                duel.run(1, |_| UnitCommand {
                    view: Heading::of(Vec2::new(-PLACE.x, -PLACE.z)),
                    attack: tick % SHOT_TICKS < HELD_TICKS,
                    ..UnitCommand::default()
                });
                let hits = duel.battle.hits().iter();
                let hits = hits.filter(|hit| hit.victim == Some(duel.victim));
                harmless += hits.filter(|hit| hit.is_harmless).count();
            }
            assert!(harmless > 0, "its shell is struck");
            assert_eq!(duel.state(duel.victim).health < health, shows_core);
        }
    }
}

#[test]
fn the_upper_towers_of_a_fortress_can_be_struck_before_anybody_can_aim_at_them() {
    const GUNMAN: &str = "pl0604";
    const UPPER: &str = "towers_turn_4";
    /// Where it shoots from, away from the fortress and under the middle of the tower.
    const AWAY: f32 = 600.0;
    const UNDER: f32 = 300.0;
    const SHOOTING_TICKS: u32 = 60;
    let tower = |battle: &Battle| {
        let mut things = battle.projectiles().iter();
        let tower = things.find(|thing| thing.name == UPPER).expect("a tower");
        (tower.position, tower.health().expect("hit points"))
    };
    for library in libraries() {
        let upper_only = |borg: &mut BorgDefinition| remove_towers(borg, false);
        let (mut battle, [fortress, gunman]) = foes_of(library, GUNMAN, [&upper_only, &|_| {}]);
        battle.spawn(fortress).expect("a borg that starts");
        battle
            .advance(|_| UnitCommand::default())
            .expect("no script fails");
        let (place, health) = tower(&battle);
        let position = place + place.with_y(0.0).normalize() * AWAY - Vec3::Y * UNDER;
        let gunman = battle
            .spawn(UnitSpawn {
                position,
                team: 1,
                ..gunman
            })
            .expect("a borg that starts");
        for tick in 0..SHOOTING_TICKS {
            let command = UnitCommand {
                view: Heading::of(Vec2::new(-place.x, -place.z)),
                ..attack_every(SHOOTING_TICKS)(tick)
            };
            let commands = |unit| {
                if unit == gunman {
                    command
                } else {
                    UnitCommand::default()
                }
            };
            battle.advance(commands).expect("no script fails");
            assert!(
                battle.thing_aimed_at(gunman).is_none(),
                "only the core can be aimed at"
            );
        }
        assert!(tower(&battle).1 < health);
    }
}

#[test]
fn what_falls_from_a_fortress_lifts_what_it_touches_to_places_around_it() {
    /// Distance between the fortress and those places.
    const FAR: f32 = 6000.0;
    /// What is seen where it comes out.
    const LIGHT: &str = "landing_light";
    /// How far from the fortress and how high above it this is.
    const LIGHT_PLACE: Vec2 = Vec2::new(6014.0, 3583.0);
    let viewer = Viewer {
        eye: Vec3::ZERO,
        height: Vec3::Y,
    };
    let reactions = [ReactionStyle::Full, ReactionStyle::Unmoved];
    for (library, reaction) in libraries()
        .iter()
        .flat_map(|library| reactions.map(|reaction| (library, reaction)))
    {
        let reacts = |borg: &mut BorgDefinition| borg.resilience.reaction = reaction;
        let (battle, [fortress, target]) = foes(library, [&|borg| remove_towers(borg, false), &reacts]);
        let mut duel = Duel::against(battle, fortress, target, 0.0);
        let fortress = duel.state(duel.fighter).position;
        let is_lifted = (0..WATCHED_TICKS).any(|_| {
            duel.run(1, |_| UnitCommand::default());
            let way = duel.state(duel.victim).position - fortress;
            way.y > 0.0 && (way.with_y(0.0).length() - FAR).abs() < 1.0
        });
        assert!(is_lifted, "{reaction:?} {:?}", duel.victim_actions);
        assert!(duel.victim_actions.contains("lifted"));
        let mut shown = duel.battle.effects().iter();
        let light = shown.find(|effect| effect.id.as_str() == LIGHT).expect("a light");
        let [sight] = &light.sights(viewer, 1.0)[..] else {
            panic!("{light:?}")
        };
        let way = Vec3::from(sight.placement.translation) - fortress;
        let place = Vec2::new(way.xz().length(), way.y);
        assert!(place.abs_diff_eq(LIGHT_PLACE, 1.0), "{place}");
    }
}

#[test]
fn what_falls_on_a_tower_of_a_fortress_is_pushed_off_it() {
    /// Where the unit starts above the tower, then how far from its middle it is at least once it has slid off.
    const ABOVE: Vec3 = Vec3::new(30.0, 200.0, 0.0);
    const ASIDE: f32 = 200.0;
    for library in libraries() {
        let far = duel(library, DISTANCE, |_| {});
        let mut things = far.battle.projectiles().iter();
        let tower = things
            .find(|thing| thing.name.starts_with("towers"))
            .expect("a tower");
        let duel = duel_from(library, |_| tower.position + ABOVE, |_| {});
        let way = duel.state(duel.victim).position - tower.position;
        assert!(way.with_y(0.0).length() > ASIDE, "{way}");
    }
}
