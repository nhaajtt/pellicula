//! The on-video data format of pellicula.
//!
//! This crate defines the bytes that go into a frame and how they are
//! checked and repaired. It knows nothing about pixels, files or keys.

pub mod crc;
pub mod frame;
pub mod group;
pub mod header;
pub mod header2;
pub mod layout;
pub mod layout2;

pub use frame::FrameError;
pub use group::GroupError;
pub use header::{Header, HeaderError};
pub use layout::Layout;
