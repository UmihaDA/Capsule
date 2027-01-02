//! Loads the whole content from the discs named by `CAPSULE_TEST_DISCS`, separated like `PATH`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use capsule_content::asset::{AssetName, AssetReference};
use capsule_content::definition::DefinitionKind;
use capsule_content::definition::audio::{HeldSound, SoundName};
use capsule_content::definition::borg::combat::Reload;
use capsule_content::definition::borg::tactics::{AttackKind, AttackPress};
use capsule_content::definition::borg::{BorgDefinition, ClipDefinition};
use capsule_content::definition::common::DefinitionId;
use capsule_content::library::{ContentLibrary, ContentPaths, SharedContent};
use capsule_content::modification::{
    CarriedModification, CarriedReach, ContentChoices, ModificationRole, ModificationSet,
};
use capsule_model::text::{MarkedText, TextFile, TextToken};

const DISCS_VARIABLE: &str = "CAPSULE_TEST_DISCS";
/// Another folder with the content and the mods, instead of the one of the sources.
const ROOT_VARIABLE: &str = "CAPSULE_TEST_ROOT";
/// Start of the names of the borgs of the disc.
const DISC_PREFIX: &str = "pl";
const BORG_COUNT: usize = 209;
/// The only mission that changes from a region to another.
const RETOUCHED_MISSION: &str = "mission_021";
/// The only borg that behaves in another way from a region to another, as it waits longer before its first words.
const RETIMED_BORG: &str = "pl0e04";
/// The file of what is said in the campaign.
const STORY_TEXTS: &str = "msg00.mdt";
const RETIMED_WAIT: [&str; 4] = ["garrison", "words", "first", "ticks"];

/// Only the unmodified content is shared across tests. Each variant loads its own copy.
fn libraries() -> &'static [ContentLibrary] {
    static LIBRARIES: OnceLock<Vec<ContentLibrary>> = OnceLock::new();
    LIBRARIES.get_or_init(|| libraries_with("none", &ContentChoices::default()))
}

fn libraries_with(modifications: &str, choices: &ContentChoices) -> Vec<ContentLibrary> {
    libraries_read(modifications, choices, &[])
}

/// Loads every disc with the mods of a folder and the choices of a player who reads some languages.
fn libraries_read(modifications: &str, choices: &ContentChoices, languages: &[&str]) -> Vec<ContentLibrary> {
    let paths = paths_to(modifications, choices, languages);
    paths
        .iter()
        .map(|paths| ContentLibrary::load(paths).expect("the disc is supported"))
        .collect()
}

/// Where the content of every disc is, with the mods of a folder.
fn paths_to(modifications: &str, choices: &ContentChoices, languages: &[&str]) -> Vec<ContentPaths> {
    let sources = || Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = std::env::var_os(ROOT_VARIABLE).map_or_else(sources, PathBuf::from);
    let discs = std::env::var_os(DISCS_VARIABLE).unwrap_or_default();
    std::env::split_paths(&discs)
        .filter(|disc| !disc.as_os_str().is_empty())
        .map(|disc| ContentPaths {
            content: root.join("content"),
            modifications: vec![root.join(modifications)],
            disc,
            languages: languages.iter().map(|&language| language.to_owned()).collect(),
            choices: choices.clone(),
            shared: None,
            carried: Vec::new(),
        })
        .collect()
}

#[test]
fn the_picture_covers_the_window() {
    let window = [1000, 700];
    for library in libraries() {
        assert_eq!(library.picture.shape_in(window), window);
    }
}

/// Table of the places of the hints of the garage, and the last language whose texts are read.
fn hint_places(library: &ContentLibrary) -> (&str, Option<&str>) {
    let garage = &library.screens[&"garage".parse().expect("valid identifier")];
    let places = garage.values["frame"]["hint_places"].as_str();
    (
        places.expect("the name of a table"),
        library.languages.last().map(String::as_str),
    )
}

#[test]
fn a_disc_of_several_languages_has_the_places_of_the_one_the_player_reads() {
    let read = |languages: &[&str]| libraries_read("none", &ContentChoices::default(), languages);
    let english = libraries();
    let known = [
        (vec!["fr"], "garage_hints_fr", "fr"),
        (vec!["es", "de"], "garage_hints_de", "de"),
        (vec!["es"], "garage_hints", "en"),
    ];
    for (languages, places, last) in known {
        for (library, usual) in read(&languages).iter().zip(english) {
            let (usual_places, only) = hint_places(usual);
            let expected = if only.is_some() {
                (places, Some(last))
            } else {
                (usual_places, languages.last().copied())
            };
            assert_eq!(hint_places(library), expected);
        }
    }
}

#[test]
fn every_borg_and_stage_is_usable() {
    let first_borg: DefinitionId = "pl0000".parse().expect("valid identifier");
    for library in libraries() {
        let from_disc = library
            .own_borgs()
            .filter(|(id, _)| id.as_str().starts_with(DISC_PREFIX));
        assert_eq!(from_disc.count(), BORG_COUNT);
        assert!(!library.stages.is_empty());
        for (stage, count) in [("st00", 40), ("st06", 3), ("st07", 3)] {
            let id = stage.parse().expect("a valid name");
            assert_eq!(library.stages[&id].pieces, Vec::from_iter(0..count), "{stage}");
        }
        let borg = &library.borgs[&first_borg];
        assert_eq!(borg.health["normal"].first(), Some(&150));
        assert_eq!(borg.actions["jump"].as_str(), "jump");
        let walk = borg.sequences["walk"].steps[0].clip.as_ref().expect("a clip");
        assert_eq!((walk.group, walk.index), (0, 1));
        for (id, borg) in &library.borgs {
            let speeds = [
                borg.movement.run.speed,
                borg.body.height,
                borg.camera.maximum_distance,
            ];
            assert!(speeds.iter().all(|value| value.is_finite()), "{id}");
            assert!(borg.health.values().flatten().all(|&health| health > 0), "{id}");
        }
    }
}

