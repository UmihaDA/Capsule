use std::fs;
use std::path::{Component, Path};
use std::process::Command;

use anyhow::{Context, Result, ensure};

use crate::build::capture;

const EXTENSIONS: &[&str] = &["glb", "ico", "png", "rhai", "safetensors", "toml", "ttf", "txt"];
const LANGUAGE_TABLES: &[&str] = &[
    "content/definitions/texts/languages/en.toml",
    "content/definitions/texts/languages/fr.toml",
    "content/definitions/texts/languages/de.toml",
    "content/definitions/texts/languages/ja.toml",
];
const TOPIC_TABLES: &[&str] = &[
    "content/definitions/texts/choices.toml",
    "content/definitions/texts/colours.toml",
    "content/definitions/texts/controls.toml",
    "content/definitions/texts/discs.toml",
    "content/definitions/texts/fields.toml",
    "content/definitions/texts/interface.toml",
    "content/definitions/texts/movements.toml",
];

pub(super) fn stage(root: &Path, client: &Path, server: &Path) -> Result<()> {
    for destination in [client, server] {
        fs::copy(root.join("LICENSE"), destination.join("LICENSE"))?;
    }
    for (folder, destination) in [
        ("content", client.join("content")),
        ("mods", client.join("mods")),
        ("server_mods", server.join("data/mods")),
    ] {
        let listing = |args: &[&str]| {
            capture(
                Command::new("git")
                    .current_dir(root)
                    .args(["ls-files", "-z"])
                    .args(args),
            )
        };
        let mut files = listing(&["--", folder])?;
        // Local builds can include disc profiles and translations before they are added to Git.
        if folder == "content" {
            let mut paths = vec![
                "--others",
                "--exclude-standard",
                "--",
                "content/regions/gg4?08.toml",
            ];
            paths.extend_from_slice(LANGUAGE_TABLES);
            files.push_str(&listing(&paths)?);
        }
        copy_files(root, folder, &destination, &files)?;
    }
    Ok(())
}

fn copy_files(root: &Path, folder: &str, destination: &Path, files: &str) -> Result<()> {
    let source = root.join(folder);
    let absolute = source.canonicalize()?;
    ensure!(
        !source.is_symlink() && absolute.starts_with(root.canonicalize()?),
        "Invalid folder {folder}"
    );
    let languages_ready = folder == "content"
        && LANGUAGE_TABLES.iter().all(|&language| {
            files.split_terminator('\0').any(|name| name == language) && root.join(language).is_file()
        });
    for name in files.split_terminator('\0') {
        let relative = Path::new(name).strip_prefix(folder)?;
        if relative.components().any(|part| part.as_os_str() == "source") {
            continue;
        }
        ensure!(
            relative
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
            "Invalid runtime path {name}"
        );
        let extension = relative
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default();
        ensure!(EXTENSIONS.contains(&extension), "Unexpected runtime file {name}");
        let path = source.join(relative);
        // Git can still list deleted topic tables while the translations are unstaged.
        if languages_ready && TOPIC_TABLES.contains(&name) && !path.is_symlink() && !path.try_exists()? {
            continue;
        }
        ensure!(
            !path.is_symlink() && path.canonicalize()?.starts_with(&absolute),
            "Runtime file outside {folder} at {name}"
        );
        let output = destination.join(relative);
        fs::create_dir_all(output.parent().context("Missing runtime folder")?)?;
        fs::copy(path, output).with_context(|| format!("Cannot copy {name}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_runtime_files_are_included() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let root = workspace.path();
        let staging = root.join("staging");
        fs::create_dir_all(root.join("content/source"))?;
        fs::write(root.join("content/controls.toml"), "keyboard = true")?;
        fs::write(root.join("content/local.iso"), "private")?;
        fs::write(root.join("content/source/author.png"), "original")?;
        let files = "content/controls.toml\0content/source/author.png\0";
        copy_files(root, "content", &staging, files)?;
        assert_eq!(
            fs::read_to_string(staging.join("controls.toml"))?,
            "keyboard = true"
        );
        assert_eq!(fs::read_dir(staging)?.count(), 1);
        Ok(())
    }

    #[test]
    fn a_complete_language_set_can_replace_deleted_topic_tables_before_staging() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let root = workspace.path();
        let staging = root.join("staging");
        fs::create_dir_all(root.join("content/definitions/texts/languages"))?;
        let topics = TOPIC_TABLES.join("\0");
        let languages = LANGUAGE_TABLES.join("\0");
        let files = format!("{topics}\0{languages}\0");
        for language in LANGUAGE_TABLES {
            fs::write(root.join(language), language)?;
        }
        fs::write(root.join(TOPIC_TABLES[0]), "retained")?;
        copy_files(root, "content", &staging, &files)?;
        let texts = staging.join("definitions/texts");
        assert_eq!(fs::read_to_string(texts.join("choices.toml"))?, "retained");
        assert_eq!(fs::read_dir(texts.join("languages"))?.count(), 4);
        for language in LANGUAGE_TABLES {
            let relative = Path::new(language).strip_prefix("content")?;
            assert_eq!(fs::read_to_string(staging.join(relative))?, *language);
        }
        let missing = format!("{files}content/definitions/texts/other.toml\0");
        assert!(copy_files(root, "content", &staging, &missing).is_err());
        Ok(())
    }

    #[test]
    fn incomplete_translations_do_not_excuse_missing_topics() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let root = workspace.path();
        fs::create_dir_all(root.join("content/definitions/texts/languages"))?;
        for language in &LANGUAGE_TABLES[1..] {
            fs::write(root.join(language), language)?;
        }
        let files = format!("{}\0{}", TOPIC_TABLES[0], LANGUAGE_TABLES[1..].join("\0"));
        assert!(copy_files(root, "content", &root.join("staging"), &files).is_err());
        Ok(())
    }

    #[test]
    fn listed_images_and_escaping_paths_are_rejected() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let root = workspace.path();
        let staging = root.join("staging");
        fs::create_dir(root.join("content"))?;
        for path in [
            "content/disc.iso",
            "content/disc.zip",
            "content/disc.7z",
            "content/sys/boot.bin",
            "content/disc.rvz",
            "content/../local.toml",
        ] {
            fs::create_dir_all(root.join(path).parent().expect("a containing directory"))?;
            fs::write(root.join(path), "private")?;
            let error = copy_files(root, "content", &staging, path).expect_err("private file");
            assert!(error.to_string().contains(path));
        }
        assert!(!staging.exists());
        Ok(())
    }
}
