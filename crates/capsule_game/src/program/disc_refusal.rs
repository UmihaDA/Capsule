use capsule_content::import::ImportError;
use capsule_content::library::LibraryError;
use capsule_disc::archive::AfsArchiveError;
use capsule_disc::executable::DolExecutableError;
use capsule_disc::image::DiscImageError;

/// Letters of the identifier of a disc that name the game, before the one of the region.
const GAME_LETTERS: usize = 3;

/// Why the file the player has chosen is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscRefusal {
    /// Name of the text that tells it.
    pub text: &'static str,
    /// What it is about, such as the name of a file.
    pub detail: String,
}

impl DiscRefusal {
    /// Tells whether the disc is what prevents the game from starting, and why.
    pub fn of(error: &LibraryError) -> Option<Self> {
        match error {
            LibraryError::Disc(error) => Some(Self::of_image(error)),
            LibraryError::Archive(error) => Some(Self::of_archive(error)),
            LibraryError::Import(ImportError::Disc(error)) => Some(Self::of_image(error)),
            LibraryError::Import(ImportError::Archive(error)) => Some(Self::of_archive(error)),
            LibraryError::Import(ImportError::UnknownDisc { game_id, known }) => {
                let is_same_game = |known: &String| known.get(..GAME_LETTERS) == game_id.get(..GAME_LETTERS);
                let text = if known.iter().any(is_same_game) {
                    "disc_other_edition"
                } else {
                    "disc_other_game"
                };
                Some(Self {
                    text,
                    detail: game_id.clone(),
                })
            }
            LibraryError::Import(ImportError::Executable(error)) => Some(match error {
                DolExecutableError::Image(error) => Self::of_image(error),
                error => Self::damaged(error),
            }),
            _ => None,
        }
    }

    fn of_archive(error: &AfsArchiveError) -> Self {
        match error {
            AfsArchiveError::Image { source, .. } => Self::of_image(source),
            error => Self::damaged(error),
        }
    }

    fn of_image(error: &DiscImageError) -> Self {
        let (text, detail) = match error {
            DiscImageError::Open { path, .. } => ("disc_unreadable", path.display().to_string()),
            DiscImageError::NotAGameCubeDisc { path } => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                ("disc_foreign", name.to_string_lossy().into_owned())
            }
            DiscImageError::UnsupportedFormat { format } => ("disc_format", (*format).to_owned()),
            DiscImageError::IncompleteFile { name, .. } => ("disc_incomplete", name.clone()),
            DiscImageError::Truncated { .. } => ("disc_incomplete", String::new()),
            error => return Self::damaged(error),
        };
        Self { text, detail }
    }

    fn damaged(error: &impl ToString) -> Self {
        Self {
            text: "disc_damaged",
            detail: error.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn unknown(game_id: &str) -> Option<DiscRefusal> {
        let known = vec!["GG4E08".to_owned(), "GG4J08".to_owned(), "GG4P08".to_owned()];
        DiscRefusal::of(&LibraryError::Import(ImportError::UnknownDisc {
            game_id: game_id.to_owned(),
            known,
        }))
    }

    #[test]
    fn another_edition_is_not_another_game() {
        let text = |game_id| unknown(game_id).map(|refusal| refusal.text);
        assert_eq!(text("GG4X08"), Some("disc_other_edition"));
        assert_eq!(text("GALE01"), Some("disc_other_game"));
    }

    #[test]
    fn a_file_is_named_without_its_folder() {
        let error = LibraryError::Disc(DiscImageError::NotAGameCubeDisc {
            path: PathBuf::from("folder").join("picture.png"),
        });
        let refusal = DiscRefusal::of(&error).expect("a refusal");
        assert_eq!(
            (refusal.text, refusal.detail.as_str()),
            ("disc_foreign", "picture.png")
        );
    }
}
