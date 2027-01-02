use std::path::{Component, Path, PathBuf};

const BOOT: &str = "boot.bin";
const SYSTEM: &str = "sys";
pub(super) const FILES: &str = "files";
pub(super) const EXECUTABLE: &str = "main.dol";
pub(super) const ZIP: &str = "zip";
pub(super) const SEVEN_ZIP: &str = "7z";
const BINARY: &str = "bin";

/// File extensions accepted by the disc picker, including extracted disc headers.
pub const DISC_EXTENSIONS: &[&str] = &["iso", "gcm", "ciso", "gcz", "rvz", ZIP, SEVEN_ZIP, BINARY];

pub(super) struct Entry {
    pub(super) path: PathBuf,
    pub(super) index: usize,
}

impl Entry {
    pub(super) fn is_candidate(&self) -> bool {
        let Some(extension) = self.path.extension() else {
            return false;
        };
        if extension.eq_ignore_ascii_case(BINARY) {
            return boot_root(&self.path).is_some();
        }
        DISC_EXTENSIONS
            .iter()
            .any(|ending| extension.eq_ignore_ascii_case(ending))
    }

    pub(super) fn is_executable(&self, boot: &Path) -> bool {
        self.path.parent() == boot.parent() && named(&self.path, EXECUTABLE)
    }

    pub(super) fn disc_name(&self, root: &Path) -> Option<&std::ffi::OsStr> {
        let relative = self.path.strip_prefix(root).ok()?;
        let mut parts = relative.components();
        let folder = parts.next()?.as_os_str();
        if !folder.eq_ignore_ascii_case(FILES) {
            return None;
        }
        parts.as_path().file_name()
    }
}

fn named(path: &Path, name: &str) -> bool {
    path.file_name()
        .is_some_and(|leaf| leaf.eq_ignore_ascii_case(name))
}

pub(super) fn boot_root(path: &Path) -> Option<&Path> {
    let system = path.parent()?;
    if named(path, BOOT) && named(system, SYSTEM) {
        system.parent()
    } else {
        None
    }
}

pub(super) fn visible(path: &Path) -> bool {
    path.components().all(|part| match part {
        Component::Normal(name) => name != "__MACOSX" && !name.as_encoded_bytes().starts_with(b"._"),
        Component::CurDir => true,
        _ => false,
    })
}

pub(super) fn is_archive(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ending| ending.eq_ignore_ascii_case(ZIP) || ending.eq_ignore_ascii_case(SEVEN_ZIP))
}
