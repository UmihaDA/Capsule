use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};

use sevenz_rust2::{Archive, BlockDecoder, Password};
use thiserror::Error;

use super::{Budget, DiscImageError, Entry, visible};

/// Bound the header and decoder dictionaries separately from the streamed disc data.
const MEMORY_LIMIT_KIB: usize = 256 * 1024;
const DECODER_THREADS: u32 = 1;

/// Why an entry of a 7z archive cannot be used as a disc.
#[derive(Debug, Error)]
pub enum SevenZipError {
    /// The archive could not be decoded.
    #[error(transparent)]
    Decode(Box<sevenz_rust2::Error>),
    /// The member path would not identify one file.
    #[error("duplicate file name in the 7z archive: {}", .0.display())]
    Duplicate(PathBuf),
}

impl From<sevenz_rust2::Error> for SevenZipError {
    fn from(error: sevenz_rust2::Error) -> Self {
        Self::Decode(Box::new(error))
    }
}

pub(super) struct SevenZip {
    archive: Archive,
    source: BufReader<File>,
    prepared: BTreeMap<usize, File>,
}

impl SevenZip {
    pub(super) fn new(file: File) -> Result<Self, DiscImageError> {
        let mut source = BufReader::new(file);
        let archive = Archive::read_with_memory_limit(&mut source, &Password::empty(), MEMORY_LIMIT_KIB)
            .map_err(SevenZipError::from)?;
        Ok(Self {
            archive,
            source,
            prepared: BTreeMap::new(),
        })
    }

    pub(super) fn entries(&self, budget: &mut Budget) -> Result<Vec<Entry>, DiscImageError> {
        budget.scan(self.archive.files.len())?;
        let mut entries = Vec::new();
        let mut paths = HashSet::new();
        for (index, member) in self.archive.files.iter().enumerate() {
            if member.is_directory || member.is_anti_item {
                continue;
            }
            let path = PathBuf::from(member.name.replace('\\', "/"));
            if visible(&path) {
                if !paths.insert(path.clone()) {
                    return Err(SevenZipError::Duplicate(path).into());
                }
                entries.push(Entry { path, index });
            }
        }
        Ok(entries)
    }

    /// Decode each solid block of the selected extracted disc just once.
    pub(super) fn prepare(
        &mut self,
        boot: &Entry,
        root: &Path,
        entries: &[Entry],
        budget: &mut Budget,
    ) -> Result<(), DiscImageError> {
        if !self.archive.is_solid {
            return Ok(());
        }
        let mut blocks: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for entry in entries {
            if (entry.index == boot.index
                || entry.is_executable(&boot.path)
                || entry.disc_name(root).is_some())
                && let Some(block) = self.archive.stream_map.file_block_index[entry.index]
            {
                blocks.entry(block).or_default().push(entry);
            }
        }
        for (block, entries) in blocks {
            self.decode(block, &entries, budget)?;
        }
        Ok(())
    }

    pub(super) fn file(&mut self, entry: &Entry, budget: &mut Budget) -> Result<File, DiscImageError> {
        if let Some(file) = self.prepared.remove(&entry.index) {
            return Ok(file);
        }
        let Some(block) = self.archive.stream_map.file_block_index[entry.index] else {
            return budget.unpack(&entry.path, self.archive.files[entry.index].size, io::empty());
        };
        self.decode(block, &[entry], budget)?;
        self.prepared
            .remove(&entry.index)
            .ok_or_else(|| DiscImageError::MissingFile {
                name: entry.path.display().to_string(),
            })
    }