#[test]
fn the_us_disc_has_one_english_name_page_and_three_versus_rows() {
    const US_DISC: &str = "GG4E08";
    const NAME_PAGE: usize = 7 * 15;
    const VERSUS_ROW: usize = 27;
    for library in libraries() {
        if library.assets.disc().image.game_id() != US_DISC {
            continue;
        }
        let rows = |name: &str| &library.free_tables[&name.parse().expect("a table name")].rows;
        let letters = rows("name_letters");
        assert_eq!(letters.len(), 1);
        let page = letters[0]["text"]["en"].as_str().expect("the English alphabet");
        assert_eq!(page.chars().count(), NAME_PAGE);
        assert!(page.contains('A') && page.contains('z') && page.contains('0'));
        let versus = rows("versus_letters");
        assert_eq!(versus.len(), 3);
        for row in versus {
            let text = row["text"]["en"].as_str().expect("a row of letters");
            assert_eq!(text.chars().count(), VERSUS_ROW);
        }
        assert_eq!(rows("versus_names").len(), 4);
    }
}

#[test]
fn some_borgs_shoot_more_at_each_level() {
    /// Borgs of the disc whose level or colour changes what they shoot.
    const GROWING_BORGS: usize = 35;
    let red: DefinitionId = "pl0615".parse().expect("valid identifier");
    for library in libraries() {
        let borg = &library.borgs[&red];
        let shots = |colour: &str, level| borg.ammunition_at(colour, level)["shot"].maximum;
        assert_eq!([0, 1, 2, 9].map(|level| shots("normal", level)), [5, 5, 6, 8]);
        assert_eq!([0, 9].map(|level| shots("gold", level)), [7, 10]);
        assert_eq!(shots("crystal", 0), borg.ammunition["shot"].maximum);
        let usual = &library.borgs[&"pl0000".parse().expect("valid identifier")];
        assert_eq!(usual.ammunition_at("gold", 9), &usual.ammunition);
        let growing = library
            .borgs
            .values()
            .filter(|borg| !borg.ammunition_levels.is_empty());
        assert_eq!(growing.count(), GROWING_BORGS);
    }
}

#[test]
fn a_borg_can_move_as_another_and_stay_itself() {
    let [borg, mover]: [DefinitionId; 2] =
        ["pl070c", "pl070b"].map(|name| name.parse().expect("valid identifier"));
    for library in libraries() {
        let [borg, mover] = [&library.borgs[&borg], &library.borgs[&mover]];
        assert_ne!(borg.sequences, mover.sequences);
        let moving = borg.moving_as(mover);
        assert_eq!(moving.animations, mover.animations);
        assert_eq!(moving.clips, mover.clips);
        assert_eq!(moving.sequences, mover.sequences);
        assert_eq!(moving.appearances, borg.appearances);
        assert_eq!(moving.parts, borg.parts);
    }
}

#[test]
fn the_levels_no_battle_gives_are_around_those_of_the_borgs() {
    for library in libraries() {
        let levels = library.stray_levels.values().next().expect("what the disc has");
        let own = library
            .borgs
            .iter()
            .filter(|(id, _)| levels.borgs.contains_key(*id));
        assert!(own.clone().count() >= BORG_COUNT);
        for (id, borg) in own {
            for (colour, health) in &borg.health {
                for (level, &health) in (0..).zip(health) {
                    assert_eq!(
                        levels.health(id, colour, level),
                        i32::try_from(health).ok(),
                        "{id}"
                    );
                    let ammunition = levels.ammunition(id, colour, level);
                    assert_eq!(
                        ammunition.as_ref(),
                        Some(borg.ammunition_at(colour, level)),
                        "{id}"
                    );
                }
                // Every level a byte can say is there.
                assert!(
                    [-128, 127]
                        .map(|level| levels.health(id, colour, level))
                        .iter()
                        .all(Option::is_some)
                );
            }
            assert!(borg.health.keys().eq(borg.appearances.keys()), "{id}");
            let first = levels.borgs[id].experience;
            let experience = levels.experience[first..].iter().zip(&borg.experience);
            assert!(
                experience
                    .clone()
                    .all(|(&stray, &own)| i64::from(stray) == i64::from(own)),
                "{id}"
            );
            assert_eq!(
                (experience.len(), first >= 128),
                (borg.experience.len(), true),
                "{id}"
            );
        }
        let ninja = "pl0000".parse().expect("valid identifier");
        assert_eq!(levels.health(&ninja, "normal", -128), Some(17_530));
        assert_eq!(levels.health(&ninja, "normal", -127), Some(0));
    }
}

#[test]
fn every_borg_can_fight() {
    let first_borg: DefinitionId = "pl0000".parse().expect("valid identifier");
    for library in libraries() {
        let borg = &library.borgs[&first_borg];
        let shots = borg.ammunition["shot"];
        assert_eq!((shots.maximum, shots.reload), (10, Reload::WhenEmpty));
        assert_eq!(borg.projectiles["shot"].joint, Some(7));
        assert_eq!(borg.joint_groups["upper"].first(), Some(&2));
        let slash = &borg.sequences["near_1"].steps;
        assert_eq!(slash[0].swing.as_deref(), Some("swing_2"));
        assert!(slash.iter().any(|step| step.mark == Some(1)));
        for (id, borg) in &library.borgs {
            assert!(!borg.hurt_volumes.is_empty(), "{id}");
            assert!(!borg.target_volumes.is_empty(), "{id}");
            let named = borg.swings.values().flatten().map(|hit| &hit.strike);
            for strike in named {
                assert!(borg.strikes[strike].damage < 10_000.0, "{id} {strike}");
            }
        }
    }
}

/// Every clip a borg plays, with the name of what plays it.
fn clips(borg: &BorgDefinition) -> impl Iterator<Item = (&str, &ClipDefinition)> {
    let alone = borg.clips.iter().map(|(name, clip)| (name.as_str(), clip));
    let in_sequences = borg.sequences.iter().flat_map(|(name, sequence)| {
        let clips = sequence.steps.iter().filter_map(|step| step.clip.as_ref());
        clips.map(|clip| (name.as_str(), clip))
    });
    alone.chain(in_sequences)
}

