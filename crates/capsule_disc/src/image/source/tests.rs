use std::fs;

use super::*;
use crate::executable::{Address, DolExecutable};
use crate::image::disc_image::HEADER_SIZE;
use crate::image::fixtures::{archive, disc};

fn check_image(path: &Path) {
    let image = DiscImage::open(path).expect("one disc");
    assert_eq!(image.path(), path);
    assert_eq!(image.game_id(), "GAME01");
    let file = image.file("a.bin").expect("an image member");
    assert_eq!(image.read(file.offset, file.size).expect("its bytes"), b"file");
}

#[test]
fn nested_archives_preserve_the_source_and_ignore_sidecars() {
    let inner = archive(&[
        ("deep/images/game.IsO", &disc()),
        ("__MACOSX/._game.iso", b"resource fork"),
        ("notes.txt", b"notes"),
    ]);
    let outer = archive(&[("game/backup.ZIP", &inner)]);
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("backup.zip");
    fs::write(&path, &outer).expect("a ZIP file");
    check_image(&path);
    check_image(folder.path());
    assert_eq!(fs::read(&path).expect("the original archive"), outer);
    assert_eq!(fs::read_dir(folder.path()).expect("the folder").count(), 1);
}

#[test]
fn a_zip_marker_is_recognised_without_a_zip_extension() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("copy");
    fs::write(&path, archive(&[("game.gcm", &disc())])).expect("a ZIP file");
    check_image(&path);
}

fn executable() -> Vec<u8> {
    let mut bytes = vec![0; 0x104];
    bytes[..4].copy_from_slice(&0x100_u32.to_be_bytes());
    bytes[0x48..0x4c].copy_from_slice(&0x8000_1000_u32.to_be_bytes());
    bytes[0x90..0x94].copy_from_slice(&4_u32.to_be_bytes());
    bytes[0x100..].copy_from_slice(&0x1234_5678_u32.to_be_bytes());
    bytes
}

fn check_extracted(path: &Path) {
    let image = DiscImage::open(path).expect("an extracted disc");
    assert_eq!(image.path(), path);
    assert_eq!(image.checksum().expect("no original padding"), None);
    assert_eq!(image.game_id(), "GAME01");
    assert_eq!(image.files().len(), 2);
    let executable = DolExecutable::open(&image).expect("the main executable");
    assert_eq!(
        executable.u32(Address(0x8000_1000)).expect("section data"),
        0x1234_5678
    );
    for (name, expected) in [("A.AFS", b"files".as_slice()), ("sub.zip", b"zip asset")] {
        let file = image.file(name).expect("a file from the extracted disc");
        assert_eq!(
            image.read(file.offset, file.size).expect("the whole file"),
            expected
        );
    }
}

#[test]
fn extracted_files_are_addressable_in_a_folder_or_zip() {
    let folder = tempfile::tempdir().expect("a folder");
    let boot = disc();
    let executable = executable();
    let files: &[(&str, &[u8])] = &[
        ("game/SYS/BOOT.bin", &boot[..HEADER_SIZE]),
        ("game/SYS/Main.DOL", &executable),
        ("game/Files/archives/a.afs", b"files"),
        ("game/Files/sub.zip", b"zip asset"),
        ("other/Files/unrelated.afs", b"unrelated"),
    ];
    for (name, bytes) in files {
        let path = folder.path().join(name);
        fs::create_dir_all(path.parent().expect("parent")).expect("subfolders");
        fs::write(path, bytes).expect("an extracted file");
    }
    check_extracted(folder.path());
    check_extracted(&folder.path().join("game"));
    let zip = folder.path().join("game/extracted.zip");
    fs::write(&zip, archive(&[("folder/inner.zip", &archive(files))])).expect("a ZIP file");
    check_extracted(&zip);
    check_extracted(&folder.path().join(files[0].0));
}

