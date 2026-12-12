//! Store files in a video that survives lossy re-encoding, and get them back.
//!
//! This is the engine behind the `pellicula` command and the desktop app.
//! [`ops`] holds the jobs, [`keys`] what they encrypt and decrypt with, and
//! a [`Meter`] follows a running job and can stop it.
//!
//! A program using this crate must call [`sandbox::helper`] first thing in
//! `main`, because confining FFmpeg starts the same program again.

pub mod calibrate;
pub mod doctor;
mod fetch;
mod ffmpeg;
pub mod keys;
pub mod locale;
pub mod meter;
pub mod ops;
mod padding;
mod pipe;
mod probe;
pub mod sandbox;
mod source;

pub use meter::{Cancelled, Meter, is_cancelled};