/// The sequences a borg asks for in the plans of its attacks, without those it has.
fn missing_sequences(library: &ContentLibrary, borg: &BorgDefinition) -> Vec<String> {
    let planned = borg.actions.iter();
    let planned = planned.filter(|(_, action)| library.actions[*action].is_planned);
    let mut missing = Vec::new();
    for (role, _) in planned {
        let plan = borg.plans.get(role);
        let followed = plan.and_then(|plan| plan.like.as_ref()).unwrap_or(role);
        let Some(plan) = borg.plans.get(followed) else {
            missing.push(format!("{role}: no plan"));
            continue;
        };
        for stage in &plan.stages {
            let low = stage.lower.iter().map(|low| &low.sequence);
            let poses = stage.start.clip.iter().chain(&stage.legs_clip);
            let names = stage
                .sequence
                .iter()
                .chain(stage.sequences.values())
                .chain(low)
                .chain(poses);
            let absent = names.filter(|&name| {
                let sequence = borg.attacks.get(name).unwrap_or(name);
                !borg.sequences.contains_key(sequence)
            });
            missing.extend(absent.map(|name| format!("{role}: {name}")));
        }
    }
    missing
}

#[test]
fn every_planned_attack_has_its_sequences() {
    for library in libraries() {
        let borgs = library.borgs.iter();
        let missing: BTreeMap<_, _> = borgs
            .map(|(id, borg)| (id.as_str(), missing_sequences(library, borg)))
            .filter(|(_, missing)| !missing.is_empty())
            .collect();
        assert!(missing.is_empty(), "{missing:#?}");
    }
}

/// How many borgs have more than one clip in a movement of the disc.
const LONG_MOVEMENTS: &[(&str, usize)] = &[
    ("idle", 0),
    ("walk", 40),
    ("stopping", 14),
    ("crouch", 0),
    ("jump", 15),
    ("air_jump_start", 0),
    ("air_jump", 16),
    ("fall", 162),
    ("drop", 0),
    ("second_fall", 162),
    ("landing", 21),
    ("boost_start", 18),
    ("boost", 12),
    ("boost_end", 23),
    ("soar", 0),
    ("dash_forward", 39),
    ("dash_side", 39),
    ("dash_other_side", 39),
    ("dash_back", 39),
    ("victory", 111),
    ("leave", 0),
    ("leave_in_air", 0),
];

#[test]
fn every_movement_plays_every_clip_of_its_script() {
    for library in libraries() {
        let borgs: Vec<_> = library
            .own_borgs()
            .filter(|(id, _)| id.as_str().starts_with(DISC_PREFIX))
            .collect();
        for (id, borg) in &borgs {
            assert!(borg.clips.is_empty(), "{id} plays a clip out of its scripts");
        }
        let long = LONG_MOVEMENTS.iter().map(|&(name, _)| {
            let clips = |borg: &BorgDefinition| {
                let steps = borg.sequences.get(name).map(|sequence| &sequence.steps);
                let steps = steps.into_iter().flatten();
                steps.filter(|step| step.clip.is_some()).count()
            };
            (name, borgs.iter().filter(|(_, borg)| clips(borg) > 1).count())
        });
        assert_eq!(long.collect::<Vec<_>>(), LONG_MOVEMENTS);
    }
}

/// What the actions of a borg play that it lacks.
fn missing_poses(library: &ContentLibrary, borg: &BorgDefinition) -> Vec<String> {
    let played = borg.actions.iter().filter_map(|(role, action)| {
        let pose = library.actions.get(action)?.clip.as_ref()?;
        let is_there = borg.sequences.contains_key(pose) || borg.clips.contains_key(pose);
        (!is_there).then(|| format!("{role}: {pose}"))
    });
    played.collect()
}

#[test]
fn every_action_plays_what_its_borg_has() {
    for library in libraries() {
        let borgs = library
            .borgs
            .iter()
            .filter(|(_, borg)| !borg.sequences.is_empty());
        let missing: BTreeMap<_, _> = borgs
            .map(|(id, borg)| (id.as_str(), missing_poses(library, borg)))
            .filter(|(_, missing)| !missing.is_empty())
            .collect();
        assert!(missing.is_empty(), "{missing:#?}");
    }
}

/// Some borgs, a number their sequences call, and why none of their definitions answers it.
type Unanswered = (&'static [&'static str], u32, &'static str);

const DOES_NOTHING: &str = "the borg does nothing at this number";
const FIRED_BY_PLAN: &str = "its attack shoots at a mark of the same frame";
const HAS_NO_PROGRAM: &str = "the borg listens to no number";
const LEAVES_NO_TRAIL: &str = "none of its weapons leaves a trail";
const LEFT_TO_ANOTHER: &str = "only another borg of its kind answers this number";
const HEARD_BY_ROUTINE: &str = "its routine makes its sword grow at this number";
const LOOKS_AGAIN: &str = "its special attack looks for its target again at a mark of the same frame";

const UNANSWERED: &[Unanswered] = &[
    (&["pl0008", "pl000c"], 4, DOES_NOTHING),
    (&["pl0100", "pl0108"], 2, DOES_NOTHING),
    (&["pl0100", "pl0108"], 3, DOES_NOTHING),
    (&["pl0202"], 1, LEFT_TO_ANOTHER),
    (&["pl0203", "pl020c"], 1, DOES_NOTHING),
    (&["pl0203", "pl020c"], 3, DOES_NOTHING),
    (&["pl0203", "pl020c"], 4, DOES_NOTHING),
    (&["pl0206"], 1, DOES_NOTHING),
    (&["pl020a", "pl020d"], 1, LEFT_TO_ANOTHER),
    (&["pl020f"], 1, DOES_NOTHING),
    (&["pl020f"], 3, LEAVES_NO_TRAIL),
    (&["pl020f"], 4, LEAVES_NO_TRAIL),
    (&["pl020f"], 5, LEAVES_NO_TRAIL),
    (&["pl0209"], 7, DOES_NOTHING),
    (&["pl0403", "pl040b", "pl040c", "pl040d"], 1, HAS_NO_PROGRAM),
    (&["pl0615", "pl0629", "pl062a"], 2, LOOKS_AGAIN),
    (&["pl0706"], 5, DOES_NOTHING),
    (&["pl0706"], 6, HEARD_BY_ROUTINE),
    (&["pl070c", "pl070d"], 1, LEAVES_NO_TRAIL),
    (&["pl070c", "pl070d"], 2, LEAVES_NO_TRAIL),
    (&["pl070c", "pl070d"], 3, LEAVES_NO_TRAIL),
    (&["pl070c", "pl070d"], 4, LEAVES_NO_TRAIL),
    (&["pl080a", "pl080a_as_pl080b"], 5, FIRED_BY_PLAN),
    (&["pl0901"], 0, HAS_NO_PROGRAM),
    (&["pl0901"], 1, HAS_NO_PROGRAM),
    (&["pl0a02"], 3, LEFT_TO_ANOTHER),
    (&["pl0a02"], 4, LEFT_TO_ANOTHER),
    (&["pl0a04", "pl0a09"], 1, FIRED_BY_PLAN),
    (&["pl0a08"], 4, LEFT_TO_ANOTHER),
    (&["pl0b05", "pl0b07"], 1, DOES_NOTHING),
];

