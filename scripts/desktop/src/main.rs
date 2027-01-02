//! Builds and checks the desktop game and server, then packages both for one target.

mod build;
mod distribution;

use std::path::{Path, PathBuf};
use std::{env, fs};

use anyhow::{Context, Result, ensure};
use capsule_update::release::VersionNumber;
use clap::Parser;

/// Test and package Capsule on this computer, or package a prebuilt desktop target.
#[derive(Parser)]
#[command(version)]
struct Options {
    /// Release number in year.month.day.sequence order.
    #[arg(long, env = "CAPSULE_DESKTOP_NUMBER")]
    number: VersionNumber,
    /// Parent of the platform directory.
    #[arg(long, env = "CAPSULE_DESKTOP_OUTPUT", default_value = "target/dist")]
    output: PathBuf,
    /// Directory holding the game and server binaries. Skips native compilation and tests.
    #[arg(long, env = "CAPSULE_DESKTOP_PREBUILT")]
    prebuilt: Option<PathBuf>,
    /// Rust target triple, inferred from the parent of the prebuilt directory by default.
    #[arg(long, env = "CAPSULE_DESKTOP_TARGET", requires = "prebuilt")]
    target: Option<String>,
    /// Native server to prepare the update manifest for a cross-compiled client.
    #[arg(long, env = "CAPSULE_DESKTOP_HOST_SERVER", requires = "prebuilt")]
    host_server: Option<PathBuf>,
}

fn main() -> Result<()> {
    let options = Options::parse();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let output = env::current_dir()?.join(&options.output);
    let target = build::target(options.prebuilt.as_deref(), options.target.as_deref())?;
    let platform = build::platform(&target)?;
    let destination = output.join(platform.to_string());
    ensure!(
        !destination.try_exists()?,
        "{} already exists. Choose another --output directory.",
        destination.display()
    );
    println!(
        "Capsule {} for {target}, release {}",
        env!("CARGO_PKG_VERSION"),
        options.number
    );
    let binaries = match &options.prebuilt {
        Some(directory) => directory
            .canonicalize()
            .context("Cannot open prebuilt directory")?,
        None => build::native(&root, &target)?,
    };
    fs::create_dir_all(&output)?;
    let staging = tempfile::tempdir_in(output)?;
    let bundles = distribution::package(
        &root,
        staging.path(),
        &binaries,
        &platform,
        options.number,
        options.prebuilt.is_none(),
        options.host_server.as_deref(),
    )?;
    publish(&bundles, &destination)
        .with_context(|| format!("Cannot place bundles in {}", destination.display()))?;
    println!("Packages written to {}", destination.display());
    Ok(())
}

/// Windows may briefly keep a handle on a newly closed archive.
fn publish(bundles: &Path, destination: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::{io::ErrorKind, thread, time::Duration};

        const RETRY_DELAYS_MS: [u64; 5] = [50, 100, 200, 400, 800];
        for delay in RETRY_DELAYS_MS {
            match fs::rename(bundles, destination) {
                Err(error) if error.kind() == ErrorKind::PermissionDenied && !destination.try_exists()? => {
                    thread::sleep(Duration::from_millis(delay));
                }
                result => return result,
            }
        }
    }
    fs::rename(bundles, destination)
}
