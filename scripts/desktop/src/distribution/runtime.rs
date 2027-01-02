use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path};
use std::process::Command;

use anyhow::{Context, Result, ensure};

use crate::build::capture;

const EXTENSIONS: &[&str] = &["glb", "ico", "png", "rhai", "safetensors", "toml", "ttf", "txt"];
const LANGUAGES: &[&str] = &["de", "en", "fr", "ja"];
const TEXT_CATEGORIES: &[&str] = &[
    "choices",
    "colours",
    "controls",
    "discs",
    "fields",
    "interface",
    "movements",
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
        if folder == "content" {
            require_translations(root, &files)?;
            // Local builds can include new disc profiles before they are added to Git.
            files.push_str(&listing(&[
                "--others",
                "--exclude-standard",
                "--",
                "content/regions/gg4?08.toml",
            ])?);
        }
        copy_files(root, folder, &destination, &files)?;
    }
    Ok(())
}

fn require_translations(root: &Path, files: &str) -> Result<()> {
    let tracked: BTreeSet<_> = files.split_terminator('\0').collect();
    for category in TEXT_CATEGORIES {
        for language in LANGUAGES {
            let name = format!("content/definitions/texts/{category}/{language}.toml");
            ensure!(
                tracked.contains(name.as_str()),
                "Missing tracked translation {name}"
            );
            ensure!(root.join(&name).is_file(), "Missing translation file {name}");
        }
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
    fn every_text_category_has_a_tracked_file_for_each_language() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let root = workspace.path();
        let staging = root.join("staging");
        let mut paths = Vec::new();
        for category in TEXT_CATEGORIES {
            let folder = format!("content/definitions/texts/{category}");
            fs::create_dir_all(root.join(&folder))?;
            for language in LANGUAGES {
                let path = format!("{folder}/{language}.toml");
                fs::write(root.join(&path), &path)?;
                paths.push(path);
            }
        }
        assert_eq!(paths.len(), 28);
        let files = paths.join("\0");
        require_translations(root, &files)?;
        copy_files(root, "content", &staging, &files)?;
        for path in &paths {
            let relative = Path::new(path).strip_prefix("content")?;
            assert_eq!(fs::read_to_string(staging.join(relative))?, *path);
        }
        for path in &paths {
            let incomplete = files.replace(path, "");
            let untracked = require_translations(root, &incomplete).expect_err("not in Git");
            assert!(untracked.to_string().contains(path));
            fs::remove_file(root.join(path))?;
            let missing = require_translations(root, &files).expect_err("missing from disk");
            assert!(missing.to_string().contains(path));
            fs::write(root.join(path), path)?;
        }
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
