use std::path::PathBuf;

use capsule_content::definition::form::FileSort;
use capsule_disc::image::DISC_EXTENSIONS;
use rfd::AsyncFileDialog;
use winit::window::Window;

use crate::background::Pending;
use crate::content_editor::ContentQuestion;
use crate::editor::{EditorQuestion, copy_name};
use crate::model_editor::{ModelQuestion, OpenedQuestion};
use crate::program::FileQuestion;

/// Name of the thread that waits for the player.
const DIALOG: &str = "file dialog";

/// Files the player can choose among: their name, and the endings of their names.
type FileKind = (&'static str, &'static [&'static str]);

const DISCS: FileKind = ("GameCube", DISC_EXTENSIONS);
const PICTURES: FileKind = ("PNG, TGA, BMP, JPEG", &["png", "tga", "bmp", "jpg", "jpeg"]);
const COPIES: FileKind = ("PNG", &["png"]);
const MUSICS: FileKind = ("MP3, OGG, FLAC, WAV, ADX", &["mp3", "ogg", "flac", "wav", "adx"]);
const MODELS: FileKind = (
    "GLB, GLTF, FBX, ARC, PZZ",
    &["glb", "gltf", "fbx", "arc", "arz", "pzz"],
);
/// The pictures that the game shows as they are.
const WHOLE_PICTURES: FileKind = ("PNG, JPEG, BMP, WebP", &["png", "jpg", "jpeg", "bmp", "webp"]);
/// The models that a single file holds.
const WHOLE_MODELS: FileKind = ("GLB, FBX, ARC", &["glb", "fbx", "arc", "arz"]);
const MODEL_COPIES: [FileKind; 3] = [("GLB", &["glb"]), ("FBX", &["fbx"]), ("ARC", &["arc"])];

/// Asks for one or more discs, or a single file or folder for an editor.
///
/// # Errors
/// Fails when the system refuses another thread.
pub fn choose_file(
    window: &Window,
    title: &str,
    question: &FileQuestion,
) -> anyhow::Result<Pending<Vec<PathBuf>>> {
    let dialog = |(name, endings): FileKind| {
        let dialog = AsyncFileDialog::new().set_parent(window).set_title(title);
        dialog.add_filter(name, endings)
    };
    let folder = || {
        AsyncFileDialog::new()
            .set_parent(window)
            .set_title(title)
            .pick_folder()
    };
    match question {
        FileQuestion::Disc => {
            let files = dialog(DISCS).pick_files();
            wait(async move { files.await.unwrap_or_default() })
        }
        FileQuestion::Content(ContentQuestion { file, .. }) => wait(match file.sort {
            FileSort::Sound => dialog(MUSICS).pick_file(),
            FileSort::Picture => dialog(WHOLE_PICTURES).pick_file(),
            FileSort::Model => dialog(WHOLE_MODELS).pick_file(),
        }),
        FileQuestion::Editor(EditorQuestion::NewPicture(_) | EditorQuestion::AddPicture) => {
            wait(dialog(PICTURES).pick_file())
        }
        FileQuestion::Editor(EditorQuestion::AddModel) => wait(dialog(MODELS).pick_file()),
        FileQuestion::Editor(EditorQuestion::NewMusic(_)) => wait(dialog(MUSICS).pick_file()),
        FileQuestion::Editor(EditorQuestion::Copy(name)) => {
            wait(dialog(COPIES).set_file_name(copy_name(name)).save_file())
        }
        FileQuestion::Editor(EditorQuestion::NewPictures(_) | EditorQuestion::Copies(_)) => wait(folder()),
        FileQuestion::Model(ModelQuestion::NewModel) => wait(dialog(MODELS).pick_file()),
        FileQuestion::Model(ModelQuestion::Opened(question)) => match question {
            OpenedQuestion::Replacement(_) | OpenedQuestion::Addition { .. } => {
                wait(dialog(PICTURES).pick_file())
            }
            OpenedQuestion::Copy(position) => {
                let name = format!("image_{position}.png");
                wait(dialog(COPIES).set_file_name(name).save_file())
            }
            OpenedQuestion::Surfaces(_) | OpenedQuestion::Movements => wait(dialog(MODELS).pick_file()),
            OpenedQuestion::Export { name } => {
                let mut dialog = AsyncFileDialog::new().set_parent(window).set_title(title);
                for (name, endings) in MODEL_COPIES {
                    dialog = dialog.add_filter(name, endings);
                }
                wait(dialog.set_file_name(format!("{name}.glb")).save_file())
            }
        },
    }
}

/// Waits for the choice in another thread.
fn wait<Files: IntoIterator<Item = rfd::FileHandle>>(
    choice: impl Future<Output = Files> + Send + 'static,
) -> anyhow::Result<Pending<Vec<PathBuf>>> {
    let wait = move || {
        pollster::block_on(choice)
            .into_iter()
            .map(|file| file.path().to_owned())
            .collect()
    };
    Ok(Pending::start(DIALOG, wait)?)
}
