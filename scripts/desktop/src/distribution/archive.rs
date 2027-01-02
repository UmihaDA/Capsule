use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;

use anyhow::Result;
use flate2::Compression;
use flate2::write::GzEncoder;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const PROGRAM_MODE: u32 = 0o755;
const CONTENT_MODE: u32 = 0o644;

pub(super) fn write(folder: &Path, program: &Path, output: &Path) -> Result<()> {
    let sink = BufWriter::new(File::create_new(output)?);
    let entries = WalkDir::new(folder).sort_by_file_name().into_iter();
    if output.extension().is_some_and(|extension| extension == "zip") {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let mut archive = ZipWriter::new(sink);
        for entry in entries {
            let entry = entry?;
            if entry.file_type().is_file() {
                archive.start_file_from_path(entry.path().strip_prefix(folder)?, options)?;
                io::copy(&mut File::open(entry.path())?, &mut archive)?;
            }
        }
        archive.finish()?.flush()?;
    } else {
        let mut archive = tar::Builder::new(GzEncoder::new(sink, Compression::default()));
        for entry in entries {
            let entry = entry?;
            if entry.file_type().is_file() {
                let mut header = tar::Header::new_gnu();
                header.set_size(entry.metadata()?.len());
                let mode = if entry.path() == program {
                    PROGRAM_MODE
                } else {
                    CONTENT_MODE
                };
                header.set_mode(mode);
                archive.append_data(
                    &mut header,
                    entry.path().strip_prefix(folder)?,
                    File::open(entry.path())?,
                )?;
            }
        }
        archive.into_inner()?.finish()?.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::Read;
    use std::path::PathBuf;

    use flate2::read::GzDecoder;

    use super::*;

    fn client(folder: &Path, name: &str) -> Result<PathBuf> {
        fs::create_dir_all(folder.join("content"))?;
        fs::write(folder.join("content/controls.toml"), "keyboard = true")?;
        let program = folder.join(name);
        fs::write(&program, "game")?;
        Ok(program)
    }

    #[test]
    fn only_the_program_is_executable_on_unix() -> Result<()> {
        let staging = tempfile::tempdir()?;
        let folder = staging.path().join("client");
        let program = client(&folder, "capsule")?;
        let bundle = staging.path().join("game.tar.gz");
        write(&folder, &program, &bundle)?;
        let mut archive = tar::Archive::new(GzDecoder::new(File::open(bundle)?));
        let mut modes = BTreeMap::new();
        for entry in archive.entries()? {
            let mut entry = entry?;
            let path = entry.path()?.into_owned();
            let mut contents = Vec::new();
            entry.read_to_end(&mut contents)?;
            assert_eq!(contents, fs::read(folder.join(&path))?);
            modes.insert(path, entry.header().mode()?);
        }
        assert_eq!(modes[Path::new("capsule")], 0o755);
        assert_eq!(modes[Path::new("content/controls.toml")], 0o644);
        Ok(())
    }

    #[test]
    fn zip_paths_are_relative_and_use_forward_slashes() -> Result<()> {
        let staging = tempfile::tempdir()?;
        let folder = staging.path().join("client");
        let program = client(&folder, "capsule.exe")?;
        let bundle = staging.path().join("game.zip");
        write(&folder, &program, &bundle)?;
        let mut archive = zip::ZipArchive::new(File::open(bundle)?)?;
        assert_eq!(archive.len(), 2);
        for path in ["capsule.exe", "content/controls.toml"] {
            let mut contents = Vec::new();
            archive.by_name(path)?.read_to_end(&mut contents)?;
            assert_eq!(contents, fs::read(folder.join(path))?);
        }
        Ok(())
    }
}
