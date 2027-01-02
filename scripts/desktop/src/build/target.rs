use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};
use capsule_update::release::PlatformName;

use super::capture;

pub(crate) fn target(prebuilt: Option<&Path>, requested: Option<&str>) -> Result<String> {
    if let Some(target) = requested {
        return Ok(target.to_owned());
    }
    if let Some(directory) = prebuilt {
        let directory = directory.canonicalize()?;
        let parent = directory.parent().and_then(Path::file_name);
        let target = parent
            .and_then(|name| name.to_str())
            .context("Specify --target for this directory")?;
        return Ok(target.to_owned());
    }
    let version = capture(Command::new("rustc").arg("-vV"))?;
    let host = version.lines().find_map(|line| line.strip_prefix("host: "));
    Ok(host.context("rustc did not report its host target")?.to_owned())
}

pub(crate) fn platform(target: &str) -> Result<PlatformName> {
    let config = capture(Command::new("rustc").args(["--print", "cfg", "--target", target]))?;
    let field = |key: &str| -> Result<String> {
        let mut values = config.lines().filter_map(|line| line.split_once('='));
        let value = values.find_map(|(name, value)| (name == key).then_some(value));
        let value = value.with_context(|| format!("Missing {key} for {target}"))?;
        Ok(serde_json::from_str(value)?)
    };
    let system = field("target_os")?;
    let architecture = field("target_arch")?;
    ensure!(
        matches!(system.as_str(), "windows" | "macos" | "linux"),
        "Unsupported desktop target {target}"
    );
    Ok(format!("{system}-{architecture}").parse()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_target_has_the_platform_name_expected_by_the_updater() -> Result<()> {
        assert_eq!(platform(&target(None, None)?)?, PlatformName::own());
        Ok(())
    }

    #[test]
    fn prebuilt_targets_are_taken_from_the_directory_or_an_explicit_triple() -> Result<()> {
        let root = tempfile::tempdir()?;
        let release = root.path().join("aarch64-apple-darwin/release");
        std::fs::create_dir_all(&release)?;
        assert_eq!(target(Some(&release), None)?, "aarch64-apple-darwin");
        assert_eq!(
            target(Some(&release), Some("x86_64-apple-darwin"))?,
            "x86_64-apple-darwin"
        );
        Ok(())
    }
}
