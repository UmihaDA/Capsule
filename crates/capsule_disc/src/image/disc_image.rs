use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use sha1::{Digest as _, Sha1};

use super::disc_reader::DiscReader;
use super::format::{ImageReader, Storage, length, read_at};
use super::{DiscFile, DiscImageError, DiscLimits, source};
use crate::bytes::ByteView;

pub(super) const HEADER_SIZE: usize = 0x440;
pub(super) const GAME_ID_LENGTH: usize = 6;
pub(super) const MAGIC_OFFSET: usize = 0x1c;
pub(super) const MAGIC: u32 = 0xc233_9f3d;
const EXECUTABLE_OFFSET_FIELD: usize = 0x420;
pub(super) const FILE_TABLE_OFFSET_FIELD: usize = 0x424;
pub(super) const FILE_TABLE_SIZE_FIELD: usize = 0x428;

const FILE_ENTRY_SIZE: usize = 12;
const FILE_ENTRY_NAME_MASK: u32 = 0x00ff_ffff;
pub(super) const FILE_ENTRY_KIND_SHIFT: u32 = 24;
const FILE_ENTRY_OFFSET_FIELD: usize = 4;
const FILE_ENTRY_SIZE_FIELD: usize = 8;
const CHECKSUM_CHUNK_BYTES: u64 = 1024 * 1024;
const HEX_DIGITS_PER_BYTE: usize = 2;

/// The player's own disc image, opened for reading only.
#[derive(Debug)]
pub struct DiscImage {
    path: PathBuf,
    content: Mutex<DiscReader>,
    game_id: String,
    executable_offset: u64,
    files: Vec<DiscFile>,
}

impl DiscImage {
    /// Opens an image, nested ZIP or 7z archives, an extracted disc folder or its `sys/boot.bin`.
    /// Paths returned in [DiscImageError::MultipleDiscs] select one archived disc directly.
    ///
    /// # Errors
    /// Fails if the source cannot be read as a single GameCube disc within the default limits.
    pub fn open(path: &Path) -> Result<Self, DiscImageError> {
        Self::open_with_limits(path, DiscLimits::default())
    }

    /// Opens a disc with custom limits for directory scans and archive decompression.
    ///
    /// # Errors
    /// Fails if the source cannot be read as a single GameCube disc within the given limits.
    pub fn open_with_limits(path: &Path, limits: DiscLimits) -> Result<Self, DiscImageError> {
        source::open(path, limits)
    }

    pub(super) fn read_from(storage: Box<dyn Storage>, path: &Path) -> Result<Self, DiscImageError> {
        let foreign = || DiscImageError::NotAGameCubeDisc {
            path: path.to_owned(),
        };
        // A file too short to have a header is another kind of file.
        let or_foreign = |error| match error {
            DiscImageError::Read { .. } => foreign(),
            error => error,
        };
        let mut content = ImageReader::open(storage).map_err(or_foreign)?;
        let header_bytes = content.read(0, HEADER_SIZE as u64).map_err(or_foreign)?;
        let header = ByteView::new(&header_bytes);
        let game_id = read_game_id(header, path)?;
        let table_offset = u64::from(header.u32(FILE_TABLE_OFFSET_FIELD)?);
        let table_size = u64::from(header.u32(FILE_TABLE_SIZE_FIELD)?);
        let table = content.read(table_offset, table_size)?;
        let files = read_file_table(ByteView::new(&table))?;
        if let Some(size) = content.size()? {
            check_files(&files, size)?;
        }
        Ok(Self {
            path: path.to_owned(),
            files,
            content: Mutex::new(DiscReader::Image(content)),
            game_id,
            executable_offset: u64::from(header.u32(EXECUTABLE_OFFSET_FIELD)?),
        })
    }