/// The numbers a borg waits for in its attacks and in what it launches.
fn awaited(borg: &BorgDefinition) -> BTreeSet<u32> {
    let stages = borg.plans.values().flat_map(|plan| &plan.stages);
    let exits = stages
        .flat_map(|stage| &stage.exits)
        .filter_map(|exit| exit.signal);
    let recalls = borg
        .projectiles
        .values()
        .filter_map(|projectile| projectile.extra.get("recall"));
    let recalls = recalls.filter_map(|number| number.as_integer()?.try_into().ok());
    exits.chain(recalls).collect()
}

#[test]
fn everything_the_sequences_ask_for_is_answered() {
    for library in libraries() {
        let mut unanswered = BTreeSet::new();
        for (id, borg) in &library.borgs {
            let awaited = awaited(borg);
            let steps = borg.sequences.values().flat_map(|sequence| &sequence.steps);
            let calls = steps.flat_map(|step| &step.unanswered).map(|call| call.number);
            let calls = calls.filter(|number| !awaited.contains(number));
            unanswered.extend(calls.map(|number| (id.as_str(), number)));
        }
        let known: BTreeMap<_, _> = UNANSWERED
            .iter()
            .flat_map(|&(borgs, number, reason)| borgs.iter().map(move |&borg| ((borg, number), reason)))
            .collect();
        let missing: Vec<_> = unanswered
            .iter()
            .filter(|call| !known.contains_key(call))
            .collect();
        let answered: Vec<_> = known
            .iter()
            .filter(|(call, _)| !unanswered.contains(call))
            .collect();
        assert!(
            missing.is_empty() && answered.is_empty(),
            "{missing:?} {answered:?}"
        );
    }
}

#[test]
fn every_gun_of_an_attack_is_one_of_its_borg() {
    for library in libraries() {
        let mut missing = Vec::new();
        for (id, borg) in &library.borgs {
            for (role, plan) in &borg.plans {
                let named = plan.gun.iter().chain(&plan.guns);
                let unknown = named.filter(|gun| !borg.guns.contains_key(*gun));
                missing.extend(unknown.map(|gun| format!("{id} {role} {gun}")));
            }
        }
        assert!(missing.is_empty(), "{missing:#?}");
    }
}

#[test]
fn every_attack_plays_sequences_that_its_borg_has() {
    for library in libraries() {
        let mut missing = Vec::new();
        for (id, borg) in &library.borgs {
            let is_known = |sequence: &str| {
                borg.sequences
                    .contains_key(borg.attacks.get(sequence).map_or(sequence, String::as_str))
            };
            let plans = borg
                .plans
                .iter()
                .filter(|(role, _)| borg.actions.contains_key(*role));
            for (role, stage) in
                plans.flat_map(|(role, plan)| plan.stages.iter().map(move |stage| (role, stage)))
            {
                let lower = stage.lower.iter().map(|low| &low.sequence);
                let played = stage.sequence.iter().chain(stage.sequences.values()).chain(lower);
                let unknown = played.filter(|sequence| !sequence.is_empty() && !is_known(sequence));
                missing.extend(unknown.map(|sequence| format!("{id} {role} {sequence}")));
            }
        }
        assert!(missing.is_empty(), "{missing:#?}");
    }
}

#[test]
fn a_change_to_what_only_a_mod_that_is_off_has_is_left_out() {
    let folder = std::env::temp_dir().join(format!("capsule_idle_mod_{}", std::process::id()));
    for (name, mission, text) in [
        ("added", "extra", "based_on = 'mission_001'"),
        ("change", "extra", "stars = 2"),
        ("change", "copied", "based_on = 'extra'\nstars = 3"),
        ("change", "mission_002", "stars = 4"),
    ] {
        let missions = folder.join(name).join("content/missions");
        fs::create_dir_all(&missions).expect("a folder");
        let manifest = format!("id = '{name}'\nname = '{name}'\nversion = '1.0'\nis_on = true");
        fs::write(folder.join(name).join("mod.toml"), manifest).expect("a manifest");
        fs::write(missions.join(format!("{mission}.toml")), text).expect("a mission");
    }
    let stars = |is_on: bool| -> Vec<_> {
        let choices = ContentChoices {
            modifications: BTreeMap::from([("added".parse().expect("valid identifier"), is_on)]),
            ..ContentChoices::default()
        };
        let libraries = libraries_with(folder.to_str().expect("a valid path"), &choices);
        let stars = libraries.iter().map(|library| {
            ["extra", "copied", "mission_002"].map(|mission| {
                let id: DefinitionId = mission.parse().expect("valid identifier");
                library.missions.get(&id)?.values["stars"].as_integer()
            })
        });
        stars.collect()
    };
    let (on, off) = (stars(true), stars(false));
    fs::remove_dir_all(&folder).expect("the folder is removed");
    assert!(
        on.iter().all(|stars| *stars == [Some(2), Some(3), Some(4)]),
        "{on:?}"
    );
    assert!(off.iter().all(|stars| *stars == [None, None, Some(4)]), "{off:?}");
}

