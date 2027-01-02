use std::collections::BTreeMap;
use std::fs::File;
use std::io::ErrorKind;

use super::DiscImageError;
use super::format::{ImageReader, read_at};

/// Extracted discs address each file in its own range of a shared address space.
#[derive(Debug)]
pub(super) enum DiscReader {
    Image(ImageReader),
    Extracted(BTreeMap<u64, File>),
}

impl DiscReader {
    pub(super) fn read(&mut self, offset: u64, size: u64) -> Result<Vec<u8>, DiscImageError> {
        match self {
            Self::Image(image) => image.read(offset, size),
            Self::Extracted(parts) => {
                let (&start, file) =
                    parts
                        .range_mut(..=offset)
                        .next_back()
                        .ok_or_else(|| DiscImageError::Read {
                            offset,
                            size,
                            source: ErrorKind::UnexpectedEof.into(),
                        })?;
                read_at(file, offset - start, size)
            }
        }
    }
}