#[test]
fn choices_from_sibling_zip_archives_reopen_the_selected_disc() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("collection.zip");
    let mut second = disc();
    second[..6].copy_from_slice(b"GAME02");
    let first = archive(&[("nested/game.GCM", &disc())]);
    let other = archive(&[
        ("sys/boot.bin", &second[..HEADER_SIZE]),
        ("sys/main.dol", &executable()),
        ("files/data", b"data"),
    ]);
    fs::write(&path, archive(&[("a.zip", &first), ("b.zip", &other)])).expect("a ZIP file");
    let error = DiscImage::open(&path).expect_err("a choice between two discs");
    let DiscImageError::MultipleDiscs { choices } = &error else {
        panic!("{error}");
    };
    assert_eq!(
        choices,
        &[
            path.join("a.zip/nested/game.GCM"),
            path.join("b.zip/sys/boot.bin")
        ]
    );
    let message = error.to_string();
    for (choice, expected) in choices.iter().zip(["GAME01", "GAME02"]) {
        assert!(message.contains(&format!("--disc \"{}\"", choice.display())));
        let image = DiscImage::open(choice).expect("the selected disc");
        assert_eq!(image.path(), choice);
        assert_eq!(image.game_id(), expected);
    }
}

#[test]
fn selecting_one_disc_skips_a_different_archive() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("collection.zip");
    fs::write(
        &path,
        archive(&[("unused.zip", b"broken ZIP"), ("wanted/game.iso", &disc())]),
    )
    .expect("a ZIP file");
    check_image(&path.join("wanted/game.iso"));
    assert!(matches!(
        DiscImage::open(&path.join("missing.iso")),
        Err(DiscImageError::NotAGameCubeDisc { .. })
    ));
    assert!(matches!(
        DiscImage::open(&path.join("wanted/game.iso/missing.iso")),
        Err(DiscImageError::NotAGameCubeDisc { .. })
    ));
}

#[test]
fn missing_executable_and_truncated_inner_archive_are_reported() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("collection.zip");
    fs::write(&path, archive(&[("sys/boot.bin", &disc())])).expect("a ZIP file");
    assert!(
        matches!(DiscImage::open(&path), Err(DiscImageError::MissingFile { name }) if name == "main.dol")
    );
    fs::write(&path, archive(&[("bad.zip", b"PK\x03\x04")])).expect("a ZIP file");
    assert!(matches!(DiscImage::open(&path), Err(DiscImageError::Zip(_))));
}

#[test]
fn nested_limits_apply_to_the_entire_search() {
    let inner = archive(&[("game.iso", &disc())]);
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("collection.zip");
    fs::write(
        &path,
        archive(&[("inner.zip", &inner), ("unused.dat", &[0; 10000])]),
    )
    .expect("a ZIP file");
    let limits = DiscLimits {
        max_archive_depth: 2,
        max_unpacked_bytes: (inner.len() + disc().len()) as u64,
        max_entries: 3,
    };
    DiscImage::open_with_limits(&path, limits).expect("the exact budget");
    let shallow = DiscLimits {
        max_archive_depth: 1,
        ..limits
    };
    assert!(matches!(
        DiscImage::open_with_limits(&path, shallow),
        Err(DiscImageError::TooManyLayers { .. })
    ));
    let short = DiscLimits {
        max_unpacked_bytes: limits.max_unpacked_bytes - 1,
        ..limits
    };
    assert!(matches!(
        DiscImage::open_with_limits(&path, short),
        Err(DiscImageError::TooLarge { .. })
    ));
    let few = DiscLimits {
        max_entries: 2,
        ..limits
    };
    assert!(matches!(
        DiscImage::open_with_limits(&path, few),
        Err(DiscImageError::TooManyEntries { .. })
    ));
}

#[test]
fn an_escaping_name_cannot_enter_the_disc_choices() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("archive.zip");
    fs::write(
        &path,
        archive(&[("../outside.iso", &disc()), ("./game.iso", &disc())]),
    )
    .expect("a ZIP file");
    check_image(&path);
}
