//! The editor of the scripts, used with the keyboard, and the game in which they are tried.

use std::fs;
use std::path::{Path, PathBuf};

use capsule_content::definition::DefinitionKind;
use capsule_content::layer::DefinitionKey;
use capsule_content::library::ContentLibrary;
use capsule_content::modification::ModificationSet;
use capsule_rehearsal::game::RehearsedGame as _;
use capsule_simulation::battle::UnitThreads;
use egui::{Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect};

use super::played_session::PlayedSession;
use crate::editor::{DefinitionFolder, EditedMod, EditorFolders};
use crate::input::ControlPorts;
use crate::interface::InterfaceTexts;
use crate::script_editor::{ScriptEditor, ScriptEditorView};
use crate::tested_discs::{discs, library};

const WINDOW: [f32; 2] = [1200.0, 800.0];
/// Pictures the interface takes to follow what is done.
const SETTLED: usize = 3;
/// Ticks a screen runs for.
const RUN: usize = 30;
/// Most ticks a screen takes to be loaded.
const LOADING: usize = 2000;
const SCREEN: &str = "title";
/// The control key as the system tells it.
const CONTROL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};
/// Where the button that makes a script is.
const NEW_SCRIPT: Pos2 = Pos2::new(199.0, 60.0);

/// The title of the game, with the editor of its scripts.
struct EditedScript {
    game: PlayedSession,
    editor: ScriptEditor,
    context: Context,
    texts: InterfaceTexts,
    folders: EditorFolders,
    receiver: EditedMod,
    seconds: f64,
    /// Whether the player has left the editor.
    is_left: bool,
}

impl EditedScript {
    fn open(library: ContentLibrary, folder: &Path) -> Self {
        let texts = InterfaceTexts::new(library.texts.clone(), Vec::new());
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let folders = EditorFolders {
            game: DefinitionFolder(root.join("content/definitions")),
            mods: folder.to_owned(),
        };
        let receiver = EditedMod::named("Own scripts", &folders.mods, &library.modifications).expect("a mod");
        let mut editor = ScriptEditor::new(&library);
        editor.open(key(DefinitionKind::Screen, SCREEN));
        let game = PlayedSession::played(library, UnitThreads::One).expect("a game");
        let mut edited = Self {
            game,
            editor,
            context: Context::default(),
            texts,
            folders,
            receiver,
            seconds: 0.0,
            is_left: false,
        };
        edited.wait(SETTLED);
        edited
    }

    /// Draws the editor once, with what the player does.
    fn show(&mut self, events: Vec<Event>) {
        self.seconds += 1.0;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW.into())),
            time: Some(self.seconds),
            events,
            ..RawInput::default()
        };
        let mut view = ScriptEditorView {
            session: self.game.session_mut(),
            texts: &self.texts,
            folders: &self.folders,
            receiver: &self.receiver,
        };
        let (editor, is_left) = (&mut self.editor, &mut self.is_left);
        let mut shown = self.context.run_ui(input, |ui| {
            *is_left |= editor.show(ui, &mut view);
        });
        // Nothing draws the pictures of the panels.
        shown.textures_delta.clear();
    }

    fn wait(&mut self, pictures: usize) {
        for _ in 0..pictures {
            self.show(Vec::new());
        }
    }

    fn press(&mut self, modifiers: Modifiers, key: Key) {
        let events = [true, false].map(|pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        });
        self.show(events.into());
        self.wait(SETTLED);
    }

    fn click(&mut self, pos: Pos2) {
        self.show(vec![Event::PointerMoved(pos)]);
        let events = [true, false].map(|pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        self.show(events.into());
        self.wait(SETTLED);
    }

    fn write(&mut self, text: &str) {
        for letter in text.chars() {
            self.show(vec![Event::Text(letter.into())]);
        }
        self.wait(SETTLED);
    }

    /// Goes to the end of the script and writes there.
    fn write_at_end(&mut self, text: &str) {
        self.press(CONTROL, Key::End);
        self.show(vec![Event::Paste(text.to_owned())]);
        self.wait(SETTLED);
    }

    /// Runs what is tried, and gives back to the editor what stops it.
    fn run(&mut self, ticks: usize) {
        for _ in 0..ticks {
            let session = self.game.session_mut();
            if !session.is_trying() {
                return;
            }
            let outcome = session
                .inputs(&ControlPorts::default())
                .and_then(|inputs| session.advance(&inputs));
            if let Err(error) = outcome {
                self.editor.fail(&error.into(), session);
            }
        }
    }

    /// Runs what is tried from its beginning, and gives back to the editor what stops it.
    fn try_out(&mut self) {
        let session = self.game.session_mut();
        if let Err(error) = session.settle() {
            self.editor.fail(&error.into(), session);
        }
        self.run(RUN);
        self.wait(SETTLED);
    }

    /// Waits for the screen that is tried.
    fn load(&mut self) {
        for _ in 0..LOADING {
            let session = self.game.session_mut();
            session.settle().expect("a screen that opens");
            if !session.is_loading() {
                return;
            }
        }
        panic!("the screen does not open");
    }

    fn file(&self, folder: &str, name: &str) -> PathBuf {
        self.receiver.definitions().0.join(folder).join(name)
    }
}

