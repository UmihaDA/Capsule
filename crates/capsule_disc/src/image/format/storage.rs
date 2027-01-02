use std::fmt::Debug;
use std::io::{ErrorKind, Read, Seek, SeekFrom};

use crate::image::DiscImageError;

/// What the bytes of an image come from.
pub(in crate::image) trait Storage: Read + Seek + Send + Debug {}

impl<T: Read + Seek + Send + Debug> Storage for T {}

/// Reads `size` bytes starting at `offset`.
pub(in crate::image) fn read_at(
    storage: &mut dyn Storage,
    offset: u64,
    size: u64,
) -> Result<Vec<u8>, DiscImageError> {
    let mut bytes = Vec::new();
    storage
        .seek(SeekFrom::Start(offset))
        .and_then(|_| storage.take(size).read_to_end(&mut bytes))
        .and_then(|count| {
            if (count as u64) < size {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            Ok(())
        })
        .map_err(|source| DiscImageError::Read { offset, size, source })?;
    Ok(bytes)
}

/// Checks that a file has at least `expected` bytes.
pub(super) fn check_length(storage: &mut dyn Storage, expected: u64) -> Result<(), DiscImageError> {
    let size = length(storage)?;
    if size < expected {
        return Err(DiscImageError::Truncated { size, expected });
    }
    Ok(())
}

/// Number of bytes of the whole file.
pub(in crate::image) fn length(storage: &mut dyn Storage) -> Result<u64, DiscImageError> {
    storage
        .seek(SeekFrom::End(0))
        .map_err(|source| DiscImageError::Read {
            offset: 0,
            size: 0,
            source,
        })
}
