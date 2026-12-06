//! Command-line front end.

mod ffmpeg;

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use pellicula_codec::{EncodeParams, FRAME_LEN, Layout, StreamDecoder, StreamEncoder};

use crate::ffmpeg::{FPS, VideoReader, VideoWriter};

#[derive(Parser)]
#[command(version, about, propagate_version = true)]
struct Cli {
    /// `FFmpeg` program to run.
    #[arg(long, global = true, default_value = "ffmpeg", value_name = "PATH")]
    ffmpeg: OsString,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Turn a file into a video.
    Encode {
        /// File to store.
        input: PathBuf,
        /// Video to write (MP4).
        output: PathBuf,
        /// Edge of a data cell in pixels. Smaller holds more and needs a
        /// higher video bitrate to survive.
        #[arg(long, default_value_t = 8, value_parser = parse_cell)]
        cell: u8,
        /// Video frames each data frame is shown for. More is slower and
        /// survives lower bitrates.
        #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u8).range(1..=30))]
        hold: u8,
        /// Data frames per protection group.
        #[arg(long, default_value_t = 223, value_parser = clap::value_parser!(u8).range(1..))]
        group_data: u8,
        /// Parity frames per group: this many frames of a group may be lost.
        #[arg(long, default_value_t = 32)]
        group_parity: u8,
        /// x264 quality of the written video, lower is better.
        #[arg(long, default_value_t = 12, value_parser = clap::value_parser!(u8).range(0..=30))]
        crf: u8,
        /// Replace the output if it exists.
        #[arg(long)]
        force: bool,
    },
    /// Recover the file stored in a video.
    Decode {
        /// Video to read.
        input: PathBuf,
        /// File to write.
        output: PathBuf,
        /// Replace the output if it exists.
        #[arg(long)]
        force: bool,
    },
}

fn parse_cell(text: &str) -> Result<u8, String> {
    text.parse()
        .ok()
        .filter(|&cell| Layout::from_profile(cell).is_some())
        .ok_or_else(|| format!("must be one of {:?}", Layout::CELLS))
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // Nothing useful can be done if stderr itself is gone.
            let _ = writeln!(io::stderr(), "error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Encode { input, output, cell, hold, group_data, group_parity, crf, force } => {
            ensure!(
                usize::from(group_data) + usize::from(group_parity) <= 255,
                "a group can have at most 255 frames in total"
            );
            let layout = Layout::from_profile(cell).context("unsupported cell size")?;
            let mut stream_id = [0u8; 8];
            getrandom::fill(&mut stream_id).context("no random numbers from the system")?;
            let params = EncodeParams { layout, group_data, group_parity, stream_id };
            into_place(&output, force, |partial| {
                encode(&cli.ffmpeg, &input, partial, params, hold, crf)
            })
        }
        Command::Decode { input, output, force } => {
            into_place(&output, force, |partial| decode(&cli.ffmpeg, &input, partial))
        }
    }
}

/// Run `work` against a temporary neighbour of `output` and move it into
/// place only on success, so a failed run never leaves a half-written file
/// under the final name.
fn into_place(output: &Path, force: bool, work: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    ensure!(force || !output.exists(), "{} exists; pass --force to replace it", output.display());
    let mut name = output.file_name().context("output has no file name")?.to_os_string();
    name.push(".partial");
    let partial = output.with_file_name(name);
    let result = work(&partial).and_then(|()| {
        fs::rename(&partial, output).with_context(|| format!("cannot write {}", output.display()))
    });
    if result.is_err() {
        // Best effort: the original error is the one worth reporting.
        let _ = fs::remove_file(&partial);
    }
    result
}

fn encode(
    ffmpeg: &OsString,
    input: &Path,
    output: &Path,
    params: EncodeParams,
    hold: u8,
    crf: u8,
) -> Result<()> {
    let file = File::open(input).with_context(|| format!("cannot open {}", input.display()))?;
    let mut encoder = StreamEncoder::new(BufReader::new(file), params)?;
    let mut video = VideoWriter::create(ffmpeg, output, crf)?;
    let mut frames = 0u64;
    while let Some(luma) = encoder.next_frame()? {
        for _ in 0..hold {
            video.write(&luma)?;
        }
        frames += 1;
    }
    video.finish()?;
    let seconds = frames * u64::from(hold) / u64::from(FPS);
    writeln!(io::stdout(), "{frames} data frames, {seconds} s of video")?;
    Ok(())
}

fn decode(ffmpeg: &OsString, input: &Path, output: &Path) -> Result<()> {
    ensure!(input.is_file(), "{} is not a file", input.display());
    let file =
        File::create(output).with_context(|| format!("cannot create {}", output.display()))?;
    let mut decoder = StreamDecoder::new(BufWriter::new(file));
    let mut video = VideoReader::open(ffmpeg, input)?;
    let mut luma = vec![0u8; FRAME_LEN];
    while video.read(&mut luma)? {
        decoder.push_frame(&luma)?;
    }
    // A decoding error explains more than FFmpeg's exit status, so check it first.
    let (out, stats) = decoder.finish()?;
    video.finish()?;
    out.into_inner().map_err(io::IntoInnerError::into_error)?.sync_all()?;
    if stats.bad_frames + stats.rebuilt_frames > 0 {
        writeln!(
            io::stderr(),
            "note: {} frames were unreadable, {} were rebuilt; worst group was missing {}",
            stats.bad_frames,
            stats.rebuilt_frames,
            stats.worst_group_missing,
        )?;
    }
    writeln!(
        io::stdout(),
        "{} bytes recovered from {} video frames",
        stats.bytes,
        stats.video_frames
    )?;
    if stats.bytes == 0 && stats.good_frames == 0 {
        bail!("no data frames could be read");
    }
    Ok(())
}
