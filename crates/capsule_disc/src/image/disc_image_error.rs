use std::io;
use std::path::PathBuf;

use thiserror::Error;

use super::SevenZipError;
use crate::bytes::OutOfBounds;

fn disc_choices(choices: &[PathBuf]) -> String {
    choices
        .iter()
        .map(|choice| format!("  --disc \"{}\"", choice.display()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Why a disc image could not be used.
#[derive(Debug, Error)]
pub enum DiscImageError {
    /// A folder could not be enumerated.
    #[error("cannot scan the disc folder: {0}")]
    Scan(#[source] Box<walkdir::Error>),
    /// The archive or one of its members could not be opened.
    #[error("cannot read the disc ZIP: {0}")]
    Zip(#[from] zip::result::ZipError),
    /// The 7z archive or one of its members could not be opened.
    #[error("cannot read the disc 7z archive: {0}")]
    SevenZip(#[from] SevenZipError),
    /// The same path names several entries in a ZIP.
    #[error("duplicate file names in the disc ZIP")]
    DuplicateZipNames,
    /// Too many nested archives.
    #[error("the disc exceeds the limit of {limit} archive layers")]
    TooManyLayers {
        /// Maximum nesting depth.
        limit: usize,
    },
    /// The directory listing exceeds the scan budget.
    #[error("the disc source exceeds the limit of {limit} directory entries")]
    TooManyEntries {
        /// Maximum number of entries.
        limit: usize,
    },
    /// The selected members exceed the total decompression budget.
    #[error("the disc source exceeds the limit of {limit} decompressed bytes")]
    TooLarge {
        /// Maximum total uncompressed bytes.
        limit: u64,
    },
    /// A member could not be streamed into temporary storage.
    #[error("cannot unpack {} from the disc archive: {source}", name.display())]
    Unpack {
        /// Member of the archive.
        name: PathBuf,
        /// Cause reported by the reader or temporary storage.
        #[source]
        source: io::Error,
    },
    /// More than one disc could be selected.
    #[error("select a disc by its path:\n{}", disc_choices(.choices))]
    MultipleDiscs {
        /// Paths accepted by [super::DiscImage::open], including archive members.
        choices: Vec<PathBuf>,
    },
    /// The extracted files cannot fit in a single address space.
    #[error("the extracted disc exceeds the addressable size")]
    DiscSizeOverflow,
    /// The image could not be opened.
    #[error("cannot open the disc image {}", path.display())]
    Open {
        /// Path of the image.
        path: PathBuf,
        /// Cause reported by the system.
        #[source]
        source: io::Error,
    },
    /// The image could not be read.
    #[error("cannot read {size:#x} bytes at {offset:#x} in the disc image")]
    Read {
        /// Position of the read.
        offset: u64,
        /// Size of the read.
        size: u64,
        /// Cause reported by the system.
        #[source]
        source: io::Error,
    },
    /// The file does not carry the marker every GameCube disc starts with.
    #[error("{} is not a GameCube disc image", path.display())]
    NotAGameCubeDisc {
        /// Path of the image.
        path: PathBuf,
    },
    /// The image is stored in a way that cannot be read.
    #[error("disc images in the {format} format cannot be read")]
    UnsupportedFormat {
        /// Name of the format.
        format: &'static str,
    },
    /// A part of a compressed image does not have what it should.
    #[error("the block {block} of the disc image is damaged")]
    DamagedBlock {
        /// Number of the block.
        block: usize,
    },
    /// The end of the file of a compressed image is missing.
    #[error("the disc image has {size:#x} bytes instead of {expected:#x}")]
    Truncated {
        /// Size of the file.
        size: u64,
        /// Size it should have.
        expected: u64,
    },
    /// A file of the disc goes further than the end of the image.
    #[error("the disc image stops at {size:#x}, before the end of {name}")]
    IncompleteFile {
        /// Name of the file.
        name: String,
        /// Size of the content of the image.
        size: u64,
    },
    /// The file table points outside itself.
    #[error("the disc's file table is damaged")]
    DamagedFileTable(#[from] OutOfBounds),
    /// The disc has no file with that name.
    #[error("the disc has no file named {name}")]
    MissingFile {
        /// Name that was requested.
        name: String,
    },
}
