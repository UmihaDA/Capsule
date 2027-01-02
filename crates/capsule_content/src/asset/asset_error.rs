use std::io;
use std::path::PathBuf;

use capsule_disc::container::{CompressionError, PzzContainerError};
use capsule_disc::image::DiscImageError;
use capsule_model::DecodeError;
use capsule_model::edit::ModelEditError;
use thiserror::Error;

use super::{AssetName, AssetOrigin, AssetReference, EditFileError};

/// Why an asset cannot be read.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum AssetError {
    /// Neither the disc nor a mod has the file.
    #[error("no mod and no disc has the file `{name}`")]
    Missing {
        /// The file.
        name: AssetName,
    },
    /// The file of a mod cannot be read.
    #[error("cannot read `{path}`", path = path.display())]
    Unreadable {
        /// The file.
        path: PathBuf,
        /// The failure.
        #[source]
        source: io::Error,
    },
    /// The disc cannot be read.
    #[error("cannot read `{name}` from the disc")]
    Disc {
        /// The file.
        name: AssetName,
        /// The failure.
        #[source]
        source: Box<DiscImageError>,
    },
    /// The compressed file is damaged.
    #[error("cannot expand `{name}` of {origin}")]
    Compression {
        /// The file.
        name: AssetName,
        /// Where it comes from.
        origin: AssetOrigin,
        /// The failure.
        #[source]
        source: CompressionError,
    },
    /// The container is damaged or lacks the file.
    #[error("cannot open `{name}` of {origin}")]
    Container {
        /// The container.
        name: AssetName,
        /// Where it comes from.
        origin: AssetOrigin,
        /// The failure.
        #[source]
        source: PzzContainerError,
    },
    /// The file is a container, and nothing tells which of its files is meant.
    #[error("`{name}` of {origin} holds several files: `entry` must tell which one")]
    MissingEntry {
        /// The container.
        name: AssetName,
        /// Where it comes from.
        origin: AssetOrigin,
    },
    /// The file is damaged, or not of the kind that is needed.
    #[error("cannot understand {asset} of {origin}")]
    Content {
        /// The file.
        asset: AssetReference,
        /// Where it comes from.
        origin: AssetOrigin,
        /// The failure.
        #[source]
        source: Box<DecodeError>,
    },
    /// What a mod changes in the model cannot be read.
    #[error("cannot read what {owner} changes in {asset}")]
    EditFile {
        /// The file.
        asset: AssetReference,
        /// Whose changes they are.
        owner: AssetOrigin,
        /// The failure.
        #[source]
        source: Box<EditFileError>,
    },
    /// What a mod changes in the model was made on another one.
    #[error("{owner} cannot change {asset}")]
    Edit {
        /// The file.
        asset: AssetReference,
        /// Whose changes they are.
        owner: AssetOrigin,
        /// The failure.
        #[source]
        source: Box<ModelEditError>,
    },
}
