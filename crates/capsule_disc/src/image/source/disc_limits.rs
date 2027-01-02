/// Resource limits for opening one disc, including every enclosing archive.
#[derive(Debug, Clone, Copy)]
pub struct DiscLimits {
    /// Maximum number of archive layers, counting the outer archive.
    pub max_archive_depth: usize,
    /// Maximum number of directory entries scanned in total.
    pub max_entries: usize,
    /// Maximum total bytes decompressed.
    pub max_unpacked_bytes: u64,
}

impl Default for DiscLimits {
    fn default() -> Self {
        const MAX_ARCHIVE_DEPTH: usize = 8;
        const MAX_ENTRIES: usize = 65_536;
        // Room for several nested copies of a full GameCube disc.
        const MAX_UNPACKED_BYTES: u64 = 8 * 1024 * 1024 * 1024;
        Self {
            max_archive_depth: MAX_ARCHIVE_DEPTH,
            max_entries: MAX_ENTRIES,
            max_unpacked_bytes: MAX_UNPACKED_BYTES,
        }
    }
}
