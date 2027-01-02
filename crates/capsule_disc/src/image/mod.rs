//! The disc image and its file system.

mod disc_file;
mod disc_image;
mod disc_image_error;
mod disc_reader;
mod format;
mod source;

#[cfg(test)]
mod fixtures;

pub use disc_file::DiscFile;
pub use disc_image::DiscImage;
pub use disc_image_error::DiscImageError;
pub use source::{DISC_EXTENSIONS, DiscLimits, SevenZipError};
