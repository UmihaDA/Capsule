//! Native checks and Cargo output discovery.

mod target;

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;

use anyhow::{Context, Result, ensure};

pub(super) use target::{platform, target};

// Disc tests can each keep several running games and their models in memory.
const MAX_DISC_TESTS: usize = 4;
// Simulations also distribute work across a shared Rayon pool.
const MAX_DISC_WORKERS: usize = 8;

fn disc_workers(step: &mut Command, available: usize, configured: impl Fn(&str) -> bool) {
    for (name, limit) in [
        ("RUST_TEST_THREADS", MAX_DISC_TESTS),
        ("RAYON_NUM_THREADS", MAX_DISC_WORKERS),
    ] {
        if available > limit && !configured(name) {
            step.env(name, limit.to_string());
        }
    }
}

fn cargo(root: &Path) -> Command {
    let mut command = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command.current_dir(root);
    command
}

pub(super) fn native(root: &Path, target: &str) -> Result<PathBuf> {
    let has_discs = env::var_os("CAPSULE_TEST_DISCS").is_some_and(|paths| !paths.is_empty());
    if !has_discs {
        println!("CAPSULE_TEST_DISCS is unset. Real disc tests have no input.");
    }
    let check = |command: &str, arguments: &[&str]| {
        let mut step = cargo(root);
        step.arg(command);
        if command != "fmt" {
            step.args(["--locked", "--release", "--target", target]);
        }
        if command == "test" && has_discs {
            let available = thread::available_parallelism().map_or(1, usize::from);
            disc_workers(&mut step, available, |name| env::var_os(name).is_some());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disc_tests_respect_existing_worker_limits() {
        let mut step = Command::new("cargo");
        disc_workers(&mut step, 32, |name| name == "RUST_TEST_THREADS");
        let mut changes = step.get_envs();
        let (name, count) = changes.next().expect("a limit on the simulation pool");
        assert_eq!(name, "RAYON_NUM_THREADS");
        assert_eq!(
            count.expect("worker count"),
            MAX_DISC_WORKERS.to_string().as_str()
        );
        assert!(changes.next().is_none());
    }

    #[test]
    fn a_small_machine_does_not_gain_extra_workers() {
        let mut step = Command::new("cargo");
        disc_workers(&mut step, 2, |_| false);
        assert!(step.get_envs().next().is_none());
    }
}
