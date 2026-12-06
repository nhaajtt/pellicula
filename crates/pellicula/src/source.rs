//! The byte stream stored in a video, as a reader.

use std::ffi::OsStr;
use std::io::{self, Read};
use std::path::Path;

use anyhow::Result;
use pellicula_codec::{DecodeStats, FRAME_LEN, StreamDecoder};

use crate::ffmpeg::VideoReader;

/// Pulls frames from a video as bytes are asked for, so memory use does not
/// grow with the video.
pub(crate) struct VideoSource {
    video: Option<VideoReader>,
    decoder: Option<StreamDecoder<Vec<u8>>>,
    frame: Vec<u8>,
    ready: Vec<u8>,
    at: usize,
    stats: Option<DecodeStats>,
}

impl VideoSource {
    pub(crate) fn open(ffmpeg: &OsStr, input: &Path) -> Result<Self> {
        Ok(Self {
            video: Some(VideoReader::open(ffmpeg, input)?),
            decoder: Some(StreamDecoder::new(Vec::new())),
            frame: vec![0; FRAME_LEN],
            ready: Vec::new(),
            at: 0,
            stats: None,
        })
    }

    /// Decode more of the video into `ready`. Returns `false` at the end.
    fn refill(&mut self) -> io::Result<bool> {
        self.ready.clear();
        self.at = 0;
        let (Some(video), Some(decoder)) = (&mut self.video, &mut self.decoder) else {
            return Ok(false);
        };
        if video.read(&mut self.frame).map_err(io::Error::other)? {
            decoder.push_frame(&self.frame).map_err(io::Error::other)?;
            std::mem::swap(&mut self.ready, decoder.get_mut());
            return Ok(true);
        }
        // End of the video: the stream must be complete, and FFmpeg content.
        if let Some(decoder) = self.decoder.take() {
            let (rest, stats) = decoder.finish().map_err(io::Error::other)?;
            self.ready = rest;
            self.stats = Some(stats);
        }
        if let Some(video) = self.video.take() {
            video.finish().map_err(io::Error::other)?;
        }
        Ok(true)
    }

    /// Confirm that everything was consumed and report what was seen.
    pub(crate) fn finish(mut self) -> Result<DecodeStats> {
        let mut extra = [0u8; 1];
        anyhow::ensure!(self.read(&mut extra)? == 0, "unexpected data after the end of the stream");
        self.stats.ok_or_else(|| anyhow::anyhow!("the video was not read to its end"))
    }
}

impl Read for VideoSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.at == self.ready.len() {
            if !self.refill()? {
                return Ok(0);
            }
        }
        let rest = &self.ready[self.at..];
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        self.at += n;
        Ok(n)
    }
}