fn key(kind: DefinitionKind, id: &str) -> DefinitionKey {
    DefinitionKey {
        kind,
        id: id.parse().expect("a name"),
    }
}

/// Uses the editor on every disc, with an empty folder for the mods.
fn with_editor(name: &str, test: impl Fn(&mut EditedScript)) {
    for (number, disc) in discs().into_iter().enumerate() {
        let folder = std::env::temp_dir().join(format!("capsule_{name}_{}_{number}", std::process::id()));
        let mut edited = EditedScript::open(library(&disc).expect("the content"), &folder);
        test(&mut edited);
        if folder.exists() {
            fs::remove_dir_all(&folder).expect("a folder that can be removed");
        }
    }
}

#[test]
fn the_scripts_have_a_mod_in_every_language() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let texts = ContentLibrary::shipped_texts(&root.join("content")).expect("the texts");
    let interface = key(DefinitionKind::Text, "interface");
    let names = &texts[&interface.id].0["my_changes"].0;
    assert!(!names.is_empty());
    for (language, name) in names {
        let named = EditedMod::named(name, Path::new("mods"), &ModificationSet::default());
        assert!(named.is_ok(), "`{name}` in {language}");
    }
}

#[test]
fn a_screen_is_tried_then_the_game_comes_back() {
    with_editor("tried_script", |edited| {
        let before = edited.game.memory().to_string();
        let own = "\nfn told_by_test() { \"tried\" }\n";
        edited.write_at_end(own);
        assert!(!edited.editor.is_saved());
        edited.press(Modifiers::NONE, Key::F5);
        edited.load();
        edited.run(RUN);
        assert!(edited.game.session_mut().is_trying());
        let kept = edited.game.session_mut().edited();
        assert!(kept.screens.is_empty(), "what is tried is not kept");
        assert!(!edited.editor.leave());
        edited.wait(SETTLED);
        assert!(!edited.game.session_mut().is_trying());
        assert_eq!(edited.game.memory().to_string(), before);
        assert!(!edited.file("screens", "title.rhai").exists());
    });
}

#[test]
fn a_script_that_fails_shows_where() {
    with_editor("failed_script", |edited| {
        // The last function of a name replaces the others, and the game calls this one at once.
        edited.press(CONTROL, Key::A);
        edited.show(vec![Event::Paste(
            "fn start(screen) {\n    let a = 1;\n    a.gone();\n}\n".to_owned(),
        )]);
        edited.wait(SETTLED);
        edited.press(Modifiers::NONE, Key::F5);
        edited.try_out();
        assert!(!edited.game.session_mut().is_trying());
        // The player is where the script fails.
        edited.show(vec![Event::Paste("/* here */".to_owned())]);
        edited.press(CONTROL, Key::S);
        let written = fs::read_to_string(edited.file("screens", "title.rhai")).expect("a script");
        assert_eq!(written.lines().nth(2), Some("    a./* here */gone();"));
    });
}

#[test]
fn a_script_is_saved_in_the_mod_then_given_back() {
    with_editor("saved_script", |edited| {
        let file = edited.file("screens", "title.rhai");
        edited.write_at_end("\n// Mine\n");
        edited.press(CONTROL, Key::S);
        assert!(edited.editor.is_saved());
        let written = fs::read_to_string(&file).expect("a script");
        assert!(written.ends_with("\n// Mine\n"), "{written}");
        let session = edited.game.session_mut();
        assert_eq!(session.edited().screens.len(), 1);

        edited.press(CONTROL, Key::Z);
        assert!(!edited.editor.is_saved());
        edited.press(CONTROL, Key::S);
        assert!(!file.exists(), "the original does not need any copy");
    });
}

#[test]
fn the_script_of_a_mind_is_saved_in_the_mod() {
    with_editor("mind_script", |edited| {
        edited.editor.open(key(DefinitionKind::Mind, "fighter"));
        edited.wait(SETTLED);
        edited.write_at_end("\n// Mine\n");
        edited.press(CONTROL, Key::S);
        assert!(edited.editor.is_saved());
        let written = fs::read_to_string(edited.file("minds", "fighter.rhai")).expect("a script");
        assert!(written.ends_with("\n// Mine\n"), "{written}");
    });
}

