use std::collections::HashSet;
use std::fs::File;
use std::path::{Path, PathBuf};

use super::{Budget, DiscImage, DiscImageError, DiscLimits, Entry, Source, boot_root, is_archive};

/// Keep one source open until the search confirms that no second disc needs a choice.
pub(super) struct Search<'a> {
    requested: &'a Path,
    budget: Budget,
    choices: Vec<PathBuf>,
    selected: Option<(Source, Vec<Entry>, usize)>,
}

impl<'a> Search<'a> {
    pub(super) fn new(requested: &'a Path, limits: DiscLimits) -> Self {
        Self {
            requested,
            budget: Budget::new(limits),
            choices: Vec::new(),
            selected: None,
        }
    }

    pub(super) fn folder(&mut self, root: &Path) -> Result<DiscImage, DiscImageError> {
        self.visit(Source::Folder(root.to_owned()), Path::new(""), 0)?;
        self.finish()
    }

    pub(super) fn archive(
        &mut self,
        path: &Path,
        file: File,
        marker: Option<&str>,
    ) -> Result<DiscImage, DiscImageError> {
        self.budget.enter_archive(1)?;
        self.visit(Source::archive(file, path, marker)?, path, 1)?;
        self.finish()
    }

    fn visit(&mut self, mut source: Source, prefix: &Path, depth: usize) -> Result<(), DiscImageError> {
        let entries = source.entries(&mut self.budget)?;
        let roots: HashSet<_> = entries
            .iter()
            .filter_map(|entry| boot_root(&entry.path))
            .collect();
        let mut selected = None;
        for (index, entry) in entries.iter().enumerate() {
            if !entry.is_candidate() {
                continue;
            }
            // An archive under a disc's own files/ tree belongs to the game.
            if entry
                .path
                .ancestors()
                .any(|root| roots.contains(root) && entry.disc_name(root).is_some())
            {
                continue;
            }
            let choice = prefix.join(&entry.path);
            if let Source::Folder(root) = &source
                && boot_root(self.requested).is_some()
            {
                if boot_root(&entry.path) != Some(root) {
                    continue;
                }
            } else if !(choice.starts_with(self.requested)
                || is_archive(&choice) && self.requested.starts_with(&choice))
            {
                continue;
            }
            if is_archive(&choice) {
                let nested = depth + 1;
                self.budget.enter_archive(nested)?;
                let file = source.file(entry, &mut self.budget)?;
                self.visit(Source::archive(file, &choice, None)?, &choice, nested)?;
            } else {
                selected = Some(index);
                self.choices.push(choice);
            }
        }
        if self.choices.len() > 1 {
            self.selected = None;
        } else if let Some(index) = selected {
            self.selected = Some((source, entries, index));
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<DiscImage, DiscImageError> {
        if self.choices.len() > 1 {
            self.choices.sort();
            return Err(DiscImageError::MultipleDiscs {
                choices: std::mem::take(&mut self.choices),
            });
        }
        let (mut source, entries, index) =
            self.selected
                .take()
                .ok_or_else(|| DiscImageError::NotAGameCubeDisc {
                    path: self.requested.to_owned(),
                })?;
        let selected = &entries[index];
        if let Some(root) = boot_root(&selected.path) {
            return source.extracted(self.requested, root, selected, &entries, &mut self.budget);
        }
        let image = source.file(selected, &mut self.budget)?;
        DiscImage::read_from(Box::new(image), self.requested)
    }
}
