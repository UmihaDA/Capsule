//! The runs of the modes, with the mod that brings them, from the list of the modes to a defeat.

use std::fmt::{self, Display, Formatter};
use std::ops::Range;
use std::thread;

use capsule_content::definition::common::DefinitionId;
use capsule_content::library::ContentLibrary;
use capsule_rehearsal::game::RehearsedGame as _;
use capsule_rehearsal::game::memory::{list, number, part};
use capsule_screen::input::ScreenButton;
use rhai::{Dynamic, INT, Map};

use super::mode_library::{change_mode, library_of_modes, make_frail, opened_at_once};
use super::played_session::PlayedSession;
use super::warning_log;
use crate::input::ControlPorts;
use crate::tested_discs::discs;

/// The screens of a run.
const CHOICE: &str = "mode_choice";
const PLAYERS: &str = "mode_players";
const JOIN: &str = "mode_join";
const END: &str = "mode_end";
/// The table that names the modes.
const MODES: &str = "mode_list";
/// What a mode that leads to a screen of the game has.
const OTHER_SCREEN: &str = "screen";
/// Ticks after which something never comes.
const PATIENCE: u32 = 20_000;
/// What the enemies of a mode grow with, from a battle that is won to one that is lost.
const SHORT_RUN: [(&str, &str); 2] = [
    (
        "rivals",
        "
energy = { from = 1, step = 9000, most = 9000 }
dearest = { from = 200, step = 50, most = 300 }
commanders = { from = 1, step = 2, most = 3 }
skill = { from = 0, step = 15, most = 15 }
",
    ),
    (
        "waves",
        "
size = { from = 1, step = 20, most = 40 }
skill = { from = 0, step = 15, most = 15 }
left = 0
",
    ),
];
/// A conquest whose battles can be lost many times, and one that ends with the first defeat, which cannot be avoided for
/// long.
const LONG_CONQUEST: [(&str, &str); 1] = [(
    "conquest",
    "chances = 40\nskill = { from = 0, step = 0, most = 0 }",
)];
const SHORT_CONQUEST: [(&str, &str); 1] = [(
    "conquest",
    "chances = 1\nskill = { from = 0, step = 15, most = 15 }\nlevel = { from = 0, step = 90, most = 90 }",
)];
/// The territories of a conquest.
const TERRITORIES: Range<INT> = 11..12;
/// Battles that are won when a run is a short one: the first one, but not those that no player wins.
const SHORT_BATTLES: Range<INT> = 1..4;
/// Rounds of a tournament, any of which can be the last one of the players, and the victory after them.
const TOURNAMENT_ROUNDS: Range<INT> = 0..5;
/// The runs that are measured of each mode.
const MEASURED_RUNS: u64 = 6;

/// What a run was.
struct RunRecord {
    battles: INT,
    ticks: u64,
    borgs: usize,
    defeated: usize,
}

impl Display for RunRecord {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let Self {
            battles,
            ticks,
            borgs,
            defeated,
        } = self;
        write!(
            formatter,
            "{battles} battles, {ticks} ticks, {borgs} borgs, {defeated} defeated"
        )
    }
}

/// The modes whose battles follow each other.
fn modes(library: &ContentLibrary) -> Vec<String> {
    let table = |name: &str| &library.free_tables[&name.parse().expect("a valid name")];
    let names = table(MODES).rows.iter().filter_map(|row| row["mode"].as_str());
    let own = names.filter(|name| !table(name).values.contains_key(OTHER_SCREEN));
    own.map(str::to_owned).collect()
}

/// Opens a mode, and changes those of its settings that it has.
fn shorten(library: &mut ContentLibrary, mode: &str, settings: &[(&str, &str)]) {
    let id: DefinitionId = mode.parse().expect("a valid name");
    let known = &library.free_tables[&id].values;
    let mut changes = opened_at_once();
    for (part, settings) in settings.iter().filter(|(part, _)| known.contains_key(*part)) {
        let settings: toml::Table = settings.parse().expect("valid settings");
        changes.insert((*part).to_owned(), settings.into());
    }
    change_mode(library, mode, changes);
}

/// Opens the list of the modes for a player, or the places of the players when there are several.
fn open_mode(game: &mut PlayedSession, mode: &str, players: usize) {
    let mut chosen = Map::from([("mode".into(), Dynamic::from(mode.to_owned()))]);
    let screen = if players > 1 {
        let ports: Vec<Dynamic> = (0..players as INT).map(Dynamic::from).collect();
        chosen.insert("port".into(), Dynamic::from(0 as INT));
        chosen.insert("ports".into(), ports.into());
        PLAYERS
    } else {
        CHOICE
    };
    game.open(screen, chosen)
        .unwrap_or_else(|error| panic!("{error:?}"));
}

