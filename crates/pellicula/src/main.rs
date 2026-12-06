//! Command-line front end.

mod calibrate;
mod fetch;
mod ffmpeg;
mod keys;
mod padding;
mod pipe;
mod sandbox;
mod source;

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;

use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use lz4_flex::frame::FrameEncoder;
use pellicula_archive::{ArchiveError, Summary};
use pellicula_codec::{DecodeStats, EncodeParams, Layout, StreamEncoder};

use crate::ffmpeg::VideoWriter;
use crate::keys::{OpenArgs, SealArgs};
use crate::padding::{Counting, Unpadded};
use crate::source::VideoSource;

#[derive(Parser)]
#[command(version, about, propagate_version = true)]
struct Cli {
    /// `FFmpeg` program to run.
    #[arg(long, global = true, default_value = "ffmpeg", value_name = "PATH")]
    ffmpeg: OsString,

    /// Confine `FFmpeg` with the operating system's sandbox (Linux, macOS).
    #[arg(
        long,
        global = true,
        value_enum,
        default_value_t = sandbox::Mode::Auto,
        env = "PELLICULA_SANDBOX",
        value_name = "MODE"
    )]
    sandbox: sandbox::Mode,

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
        /// Start a new video file every this many minutes, named
        /// `name.001.mp4`, `name.002.mp4` and so on. Hosts limit how long
        /// one video may be.
        #[arg(long, value_name = "MINUTES", value_parser = clap::value_parser!(u32).range(1..=1440))]
        volume_minutes: Option<u32>,
        /// Volume length in video frames, for tests.
        #[arg(long, hide = true, conflicts_with = "volume_minutes")]
        volume_frames: Option<u64>,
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
        /// Video to read, or all volumes of one in order.
        #[arg(required = true, num_args = 1.., value_name = "VIDEO")]
        inputs: Vec<PathBuf>,
        /// Directory to create. It must not exist.
        #[arg(required = true)]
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
    /// Run a program confined; used internally to start `FFmpeg`.
    #[command(hide = true)]
    SandboxExec {
        /// Fail if the rules cannot be enforced.
        #[arg(long)]
        require: bool,
        /// File the program may read.
        #[arg(long)]
        read: Vec<PathBuf>,
        /// Existing file the program may overwrite.
        #[arg(long)]
        write: Vec<PathBuf>,
        /// Program and its arguments.
        #[arg(last = true, required = true)]
        command: Vec<OsString>,
    },
    /// Find the fastest settings a video host leaves readable.
    Calibrate {
        #[command(subcommand)]
        step: Calibrate,
    },
    /// Show the names and sizes of what a video stores, without extracting.
    List {
        /// Video to read, or all volumes of one in order.
        #[arg(required = true, value_name = "VIDEO")]
        inputs: Vec<PathBuf>,
        #[command(flatten)]
        open: OpenArgs,
    },
    /// Check that a video can still be decoded and how much damage it has.
    /// Needs no key; run it on what a host gives back before trusting it.
    Verify {
        /// Video to check, or all volumes of one in order.
        #[arg(required = true, value_name = "VIDEO")]
        inputs: Vec<PathBuf>,
    },
}

