//! Finding the fastest settings a video host leaves readable.
//!
//! `make` writes one video holding a short stream for each setting. After it
//! has been through a host, `read` reports which of them survived.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{self, Read};
use std::path::Path;

use anyhow::{Context, Result, bail};
use pellicula_codec::{DecodeStats, EncodeParams, FRAME_LEN, Layout, StreamDecoder, StreamEncoder};

use crate::ffmpeg::{VideoReader, VideoWriter};

/// Frames per group, as `encode` uses by default.
const GROUP_DATA: u8 = 223;
const GROUP_PARITY: u8 = 32;
/// Start of the stream id of every probe stream; the last two bytes are the
/// position in [`SETTINGS`] and the hold.
const TAG: [u8; 6] = *b"PLcal\x01";

/// One candidate: cell edge, hold, and how to ask `encode` for it.
struct Setting {
    cell: u8,
    hold: u8,
    flags: &'static str,
}

/// From the most robust to the fastest.
const SETTINGS: [Setting; 5] = [
    Setting { cell: 16, hold: 1, flags: "--cell 16 --hold 1" },
    Setting { cell: 8, hold: 3, flags: "--preset safe" },
    Setting { cell: 8, hold: 1, flags: "--preset balanced" },
    Setting { cell: 4, hold: 2, flags: "--cell 4 --hold 2" },
    Setting { cell: 4, hold: 1, flags: "--preset fast" },
];

/// Bytes that look random, the same on every run.
struct Noise(u64);

impl Read for Noise {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        for byte in buf.iter_mut() {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            *byte = self.0.to_le_bytes()[0];
        }
        Ok(buf.len())
    }
}

/// Stored bytes per second of video, parity and hold accounted for.
fn rate(layout: Layout, hold: u8, fps: u8) -> u64 {
    let per_second = u64::try_from(layout.payload_len()).unwrap_or(u64::MAX) * u64::from(fps);
    per_second * u64::from(GROUP_DATA)
        / (u64::from(GROUP_DATA) + u64::from(GROUP_PARITY))
        / u64::from(hold)
}

/// Write the probe video: `seconds` of every setting, one after the other.
/// Returns what to do next, for people.
///
/// # Errors
///
/// When the video cannot be written.
pub fn make(ffmpeg: &OsStr, output: &Path, seconds: u8, fps: u8, crf: u8) -> Result<String> {
    let mut video = VideoWriter::create(ffmpeg, output, crf, fps, None)?;
    for (index, setting) in (0u8..).zip(&SETTINGS) {
        let layout = Layout::from_profile(setting.cell).context("unsupported cell size")?;
        // Whole groups plus one short one, like a real stream.
        let frames = u64::from(seconds) * u64::from(fps) / u64::from(setting.hold);
        let group = u64::from(GROUP_DATA) + u64::from(GROUP_PARITY);
        let parity = frames.div_ceil(group) * u64::from(GROUP_PARITY);
        let data = frames.saturating_sub(parity).max(1);
        let bytes = data * u64::try_from(layout.payload_len())?;

        let mut stream_id = [0u8; 8];
        stream_id[..6].copy_from_slice(&TAG);
        stream_id[6] = index;
        stream_id[7] = setting.hold;
        let params =
            EncodeParams { layout, group_data: GROUP_DATA, group_parity: GROUP_PARITY, stream_id };
        let noise = Noise(0x9E37_79B9_7F4A_7C15 ^ u64::from(index)).take(bytes);
        let mut encoder = StreamEncoder::new(noise, params)?;
        while let Some(luma) = encoder.next_frame()? {
            for _ in 0..setting.hold {
                video.write(&luma)?;
            }
        }
    }
    video.finish()?;
    let total = u64::from(seconds) * u64::try_from(SETTINGS.len())?;
    Ok(format!(
        "{total} s probe at {fps} frames per second\n\
         upload it, download each quality you care about (`pellicula fetch`),\n\
         then run `pellicula calibrate read <download> --fps {fps}`"
    ))
}

/// How one probe stream came back.
enum Outcome {
    Decoded(DecodeStats),
    Lost(String),
}

/// Read a probe video that has been through a host and report on every
/// setting, ending with the fastest one to use.
///
/// # Errors
///
/// When the video cannot be read at all.
pub fn read(ffmpeg: &OsStr, input: &Path, fps: u8) -> Result<String> {
    anyhow::ensure!(input.is_file(), "{} is not a file", input.display());
    let mut video = VideoReader::open(ffmpeg, input)?;
    let mut streams: BTreeMap<u8, StreamDecoder<io::Sink>> = BTreeMap::new();
    let mut frame = vec![0u8; FRAME_LEN];
    let mut failed: BTreeMap<u8, String> = BTreeMap::new();
    while video.read(&mut frame)? {
        let Some(id) = pellicula_codec::stream_id_of(&frame) else { continue };
        let (Some(tag), Some(&index)) = (id.get(..6), id.get(6)) else { continue };
        if tag != TAG || failed.contains_key(&index) {
            continue;
        }
        let decoder = streams.entry(index).or_insert_with(|| StreamDecoder::new(io::sink()));
        if let Err(error) = decoder.push_frame(&frame) {
            failed.insert(index, error.to_string());
            streams.remove(&index);
        }
    }
    video.finish()?;
    if streams.is_empty() && failed.is_empty() {
        bail!("no probe found; is this a video made by `pellicula calibrate make`?");
    }

    let mut outcomes: BTreeMap<u8, Outcome> =
        failed.into_iter().map(|(index, why)| (index, Outcome::Lost(why))).collect();
    for (index, decoder) in streams {
        outcomes.insert(
            index,
            match decoder.finish() {
                Ok((_, stats)) => Outcome::Decoded(stats),
                Err(error) => Outcome::Lost(error.to_string()),
            },
        );
    }

    let mut lines = Vec::new();
    let mut best: Option<(&Setting, u64)> = None;
    for (index, setting) in (0u8..).zip(&SETTINGS) {
        let layout = Layout::from_profile(setting.cell).context("unsupported cell size")?;
        let speed = rate(layout, setting.hold, fps);
        let verdict = match outcomes.get(&index) {
            None => "not found".to_owned(),
            Some(Outcome::Lost(why)) => format!("FAILS ({why})"),
            Some(Outcome::Decoded(stats)) => {
                let lost = stats.worst_group_missing;
                let safe = lost * 2 <= u32::from(GROUP_PARITY);
                if safe {
                    best = Some((setting, speed));
                }
                format!(
                    "{} (worst group missing {lost} of {GROUP_PARITY})",
                    if safe { "ok" } else { "too close" }
                )
            }
        };
        lines.push(format!("{:<22}{:>5} kB/s  {verdict}", setting.flags, speed / 1000));
    }
    lines.push(match best {
        Some((setting, speed)) => format!(
            "use: pellicula encode ... {} --fps {fps}   ({} kB/s)",
            setting.flags,
            speed / 1000
        ),
        None => "no setting survived this host at this quality".to_owned(),
    });
    Ok(lines.join(
        "
",
    ))
}
