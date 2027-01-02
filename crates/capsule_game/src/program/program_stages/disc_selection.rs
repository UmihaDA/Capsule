use std::io;
use std::path::PathBuf;

use capsule_content::library::LibraryError;
use capsule_content::modification::ContentChoices;
use capsule_disc::image::DiscImageError;
use egui::Ui;

use super::{FileQuestion, Program, ProgramRequest};
use crate::background::Pending;
use crate::interface::InterfaceTexts;
use crate::launcher::{DiscAction, DiscList, DiscRow, Launcher};
use crate::program::LoadingPurpose;
use crate::program::disc_catalog::{DiscEntry, scan};
use crate::program::disc_check::supported;

/// The order of editions does not depend on file names or the order of selection.
const REGIONS: [(&str, &str); 3] = [
    ("GG4E08", "disc_america"),
    ("GG4P08", "disc_europe"),
    ("GG4J08", "disc_japan"),
];

/// A collection is kept in memory while the player switches between editions.
#[derive(Debug)]
pub(super) struct DiscSelection {
    sources: Vec<PathBuf>,
    pending: Option<Pending<Vec<DiscEntry>>>,
    editions: Vec<DiscRow>,
    copies: Vec<DiscRow>,
    page: DiscList,
    content: ContentChoices,
    pub(super) visible: bool,
}

impl DiscSelection {
    fn new(sources: Vec<PathBuf>, paths: Vec<PathBuf>, content: ContentChoices) -> io::Result<Self> {
        Ok(Self {
            sources,
            pending: Some(Pending::start("disc inventory", move || scan(paths))?),
            editions: Vec::new(),
            copies: Vec::new(),
            page: DiscList::default(),
            content,
            visible: true,
        })
    }

    pub(super) fn of(
        error: &anyhow::Error,
        path: PathBuf,
        content: &ContentChoices,
    ) -> Option<io::Result<Self>> {
        let LibraryError::Disc(DiscImageError::MultipleDiscs { choices }) = error.downcast_ref()? else {
            return None;
        };
        Some(Self::new(vec![path], choices.clone(), content.clone()))
    }

    pub(super) const fn scanning(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn poll(&mut self, texts: &InterfaceTexts) -> anyhow::Result<()> {
        if let Some(result) = self.pending.as_ref().and_then(Pending::poll) {
            self.pending = None;
            let entries = result?;
            self.editions = editions(&entries, texts);
            self.copies = entries.into_iter().map(|entry| copy(entry, texts)).collect();
        }
        Ok(())
    }

    fn show(&mut self, launcher: &Launcher, ui: &Ui, texts: &InterfaceTexts) -> Option<DiscAction> {
        let scanning = self.scanning();
        self.page.show(
            launcher.disc_page(ui),
            ui,
            texts,
            &self.editions,
            &self.copies,
            scanning,
        )
    }
}

/// The inventory already puts verified copies first within each edition.
fn editions(entries: &[DiscEntry], texts: &InterfaceTexts) -> Vec<DiscRow> {
    REGIONS
        .into_iter()
        .filter_map(|(id, region)| {
            let best = entries.iter().find(|entry| entry.id == id)?;
            Some(DiscRow {
                path: best.path.clone(),
                title: texts.interface(region).to_owned(),
                detail: String::new(),
                note: String::new(),
                selectable: true,
            })
        })
        .collect()
}

fn copy(entry: DiscEntry, texts: &InterfaceTexts) -> DiscRow {
    let selectable = supported(&entry.id);
    let status = if entry.id.is_empty() {
        "disc_unreadable_label"
    } else if !selectable {
        "disc_unsupported"
    } else if entry.verified {
        "disc_verified"
    } else if entry.checksum.is_none() {
        "disc_unchecked"
    } else {
        "disc_unknown"
    };
    let mut fields = Vec::new();
    if !entry.id.is_empty() {
        if !entry.title.is_empty() {
            fields.push(entry.title);
        }
        if let Some((_, region)) = REGIONS.iter().find(|(id, _)| *id == entry.id) {
            fields.push(texts.interface(region).to_owned());
        }
        fields.push(entry.id);
        fields.push(format!("{} {}", texts.interface("disc_revision"), entry.revision));
        fields.push(format!("{} {}", texts.interface("disc_number"), entry.number));
    }
    fields.push(texts.interface(status).to_owned());
    DiscRow {
        title: entry
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        path: entry.path,
        detail: fields.join("   /   "),
        note: entry.format,
        selectable,
    }
}

impl Program {
    fn sources(&self) -> Vec<PathBuf> {
        if let Some(selection) = &self.discs {
            return selection.sources.clone();
        }
        let settings = &self.setup.settings;
        if settings.disc_sources.is_empty() {
            return settings.disc.iter().cloned().collect();
        }
        settings.disc_sources.clone()
    }