    pub(super) fn extracted(
        path: &Path,
        mut boot: File,
        mut executable: File,
        contents: impl Iterator<Item = Result<(String, File), DiscImageError>>,
    ) -> Result<Self, DiscImageError> {
        let header = read_at(&mut boot, 0, HEADER_SIZE as u64)?;
        let game_id = read_game_id(ByteView::new(&header), path)?;
        // The extracted files have no on-disc padding and may have changed size.
        let executable_offset = length(&mut boot)?;
        let mut offset = executable_offset
            .checked_add(length(&mut executable)?)
            .ok_or(DiscImageError::DiscSizeOverflow)?;
        let mut parts = BTreeMap::from([(0, boot), (executable_offset, executable)]);
        let mut files = Vec::new();
        for file in contents {
            let (name, mut file) = file?;
            let size = length(&mut file)?;
            parts.insert(offset, file);
            files.push(DiscFile { name, offset, size });
            offset = offset.checked_add(size).ok_or(DiscImageError::DiscSizeOverflow)?;
        }
        Ok(Self {
            path: path.to_owned(),
            content: Mutex::new(DiscReader::Extracted(parts)),
            game_id,
            executable_offset,
            files,
        })
    }

    /// Path the image was opened from.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Six-character identifier of the game and its region.
    #[must_use]
    pub fn game_id(&self) -> &str {
        &self.game_id
    }

    /// Uppercase SHA-1 of the complete logical disc, including padding.
    /// Extracted folders and images with no known end have no checksum.
    ///
    /// # Errors
    /// Fails if any part of the image cannot be read or decompressed.
    pub fn checksum(&self) -> Result<Option<String>, DiscImageError> {
        let mut content = self.content.lock().unwrap_or_else(PoisonError::into_inner);
        let DiscReader::Image(image) = &mut *content else {
            return Ok(None);
        };
        let Some(size) = image.size()? else {
            return Ok(None);
        };
        let mut hash = Sha1::new();
        let mut offset = 0;
        while offset < size {
            let count = CHECKSUM_CHUNK_BYTES.min(size - offset);
            hash.update(image.read(offset, count)?);
            offset += count;
        }
        let digest = hash.finalize();
        let mut text = String::with_capacity(digest.len() * HEX_DIGITS_PER_BYTE);
        for byte in digest {
            write!(text, "{byte:02X}").expect("writing to a string");
        }
        Ok(Some(text))
    }

    /// Position of the executable in the image.
    #[must_use]
    pub const fn executable_offset(&self) -> u64 {
        self.executable_offset
    }

    /// Every file on the disc.
    #[must_use]
    pub fn files(&self) -> &[DiscFile] {
        &self.files
    }

    /// Finds a file by name.
    ///
    /// # Errors
    /// Fails when the disc has no such file.
    pub fn file(&self, name: &str) -> Result<&DiscFile, DiscImageError> {
        self.files
            .iter()
            .find(|file| file.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| DiscImageError::MissingFile {
                name: name.to_owned(),
            })
    }

    /// Reads `size` bytes starting at `offset`.
    ///
    /// # Errors
    /// Fails when the image cannot provide them.
    pub fn read(&self, offset: u64, size: u64) -> Result<Vec<u8>, DiscImageError> {
        let mut content = self.content.lock().unwrap_or_else(PoisonError::into_inner);
        content.read(offset, size)
    }
}

fn read_game_id(header: ByteView<'_>, path: &Path) -> Result<String, DiscImageError> {
    if header.u32(MAGIC_OFFSET)? != MAGIC {
        return Err(DiscImageError::NotAGameCubeDisc {
            path: path.to_owned(),
        });
    }
    Ok(String::from_utf8_lossy(header.slice(0, GAME_ID_LENGTH)?).into_owned())
}

/// Checks that an image of `size` bytes has every file whole.
fn check_files(files: &[DiscFile], size: u64) -> Result<(), DiscImageError> {
    let cut = files
        .iter()
        .find(|file| file.offset.saturating_add(file.size) > size);
    cut.map_or(Ok(()), |file| {
        Err(DiscImageError::IncompleteFile {
            name: file.name.clone(),
            size,
        })
    })
}

