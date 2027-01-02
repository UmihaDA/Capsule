use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Result, ensure};
use capsule_update::release::{FileDigest, Release, ReleaseFolder, ReleasePlan, VERSION_FILE};

use super::VERSION;
use crate::build::{capture, run};

pub(super) fn check_version(binary: &Path, staging: &Path) -> Result<()> {
    let version = capture(Command::new(binary).arg("--version").current_dir(staging))?;
    ensure!(
        version.trim().ends_with(&format!(" {VERSION}")),
        "Unexpected version from {}: {version:?}",
        binary.display()
    );
    Ok(())
}

pub(super) fn write(staging: &Path, plan: &ReleasePlan<'_>, server: Option<&Path>) -> Result<()> {
    // Update preparation stays isolated from the server's live release store.
    let updates = staging.join("updates");
    if let Some(path) = server {
        let binary = path.canonicalize()?;
        check_version(&binary, staging)?;
        run(Command::new(binary)
            .current_dir(staging)
            .arg("release")
            .arg("--from")
            .arg(plan.game)
            .arg("--to")
            .arg(updates)
            .arg("--number")
            .arg(plan.number.to_string())
            .arg("--platform")
            .arg(plan.platform.to_string())
            .arg("--program")
            .arg(&plan.program))?;
    } else {
        ReleaseFolder::new(updates).add(plan)?;
    }
    verify(plan)
}

fn verify(plan: &ReleasePlan<'_>) -> Result<()> {
    let release = Release::read(&fs::read_to_string(plan.game.join(VERSION_FILE))?)?;
    ensure!(release.platform == plan.platform, "Wrong release platform");
    ensure!(release.number == plan.number, "Wrong release number");
    ensure!(release.program == plan.program, "Wrong release program");
    for (name, entry) in &release.files {
        let bytes = fs::read(plan.game.join(name))?;
        ensure!(bytes.len() as u64 == entry.size, "Wrong size for {name}");
        ensure!(FileDigest::of(&bytes) == entry.digest, "Wrong SHA-256 for {name}");
    }
    println!("Verified {} files for {}", release.files.len(), release.platform);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prebuilt_manifest_describes_the_target_and_detects_changed_files() -> Result<()> {
        let staging = tempfile::tempdir()?;
        let game = staging.path().join("game");
        fs::create_dir(&game)?;
        let plan = ReleasePlan {
            game: &game,
            platform: "macos-aarch64".parse()?,
            program: "capsule".to_owned(),
            number: "2027.1.2.1".parse()?,
        };
        fs::write(game.join("capsule"), "game")?;
        write(staging.path(), &plan, None)?;
        fs::write(game.join("capsule"), "edit")?;
        assert!(verify(&plan).is_err());
        Ok(())
    }
}
