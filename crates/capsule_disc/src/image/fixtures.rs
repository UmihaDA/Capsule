use std::io::{Cursor, Write};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::disc_image::{
    FILE_ENTRY_KIND_SHIFT, FILE_TABLE_OFFSET_FIELD, FILE_TABLE_SIZE_FIELD, GAME_ID_LENGTH, HEADER_SIZE,
    MAGIC, MAGIC_OFFSET,
};

pub(super) fn entry(is_folder: bool, name_offset: u32, offset: u32, size: u32) -> Vec<u8> {
    let kind = u32::from(is_folder) << FILE_ENTRY_KIND_SHIFT;
    [kind | name_offset, offset, size]
        .iter()
        .flat_map(|word| word.to_be_bytes())
        .collect()
}

/// A disc with a single file.
pub(super) fn disc() -> Vec<u8> {
    let mut table = entry(true, 0, 0, 2);
    table.extend(entry(false, 0, 0x500, 4));
    table.extend(b"a.bin\0");
    let mut disc = vec![0; 0x504];
    disc[..GAME_ID_LENGTH].copy_from_slice(b"GAME01");
    for (field, word) in [
        (MAGIC_OFFSET, MAGIC),
        (FILE_TABLE_OFFSET_FIELD, HEADER_SIZE as u32),
        (FILE_TABLE_SIZE_FIELD, table.len() as u32),
    ] {
        disc[field..field + 4].copy_from_slice(&word.to_be_bytes());
    }
    disc[HEADER_SIZE..HEADER_SIZE + table.len()].copy_from_slice(&table);
    disc[0x500..].copy_from_slice(b"file");
    disc
}

pub(super) fn archive(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for &(name, bytes) in members {
        writer
            .start_file(name, SimpleFileOptions::default())
            .expect("a ZIP entry");
        writer.write_all(bytes).expect("member content");
    }
    writer.finish().expect("a ZIP archive").into_inner()
}
