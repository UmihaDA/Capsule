use std::io::ErrorKind;

use super::block_format::BlockFormat;
use super::ciso_format::{self, CisoFormat};
use super::gcz_format::{self, GczFormat};
use super::rvz_format::{self, RvzFormat};
use super::storage::{Storage, length, read_at};
use crate::image::DiscImageError;

const MARKER_SIZE: u64 = 4;
/// First bytes of the files that cannot be read, and what they are called.
const UNSUPPORTED: [([u8; 4], &str); 3] = [(*b"WIA\x01", "WIA"), (*b"WBFS", "WBFS"), (*b"Rar!", "RAR")];

/// Reads the content of an image, whatever its format is.
#[derive(Debug)]
pub(in crate::image) struct ImageReader {
    storage: Box<dyn Storage>,
    /// How the content is stored, or nothing when the file is the content itself.
    format: Option<Box<dyn BlockFormat>>,
    /// Number of the last block and its content, which the next read often needs as well.
    kept: Option<(usize, Vec<u8>)>,
}

impl ImageReader {
    /// Recognises the format of an image.
    ///
    /// # Errors
    /// Fails when the format is not supported, or when the end of the file is missing.
    pub(in crate::image) fn open(mut storage: Box<dyn Storage>) -> Result<Self, DiscImageError> {
        let marker = read_at(&mut *storage, 0, MARKER_SIZE)?;
        let known = UNSUPPORTED.iter().find(|(known, _)| marker == *known);
        if let Some((_, format)) = known {
            return Err(DiscImageError::UnsupportedFormat { format });
        }
        let format: Option<Box<dyn BlockFormat>> = if marker == ciso_format::MARKER {
            Some(Box::new(CisoFormat::open(&mut *storage)?))
        } else if marker == gcz_format::MARKER {
            Some(Box::new(GczFormat::open(&mut *storage)?))
        } else if marker == rvz_format::MARKER {
            Some(Box::new(RvzFormat::open(&mut *storage)?))
        } else {
            None
        };
        Ok(Self {
            storage,
            format,
            kept: None,
        })
    }

    /// Number of bytes of the content, or nothing when the image does not tell it.
    pub(in crate::image) fn size(&mut self) -> Result<Option<u64>, DiscImageError> {
        match &self.format {
            Some(format) => Ok(format.size()),
            None => length(&mut *self.storage).map(Some),
        }
    }

