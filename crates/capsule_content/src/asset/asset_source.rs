use std::collections::BTreeSet;
use std::io;
use std::sync::{PoisonError, RwLock};

use capsule_disc::archive::{AfsArchive, AfsEntry};
use capsule_disc::container::{PzzContainer, decompress};
use capsule_model::DecodeError;
use capsule_model::source::{Decode, SourceFile};

use super::{
    AssetContainer, AssetEdit, AssetError, AssetFolder, AssetName, AssetNeighbours, AssetOrigin, AssetReader,
    AssetReference, DiscAssets, EditFile,
};
use crate::folder::ContentFolder;

/// Reads assets, the files of the mods hiding those of the disc.
#[derive(Debug)]
pub struct AssetSource {
    disc: DiscAssets,
    /// The folders of the mods, to which the game adds the one of a mod it makes.
    folders: RwLock<Vec<AssetFolder>>,
}

impl AssetSource {
    /// Reads from a disc, with no mod.
    #[must_use]
    pub const fn new(disc: DiscAssets) -> Self {
        Self {
            disc,
            folders: RwLock::new(Vec::new()),
        }
    }

    /// Adds the folders of mods, the last one winning.
    #[must_use]
    pub fn with_folders(self, folders: impl IntoIterator<Item = AssetFolder>) -> Self {
        for folder in folders {
            self.join(folder);
        }
        self
    }

    /// Adds the folder of a mod that has just been made, which wins over the others, unless it is already there.
    pub fn join(&self, folder: AssetFolder) {
        let mut folders = self.folders.write().unwrap_or_else(PoisonError::into_inner);
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }

    /// The folders of the mods, the last one winning.
    #[must_use]
    pub fn folders(&self) -> Vec<AssetFolder> {
        let folders = self.folders.read().unwrap_or_else(PoisonError::into_inner);
        folders.clone()
    }

    /// The disc of the player.
    #[must_use]
    pub const fn disc(&self) -> &DiscAssets {
        &self.disc
    }

    /// Whether a mod or the disc has a file.
    #[must_use]
    pub fn contains(&self, name: &AssetName) -> bool {
        let mut folders = self.folders().into_iter();
        self.disc.entry(name.as_str()).is_some()
            || folders.any(|AssetFolder { folder, .. }| folder.contains(name.as_str()))
    }

    /// Whether no mod has a file of this name, which can only come from the disc.
    #[must_use]
    pub fn is_only_on_disc(&self, name: &AssetName) -> bool {
        let mut folders = self.folders().into_iter();
        !folders.any(|AssetFolder { folder, .. }| folder.contains(name.as_str()))
    }

    /// Whether the file of this name comes from a mod that is only in memory.
    #[must_use]
    pub fn is_carried(&self, name: &AssetName) -> bool {
        let folders = self.folders().into_iter().rev();
        let mut holders = folders.filter(|AssetFolder { folder, .. }| folder.contains(name.as_str()));
        holders
            .next()
            .is_some_and(|holder| holder.folder.on_disk().is_none())
    }

    /// Names of the files in the archives of the disc.
    pub fn disc_names(&self) -> impl Iterator<Item = &str> {
        let entries = self.disc.archives.iter().flat_map(AfsArchive::entries);
        entries.map(|entry| entry.name.as_str())
    }

    /// Names of the files of the mods, in the order of the names.
    ///
    /// # Errors
    /// Fails when a folder cannot be read.
    pub fn modified_names(&self) -> Result<BTreeSet<AssetName>, AssetError> {
        let mut names = BTreeSet::new();
        for AssetFolder { folder, .. } in self.folders() {
            // Some mods have no file.
            if !folder.exists() {
                continue;
            }
            let paths = folder.paths().map_err(|source| AssetError::Unreadable {
                path: folder.path_of(""),
                source,
            })?;
            names.extend(
                paths
                    .into_iter()
                    .filter_map(|path| AssetName::try_from(path).ok()),
            );
        }
        Ok(names)
    }

    /// Reads an asset.
    ///
    /// # Errors
    /// Fails when the file is missing, unreadable or damaged.
    pub fn read(&self, asset: &AssetReference) -> Result<Vec<u8>, AssetError> {
        self.read_with_origin(asset).map(|(content, _)| content)
    }

    /// What the mods change in the model of a file, in the order it is changed.
    ///
    /// # Errors
    /// Fails when the changes of a mod cannot be read.
    pub fn edits(&self, asset: &AssetReference) -> Result<Vec<AssetEdit>, AssetError> {
        let edits =
            self.folders()
                .into_iter()
                .filter_map(
                    |AssetFolder { owner, folder }| match EditFile::of(folder, asset).read() {
                        Ok(edit) => edit.map(|edit| Ok(AssetEdit { owner, edit })),
                        Err(source) => Some(Err(AssetError::EditFile {
                            asset: asset.clone(),
                            owner,
                            source: Box::new(source),
                        })),
                    },
                );
        edits.collect()
    }

