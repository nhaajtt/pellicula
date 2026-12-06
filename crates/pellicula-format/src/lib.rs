//! The on-video data format of pellicula.
//!
//! This crate defines the bytes that go into a frame and how they are checked.
//! It knows nothing about pixels, files or keys.

pub mod crc;
pub mod header;

pub use header::{Header, HeaderError};