    fn decode(
        &mut self,
        block: usize,
        entries: &[&Entry],
        budget: &mut Budget,
    ) -> Result<(), DiscImageError> {
        let mut index = self.archive.stream_map.block_first_file_index[block];
        let mut pending = entries.iter().peekable();
        let mut result = Ok(());
        BlockDecoder::new_with_memory_limit(
            DECODER_THREADS,
            MEMORY_LIMIT_KIB,
            block,
            &self.archive,
            &Password::empty(),
            &mut self.source,
        )
        .for_each_entries(&mut |member, reader| {
            result = if let Some(entry) = pending.next_if(|entry| entry.index == index) {
                budget.unpack(&entry.path, member.size, reader).map(|file| {
                    self.prepared.insert(index, file);
                })
            } else {
                // The decoder consumes skipped data to reach the next member of a solid block.
                budget.account(member.size)
            };
            index += 1;
            Ok(result.is_ok() && pending.peek().is_some())
        })
        .map_err(SevenZipError::from)?;
        result
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Cursor;

    use sevenz_rust2::{ArchiveEntry, ArchiveWriter, SourceReader};

    use super::*;
    use crate::image::fixtures::{archive, disc};
    use crate::image::{DiscImage, DiscLimits};

    fn solid(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ArchiveWriter::new(Cursor::new(Vec::new())).expect("a 7z writer");
        let entries = members
            .iter()
            .map(|(name, _)| ArchiveEntry::new_file(name))
            .collect();
        let streams = members.iter().map(|&(_, data)| SourceReader::new(data)).collect();
        writer
            .push_archive_entries(entries, streams)
            .expect("a solid block");
        writer.finish().expect("a 7z archive").into_inner()
    }

    fn read_disc(name: &str, data: &[u8], limits: DiscLimits) -> Result<DiscImage, DiscImageError> {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join(name);
        fs::write(&path, data).expect("an archive");
        DiscImage::open_with_limits(&path, limits)
    }

    #[test]
    fn a_zip_and_a_solid_archive_can_enclose_each_other() {
        let image = disc();
        let inner = archive(&[("images/game.GCM", &image)]);
        let middle = solid(&[("../outside.iso", &image), ("folder/inside.zip", &inner)]);
        let outer = archive(&[("backup.7Z", &middle)]);
        let opened = read_disc("collection.zip", &outer, DiscLimits::default()).expect("one disc");
        assert_eq!(opened.game_id(), "GAME01");
        let file = opened.file("a.bin").expect("an image member");
        assert_eq!(opened.read(file.offset, file.size).expect("the file"), b"file");
    }

    #[test]
    fn a_choice_in_a_nested_zip_reopens_the_requested_disc() {
        let mut other = disc();
        other[..b"GAME02".len()].copy_from_slice(b"GAME02");
        let nested = archive(&[("game.iso", &other)]);
        let data = solid(&[("game.iso", &disc()), ("another.zip", &nested)]);
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("collection.7z");
        fs::write(&path, data).expect("an archive");
        let Err(DiscImageError::MultipleDiscs { choices }) = DiscImage::open(&path) else {
            panic!("expected both disc paths");
        };
        assert_eq!(
            choices,
            [path.join("another.zip/game.iso"), path.join("game.iso")]
        );
        let chosen = DiscImage::open(&choices[0]).expect("the requested disc");
        assert_eq!(chosen.game_id(), "GAME02");
    }

    #[test]
    fn an_extracted_disc_in_one_solid_block_needs_only_one_pass() {
        let image = disc();
        let members: &[(&str, &[u8])] = &[
            ("game/files/data/a.bin", b"asset"),
            ("game/sys/main.dol", b"program"),
            ("game/sys/boot.bin", &image),
        ];
        let limits = DiscLimits {
            max_unpacked_bytes: members.iter().map(|(_, data)| data.len() as u64).sum(),
            ..DiscLimits::default()
        };
        let opened = read_disc("game.7z", &solid(members), limits).expect("one pass");
        assert_eq!(opened.game_id(), "GAME01");
        let file = opened.file("a.bin").expect("an extracted file");
        assert_eq!(opened.read(file.offset, file.size).expect("the file"), b"asset");
    }

    #[test]
    fn reaching_a_disc_in_a_solid_block_charges_the_skipped_data() {
        let image = disc();
        let bytes = solid(&[("notes.txt", b"before"), ("game.iso", &image)]);
        let limits = DiscLimits {
            max_unpacked_bytes: image.len() as u64,
            ..DiscLimits::default()
        };
        let result = read_disc("game.7z", &bytes, limits);
        assert!(matches!(result, Err(DiscImageError::TooLarge { .. })));
    }

    #[test]
    fn duplicate_member_names_do_not_silently_select_a_disc() {
        let bytes = solid(&[("game.iso", &disc()), ("game.iso", &disc())]);
        let result = read_disc("game.7z", &bytes, DiscLimits::default());
        assert!(matches!(
            result,
            Err(DiscImageError::SevenZip(SevenZipError::Duplicate(_)))
        ));
    }
}
