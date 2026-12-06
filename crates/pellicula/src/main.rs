//! Command-line front end.

mod fetch;
mod ffmpeg;
mod keys;
mod pipe;
mod source;

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;

use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use lz4_flex::frame::{FrameDecoder, FrameEncoder};
use pellicula_archive::{ArchiveError, Summary};
use pellicula_codec::{DecodeStats, EncodeParams, Layout, StreamEncoder};

use crate::ffmpeg::VideoWriter;
use crate::keys::{OpenArgs, SealArgs};
use crate::source::VideoSource;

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
    /// Create a key file and print its public key.
    Keygen {
        /// Key file to create. Keep it safe: it decrypts your videos.
        output: PathBuf,
    },
    /// Encrypt a file or directory and turn it into a video.
    Encode {
        /// File or directory to store.
        input: PathBuf,
        /// Video to write (MP4).
        output: PathBuf,
        #[command(flatten)]
        seal: SealArgs,
        /// Speed against the video bitrate needed to survive a host.
        #[arg(long, value_enum, default_value_t = Preset::Fast)]
        preset: Preset,
        /// Edge of a data cell in pixels, overriding the preset.
        #[arg(long, value_parser = parse_cell)]
        cell: Option<u8>,
        /// Video frames each data frame is shown for, overriding the preset.
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=30))]
        hold: Option<u8>,
        /// Frames per second of the video, overriding the preset.
        #[arg(long, value_parser = clap::value_parser!(u8).range(10..=60))]
        fps: Option<u8>,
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
    /// Recover and decrypt what a video stores, into a new directory.
    Decode {
        /// Video to read.
        input: PathBuf,
        /// Directory to create. It must not exist.
        output: PathBuf,
        #[command(flatten)]
        open: OpenArgs,
        /// Refuse to extract more than this many megabytes.
        #[arg(long, value_name = "MB")]
        max_size: Option<u64>,
    },
    /// Download a video from a host with yt-dlp, ready for `verify` and `decode`.
    Fetch {
        /// Address of the video, starting with https://.
        url: String,
        /// Video file to write.
        output: PathBuf,
        /// Picture height to ask the host for.
        #[arg(long, default_value_t = 1080)]
        height: u16,
        /// yt-dlp program to run.
        #[arg(long, default_value = "yt-dlp", value_name = "PATH")]
        yt_dlp: OsString,
    },
    /// Check that a video can still be decoded and how much damage it has.
    /// Needs no key; run it on what a host gives back before trusting it.
    Verify {
        /// Video to check.
        input: PathBuf,
    },
}

/// Ready-made settings. Faster ones need the host to keep a higher bitrate.
#[derive(Clone, Copy, ValueEnum)]
enum Preset {
    /// About 29 kB/s; survives roughly 1.1 Mbit/s.
    Safe,
    /// About 88 kB/s; survives roughly 2.7 Mbit/s.
    Balanced,
    /// About 350 kB/s; needs roughly 10.5 Mbit/s, which `YouTube` was seen
    /// to give 1080p video of this kind.
    Fast,
    /// About 700 kB/s at 60 frames per second; needs roughly 21 Mbit/s.
    Max,
}