/// Folders only group entries, so walking the flat table and skipping them yields every file.
fn read_file_table(table: ByteView) -> Result<Vec<DiscFile>, DiscImageError> {
    let entry_count = table.size(FILE_ENTRY_SIZE_FIELD)?;
    let names_offset = entry_count.saturating_mul(FILE_ENTRY_SIZE);
    let mut files = Vec::new();
    for index in 1..entry_count {
        let entry = index * FILE_ENTRY_SIZE;
        let kind_and_name = table.u32(entry)?;
        if kind_and_name >> FILE_ENTRY_KIND_SHIFT != 0 {
            continue;
        }
        let name_offset = names_offset + (kind_and_name & FILE_ENTRY_NAME_MASK) as usize;
        files.push(DiscFile {
            name: String::from_utf8_lossy(table.terminated(name_offset)?).into_owned(),
            offset: u64::from(table.u32(entry + FILE_ENTRY_OFFSET_FIELD)?),
            size: u64::from(table.u32(entry + FILE_ENTRY_SIZE_FIELD)?),
        });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::image::fixtures::{disc, entry};

    #[test]
    fn files_inside_folders_are_listed() {
        let mut table = entry(true, 0, 0, 4);
        table.extend(entry(false, 0, 0x1000, 0x20));
        table.extend(entry(true, 6, 0, 4));
        table.extend(entry(false, 13, 0x2000, 0x40));
        table.extend(b"a.afs\0folder\0b.bnr\0");
        let files = read_file_table(ByteView::new(&table)).expect("valid table");
        assert_eq!(
            files,
            [
                DiscFile {
                    name: "a.afs".into(),
                    offset: 0x1000,
                    size: 0x20
                },
                DiscFile {
                    name: "b.bnr".into(),
                    offset: 0x2000,
                    size: 0x40
                },
            ]
        );
    }

    #[test]
    fn a_table_that_overruns_is_rejected() {
        let table = entry(true, 0, 0, 900);
        assert!(matches!(
            read_file_table(ByteView::new(&table)),
            Err(DiscImageError::DamagedFileTable(_))
        ));
    }

    fn image(content: Vec<u8>) -> Result<DiscImage, DiscImageError> {
        DiscImage::read_from(Box::new(Cursor::new(content)), Path::new("disc.iso"))
    }

    #[test]
    fn a_whole_disc_gives_its_files() {
        let image = image(disc()).expect("a disc");
        assert_eq!(image.game_id(), "GAME01");
        let file = image.file("A.BIN").expect("a file");
        assert_eq!(image.read(file.offset, file.size).expect("its content"), b"file");
    }

    #[test]
    fn the_checksum_includes_a_partial_final_chunk_beyond_the_last_file() {
        let mut bytes = disc();
        bytes.resize(1_048_583, 0);
        *bytes.last_mut().expect("a final byte") = 123;
        let image = image(bytes).expect("a padded image");
        let checksum = image.checksum().expect("readable image");
        assert_eq!(
            checksum.as_deref(),
            Some("0F9F73AE323CDA258CD90D812B65FC659640A033")
        );
        assert_eq!(image.read(0, 6).expect("can still seek"), b"GAME01");
    }

    #[test]
    fn a_disc_that_stops_too_early_names_the_file() {
        let mut disc = disc();
        disc.pop();
        let name = match image(disc) {
            Err(DiscImageError::IncompleteFile { name, .. }) => name,
            other => panic!("{other:?}"),
        };
        assert_eq!(name, "a.bin");
    }

    #[test]
    fn another_kind_of_file_is_not_a_disc() {
        for file in [Vec::new(), b"text".to_vec(), vec![0; HEADER_SIZE]] {
            assert!(matches!(
                image(file),
                Err(DiscImageError::NotAGameCubeDisc { .. })
            ));
        }
    }
}