#[test]
fn what_is_not_saved_is_asked_before_the_editor_closes() {
    with_editor("asked_script", |edited| {
        assert!(edited.editor.leave() && edited.editor.close());
        edited.write_at_end("// Mine");
        assert!(!edited.editor.close());
        edited.wait(SETTLED);
        // The first answer writes the script.
        edited.press(Modifiers::NONE, Key::Enter);
        assert!(edited.is_left);
        assert!(edited.file("screens", "title.rhai").exists());
    });
}

#[test]
fn letters_are_written_with_their_brackets_and_suggestions() {
    with_editor("written_script", |edited| {
        edited.press(CONTROL, Key::A);
        edited.write("fn halve(a) {");
        edited.press(Modifiers::NONE, Key::Enter);
        edited.write("hal");
        edited.press(Modifiers::NONE, Key::Tab);
        edited.write("a");
        edited.press(CONTROL, Key::S);
        let written = fs::read_to_string(edited.file("screens", "title.rhai")).expect("a script");
        assert_eq!(written, "fn halve(a) {\n    halve(a)\n}");
    });
}

#[test]
fn a_shared_script_that_fails_shows_where() {
    with_editor("failed_shared_script", |edited| {
        let script = key(DefinitionKind::Script, "option_volumes");
        let text = &edited.game.session_mut().library().scripts[&script.id].script;
        // The screen calls it at its beginning.
        let start = text.find("fn follow_options").expect("a function");
        let body = start + text[start..].find('\n').expect("its body") + 1;
        let (before, after) = text.split_at(body);
        let wrong = format!("{before}    gone();\n{after}");
        let line = before.lines().count();

        edited.editor.open(script);
        edited.wait(SETTLED);
        edited.press(CONTROL, Key::A);
        edited.show(vec![Event::Paste(wrong)]);
        edited.wait(SETTLED);
        edited.press(Modifiers::NONE, Key::F5);
        edited.try_out();
        assert!(!edited.game.session_mut().is_trying());
        edited.show(vec![Event::Paste("/* here */".to_owned())]);
        edited.press(CONTROL, Key::S);
        let written = fs::read_to_string(edited.file("scripts", "option_volumes.rhai")).expect("a script");
        assert_eq!(written.lines().nth(line), Some("    /* here */gone();"));
    });
}

#[test]
fn a_new_shared_script_is_used_by_its_screen() {
    with_editor("new_script", |edited| {
        edited.click(NEW_SCRIPT);
        edited.write("My steps");
        edited.press(Modifiers::NONE, Key::Enter);
        edited.press(CONTROL | Modifiers::SHIFT, Key::S);
        assert!(edited.editor.is_saved());
        let script = fs::read_to_string(edited.file("scripts", "my_steps.rhai")).expect("a script");
        assert_eq!(script, "fn my_steps() {\n    \n}\n");
        let definition = edited.file("screens", "title.toml");
        let written = fs::read_to_string(&definition).expect("a definition");
        let written: toml::Table = written.parse().expect("a valid definition");
        assert_eq!(written["uses"]["add"], toml::Value::from(vec!["my_steps"]));
        let session = edited.game.session_mut();
        let screen = key(DefinitionKind::Screen, SCREEN);
        let known = session.library().screens[&screen.id].uses.clone();
        let uses = session.edited().screens[&screen.id].uses.clone();
        let own = "my_steps".parse().expect("a name");
        assert_eq!(uses, Some([known, vec![own]].concat()));

        // The screen that is tried has the function.
        edited.editor.open(screen);
        edited.wait(SETTLED);
        edited.press(CONTROL, Key::A);
        edited.show(vec![Event::Paste(
            "fn start(screen) { my_steps(); }\nfn update(screen) {}\n".to_owned(),
        )]);
        edited.wait(SETTLED);
        edited.press(Modifiers::NONE, Key::F5);
        edited.try_out();
        assert!(edited.game.session_mut().is_trying());
    });
}

#[test]
fn what_is_tried_does_not_change_the_saves() {
    with_editor("tried_save", |edited| {
        let number = edited.game.session_mut().save_number();
        edited.press(CONTROL, Key::A);
        let start = "fn start(screen) { screen.choose_save(3); screen.keep(\"tried\", 1); screen.save(); }\n";
        edited.show(vec![Event::Paste(format!("{start}fn update(screen) {{}}\n"))]);

        edited.wait(SETTLED);
        edited.press(Modifiers::NONE, Key::F5);
        edited.try_out();
        let session = edited.game.session_mut();
        assert!(session.is_trying());
        assert!(session.saved.player.chosen().get("tried").is_some());
        assert_ne!(session.saved.player.number(), number);
        assert_eq!(session.save_number(), number);
        assert!(!edited.editor.leave());
        edited.wait(SETTLED);
        let session = edited.game.session_mut();
        assert_eq!(session.save_number(), number);
        assert_eq!(session.saved.player.number(), number);
        assert!(session.saved.player.chosen().get("tried").is_none());
    });
}
