use std::env;
use std::path::PathBuf;

use anyhow::Context as _;
use capsule_content::library::{ContentLibrary, ContentPaths};
use clap::Args;

use crate::editor::{DefinitionFolder, EditorFolders};
use crate::settings::{PlayerSettings, UserFolder};

const CONTENT_FOLDER: &str = "content";
const MODIFICATIONS_FOLDER: &str = "mods";

/// Where the content is.
#[derive(Debug, Clone, Args)]
pub struct ContentOptions {
    /// Disc image, extracted folder, ZIP or 7z archive. Append an inner path to select one disc.
    #[arg(long, global = true, env = "CAPSULE_DISC", value_name = "PATH")]
    pub disc: Option<PathBuf>,
    /// Files shipped with the game.
    #[arg(long, global = true, env = "CAPSULE_CONTENT", value_name = "FOLDER")]
    pub content: Option<PathBuf>,
    /// Mods, next to the content by default, besides those the player makes.
    #[arg(long, global = true, env = "CAPSULE_MODS", value_name = "FOLDER")]
    pub mods: Option<PathBuf>,
    /// Settings of the player.
    #[arg(long, global = true, env = "CAPSULE_USER", value_name = "FOLDER")]
    pub user: Option<PathBuf>,
}

impl ContentOptions {
    /// Files shipped with the game: the given folder, or else the nearest one above the program or the current
    /// folder.
    ///
    /// # Errors
    /// Fails when there is none.
    pub fn content_folder(&self) -> anyhow::Result<PathBuf> {
        if let Some(folder) = &self.content {
            return Ok(folder.clone());
        }
        [env::current_exe(), env::current_dir()]
            .iter()
            .flatten()
            .flat_map(|place| place.ancestors())
            .map(|folder| folder.join(CONTENT_FOLDER))
            .find(|folder| ContentPaths::is_content(folder))
            .context("the `content` folder is missing: put it next to the program")
    }

    /// Everything the game knows, from the given disc or the usual one of the player.
    ///
    /// # Errors
    /// Fails when there is no disc or the content is not valid.
    pub fn library(&self, settings: &PlayerSettings) -> anyhow::Result<ContentLibrary> {
        let disc = self
            .known_disc(settings)
            .context("tell where the image of your disc is, with `--disc`")?;
        Ok(ContentLibrary::load(&self.paths(disc, settings)?)?)
    }

    /// The given disc, or else the usual one of the player.
    pub fn known_disc(&self, settings: &PlayerSettings) -> Option<PathBuf> {
        self.disc.clone().or_else(|| settings.disc.clone())
    }

    /// Where the content is, with the image of a disc and the languages of the player.
    ///
    /// # Errors
    /// Fails when the files shipped with the game are missing, or when the system gives no folder for those of the player.
    pub fn paths(&self, disc: PathBuf, settings: &PlayerSettings) -> anyhow::Result<ContentPaths> {
        Ok(ContentPaths {
            modifications: self.modification_folders()?,
            content: self.content_folder()?,
            disc,
            languages: settings.preferred_languages(),
            choices: settings.content.clone(),
            shared: None,
            carried: Vec::new(),
        })
    }

    /// Folders of the mods: those that come with the game, and those the player makes.
    ///
    /// # Errors
    /// Fails when the files shipped with the game are missing, or when the system gives no folder for those of the player.
    pub fn modification_folders(&self) -> anyhow::Result<Vec<PathBuf>> {
        let shipped = match &self.mods {
            Some(folder) => folder.clone(),
            None => self.content_folder()?.with_file_name(MODIFICATIONS_FOLDER),
        };
        Ok(vec![shipped, self.user_folder()?.modifications()])
    }

    /// Where the editor of the menus writes.
    ///
    /// # Errors
    /// Fails when the files shipped with the game are missing, or when the system gives no folder for those of the player.
    pub fn editor_folders(&self) -> anyhow::Result<EditorFolders> {
        Ok(EditorFolders {
            game: DefinitionFolder(ContentPaths::definitions_of(&self.content_folder()?)),
            mods: self.user_folder()?.modifications(),
        })
    }

    /// Settings of the player.
    ///
    /// # Errors
    /// Fails when the system gives no folder for them.
    pub fn user_folder(&self) -> anyhow::Result<UserFolder> {
        Ok(UserFolder::new(self.user.clone())?)
    }
}
