//! Staging, release manifests and self-contained desktop archives.

mod archive;
mod manifest;
mod runtime;

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use capsule_update::release::{FileDigest, PlatformName, ReleasePlan, VersionNumber};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAC_CONTENTS: &str = "Capsule.app/Contents";

pub(super) fn package(
    root: &Path,
    staging: &Path,
    binaries: &Path,
    platform: &PlatformName,
    number: VersionNumber,
    native: bool,
    host_server: Option<&Path>,
) -> Result<PathBuf> {
    let name = platform.to_string();
    let windows = name.starts_with("windows-");
    let game = staging.join("game");
    let server = staging.join("server");
    let bundles = staging.join("bundles");
    let client = if name.starts_with("macos-") {
        let contents = game.join(MAC_CONTENTS);
        fs::create_dir_all(&contents)?;
        fs::write(contents.join("Info.plist"), app_properties())?;
        contents.join("MacOS")
    } else {
        game.clone()
    };
    fs::create_dir_all(&client)?;
    fs::create_dir(&server)?;
    fs::create_dir(&bundles)?;

    let extension = if windows { ".exe" } else { "" };
    let executable = format!("capsule{extension}");
    let service = format!("capsule-server{extension}");
    let program = client.join(&executable);
    let daemon = server.join(&service);
    fs::copy(binaries.join(&executable), &program)?;
    fs::copy(binaries.join(service), &daemon)?;
    runtime::stage(root, &client, &server)?;

    let plan = ReleasePlan {
        game: &client,
        number,
        platform: platform.clone(),
        program: executable,
    };
    let server_command = if native {
        manifest::check_version(&program, staging)?;
        Some(daemon.as_path())
    } else {
        host_server
    };
    manifest::write(staging, &plan, server_command)?;

    let suffix = if windows { ".zip" } else { ".tar.gz" };
    // Pterodactyl's installation script downloads this exact name.
    let server_platform = if name == "linux-x86_64" { "Linux" } else { &name };
    let archives = [
        (format!("Capsule-{name}{suffix}"), game, program),
        (
            format!("Capsule-Server-{server_platform}{suffix}"),
            server,
            daemon,
        ),
    ];
    let mut checksums = String::new();
    for (filename, folder, executable) in archives {
        println!("Archiving {filename}");
        let path = bundles.join(&filename);
        archive::write(&folder, &executable, &path)?;
        writeln!(checksums, "{}  {filename}", FileDigest::of(&fs::read(path)?))?;
    }
    fs::write(bundles.join("SHA256SUMS"), &checksums)?;
    print!("{checksums}");
    Ok(bundles)
}

fn app_properties() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>capsule</string>
    <key>CFBundleName</key><string>Capsule</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>{VERSION}</string>
    <key>CFBundleVersion</key><string>{VERSION}</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
"#
    )
}