#[derive(Subcommand)]
enum Calibrate {
    /// Write a probe video to upload to the host.
    Make {
        /// Video file to write.
        output: PathBuf,
        /// Seconds of video per setting. Longer probes judge a host better.
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u8).range(1..=120))]
        seconds: u8,
        /// Frames per second; run once with 60 to judge `--preset max`.
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u8).range(10..=60))]
        fps: u8,
        /// x264 quality of the probe, as for `encode`.
        #[arg(long, default_value_t = 18, value_parser = clap::value_parser!(u8).range(0..=40))]
        crf: u8,
    },
    /// Read a probe video downloaded from the host and recommend settings.
    Read {
        /// The downloaded probe.
        input: PathBuf,
        /// Frames per second the probe was made with.
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u8).range(10..=60))]
        fps: u8,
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
    let cli = Cli::parse();
    sandbox::set_mode(cli.sandbox);
    if let Command::SandboxExec { require, read, write, command } = &cli.command {
        return sandbox::enter(*require, read, write, command).unwrap_or_else(|error| {
            let _ = writeln!(io::stderr(), "error: {error:#}");
            ExitCode::from(127)
        });
    }
    match run(cli) {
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
            volume_minutes,
            volume_frames,
            group_data,
            group_parity,
            crf,
            force,
        } => {
            ensure!(
                usize::from(group_data) + usize::from(group_parity) <= 255,
                "a group can have at most 255 frames in total"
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
            let limit = volume_minutes
                .map(|m| u64::from(m) * 60 * u64::from(timing.fps))
                .or(volume_frames.filter(|&frames| frames > 0));
            let mut volumes = Volumes { output, limit, force, made: Vec::new() };
            let done = encode(&cli.ffmpeg, &input, &mut volumes, encryptor, params, timing, crf)
                .and_then(|report| volumes.commit().map(|()| report));
            match done {
                Ok(report) => Ok(writeln!(io::stdout(), "{report}")?),
                Err(error) => {
                    volumes.discard();
                    Err(error)
                }
            }
        }
        Command::Fetch { url, output, height, yt_dlp } => {
            ensure!(!output.exists(), "{} already exists", output.display());
            fetch::fetch(&yt_dlp, &url, &output, height)
        }
        Command::Decode { inputs, output, open, max_size } => {
            ensure!(!output.exists(), "{} already exists", output.display());
            let identities = open.identities()?;
            let limit = max_size.map_or(u64::MAX, |mb| mb.saturating_mul(1 << 20));
            into_place(&output, |partial| decode(&cli.ffmpeg, &inputs, partial, &identities, limit))
        }
        Command::Calibrate { step: Calibrate::Make { output, seconds, fps, crf } } => {
            ensure!(!output.exists(), "{} already exists", output.display());
            let mut report = String::new();
            into_place(&output, |partial| {
                report = calibrate::make(&cli.ffmpeg, partial, seconds, fps, crf)?;
                Ok(())
            })?;
            calibrate::say(&report)
        }
        Command::Calibrate { step: Calibrate::Read { input, fps } } => {
            calibrate::say(&calibrate::read(&cli.ffmpeg, &input, fps)?)
        }
        Command::SandboxExec { .. } => bail!("handled before this point"),
        Command::List { inputs, open } => list(&cli.ffmpeg, &inputs, &open.identities()?),
        Command::Verify { inputs } => verify(&cli.ffmpeg, &inputs),
    }
}

/// Where a video goes: one file, or numbered volumes of limited length.
/// Everything is written under temporary names until the whole run succeeds.
struct Volumes {
    output: PathBuf,
    /// Video frames per volume.
    limit: Option<u64>,
    force: bool,
    /// Temporary and final name of every volume started.
    made: Vec<(PathBuf, PathBuf)>,
}

impl Volumes {
    /// Start the next volume and return the temporary path to write it to.
    fn start(&mut self) -> Result<PathBuf> {
        let place = if self.limit.is_some() {
            let number = self.made.len() + 1;
            let kind = self.output.extension().and_then(|e| e.to_str());
            self.output.with_extension(
                kind.map_or_else(|| format!("{number:03}"), |kind| format!("{number:03}.{kind}")),
            )
        } else {
            self.output.clone()
        };
        ensure!(
            self.force || !place.exists(),
            "{} exists; pass --force to replace it",
            place.display()
        );
        let mut name = place.file_name().context("output has no name")?.to_os_string();
        name.push(".partial");
        let partial = place.with_file_name(name);
        remove(&partial);
        self.made.push((partial.clone(), place));
        Ok(partial)
    }

    fn commit(&self) -> Result<()> {
        for (partial, place) in &self.made {
            fs::rename(partial, place)
                .with_context(|| format!("cannot write {}", place.display()))?;
        }
        Ok(())
    }