impl Preset {
    /// Cell edge, hold and frames per second.
    fn settings(self) -> (u8, u8, u8) {
        match self {
            Self::Safe => (8, 3, 30),
            Self::Balanced => (8, 1, 30),
            Self::Fast => (4, 1, 30),
            Self::Max => (4, 1, 60),
        }
    }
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
        Command::Keygen { output } => {
            let public = keys::generate(&output)?;
            writeln!(io::stdout(), "public key: {public}")?;
            Ok(())
        }
        Command::Encode {
            input,
            output,
            seal,
            preset,
            cell,
            hold,
            fps,
            group_data,
            group_parity,
            crf,
            force,
        } => {
            ensure!(
                usize::from(group_data) + usize::from(group_parity) <= 255,
                "a group can have at most 255 frames in total"
            );
            ensure!(
                force || !output.exists(),
                "{} exists; pass --force to replace it",
                output.display()
            );
            let (preset_cell, preset_hold, preset_fps) = preset.settings();
            let layout = Layout::from_profile(cell.unwrap_or(preset_cell))
                .context("unsupported cell size")?;
            let timing =
                Timing { hold: hold.unwrap_or(preset_hold), fps: fps.unwrap_or(preset_fps) };
            let mut stream_id = [0u8; 8];
            getrandom::fill(&mut stream_id).context("no random numbers from the system")?;
            let params = EncodeParams { layout, group_data, group_parity, stream_id };
            let encryptor = seal.encryptor()?;
            into_place(&output, |partial| {
                encode(&cli.ffmpeg, &input, partial, encryptor, params, timing, crf)
            })
        }
        Command::Fetch { url, output, height, yt_dlp } => {
            ensure!(!output.exists(), "{} already exists", output.display());
            fetch::fetch(&yt_dlp, &url, &output, height)
        }
        Command::Decode { input, output, open, max_size } => {
            ensure!(!output.exists(), "{} already exists", output.display());
            let identities = open.identities()?;
            let limit = max_size.map_or(u64::MAX, |mb| mb.saturating_mul(1 << 20));
            into_place(&output, |partial| decode(&cli.ffmpeg, &input, partial, &identities, limit))
        }
        Command::Verify { input } => verify(&cli.ffmpeg, &input),
    }
}

/// How data frames are spread over video frames.
#[derive(Clone, Copy)]
struct Timing {
    hold: u8,
    fps: u8,
}

/// Run `work` against a temporary neighbour of `output` and move it into
/// place only on success, so a failed run never leaves partial results under
/// the final name.
fn into_place(output: &Path, work: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let mut name = output.file_name().context("output has no name")?.to_os_string();
    name.push(".partial");
    let partial = output.with_file_name(name);
    remove(&partial);
    let result = work(&partial).and_then(|()| {
        fs::rename(&partial, output).with_context(|| format!("cannot write {}", output.display()))
    });
    if result.is_err() {
        remove(&partial);
    }
    result
}

/// Best-effort removal of a file or directory tree.
fn remove(path: &Path) {
    let _ = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
}

fn has_io_kind(error: &anyhow::Error, kind: io::ErrorKind) -> bool {
    error.chain().any(|cause| cause.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == kind))
}

fn encode(
    ffmpeg: &OsString,
    input: &Path,
    output: &Path,
    encryptor: age::Encryptor,
    params: EncodeParams,
    timing: Timing,
    crf: u8,
) -> Result<()> {
    ensure!(input.exists(), "{} does not exist", input.display());
    let (sealed_out, sealed_in) = pipe::pipe();

    // One thread packs, compresses and encrypts; this one draws frames. The
    // pipe between them keeps memory use flat and fails loudly if either
    // side stops early.
    let (drawn, sealed) = thread::scope(|scope| {
        let sealing = scope.spawn(move || -> Result<Summary> {
            let sealed = encryptor.wrap_output(sealed_out)?;
            let mut packed = FrameEncoder::new(sealed);
            let summary = pellicula_archive::pack(input, &mut packed)?;
            packed.finish()?.finish()?.close();
            Ok(summary)
        });
        let drawn = (|| -> Result<u64> {
            let mut encoder = StreamEncoder::new(sealed_in, params)?;
            let mut video = VideoWriter::create(ffmpeg, output, crf, timing.fps)?;
            let mut frames = 0u64;
            while let Some(luma) = encoder.next_frame()? {
                for _ in 0..timing.hold {
                    video.write(&luma)?;
                }
                frames += 1;
            }
            video.finish()?;
            Ok(frames)
        })();
        let sealed = sealing.join().unwrap_or_else(|_| Err(anyhow!("the packing thread died")));
        (drawn, sealed)
    });

    // Each side sees the other's failure as a broken pipe; report the cause.
    let (frames, summary) = match (drawn, sealed) {
        (Ok(frames), Ok(summary)) => (frames, summary),
        (Err(drawing), Ok(_)) => return Err(drawing),
        (Err(drawing), Err(_)) if !has_io_kind(&drawing, pipe::ABORTED) => return Err(drawing),
        (_, Err(sealing)) => return Err(sealing.context("cannot pack the input")),
    };
    for path in &summary.skipped {
        writeln!(io::stderr(), "note: skipped {} (not a regular file)", path.display())?;
    }
    let seconds = frames * u64::from(timing.hold) / u64::from(timing.fps);
    writeln!(
        io::stdout(),
        "{} files, {} bytes -> {frames} data frames, {seconds} s of video",
        summary.files,
        summary.bytes
    )?;
    writeln!(
        io::stdout(),
        "after uploading, run `pellicula verify` on the host's copy before deleting anything"
    )?;
    Ok(())
}

