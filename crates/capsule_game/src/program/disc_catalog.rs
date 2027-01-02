use std::collections::HashSet;
use std::path::{Path, PathBuf};

use capsule_disc::image::{DiscImage, DiscImageError};
use capsule_disc::text::read_letter;
use tracing::warn;

use super::disc_check::{known, supported};

const DISC_NUMBER: usize = 0x06;
const REVISION: usize = 0x07;
const TITLE_START: usize = 0x20;
const TITLE_END: usize = 0x400;
const NKIT_OFFSET: usize = 0x200;
const NKIT_MARKER: &[u8] = b"NKIT";
const FORMAT_ORDER: &[&str] = &["ISO", "GCM", "RVZ", "GCZ", "CISO", "ZIP", "7Z", "EXTRACTED"];

/// One selectable source, with an empty identifier if the disc could not be read.
#[derive(Clone, Debug, Default)]
pub(crate) struct DiscEntry {
    pub(crate) path: PathBuf,
    pub(crate) title: String,
    pub(crate) id: String,
    pub(crate) revision: u8,
    pub(crate) number: u8,
    pub(crate) format: String,
    pub(crate) checksum: Option<String>,
    pub(crate) verified: bool,
}

impl DiscEntry {
    fn read(path: &Path) -> Result<Self, DiscImageError> {
        let image = DiscImage::open(path)?;
        let header = image.read(0, TITLE_END as u64)?;
        let checksum = image.checksum()?;
        let id = image.game_id();
        let verified = known(id, checksum.as_deref());
        Ok(Self {
            path: path.to_owned(),
            title: title(&header[TITLE_START..TITLE_END]),
            id: id.to_owned(),
            revision: header[REVISION],
            number: header[DISC_NUMBER].saturating_add(1),
            format: media_format(path, header[NKIT_OFFSET..].starts_with(NKIT_MARKER)),
            checksum,
            verified,
        })
    }

    fn priority(&self) -> (bool, bool, &str, bool, usize, &Path) {
        let format = FORMAT_ORDER.iter().position(|&name| self.format == name);
        (
            !supported(&self.id),
            self.id.is_empty(),
            &self.id,
            !self.verified,
            format.unwrap_or(FORMAT_ORDER.len()),
            &self.path,
        )
    }
}

fn title(field: &[u8]) -> String {
    let bytes = field.split(|&byte| byte == 0).next().unwrap_or_default();
    let decoded = match str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => read_letter(bytes),
    };
    decoded.replace(char::is_control, " ").trim().to_owned()
}

fn media_format(path: &Path, nkit: bool) -> String {
    if path.is_dir()
        || path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("boot.bin"))
    {
        return "EXTRACTED".to_owned();
    }
    let extension = path.extension().and_then(|value| value.to_str()).unwrap_or("ISO");
    let format = extension.to_ascii_uppercase();
    let stamp = path.file_stem().and_then(|stem| Path::new(stem).extension());
    if nkit || stamp.is_some_and(|name| name.eq_ignore_ascii_case("nkit")) {
        return format!("NKit {format}");
    }
    format
}

/// Inventory all sources, with the preferred copy of each supported edition first.
pub(super) fn scan(mut sources: Vec<PathBuf>) -> Vec<DiscEntry> {
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    while let Some(path) = sources.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        match DiscEntry::read(&path) {
            Ok(entry) => entries.push(entry),
            Err(DiscImageError::MultipleDiscs { choices }) => sources.extend(choices),
            Err(error) => {
                warn!(disc = %path.display(), %error, "cannot inspect disc");
                entries.push(DiscEntry {
                    format: media_format(&path, false),
                    path,
                    ..DiscEntry::default()
                });
            }
        }
    }
    entries.sort_by(|left, right| left.priority().cmp(&right.priority()));
    entries
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn verified_copies_precede_modified_images_and_prefer_uncompressed_media() {
        let entry = |name: &str, verified| DiscEntry {
            path: PathBuf::from(name),
            format: media_format(Path::new(name), false),
            id: "GG4E08".to_owned(),
            verified,
            ..DiscEntry::default()
        };
        let iso = entry("disc.iso", true);
        let rvz = entry("disc.rVz", true);
        let nkit = entry("disc.NKit.iso", true);
        assert_eq!(nkit.format, "NKit ISO");
        assert!(iso.priority() < rvz.priority());
        assert!(rvz.priority() < nkit.priority());
        assert!(rvz.priority() < entry("copy.iso", false).priority());
    }

    fn image(id: &[u8; 6]) -> Vec<u8> {
        let mut bytes = vec![0; 0x44c];
        bytes[..6].copy_from_slice(id);
        bytes[6] = 1;
        bytes[7] = 3;
        bytes[0x1c..0x20].copy_from_slice(&0xc233_9f3d_u32.to_be_bytes());
        bytes[0x20..0x2c].copy_from_slice(b" Title\nHere ");
        bytes[0x424..0x428].copy_from_slice(&0x440_u32.to_be_bytes());
        bytes[0x428..0x42c].copy_from_slice(&12_u32.to_be_bytes());
        bytes[0x440] = 1;
        bytes[0x44b] = 1;
        bytes
    }

    #[test]
    fn a_collection_and_its_members_are_scanned_once_per_path() {
        let root = std::env::temp_dir().join(format!("capsule_disc_catalog_{}", std::process::id()));
        fs::create_dir(&root).expect("a new folder");
        let game = root.join("game.iso");
        let invalid = root.join("cut.iso");
        fs::write(&game, image(b"GG4E08")).expect("a game");
        fs::write(root.join("other.gcm"), image(b"AAAA01")).expect("another game");
        fs::write(&invalid, b"cut").expect("an incomplete disc");
        let sys = root.join("extracted/sys");
        let files = root.join("extracted/files");
        fs::create_dir_all(&sys).expect("a system folder");
        fs::create_dir_all(&files).expect("a files folder");
        fs::write(sys.join("boot.bin"), image(b"GG4J08")).expect("a boot header");
        fs::write(sys.join("main.dol"), b"program").expect("an executable");
        fs::write(files.join("assets"), b"files").expect("an asset");
        let entries = scan(vec![root.clone(), invalid.clone(), game.clone()]);
        fs::remove_dir_all(&root).expect("remove the test folder");
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].path, game);
        assert_eq!(entries[0].title, "Title Here");
        assert_eq!(entries[0].id, "GG4E08");
        assert_eq!((entries[0].number, entries[0].revision), (2, 3));
        assert!(entries[0].checksum.is_some());
        assert!(!entries[0].verified);
        assert_eq!(entries[1].id, "GG4J08");
        assert_eq!(entries[1].title, "Title Here");
        assert_eq!(entries[1].format, "EXTRACTED");
        assert_eq!(entries[1].checksum, None);
        assert_eq!(entries[2].id, "AAAA01");
        assert_eq!(entries[3].path, invalid);
        assert!(entries[3].id.is_empty());
    }
}