    fn discard(&self) {
        for (partial, _) in &self.made {
            remove(partial);
        }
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
    volumes: &mut Volumes,
    encryptor: age::Encryptor,
    params: EncodeParams,
    timing: Timing,
    crf: u8,
) -> Result<String> {
    ensure!(input.exists(), "{} does not exist", input.display());
    let (sealed_out, sealed_in) = pipe::pipe();

    // One thread packs, compresses and encrypts; this one draws frames. The
    // pipe between them keeps memory use flat and fails loudly if either
    // side stops early.
    let (drawn, sealed) = thread::scope(|scope| {
        let sealing = scope.spawn(move || -> Result<Summary> {
            let sealed = encryptor.wrap_output(sealed_out)?;
            let mut packed = FrameEncoder::new(Counting::new(sealed));
            let summary = pellicula_archive::pack(input, &mut packed)?;
            packed.finish()?.pad()?.finish()?.close();
            Ok(summary)
        });
        let drawn = (|| -> Result<u64> {
            let mut encoder = StreamEncoder::new(sealed_in, params)?;
            let mut video: Option<VideoWriter> = None;
            let (mut frames, mut in_volume) = (0u64, 0u64);
            while let Some(luma) = encoder.next_frame()? {
                for _ in 0..timing.hold {
                    if volumes.limit.is_some_and(|limit| in_volume >= limit) {
                        if let Some(full) = video.take() {
                            full.finish()?;
                        }
                        in_volume = 0;
                    }
                    let writer = match &mut video {
                        Some(writer) => writer,
                        None => video.insert(VideoWriter::create(
                            ffmpeg,
                            &volumes.start()?,
                            crf,
                            timing.fps,
                        )?),
                    };
                    writer.write(&luma)?;
                    in_volume += 1;
                }
                frames += 1;
            }
            video.context("nothing to encode")?.finish()?;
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
    let files = match volumes.made.len() {
        1 => String::new(),
        count => format!(" in {count} files"),
    };
    Ok(format!(
        "{} files, {} bytes -> {frames} data frames, {seconds} s of video{files}\n\
         after uploading, run `pellicula verify` on the host's copy before deleting anything",
        summary.files, summary.bytes
    ))
}

/// Mark failures that come from the stored stream, not from this machine.
fn explain(error: ArchiveError) -> anyhow::Error {
    let stream_fault = matches!(&error, ArchiveError::Malformed(_))
        || matches!(&error, ArchiveError::Io { what, .. } if what == "cannot read the archive");
    let error = anyhow::Error::new(error);
    if stream_fault { error.context("the data is damaged or was modified") } else { error }
}

fn decode(
    ffmpeg: &OsString,
    inputs: &[PathBuf],
    output: &Path,
    identities: &[Box<dyn age::Identity>],
    limit: u64,
) -> Result<()> {
    let mut source = VideoSource::open(ffmpeg, inputs)?;
    let decryptor =
        age::Decryptor::new(&mut source).map_err(|e| unwrap_io(e, "not decryptable"))?;
    let plain = decryptor
        .decrypt(identities.iter().map(|identity| &**identity))
        .map_err(|e| unwrap_io(e, "cannot decrypt"))?;

    // Every chunk is authenticated before it reaches the unpacker; the last
    // one also proves that nothing was cut off.
    let mut unpacked = Unpadded::new(plain);
    let summary = pellicula_archive::unpack(&mut unpacked, output, limit).map_err(explain)?;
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

fn list(
    ffmpeg: &OsString,
    inputs: &[PathBuf],
    identities: &[Box<dyn age::Identity>],
) -> Result<()> {
    let mut source = VideoSource::open(ffmpeg, inputs)?;
    let decryptor =
        age::Decryptor::new(&mut source).map_err(|e| unwrap_io(e, "not decryptable"))?;
    let plain = decryptor
        .decrypt(identities.iter().map(|identity| &**identity))
        .map_err(|e| unwrap_io(e, "cannot decrypt"))?;

    let mut out = io::stdout().lock();
    let mut printed = Ok(());
    let mut unpacked = Unpadded::new(plain);
    let summary = pellicula_archive::list(&mut unpacked, |path, size| {
        let line = match size {
            Some(size) => writeln!(out, "{size:>14}  {path}"),
            None => writeln!(out, "{:>14}  {path}/", "-"),
        };
        if printed.is_ok() {
            printed = line;
        }
    })
    .map_err(explain)?;
    printed?;
    drop(unpacked);
    let stats = source.finish()?;
    report_damage(&stats)?;
    writeln!(out, "{} files, {} bytes", summary.files, summary.bytes)?;
    Ok(())
}

fn verify(ffmpeg: &OsString, inputs: &[PathBuf]) -> Result<()> {
    let mut source = VideoSource::open(ffmpeg, inputs)?;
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