    /// Reads `size` bytes starting at `offset`.
    pub(in crate::image) fn read(&mut self, offset: u64, size: u64) -> Result<Vec<u8>, DiscImageError> {
        let Some(format) = &self.format else {
            return read_at(&mut *self.storage, offset, size);
        };
        let ended = || DiscImageError::Read {
            offset,
            size,
            source: ErrorKind::UnexpectedEof.into(),
        };
        let mut bytes = Vec::new();
        while (bytes.len() as u64) < size {
            let position = offset + bytes.len() as u64;
            let block = format.block(position).ok_or_else(ended)?;
            if self.kept.as_ref().is_none_or(|(index, _)| *index != block.index) {
                self.kept = Some((block.index, format.read(&mut *self.storage, block)?));
            }
            let content = self.kept.as_ref().map_or(&[][..], |(_, content)| content);
            let content = content
                .get((position - block.start) as usize..)
                .unwrap_or_default();
            if content.is_empty() {
                return Err(ended());
            }
            let missing = usize::try_from(size - bytes.len() as u64).unwrap_or(usize::MAX);
            bytes.extend_from_slice(&content[..content.len().min(missing)]);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use miniz_oxide::deflate::compress_to_vec_zlib;
    use ruzstd::encoding::{CompressionLevel, compress_to_vec};

    use super::*;

    const GROUP: usize = 0x8000;
    const LEVEL: u8 = 6;

    /// Two groups and a half that no block has in common, the second one being empty.
    fn content() -> Vec<u8> {
        let mut content: Vec<u8> = (0..GROUP * 5 / 2).map(|byte| (byte / 7) as u8).collect();
        content[GROUP..GROUP * 2].fill(0);
        content
    }

    fn open(file: Vec<u8>) -> Result<ImageReader, DiscImageError> {
        ImageReader::open(Box::new(Cursor::new(file)))
    }

    /// Reads across the blocks, the size being the one of the content or more.
    fn check(file: Vec<u8>, size: Option<u64>) {
        let expected = content();
        let mut reader = open(file).expect("an image");
        assert_eq!(reader.size().expect("a size"), size);
        for (offset, length) in [
            (0, 0x20),
            (GROUP - 9, 18),
            (GROUP * 2 - 9, 0x3000),
            (0, expected.len()),
        ] {
            let read = reader.read(offset as u64, length as u64).expect("the content");
            assert!(
                read == expected[offset..offset + length],
                "{length:#x} bytes at {offset:#x}"
            );
        }
        assert!(reader.read(u64::from(u32::MAX) * 2, 1).is_err());
    }

    fn ciso(content: &[u8]) -> Vec<u8> {
        let mut file = ciso_format::MARKER.to_vec();
        file.extend((GROUP as u32).to_le_bytes());
        file.extend(
            content
                .chunks(GROUP)
                .map(|block| u8::from(block.iter().any(|&byte| byte != 0))),
        );
        file.resize(GROUP, 0);
        for block in content
            .chunks(GROUP)
            .filter(|block| block.iter().any(|&byte| byte != 0))
        {
            file.extend(block);
        }
        file.resize(file.len().next_multiple_of(GROUP), 0);
        file
    }

    fn gcz(content: &[u8]) -> Vec<u8> {
        let mut places = Vec::new();
        let mut blocks = Vec::new();
        for (index, block) in content.chunks(GROUP).enumerate() {
            // The first one is stored as it is.
            let is_plain = index == 0;
            places.push(blocks.len() as u64 | u64::from(is_plain) << 63);
            blocks.extend(if is_plain {
                block.to_vec()
            } else {
                compress_to_vec_zlib(block, LEVEL)
            });
        }
        let mut file = gcz_format::MARKER.to_vec();
        file.extend(0_u32.to_le_bytes());
        file.extend((blocks.len() as u64).to_le_bytes());
        file.extend((content.len() as u64).to_le_bytes());
        file.extend((GROUP as u32).to_le_bytes());
        file.extend((places.len() as u32).to_le_bytes());
        file.extend(places.iter().flat_map(|place| place.to_le_bytes()));
        file.extend(vec![0; places.len() * 4]);
        file.extend(blocks);
        file
    }

    fn rvz(content: &[u8], compression: u32) -> Vec<u8> {
        let stored = |bytes: &[u8]| {
            if compression == 0 {
                return bytes.to_vec();
            }
            compress_to_vec(bytes, CompressionLevel::Fastest)
        };
        let mut file = vec![0; 0x124];
        let put = |file: &mut Vec<u8>, bytes: &[u8]| {
            file.resize(file.len().next_multiple_of(4), 0);
            let place = file.len();
            file.extend(bytes);
            (place, bytes.len())
        };
        let mut groups = Vec::new();
        for (index, group) in content.chunks(GROUP).enumerate() {
            let is_empty = group.iter().all(|&byte| byte == 0);
            // The last one is packed, as if it had some noise.
            let packed = [&(group.len() as u32).to_be_bytes()[..], group].concat();
            let packed = if index == 2 { &packed[..] } else { &[] };
            let bytes = if packed.is_empty() { group } else { packed };
            let (place, length) = if is_empty {
                (0, 0)
            } else {
                put(&mut file, &stored(bytes))
            };
            let flag = u32::from(compression != 0) << 31;
            groups.extend((place as u32 / 4).to_be_bytes());
            groups.extend((length as u32 | flag).to_be_bytes());
            groups.extend((packed.len() as u32).to_be_bytes());
        }
        let area = [0x80, content.len() as u64 - 0x80].map(u64::to_be_bytes).concat();
        let area = [area, [0, 3_u32].map(u32::to_be_bytes).concat()].concat();
        let area = put(&mut file, &stored(&area));
        let groups = put(&mut file, &stored(&groups));
        let mut write = |offset: usize, bytes: &[u8]| {
            file[offset..offset + bytes.len()].copy_from_slice(bytes);
        };
        write(0, &rvz_format::MARKER);
        write(0x24, &(content.len() as u64).to_be_bytes());
        write(0x4c, &compression.to_be_bytes());
        write(0x54, &(GROUP as u32).to_be_bytes());
        write(0x58, &content[..0x80]);
        write(0xfc, &1_u32.to_be_bytes());
        write(0x100, &(area.0 as u64).to_be_bytes());
        write(0x108, &(area.1 as u32).to_be_bytes());
        write(0x10c, &3_u32.to_be_bytes());
        write(0x110, &(groups.0 as u64).to_be_bytes());
        write(0x118, &(groups.1 as u32).to_be_bytes());
        let size = file.len() as u64;
        file[0x2c..0x34].copy_from_slice(&size.to_be_bytes());
        file
    }

    #[test]
    fn every_format_gives_the_same_content() {
        let content = content();
        let size = Some(content.len() as u64);
        check(content.clone(), size);
        check(ciso(&content), None);
        check(gcz(&content), size);
        check(rvz(&content, 0), size);
        check(rvz(&content, 5), size);
    }

    #[test]
    fn compressed_images_keep_their_reader_inside_a_zip() {
        use crate::image::DiscImage;
        use crate::image::fixtures::{archive, disc};

        let folder = tempfile::tempdir().expect("a folder");
        let mut bytes = disc();
        bytes.resize(GROUP * 5 / 2, 0);
        let checksum = Some("5D43EED8ECA7DA6260137DD1E90DDEC7E1C42613");
        for (name, image, expected) in [
            ("game.iso", bytes.clone(), checksum),
            ("game.gcm", bytes.clone(), checksum),
            ("game.ciso", ciso(&bytes), None),
            ("game.gcz", gcz(&bytes), checksum),
            ("game.RVZ", rvz(&bytes, 5), checksum),
        ] {
            let path = folder.path().join("compressed.zip");
            let inner = archive(&[(name, &image)]);
            std::fs::write(&path, archive(&[("nested.zip", &inner)])).expect("a ZIP archive");
            let disc = DiscImage::open(&path).expect("a compressed disc");
            assert_eq!(
                disc.checksum().expect("readable image").as_deref(),
                expected,
                "{name}"
            );
            let file = disc.file("a.bin").expect("the game file");
            assert_eq!(disc.read(file.offset, file.size).expect("the bytes"), b"file");
        }
    }

    #[test]
    fn an_unreadable_final_block_cannot_give_a_partial_checksum() {
        use crate::image::DiscImage;
        use crate::image::fixtures::disc;

        let mut bytes = disc();
        bytes.resize(GROUP * 5 / 2, 0);
        let mut file = gcz(&bytes);
        *file.last_mut().expect("last compressed block") ^= 1;
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("damaged.gcz");
        std::fs::write(&path, file).expect("a file");
        let image = DiscImage::open(&path).expect("the disc header is intact");
        assert!(matches!(
            image.checksum(),
            Err(DiscImageError::DamagedBlock { block: 2 })
        ));
    }

    #[test]
    fn a_file_without_its_end_is_refused() {
        for mut file in [ciso(&content()), gcz(&content()), rvz(&content(), 5)] {
            file.pop();
            assert!(matches!(open(file), Err(DiscImageError::Truncated { .. })));
        }
    }

    #[test]
    fn a_format_that_cannot_be_read_is_named() {
        let named = |file: Vec<u8>| match open(file) {
            Err(DiscImageError::UnsupportedFormat { format }) => format,
            other => panic!("{other:?}"),
        };
        assert_eq!(named(rvz(&content(), 3)), "RVZ (LZMA)");
        assert_eq!(named(b"Rar! and the rest".to_vec()), "RAR");
    }

    #[test]
    fn a_damaged_block_is_an_error() {
        let mut file = gcz(&content());
        let last = file.len() - 1;
        file[last] ^= 1;
        let mut reader = open(file).expect("an image");
        let read = reader.read(GROUP as u64 * 2, 1);
        assert!(matches!(read, Err(DiscImageError::DamagedBlock { block: 2 })));
    }
}