/// Presses the buttons that accept until the run ends, the machine fighting for the players.
fn play_run(library: ContentLibrary, mode: &str, players: usize, seed: u64) -> RunRecord {
    let game = PlayedSession::watched(library, "title", seed);
    let mut game = game.unwrap_or_else(|error| panic!("{error:?}"));
    open_mode(&mut game, mode, players);

    let mut ticks = 0;
    let mut still = 0;
    let mut place = String::new();
    while game.screen() != END {
        // Nobody has a file to load.
        let accepting = if game.screen() == JOIN && ticks % 4 == 0 {
            ScreenButton::Start
        } else {
            ScreenButton::Confirm
        };
        let button = (ticks % 2 == 0).then_some(accepting);
        let mut ports = ControlPorts::default();
        for port in 0..players {
            ports.plug(port).expect("a controller").buttons.extend(button);
        }
        let result = game.play(&ports);
        result.unwrap_or_else(|error| panic!("{mode}, seed {seed}: {error:?}"));
        ticks += 1;
        let next = format!("{} {}", game.screen(), number(game.memory(), &["run", "round"]));
        if next == place {
            still += 1;
        } else {
            println!("{mode}, seed {seed}, tick {ticks}: {next}");
            still = 0;
        }
        place = next;
        assert!(
            still < PATIENCE,
            "{mode}, seed {seed}: {place} never ends, {}",
            game.told_battle()
        );
    }
    // The run is over: the record is kept, and the run is not there to go on with.
    let run = part(game.memory(), &["run"]);
    let battles = number(&run, &["round"]);
    let kept = game
        .saves()
        .chosen()
        .get("modes")
        .expect("what the player keeps of the modes");
    assert_eq!(number(&kept, &["records", mode]), battles);
    assert!(part(&kept, &["runs", mode]).is_unit());
    let own = list(&run, &["players"]);
    assert_eq!(own.len(), players);
    let player = &own[0];
    RunRecord {
        battles,
        ticks,
        borgs: list(player, &["squad"]).len(),
        defeated: list(player, &["defeated"]).len(),
    }
}

/// Plays a run whose first battles are easy and whose next ones cannot be won, which ends after some `battles`.
fn end_short_run(mode: &str, players: usize, battles: Range<INT>) {
    end_run(mode, players, battles, &SHORT_RUN);
}

/// Plays a run with other settings, which ends after some `battles`.
fn end_run(mode: &str, players: usize, battles: Range<INT>, settings: &[(&str, &str)]) {
    let log = warning_log::listen();
    for disc in discs() {
        let mut library = library_of_modes(&disc);
        assert!(
            modes(&library).iter().any(|known| known == mode),
            "{mode} is not known"
        );
        make_frail(&mut library);
        shorten(&mut library, mode, settings);
        let record = play_run(library, mode, players, 1);
        println!("{mode}: {record}");
        assert!(battles.contains(&record.battles), "{mode}: {record}");
        let warnings = log.take();
        assert!(warnings.is_empty(), "{mode}: {warnings:?}");
    }
}

#[test]
fn a_roguelike_goes_on_until_a_defeat() {
    end_short_run("mode_roguelike", 4, SHORT_BATTLES);
}

#[test]
fn an_invasion_goes_on_until_a_defeat() {
    end_short_run("mode_invasion", 2, SHORT_BATTLES);
}

#[test]
fn an_evolving_survival_goes_on_until_a_defeat() {
    end_short_run("mode_survival", 1, SHORT_BATTLES);
}

#[test]
fn an_endless_progress_goes_on_until_a_defeat() {
    end_short_run("mode_endless", 1, SHORT_BATTLES);
}

#[test]
fn a_tournament_ends_for_each_player() {
    end_short_run("mode_tournament", 3, TOURNAMENT_ROUNDS);
}

#[test]
fn a_tournament_is_played_alone() {
    end_short_run("mode_tournament", 1, TOURNAMENT_ROUNDS);
}

#[test]
fn a_conquest_ends_with_the_whole_town() {
    end_run("mode_conquest", 2, TERRITORIES, &LONG_CONQUEST);
}

#[test]
fn a_conquest_ends_with_its_last_chance() {
    end_run("mode_conquest", 1, 0..TERRITORIES.end, &SHORT_CONQUEST);
}

#[test]
#[ignore = "fights dozens of battles"]
fn the_machine_measures_the_modes() {
    for disc in discs().into_iter().take(1) {
        let modes = modes(&library_of_modes(&disc));
        // Each mode has a thread, for its runs are long.
        thread::scope(|threads| {
            for mode in &modes {
                let disc = &disc;
                threads.spawn(move || {
                    for seed in 0..MEASURED_RUNS {
                        let mut library = library_of_modes(disc);
                        change_mode(&mut library, mode, opened_at_once());
                        let record = play_run(library, mode, 1, seed);
                        println!("{mode}, seed {seed}: {record}");
                    }
                });
            }
        });
    }
}
