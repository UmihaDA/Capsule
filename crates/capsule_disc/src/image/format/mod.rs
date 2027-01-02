//! The formats an image can be stored in.

mod block_format;
mod ciso_format;
mod gcz_format;
mod image_reader;
mod junk_generator;
mod packing;
mod rvz_format;
mod storage;

pub(super) use image_reader::ImageReader;
pub(super) use storage::{Storage, length, read_at};
