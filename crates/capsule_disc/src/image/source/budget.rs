use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use super::{DiscImageError, DiscLimits};

/// Shared across layers so that nesting never resets the cost of the search.
pub(super) struct Budget {
    limits: DiscLimits,
    entries: usize,
    unpacked: u64,
}

impl Budget {
    pub(super) fn new(limits: DiscLimits) -> Self {
        Self {
            limits,
            entries: 0,
            unpacked: 0,
        }
    }

    pub(super) fn enter_archive(&self, depth: usize) -> Result<(), DiscImageError> {
        let limit = self.limits.max_archive_depth;
        if depth > limit {
            return Err(DiscImageError::TooManyLayers { limit });
        }
        Ok(())
    }

    pub(super) fn scan(&mut self, count: usize) -> Result<(), DiscImageError> {
        let limit = self.limits.max_entries;
        if count > limit - self.entries {
            return Err(DiscImageError::TooManyEntries { limit });
        }
        self.entries += count;
        Ok(())
    }

    pub(super) fn account(&mut self, size: u64) -> Result<(), DiscImageError> {
        let limit = self.limits.max_unpacked_bytes;
        if size > limit - self.unpacked {
            return Err(DiscImageError::TooLarge { limit });
        }
        self.unpacked += size;
        Ok(())
    }

    pub(super) fn unpack(
        &mut self,
        name: &Path,
        size: u64,
        member: impl Read,
    ) -> Result<File, DiscImageError> {
        self.account(size)?;
        let unpack = |source| DiscImageError::Unpack {
            name: name.to_owned(),
            source,
        };
        // Reading past the declared size lets the decoder check the checksum at EOF.
        let mut file = tempfile::tempfile().map_err(unpack)?;
        let count = io::copy(&mut member.take(size.saturating_add(1)), &mut file).map_err(unpack)?;
        if count != size {
            return Err(DiscImageError::Truncated {
                size: count,
                expected: size,
            });
        }
        Ok(file)
    }
}
