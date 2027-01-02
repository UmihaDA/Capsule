//! Native checks and Cargo output discovery.

mod target;

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, ensure};

pub(super) use target::{platform, target};

fn cargo(root: &Path) -> Command {
    let mut command = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command.current_dir(root);
    command
}

pub(super) fn native(root: &Path, target: &str) -> Result<PathBuf> {
    if env::var_os("CAPSULE_TEST_DISCS").is_none_or(|paths| paths.is_empty()) {
        println!("CAPSULE_TEST_DISCS is unset. Real disc tests have no input.");
    }
    let check = |command: &str, arguments: &[&str]| {
        let mut step = cargo(root);
        step.arg(command);
        if command != "fmt" {
            step.args(["--locked", "--release", "--target", target]);
        }
        run(step.args(arguments))
    };
    check("fmt", &["--all", "--", "--check"])?;
    check(
        "clippy",
        &["--workspace", "--all-targets", "--", "-D", "warnings"],
    )?;
    check("test", &["--workspace", "--no-fail-fast"])?;
    check("build", &["-p", "capsule_game", "-p", "capsule_server"])?;

    let metadata = capture(cargo(root).args(["metadata", "--locked", "--no-deps", "--format-version", "1"]))?;
    let workspace: serde_json::Value = serde_json::from_str(&metadata)?;
    let directory = workspace["target_directory"]
        .as_str()
        .context("Missing Cargo target directory")?;
    Ok(Path::new(directory).join(target).join("release"))
}

pub(crate) fn run(command: &mut Command) -> Result<()> {
    println!("Running {command:?}");
    let status = command
        .status()
        .with_context(|| format!("Cannot start {command:?}"))?;
    ensure!(status.success(), "{command:?} exited with {status}");
    Ok(())
}

pub(crate) fn capture(command: &mut Command) -> Result<String> {
    let output = command
        .output()
        .with_context(|| format!("Cannot start {command:?}"))?;
    ensure!(
        output.status.success(),
        "{command:?} exited with {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).with_context(|| format!("Non UTF-8 output from {command:?}"))
}
