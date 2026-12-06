//! Turns a byte stream into video frames and back.
//!
//! [`StreamEncoder`] reads bytes and yields 1920x1080 luma frames.
//! [`StreamDecoder`] takes luma frames, in the order a video player would
//! show them, and writes the original bytes. Frames may be repeated, missing
//! or damaged within the limits of the stream's protection.
//!
//! Nothing here touches video files; frames are plain byte slices.

mod modem;
mod stream;

pub use modem::{FRAME_LEN, render};
pub use pellicula_format::Layout;
pub use stream::{
    DecodeError, DecodeStats, EncodeError, EncodeParams, StreamDecoder, StreamEncoder, stream_id_of,
};