    /// The file dialog and a drop of several files both add to the same collection.
    pub fn add_discs(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let mut sources = self.sources();
        let reading = self.loading.as_ref().and_then(|load| match &load.purpose {
            LoadingPurpose::Disc { disc, .. } => Some(disc.clone()),
            _ => None,
        });
        for path in reading.into_iter().chain(paths) {
            if !sources.contains(&path) {
                sources.push(path);
            }
        }
        if sources.len() == 1 && self.discs.is_none() {
            self.load(sources.remove(0));
        } else {
            self.browse(sources);
        }
    }

    fn browse(&mut self, sources: Vec<PathBuf>) {
        let content = self.wanted_content().clone();
        match DiscSelection::new(sources.clone(), sources, content) {
            Ok(selection) => {
                self.loading = None;
                self.waiting_disc = None;
                self.setup.disc.clone_from(&self.setup.settings.disc);
                self.discs = Some(selection);
            }
            Err(error) => self.refuse(&error.into()),
        }
    }

    pub(super) fn choose_disc(&mut self) -> Option<ProgramRequest> {
        let content = self.wanted_content().clone();
        if let Some(selection) = &mut self.discs {
            selection.page = DiscList::default();
            selection.content = content;
            selection.visible = true;
        } else {
            let sources = self.sources();
            if sources.is_empty() {
                return Some(ProgramRequest::ChooseFile(FileQuestion::Disc));
            }
            self.browse(sources);
        }
        None
    }

    pub(super) fn show_discs(&mut self, ui: &Ui) -> Option<ProgramRequest> {
        let selection = self.discs.as_mut()?;
        match selection.show(&self.launcher, ui, &self.setup.texts)? {
            DiscAction::Add => return Some(ProgramRequest::ChooseFile(FileQuestion::Disc)),
            DiscAction::Back => self.discs = None,
            DiscAction::Choose(disc) => {
                let content = selection.content.clone();
                selection.visible = false;
                // Always check the chosen file again. It may have changed since the inventory.
                self.load_with(disc, content, true);
            }
        }
        None
    }

    pub(super) fn remember_sources(&mut self) {
        if let Some(selection) = &self.discs {
            self.setup.settings.disc_sources.clone_from(&selection.sources);
        } else if self.setup.settings.disc != self.setup.disc {
            self.setup.settings.disc_sources.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successive_drops_join_one_collection_and_cancelling_preserves_the_saved_disc() {
        let Some((mut program, _)) = super::super::tests::program(None, false) else {
            return;
        };
        let saved = PathBuf::from("earlier.iso");
        program.setup.settings.disc = Some(saved.clone());
        program.receive(FileQuestion::Disc, vec!["a.iso".into(), "b.zip".into()]);
        program.receive(FileQuestion::Disc, Vec::new());
        program.add_discs(vec!["b.zip".into(), "other.7z".into()]);
        assert_eq!(
            program.sources(),
            [saved.clone(), "a.iso".into(), "b.zip".into(), "other.7z".into()]
        );
        program.advance(
            std::time::Instant::now(),
            &crate::input::ControlPorts::default(),
            true,
        );
        assert_eq!(program.sources(), [saved]);
        assert!(program.setup.settings.disc_sources.is_empty());
    }

    #[test]
    fn seven_images_offer_three_editions_and_keep_the_original_names_in_advanced_mode() {
        let texts = InterfaceTexts::new(Default::default(), Vec::new());
        let image = |region: &str, name: &str, verified| DiscEntry {
            path: PathBuf::from(name),
            id: region.to_owned(),
            title: "Internal title".to_owned(),
            number: 1,
            revision: 3,
            verified,
            ..DiscEntry::default()
        };
        let images = [
            image("GG4E08", "US/Disc.iso", true),
            image("GG4E08", "USA.zip/game.rvz", true),
            image("GG4E08", "USA.nkit.iso", false),
            image("GG4P08", "Europe.zip/game.rvz", true),
            image("GG4P08", "Europe.nkit.iso", false),
            image("GG4J08", "JP/Disc.iso", true),
            image("GG4J08", "Japan.nkit.iso", false),
        ];
        let rows = editions(&images, &texts);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].path, images[0].path);
        assert_eq!(rows[1].path, images[3].path);
        assert_eq!(rows[2].path, images[5].path);
        let rows = images.map(|image| copy(image, &texts));
        assert_eq!(rows[0].title, "Disc.iso");
        assert_eq!(rows[0].title, rows[5].title);
        assert_ne!(rows[0].path, rows[5].path);
        for text in [
            "Internal title",
            "GG4E08",
            "disc_revision 3",
            "disc_number 1",
            "disc_verified",
        ] {
            assert!(rows[0].detail.contains(text));
        }
    }

    #[test]
    fn unsupported_images_only_appear_in_advanced_mode() {
        let texts = InterfaceTexts::new(Default::default(), Vec::new());
        let images = [
            DiscEntry {
                id: "OTHER1".to_owned(),
                ..DiscEntry::default()
            },
            DiscEntry::default(),
        ];
        assert!(editions(&images, &texts).is_empty());
        assert!(images.into_iter().all(|image| !copy(image, &texts).selectable));
    }
}