#[test]
fn the_campaign_is_whole() {
    for library in libraries() {
        assert_eq!(library.missions.len(), 199);
        assert_eq!(library.events.len(), 29);
        let first = &library.missions[&"mission_001".parse().expect("valid identifier")];
        assert_eq!(first.unlock[0][0].test, "battles");
        assert_eq!(first.values["place"].as_integer(), Some(10));
        assert_eq!(first.battle.stage.as_str(), "st0c");
        let by_time = &library.stages[&first.battle.stage].by_time;
        let by_time: Vec<_> = by_time.iter().map(DefinitionId::as_str).collect();
        assert_eq!(by_time, ["st0c", "st2c", "st4c"]);
        assert_eq!(first.battle.teams[1].waves[0].len(), 9);
        let red = &library.palettes[&"letters".parse().expect("valid identifier")];
        assert_eq!(red.colours.len(), 31);
        for (id, mission) in &library.missions {
            assert!(library.stages.contains_key(&mission.battle.stage), "{id}");
            let plans = mission.battle.teams.iter().flat_map(|team| &team.commanders);
            for plan in plans {
                let known = |id| library.borgs.contains_key(id);
                assert!(plan.squad.iter().all(|member| known(&member.borg)), "{id}");
                let commander = plan.commander.as_ref();
                assert!(
                    commander.is_none_or(|id| library.commanders.contains_key(id)),
                    "{id}"
                );
            }
        }
        for (id, commander) in &library.commanders {
            let borgs = commander.squads.iter().flatten();
            assert!(
                borgs.into_iter().all(|borg| library.borgs.contains_key(borg)),
                "{id}"
            );
        }
    }
}

#[test]
fn the_texts_are_written_again_with_their_colours() {
    for library in libraries() {
        let asset = AssetReference::whole(STORY_TEXTS.to_owned().try_into().expect("a valid name"));
        let file = library
            .assets
            .decode::<TextFile>(&asset)
            .expect("the texts of the story");
        let mut coloured = 0;
        for tokens in file.groups.iter().flatten() {
            let said = file.read(tokens);
            let marked = MarkedText::read(&said);
            coloured += usize::from(marked.is_coloured());
            // The colour of what draws nothing is of no use, and a blank has the same width everywhere.
            let written = file.write(&marked.write());
            assert_eq!(MarkedText::read(&file.read(&written)), marked);
            assert_eq!(written.len(), file.write(&said).len());
            let variables = |tokens: &[TextToken]| {
                let is_variable = |token: &&TextToken| matches!(token, TextToken::Variable(_));
                tokens.iter().filter(is_variable).count()
            };
            assert_eq!(variables(&written), variables(tokens));
        }
        assert!(coloured > 0, "no name has its own colour");
    }
}

#[test]
fn the_borgs_to_gather_are_known() {
    let recipes: DefinitionId = "borg_recipes".parse().expect("valid identifier");
    for library in libraries() {
        let recipes = &library.free_tables[&recipes].values;
        assert_eq!(recipes.len(), 197);
        for (borg, recipe) in recipes {
            let id: DefinitionId = borg.parse().expect("valid identifier");
            assert!(library.borgs.contains_key(&id), "{borg}");
            assert!(
                recipe["parts"].as_integer().is_some_and(|parts| parts > 0),
                "{borg}"
            );
            assert_eq!(recipe["points"].as_array().map(Vec::len), Some(6), "{borg}");
            assert!(
                recipe["number"].as_integer().is_some_and(|number| number > 0),
                "{borg}"
            );
        }
        assert_eq!(recipes["pl0006"]["parts"].as_integer(), Some(2));
        assert_eq!(recipes["pl0006"]["points"][0].as_integer(), Some(24));
        assert_eq!(recipes["pl0006"]["number"].as_integer(), Some(114));
    }
}

#[test]
fn every_borg_fits_where_it_is_shown_alone() {
    for library in libraries() {
        let sheet = |borg: &str| {
            let borg: DefinitionId = borg.parse().expect("valid identifier");
            &library.borgs[&borg].sheet
        };
        // One follows its height, and the others have a size of their own.
        assert!(
            (sheet("pl0000").size
                * library.borgs[&"pl0000".parse().expect("valid identifier")]
                    .body
                    .bulk
                - 1.0)
                .abs()
                < 1e-5
        );
        assert_eq!(sheet("pl0000").rise, 15.0);
        assert_eq!(sheet("pl0907").size, 1.0);
        assert_eq!(sheet("pl0907").rise, 0.0);
        assert_eq!(sheet("pl0500").size, 0.14);
        for (id, borg) in &library.borgs {
            let shown = borg.sheet.size * borg.body.bulk;
            assert!((0.15..2.0).contains(&shown), "{id}: {shown}");
        }
    }
}

/// Takes away the wait of a borg before its first words.
fn forget_wait(borg: &mut BorgDefinition) {
    let (last, path) = RETIMED_WAIT.split_last().expect("a path");
    let words = path.iter().fold(&mut borg.extra, |table, key| {
        table[*key].as_table_mut().expect("a table")
    });
    assert!(words.remove(*last).is_some());
}

/// Names, costs and hit points may change from a region to another.
#[test]
fn every_region_moves_its_borgs_the_same_way() {
    let recipes: DefinitionId = "borg_recipes".parse().expect("valid identifier");
    let mut libraries = libraries_with("none", &ContentChoices::default());
    for library in &mut libraries {
        for borg in library.borgs.values_mut() {
            borg.name.0.clear();
            borg.energy_cost.clear();
            borg.health.clear();
        }
        let retimed = RETIMED_BORG.parse::<DefinitionId>().expect("valid identifier");
        forget_wait(library.borgs.get_mut(&retimed).expect("a borg"));
    }
    for pair in libraries.windows(2) {
        for (id, mission) in &pair[0].missions {
            let other = &pair[1].missions[id];
            if id.as_str() == RETOUCHED_MISSION {
                assert_eq!(mission.battle.stage, other.battle.stage);
            } else {
                assert_eq!(mission, other, "{id}");
            }
        }
        assert_eq!(pair[0].events, pair[1].events);
        assert_eq!(
            pair[0].free_tables[&recipes].values,
            pair[1].free_tables[&recipes].values
        );
        for (id, borg) in &pair[0].borgs {
            assert_eq!(borg, &pair[1].borgs[id], "{id}");
        }
    }
}

/// The text of a player stays the one of their disc.
#[test]
fn players_with_other_discs_have_the_same_rules() {
    let letters: DefinitionId = "name_letters".parse().expect("valid identifier");
    let lengths: DefinitionId = "name_entry".parse().expect("valid identifier");
    let own = libraries();
    let editions = own
        .iter()
        .map(|library| library.assets.disc().image.game_id().to_owned());
    for edition in editions.collect::<Vec<_>>() {
        let read = |library: &ContentLibrary| {
            let paths = ContentPaths {
                shared: Some(SharedContent {
                    edition: edition.clone(),
                    text_length: 40,
                }),
                ..library.paths.clone()
            };
            ContentLibrary::load(&paths).expect("the content of a shared game")
        };
        let mut shared: Vec<_> = own.iter().map(read).collect();
        for library in &mut shared {
            assert!(library.stray_levels.is_empty());
            assert_eq!(library.free_tables[&letters].rows.len(), 1);
            library.borgs.values_mut().for_each(|borg| borg.name.0.clear());
        }
        for pair in shared.windows(2) {
            assert_eq!(pair[0].borgs, pair[1].borgs, "{edition}");
            let kinds = |library: &ContentLibrary| library.free_tables[&lengths].values["kinds"].clone();
            assert_eq!(kinds(&pair[0]), kinds(&pair[1]), "{edition}");
        }
    }
}