    /// Reads and decodes an asset, whichever format it has, with what the mods change in its model.
    ///
    /// # Errors
    /// Fails when the file or one it names is missing, unreadable or damaged, or when the changes do not fit it.
    pub fn decode<T: Decode>(&self, asset: &AssetReference) -> Result<T, AssetError> {
        self.decode_edited(asset, &self.edits(asset)?)
    }

    /// Reads and decodes an asset, whichever format it has, with some changes of its model.
    ///
    /// # Errors
    /// Fails when the file or one it names is missing, unreadable or damaged, or when the changes do not fit it.
    pub fn decode_edited<T: Decode>(
        &self,
        asset: &AssetReference,
        edits: &[AssetEdit],
    ) -> Result<T, AssetError> {
        let (content, origin) = self.read_with_origin(asset)?;
        let neighbours = AssetNeighbours {
            assets: self,
            name: &asset.file,
        };
        let file = SourceFile {
            content: &content,
            neighbours: &neighbours,
            edits: &edits.iter().map(|edit| &edit.edit).collect::<Vec<_>>(),
        };
        T::decode(&file).map_err(|source| match source {
            DecodeError::Edit { position, source } => AssetError::Edit {
                asset: asset.clone(),
                owner: edits.get(position).map_or(origin, |edit| edit.owner.clone()),
                source: Box::new(source),
            },
            _ if asset.entry.is_none() && PzzContainer::parse(content).is_ok() => AssetError::MissingEntry {
                name: asset.file.clone(),
                origin,
            },
            source => AssetError::Content {
                asset: asset.clone(),
                origin,
                source: Box::new(source),
            },
        })
    }

    /// Opens a file that contains other files.
    ///
    /// # Errors
    /// Fails when the file is missing, unreadable or damaged.
    pub fn open_container(&self, name: &AssetName) -> Result<AssetContainer, AssetError> {
        let (file, origin) = self.read_file(name)?;
        AssetContainer::parse(name.clone(), origin, file)
    }

    /// Opens a long file, to read it part after part as it is stored.
    ///
    /// # Errors
    /// Fails when the file is missing or cannot be opened.
    pub fn open(&self, name: &AssetName) -> Result<AssetReader<'_>, AssetError> {
        if let Some((file, _)) = self.modified(name, ContentFolder::open)? {
            return Ok(AssetReader::of_file(file));
        }
        let entry = self.disc_entry(name)?;
        Ok(AssetReader::of_disc(&self.disc.image, entry.offset, entry.size))
    }

    fn read_with_origin(&self, asset: &AssetReference) -> Result<(Vec<u8>, AssetOrigin), AssetError> {
        let (file, origin) = self.read_file(&asset.file)?;
        let name = asset.file.clone();
        if let Some(entry) = asset.entry {
            let content = AssetContainer::parse(name, origin.clone(), file)?.read(entry)?;
            return Ok((content, origin));
        }
        // A mod can put a file of another format under the name of a compressed one.
        if !name.is_compressed() || (origin != AssetOrigin::Disc && SourceFile::is_marked(&file)) {
            return Ok((file, origin));
        }
        match decompress(&file) {
            Ok(content) => Ok((content, origin)),
            Err(source) => Err(AssetError::Compression { name, origin, source }),
        }
    }

    fn read_file(&self, name: &AssetName) -> Result<(Vec<u8>, AssetOrigin), AssetError> {
        if let Some(file) = self.modified(name, ContentFolder::read)? {
            return Ok(file);
        }
        let entry = self.disc_entry(name)?;
        let content = self.disc.image.read(entry.offset, entry.size);
        let content = content.map_err(|source| AssetError::Disc {
            name: name.clone(),
            source: Box::new(source),
        })?;
        Ok((content, AssetOrigin::Disc))
    }

    /// What is read from the file of the last mod that has it, if any, and this mod.
    fn modified<T>(
        &self,
        name: &AssetName,
        read: impl Fn(&ContentFolder, &str) -> io::Result<T>,
    ) -> Result<Option<(T, AssetOrigin)>, AssetError> {
        for AssetFolder { owner, folder } in self.folders().into_iter().rev() {
            match read(&folder, name.as_str()) {
                Ok(content) => {
                    return Ok(Some((content, owner)));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(source) => {
                    return Err(AssetError::Unreadable {
                        path: folder.path_of(name.as_str()),
                        source,
                    });
                }
            }
        }
        Ok(None)
    }

    fn disc_entry(&self, name: &AssetName) -> Result<&AfsEntry, AssetError> {
        let entry = self.disc.entry(name.as_str());
        entry.ok_or_else(|| AssetError::Missing { name: name.clone() })
    }
}