fn decode(
    ffmpeg: &OsString,
    input: &Path,
    output: &Path,
    identities: &[Box<dyn age::Identity>],
    limit: u64,
) -> Result<()> {
    ensure!(input.is_file(), "{} is not a file", input.display());
    let mut source = VideoSource::open(ffmpeg, input)?;
    let decryptor =
        age::Decryptor::new(&mut source).map_err(|e| unwrap_io(e, "not decryptable"))?;
    let plain = decryptor
        .decrypt(identities.iter().map(|identity| &**identity))
        .map_err(|e| unwrap_io(e, "cannot decrypt"))?;

    // Every chunk is authenticated before it reaches the unpacker; the last
    // one also proves that nothing was cut off.
    let mut unpacked = FrameDecoder::new(plain);
    let summary = pellicula_archive::unpack(&mut unpacked, output, limit).map_err(|e| {
        let stream_fault = matches!(&e, ArchiveError::Malformed(_))
            || matches!(&e, ArchiveError::Io { what, .. } if what == "cannot read the archive");
        let error = anyhow::Error::new(e);
        if stream_fault { error.context("the data is damaged or was modified") } else { error }
    })?;
    drop(unpacked);
    let stats = source.finish()?;

    report_damage(&stats)?;
    writeln!(
        io::stdout(),
        "{} files, {} bytes recovered from {} video frames",
        summary.files,
        summary.bytes,
        stats.video_frames
    )?;
    Ok(())
}

fn verify(ffmpeg: &OsString, input: &Path) -> Result<()> {
    ensure!(input.is_file(), "{} is not a file", input.display());
    let mut source = VideoSource::open(ffmpeg, input)?;
    let bytes = io::copy(&mut source, &mut io::sink())?;
    let stats = source.finish()?;
    let parity = u32::from(stats.group_parity);
    let mut out = io::stdout();
    writeln!(out, "stream      complete, {bytes} encrypted bytes")?;
    writeln!(
        out,
        "layout      {} px cells, groups of {} data + {parity} parity frames",
        stats.cell, stats.group_data
    )?;
    writeln!(
        out,
        "frames      {} video, {} good, {} unreadable, {} rebuilt",
        stats.video_frames,
        stats.good_frames,
        stats.bad_frames + stats.unreadable_headers,
        stats.rebuilt_frames
    )?;
    writeln!(out, "worst group missing {} of the {parity} it can lose", stats.worst_group_missing)?;
    if stats.worst_group_missing * 2 > parity {
        bail!("decodable, but more than half of the protection is used up; keep another copy");
    }
    writeln!(out, "ok")?;
    Ok(())
}

fn report_damage(stats: &DecodeStats) -> Result<()> {
    if stats.bad_frames + stats.rebuilt_frames > 0 {
        writeln!(
            io::stderr(),
            "note: {} frames were unreadable, {} were rebuilt; worst group was missing {} of {}",
            stats.bad_frames,
            stats.rebuilt_frames,
            stats.worst_group_missing,
            stats.group_parity,
        )?;
    }
    Ok(())
}

/// age wraps failures of the underlying reader; show those as they are,
/// since "the video is damaged" is not a decryption problem.
fn unwrap_io(error: age::DecryptError, what: &'static str) -> anyhow::Error {
    match error {
        age::DecryptError::Io(e) => anyhow::Error::new(e),
        other => anyhow::Error::new(other).context(what),
    }
}