#[test]
fn every_sound_is_on_the_disc() {
    for library in libraries() {
        assert_eq!(library.musics.len(), 32);
        assert_eq!(library.jingles.len(), 5);
        assert_eq!(library.voices.len(), 27);
        let recordings = library.musics.values().chain(library.jingles.values());
        let clips = library.voices.values().flat_map(|voice| voice.clips.values());
        let layers = library.sounds.values().flat_map(|sound| &sound.layers);
        let files = (recordings.map(|recording| &recording.file))
            .chain(clips.map(|clip| &clip.file))
            .chain(layers.map(|layer| &layer.file));
        for file in files {
            assert!(library.assets.contains(file), "{file}");
        }
        for (id, voice) in &library.voices {
            assert!(!voice.clips.is_empty(), "{id}");
            for clip in voice.lines.iter().flat_map(|lines| lines.values().flatten()) {
                assert!(
                    clip.is_empty() || voice.clips.contains_key(clip),
                    "{id} does not have the clip {clip}"
                );
            }
            for steps in voice.clips.values().map(|clip| &clip.mouth) {
                assert!(steps.is_sorted_by(|step, next| step.time <= next.time), "{id}");
            }
        }
        for (id, sound) in &library.sounds {
            assert_ne!(sound.layers.is_empty(), sound.ends.is_empty(), "{id}");
        }
    }
}

#[test]
fn the_machine_knows_how_to_play_every_borg() {
    const COMMANDERS: usize = 18;
    const LEVELS: usize = 16;
    const DRAWS: usize = 8;
    let first_borg: DefinitionId = "pl0000".parse().expect("valid identifier");
    for library in libraries() {
        let ninja = &library.borgs[&first_borg].tactics;
        assert_eq!((ninja.form, ninja.distance), (0, 450.0));
        let shot = &ninja.attacks["shot"];
        assert_eq!((shot.kind, shot.press), (AttackKind::Shot, AttackPress::Repeated));
        assert_eq!(
            (shot.odds.still, shot.odds.moving, shot.odds.in_air),
            (22, 28, 12)
        );
        assert_eq!(shot.reach, 8000.0);
        assert_eq!(ninja.attacks["near"].kind, AttackKind::Strike);

        for (id, mind) in &library.minds {
            for table in mind.tables.values() {
                assert!(library.free_tables.contains_key(table), "{id} reads {table}");
            }
        }
        let waits: DefinitionId = "mind_waits".parse().expect("valid identifier");
        let waits = &library.free_tables[&waits].values;
        assert_eq!(waits.len(), COMMANDERS);
        for decisions in waits.values().filter_map(|decisions| decisions.as_table()) {
            for (decision, levels) in decisions {
                let levels = levels.as_array().expect("a row for each level");
                assert_eq!(levels.len(), LEVELS, "{decision}");
                let mean = |level: &toml::Value| {
                    let draws = level.as_array().expect("a list of ticks");
                    assert_eq!(draws.len(), DRAWS, "{decision}");
                    draws.iter().filter_map(toml::Value::as_integer).sum::<i64>()
                };
                let (first, last) = (mean(&levels[0]), mean(&levels[LEVELS - 1]));
                assert!(last < first, "the best units wait less: {decision}");
            }
        }
    }
}

#[test]
fn a_jet_that_a_part_carries_comes_out_of_a_part_of_its_borg() {
    for library in libraries() {
        let mut carriers = BTreeSet::new();
        for (id, borg) in &library.borgs {
            for part in borg
                .jets
                .iter()
                .flat_map(|jet| &jet.flames)
                .filter_map(|flame| flame.part.as_ref())
            {
                assert!(
                    borg.parts.contains_key(part),
                    "a flame of {id} comes out of {part}"
                );
                carriers.insert(id.to_string());
            }
        }
        assert_eq!(carriers.into_iter().collect::<Vec<_>>(), ["pl0007", "pl0706"]);
    }
}

#[test]
fn every_sound_of_a_borg_is_known() {
    for library in libraries() {
        let known: BTreeSet<_> = library.sounds.values().filter_map(|sound| sound.number).collect();
        let is_known = |name: &SoundName| match name {
            SoundName::Number(number) => known.contains(number),
            SoundName::Named(name) => library.sounds.keys().any(|id| id.as_str() == name),
        };
        let mut heard = [0; 4];
        for (id, borg) in &library.borgs {
            let sounds = &borg.sounds;
            for name in sounds.tread.iter().chain(&sounds.fall) {
                assert!(is_known(name), "{id} walks or falls with {name}");
            }
            assert!(sounds.fall.is_some(), "{id} falls in silence");
            let clips: Vec<_> = clips(borg).collect();
            for (clip, definition) in &clips {
                for cue in &definition.sounds {
                    let names = [&cue.sound].into_iter().chain(&cue.small).chain(&cue.large);
                    for name in names {
                        assert!(is_known(name), "{clip} of {id} makes {name}");
                    }
                }
            }
            let sizes = borg.strikes.values().map(|strike| &strike.sounds);
            for name in sizes.clone().flatten().flatten() {
                assert!(is_known(name), "{id} hits with {name}");
            }
            heard[0] += usize::from(sounds.tread.is_some());
            heard[1] += usize::from(!borg.jets.is_empty());
            heard[2] += usize::from(clips.iter().any(|(_, clip)| !clip.sounds.is_empty()));
            heard[3] += usize::from(sizes.clone().any(|sizes| !sizes.is_empty()));
        }
        println!(
            "{} borgs, with a tread, jets, clips and hits heard: {heard:?}",
            library.borgs.len()
        );
        assert!(heard.iter().all(|count| *count > 0));
        let held: DefinitionId = "held_sounds".parse().expect("a valid name");
        let held = library.free_tables.get(&held).expect("the sounds that go on");
        for row in &held.rows {
            let held: HeldSound = row.clone().try_into().expect("a sound that goes on");
            assert!(is_known(&held.start) && is_known(&held.end), "{}", held.name);
        }
    }
}

