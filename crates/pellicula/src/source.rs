//! The byte stream stored in a video, as a reader.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::path::PathBuf;

use anyhow::{Result, ensure};
use pellicula_codec::{DecodeStats, FRAME_LEN, StreamDecoder};

use crate::ffmpeg::VideoReader;
use crate::meter::Meter;
use crate::probe;

/// Pulls frames from a video as bytes are asked for, so memory use does not
/// grow with the video.
pub(crate) struct VideoSource<'m> {
    ffmpeg: OsString,
    meter: &'m Meter,
    /// Videos not opened yet.
    rest: VecDeque<PathBuf>,
    video: Option<VideoReader>,
    decoder: Option<StreamDecoder<Vec<u8>>>,
    frame: Vec<u8>,
    ready: Vec<u8>,
    at: usize,
    stats: Option<DecodeStats>,
}

impl<'m> VideoSource<'m> {
    /// Read `inputs` one after the other as a single stream, counting video
    /// frames on `meter` and stopping when it is cancelled.
    pub(crate) fn open(ffmpeg: &OsStr, inputs: &[PathBuf], meter: &'m Meter) -> Result<Self> {
        for input in inputs {
            ensure!(input.is_file(), "{} is not a file", input.display());
        }
        let counts: Option<Vec<u64>> =
            inputs.iter().map(|input| probe::frame_count(ffmpeg, input)).collect();
        if let Some(total) = counts.map(|counts| counts.iter().sum()) {
            meter.set_total(total);
        }
        let mut rest: VecDeque<PathBuf> = inputs.iter().cloned().collect();
        let first = rest.pop_front().ok_or_else(|| anyhow::anyhow!("no video given"))?;
        Ok(Self {
            ffmpeg: ffmpeg.to_owned(),
            meter,
            rest,
            video: Some(VideoReader::open(ffmpeg, &first)?),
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
        loop {
            let (Some(video), Some(decoder)) = (&mut self.video, &mut self.decoder) else {
                return Ok(false);
            };
            self.meter.check()?;
            if video.read(&mut self.frame).map_err(io::Error::other)? {
                self.meter.add(1);
                decoder.push_frame(&self.frame).map_err(io::Error::other)?;
                std::mem::swap(&mut self.ready, decoder.get_mut());
                return Ok(true);
            }
            let ended = self.video.take();
            if let Some(next) = self.rest.pop_front() {
                if let Some(ended) = ended {
                    ended.finish().map_err(io::Error::other)?;
                }
                self.video =
                    Some(VideoReader::open(&self.ffmpeg, &next).map_err(io::Error::other)?);
                continue;
            }
            // End of the last video: the stream must be complete, and FFmpeg content.
            if let Some(decoder) = self.decoder.take() {
                let (rest, stats) = decoder.finish().map_err(io::Error::other)?;
                self.ready = rest;
                self.stats = Some(stats);
            }
            if let Some(ended) = ended {
                ended.finish().map_err(io::Error::other)?;
            }
            return Ok(true);
        }
    }

    /// Confirm that everything was consumed and report what was seen.
    pub(crate) fn finish(mut self) -> Result<DecodeStats> {
        let mut extra = [0u8; 1];
        ensure!(self.read(&mut extra)? == 0, "unexpected data after the end of the stream");
        self.stats.ok_or_else(|| anyhow::anyhow!("the video was not read to its end"))
    }
}

impl Read for VideoSource<'_> {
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
