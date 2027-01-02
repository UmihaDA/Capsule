//! Disc selection in folders and nested archives.

mod budget;
mod disc_limits;
mod entry;
mod search;
mod seven_zip;
#[cfg(test)]
mod tests;

use std::fs::File;
use std::io::{ErrorKind, Read, Seek};
use std::path::{Path, PathBuf};

use walkdir::WalkDir;
use zip::ZipArchive;

use super::{DiscImage, DiscImageError};
use budget::Budget;
pub use disc_limits::DiscLimits;
pub use entry::DISC_EXTENSIONS;
use entry::{EXECUTABLE, Entry, FILES, SEVEN_ZIP, ZIP, boot_root, is_archive, visible};
use search::Search;
use seven_zip::SevenZip;
pub use seven_zip::SevenZipError;

const ZIP_MARKER: &[u8] = b"PK\x03\x04";
const SEVEN_ZIP_MARKER: &[u8] = b"7z\xbc\xaf";

fn open_file(path: &Path) -> Result<File, DiscImageError> {
    File::open(path).map_err(|source| DiscImageError::Open {
        path: path.to_owned(),
        source,
    })
}

fn archive_marker(file: &mut File) -> Result<Option<&'static str>, DiscImageError> {
    let mut marker = [0; ZIP_MARKER.len()];
    match file.read_exact(&mut marker) {
        Ok(()) if marker == ZIP_MARKER => Ok(Some(ZIP)),
        Ok(()) if marker == SEVEN_ZIP_MARKER => Ok(Some(SEVEN_ZIP)),
        Ok(()) => Ok(None),
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => Ok(None),
        Err(source) => Err(DiscImageError::Read {
            offset: 0,
            size: marker.len() as u64,
            source,
        }),
    }
}

enum Source {
    Folder(PathBuf),
    Zip(ZipArchive<File>),
    SevenZip(Box<SevenZip>),
}

impl Source {
    fn archive(mut file: File, path: &Path, marker: Option<&str>) -> Result<Self, DiscImageError> {
        file.rewind().map_err(|source| DiscImageError::Read {
            offset: 0,
            size: 0,
            source,
        })?;
        let extension = marker.or_else(|| path.extension()?.to_str());
        if extension.is_some_and(|name| name.eq_ignore_ascii_case(SEVEN_ZIP)) {
            Ok(Self::SevenZip(Box::new(SevenZip::new(file)?)))
        } else {
            Ok(Self::Zip(ZipArchive::new(file)?))
        }
    }

    fn entries(&self, budget: &mut Budget) -> Result<Vec<Entry>, DiscImageError> {
        let mut entries = Vec::new();
        match self {
            Self::Folder(root) => {
                for (index, item) in WalkDir::new(root).min_depth(1).into_iter().enumerate() {
                    budget.scan(1)?;
                    let item = item.map_err(|error| DiscImageError::Scan(Box::new(error)))?;
                    if item.file_type().is_file() && item.path().strip_prefix(root).is_ok_and(visible) {
                        entries.push(Entry {
                            path: item.into_path(),
                            index,
                        });
                    }
                }
            }
            Self::SevenZip(archive) => return archive.entries(budget),
            Self::Zip(archive) => {
                let directory = archive.metadata();
                budget.scan(directory.len())?;
                if directory.has_duplicate_names() {
                    return Err(DiscImageError::DuplicateZipNames);
                }
                for index in 0..directory.len() {
                    let item = directory.entry(index)?;
                    if item.is_file()
                        && let Some(path) = item.enclosed_name()
                        && visible(&path)
                    {
                        entries.push(Entry { path, index });
                    }
                }
            }
        }
        Ok(entries)
    }

    fn file(&mut self, entry: &Entry, budget: &mut Budget) -> Result<File, DiscImageError> {
        match self {
            Self::Folder(_) => open_file(&entry.path),
            Self::SevenZip(archive) => archive.file(entry, budget),
            Self::Zip(archive) => {
                let member = archive.by_index(entry.index)?;
                budget.unpack(&entry.path, member.size(), member)
            }
        }
    }

    fn extracted(
        &mut self,
        path: &Path,
        root: &Path,
        boot: &Entry,
        entries: &[Entry],
        budget: &mut Budget,
    ) -> Result<DiscImage, DiscImageError> {
        let executable = entries
            .iter()
            .find(|entry| entry.is_executable(&boot.path))
            .ok_or_else(|| DiscImageError::MissingFile {
                name: EXECUTABLE.to_owned(),
            })?;
        let mut files = entries
            .iter()
            .filter_map(|entry| entry.disc_name(root).map(|name| (name, entry)))
            .peekable();
        if files.peek().is_none() {
            return Err(DiscImageError::MissingFile {
                name: FILES.to_owned(),
            });
        }
        if let Self::SevenZip(archive) = self {
            archive.prepare(boot, root, entries, budget)?;
        }
        let boot = self.file(boot, budget)?;
        let executable = self.file(executable, budget)?;
        let contents = files.map(|(name, entry)| {
            self.file(entry, budget)
                .map(|file| (name.to_string_lossy().into_owned(), file))
        });
        DiscImage::extracted(path, boot, executable, contents)
    }
}

pub(super) fn open(path: &Path, limits: DiscLimits) -> Result<DiscImage, DiscImageError> {
    let mut search = Search::new(path, limits);
    if path.is_dir() {
        return search.folder(path);
    }
    // A selected archive member extends the physical file path with its nested names.
    let physical = path.ancestors().find(|part| part.is_file()).unwrap_or(path);
    if physical == path
        && let Some(root) = boot_root(path)
    {
        return search.folder(&root.join("."));
    }
    let mut file = open_file(physical)?;
    let marker = archive_marker(&mut file)?;
    if marker.is_some() || is_archive(physical) {
        return search.archive(physical, file, marker);
    }
    if physical != path {
        return Err(DiscImageError::NotAGameCubeDisc {
            path: path.to_owned(),
        });
    }
    DiscImage::read_from(Box::new(file), path)
}