#[test]
fn the_end_of_a_battle_is_known() {
    let gains: DefinitionId = "score_gains".parse().expect("valid identifier");
    let losses: DefinitionId = "score_losses".parse().expect("valid identifier");
    for library in libraries() {
        for (table, count) in [(gains.clone(), 61), (losses.clone(), 12)] {
            let rows = &library.free_tables[&table].rows;
            assert_eq!(rows.len(), count, "{table}");
            let steps: Vec<i64> = rows.iter().filter_map(|row| row["from"].as_integer()).collect();
            assert!(steps.is_sorted_by(|first, second| first < second), "{steps:?}");
        }
        for (id, borg) in library.own_borgs() {
            let end = borg.camera.end;
            assert!(end.height > 0.0 && end.end_distance > 0.0, "{id}: {end:?}");
        }
        let mut winners = library.own_borgs();
        assert!(winners.any(|(_, borg)| borg.sequences.contains_key("victory")));
    }
}

#[test]
fn only_the_quarters_of_the_screen_are_seen_from_farther() {
    let follow: DefinitionId = "follow".parse().expect("valid identifier");
    for library in libraries() {
        let views = (1..=4).map(|players| {
            let layout = library.cameras[&follow].layout(players);
            (layout.parts.len(), layout.distance, layout.height)
        });
        let expected = [(1, 1.0, 1.0), (2, 1.0, 1.0), (4, 1.3, 1.2), (4, 1.3, 1.2)];
        assert_eq!(views.collect::<Vec<_>>(), expected);
    }
}

/// The mod that gives a borg: its own files, all of which have a name nothing else has.
const PRIZE_FILES: [(&str, &str); 6] = [
    (
        "mod.toml",
        "id = 'prize'\nname = 'Prize'\nversion = '1.0'\nis_on = true",
    ),
    (
        "content/borgs/prize_borg.toml",
        "based_on = 'pl0615'\nname = { en = 'PRIZE' }\nname_pictures = { remove = true }\n[icon.scene]\ndye = 'prize_dye'",
    ),
    (
        "content/dyes/prize_dye.toml",
        "[[changes]]\nhues = [325.0, 25.0]\nturn = 90.0",
    ),
    (
        "content/scripts/prize_words.rhai",
        "fn prize_word() {\n    1\n}\n",
    ),
    ("assets/prizes/words.txt", "won"),
    ("assets/model_edits/prizes/words.txt.toml", ""),
];
/// What would change the game, or another mod.
const FORBIDDEN_FILES: [(&str, &str); 6] = [
    ("content/borgs/pl0615.toml", "name = { en = 'CHANGED' }"),
    (
        "content/borgs/g_blue.toml",
        "based_on = 'pl0615'\nname = { en = 'CHANGED' }",
    ),
    ("content/missions/prize_mission.toml", "based_on = 'mission_001'"),
    ("content/tables/borg_list.toml", "prize_borg = 999"),
    ("assets/msg00.mdt", "changed"),
    ("assets/model_edits/msg00.mdt.toml", ""),
];

fn carried(
    files: impl IntoIterator<Item = (&'static str, &'static str)>,
    reach: CarriedReach,
) -> Arc<CarriedModification> {
    let files = files.into_iter();
    let files = files.map(|(path, content)| (path.to_owned(), content.as_bytes().to_owned()));
    Arc::new(CarriedModification::new(files.collect(), reach).expect("a valid mod"))
}

fn asset_name(name: &str) -> AssetName {
    AssetName::try_from(name.to_owned()).expect("a valid name")
}

fn libraries_carrying(
    modifications: &str,
    choices: &ContentChoices,
    prize: &Arc<CarriedModification>,
) -> Vec<ContentLibrary> {
    let paths = paths_to(modifications, choices, &[]).into_iter();
    let carrying = paths.map(|paths| ContentPaths {
        carried: vec![Arc::clone(prize)],
        ..paths
    });
    carrying
        .map(|paths| ContentLibrary::load(&paths).expect("a mod in memory is usable"))
        .collect()
}

#[test]
fn a_mod_in_memory_brings_what_it_brings_from_a_folder() {
    let folder = std::env::temp_dir().join(format!("capsule_prize_{}", std::process::id()));
    for (path, content) in PRIZE_FILES {
        let path = folder.join("prize").join(path);
        fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        fs::write(path, content).expect("a file");
    }
    let choices = ContentChoices::default();
    let on_disk = libraries_with(folder.to_str().expect("a valid path"), &choices);
    let in_memory = libraries_carrying("none", &choices, &carried(PRIZE_FILES, CarriedReach::Additions));
    let borg: DefinitionId = "prize_borg".parse().expect("valid identifier");
    let script: DefinitionId = "prize_words".parse().expect("valid identifier");
    let words = asset_name("prizes/words.txt");
    let read = |library: &ContentLibrary| {
        let mut opened = Vec::new();
        let mut file = library.assets.open(&words).expect("a file of the mod");
        file.read_to_end(&mut opened).expect("a readable file");
        let whole = AssetReference::whole(words.clone());
        let edits = library.assets.edits(&whole).expect("the changes of a model");
        let content = library.assets.read(&whole).expect("a file of the mod");
        (
            content,
            opened,
            edits.len(),
            library.assets.modified_names().expect("the files of the mods"),
        )
    };
    for (on_disk, in_memory) in on_disk.iter().zip(&in_memory) {
        assert_eq!(on_disk.tables.definitions(), in_memory.tables.definitions());
        assert_eq!(on_disk.borgs, in_memory.borgs);
        assert_eq!(in_memory.borgs[&borg].name.in_languages([]), Some("PRIZE"));
        assert_eq!(in_memory.scripts[&script].script, on_disk.scripts[&script].script);
        assert_eq!(read(on_disk), read(in_memory));
        assert_eq!(read(in_memory).1, b"won");

        assert!(in_memory.added_borgs().eq([&borg]));
        assert!(in_memory.is_carried(DefinitionKind::Borg, &borg));
        assert!(in_memory.assets.is_carried(&words));
        assert!(on_disk.carried.is_empty() && !on_disk.assets.is_carried(&words));
        // The player is told of the mods of their folder only.
        assert_eq!(mods_of(on_disk), ["prize"]);
        assert!(mods_of(in_memory).is_empty());
    }
    fs::remove_dir_all(&folder).expect("the folder is removed");
}

/// The mods of the folder of the player.
fn mods_of(library: &ContentLibrary) -> Vec<&str> {
    let ModificationSet { loaded, idle } = &library.modifications;
    let known = loaded.iter().chain(idle);
    let own = known.filter(|known| known.role == ModificationRole::Added);
    own.map(|known| known.manifest.id.as_str()).collect()
}

#[test]
fn a_mod_in_memory_that_everybody_has_changes_what_it_changes_from_a_folder() {
    let folder = std::env::temp_dir().join(format!("capsule_gift_{}", std::process::id()));
    let files = || PRIZE_FILES.into_iter().chain(FORBIDDEN_FILES);
    for (path, content) in files() {
        let path = folder.join("prize").join(path);
        fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        fs::write(path, content).expect("a file");
    }
    let choices = ContentChoices::default();
    let own = folder.to_str().expect("a valid path");
    let on_disk = libraries_with(own, &choices);
    let gift = carried(files(), CarriedReach::Everything);
    // The mod of the same name that the player has counts for nothing.
    for modifications in ["none", own] {
        let in_memory = libraries_carrying(modifications, &choices, &gift);
        for (on_disk, in_memory) in on_disk.iter().zip(&in_memory) {
            assert_eq!(on_disk.tables.definitions(), in_memory.tables.definitions());
            assert_eq!(on_disk.borgs, in_memory.borgs);
            let texts = AssetReference::whole(asset_name(STORY_TEXTS));
            assert_eq!(
                in_memory.assets.read(&texts).expect("a file of the mod"),
                b"changed"
            );
            // The player has to win its borgs, and only what is new belongs to it.
            assert_eq!(in_memory.added_borgs().next(), None);
            let id = |id: &str| id.parse::<DefinitionId>().expect("valid identifier");
            assert!(in_memory.is_carried(DefinitionKind::Mission, &id("prize_mission")));
            assert!(!in_memory.is_carried(DefinitionKind::Borg, &id("pl0615")));
            assert!(mods_of(in_memory).is_empty());
        }
    }
    fs::remove_dir_all(&folder).expect("the folder is removed");
}

#[test]
fn the_player_changes_what_everybody_has() {
    let folder = std::env::temp_dir().join(format!("capsule_own_{}", std::process::id()));
    // Its name comes before the one of the mod in memory.
    let own = folder.join("changes");
    let files = [
        ("mod.toml", "id = 'changes'\nname = 'Changes'\nversion = '1.0'"),
        (
            "content/borgs/prize_borg.toml",
            "energy_cost = { normal = 7 }\nname = { en = 'MINE' }",
        ),
        ("assets/prizes/words.txt", "mine"),
    ];
    for (path, content) in files {
        let path = own.join(path);
        fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        fs::write(path, content).expect("a file");
    }
    let gift = carried(PRIZE_FILES, CarriedReach::Everything);
    let modifications = folder.to_str().expect("a valid path");
    for library in libraries_carrying(modifications, &ContentChoices::default(), &gift) {
        let borg = &library.borgs[&"prize_borg".parse::<DefinitionId>().expect("valid identifier")];
        assert_eq!(borg.energy_cost["normal"], 7);
        assert_eq!(borg.name.in_languages(["en"].into_iter()), Some("MINE"));
        let words = AssetReference::whole(asset_name("prizes/words.txt"));
        assert_eq!(library.assets.read(&words).expect("a file of the mods"), b"mine");
    }
    fs::remove_dir_all(&folder).expect("the folder is removed");
}

#[test]
fn a_mod_in_memory_changes_nothing_that_is_already_there() {
    let g_blue: DefinitionId = "g_blue".parse().expect("valid identifier");
    for is_on in [true, false] {
        let choices = ContentChoices {
            modifications: BTreeMap::from([(g_blue.clone(), is_on)]),
            ..ContentChoices::default()
        };
        let usual = libraries_with("server_mods", &choices);
        let files = PRIZE_FILES.into_iter().chain(FORBIDDEN_FILES);
        let prize = carried(files, CarriedReach::Additions);
        for (usual, mut library) in usual
            .iter()
            .zip(libraries_carrying("server_mods", &choices, &prize))
        {
            let mut added: BTreeSet<_> = library.added_borgs().cloned().collect();
            // A borg of a mod that is off is one that nothing else brings.
            assert_eq!(added.remove(&g_blue), !is_on);
            assert_eq!(
                added.into_iter().map(|id| id.to_string()).collect::<Vec<_>>(),
                ["prize_borg"]
            );
            let ours = std::mem::take(&mut library.carried);
            library.borgs.retain(|id, _| {
                !ours
                    .keys()
                    .any(|key| key.kind == DefinitionKind::Borg && key.id == *id)
            });
            assert_eq!(library.borgs, usual.borgs);
            assert!(library.missions.keys().eq(usual.missions.keys()));
            let numbers = |library: &ContentLibrary| {
                library.free_tables[&"borg_list".parse().expect("valid identifier")]
                    .values
                    .clone()
            };
            assert_eq!(numbers(&library), numbers(usual));
            let texts = AssetReference::whole(asset_name(STORY_TEXTS));
            let read = |library: &ContentLibrary| library.assets.read(&texts).expect("a file of the disc");
            assert_eq!(read(&library), read(usual));
            assert!(library.assets.edits(&texts).expect("no change").is_empty());
        }
    }
}

#[test]
fn a_voice_in_memory_leaves_the_numbers_to_those_who_have_them() {
    let voice = ("content/voices/prize_voice.toml", "based_on = 'voice_14'");
    let prize = carried(PRIZE_FILES.into_iter().chain([voice]), CarriedReach::Additions);
    for library in libraries_carrying("none", &ContentChoices::default(), &prize) {
        let number =
            |voice: &str| library.voices[&voice.parse::<DefinitionId>().expect("valid identifier")].number;
        assert!(number("voice_14").is_some());
        assert_eq!(number("prize_voice"), None);
    }
}
