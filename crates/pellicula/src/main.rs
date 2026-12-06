//! Command-line front end.

mod ffmpeg;
mod keys;
mod pipe;
mod source;

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;

use anyhow::{Context, Result, anyhow, ensure};
use clap::{Parser, Subcommand};
use pellicula_codec::{EncodeParams, Layout, StreamEncoder};

use crate::ffmpeg::{FPS, VideoWriter};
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
    /// Encrypt a file and turn it into a video.
    Encode {
        /// File to store.
        input: PathBuf,
        /// Video to write (MP4).
        output: PathBuf,
        #[command(flatten)]
        seal: SealArgs,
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
    /// Recover and decrypt the file stored in a video.
    Decode {
        /// Video to read.
        input: PathBuf,
        /// File to write.
        output: PathBuf,
        #[command(flatten)]
        open: OpenArgs,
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
        Command::Keygen { output } => {
            let public = keys::generate(&output)?;
            writeln!(io::stdout(), "public key: {public}")?;
            Ok(())
        }
        Command::Encode {
            input,
            output,
            seal,
            cell,
            hold,
            group_data,
            group_parity,
            crf,
            force,
        } => {
            ensure!(
                usize::from(group_data) + usize::from(group_parity) <= 255,
                "a group can have at most 255 frames in total"
            );
            let layout = Layout::from_profile(cell).context("unsupported cell size")?;
            let mut stream_id = [0u8; 8];
            getrandom::fill(&mut stream_id).context("no random numbers from the system")?;
            let params = EncodeParams { layout, group_data, group_parity, stream_id };
            let encryptor = seal.encryptor()?;
            into_place(&output, force, |partial| {
                encode(&cli.ffmpeg, &input, partial, encryptor, params, hold, crf)
            })
        }
        Command::Decode { input, output, open, force } => {
            let identities = open.identities()?;
            into_place(&output, force, |partial| decode(&cli.ffmpeg, &input, partial, &identities))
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
    encryptor: age::Encryptor,
    params: EncodeParams,
    hold: u8,
    crf: u8,
) -> Result<()> {
    let file = File::open(input).with_context(|| format!("cannot open {}", input.display()))?;
    let (sealed_out, sealed_in) = pipe::pipe();

    // One thread encrypts, this one draws frames; the pipe between them
    // keeps memory use flat and fails loudly if either side stops early.
    let (drawn, sealed) = thread::scope(|scope| {
        let sealing = scope.spawn(move || -> Result<()> {
            let mut writer = encryptor.wrap_output(sealed_out)?;
            io::copy(&mut BufReader::new(file), &mut writer)?;
            writer.finish()?.close();
            Ok(())
        });
        let drawn = (|| -> Result<u64> {
            let mut encoder = StreamEncoder::new(sealed_in, params)?;
            let mut video = VideoWriter::create(ffmpeg, output, crf)?;
            let mut frames = 0u64;
            while let Some(luma) = encoder.next_frame()? {
                for _ in 0..hold {
                    video.write(&luma)?;
                }
                frames += 1;
            }
            video.finish()?;
            Ok(frames)
        })();
        let sealed = sealing.join().unwrap_or_else(|_| Err(anyhow!("the encryption thread died")));
        (drawn, sealed)
    });

    // When drawing fails first, the encryption side only sees a closed pipe;
    // report the cause, not the symptom.
    let pipe_closed = |e: &anyhow::Error| {
        e.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
    };
    let frames = match (drawn, sealed) {
        (Err(drawing), Err(sealing)) if pipe_closed(&sealing) => return Err(drawing),
        (_, Err(sealing)) => return Err(sealing.context("cannot encrypt the input")),
        (drawn, Ok(())) => drawn?,
    };
    let seconds = frames * u64::from(hold) / u64::from(FPS);
    writeln!(io::stdout(), "{frames} data frames, {seconds} s of video")?;
    Ok(())
}

fn decode(
    ffmpeg: &OsString,
    input: &Path,
    output: &Path,
    identities: &[Box<dyn age::Identity>],
) -> Result<()> {
    ensure!(input.is_file(), "{} is not a file", input.display());
    let mut source = VideoSource::open(ffmpeg, input)?;
    let decryptor =
        age::Decryptor::new(&mut source).map_err(|e| unwrap_io(e, "not decryptable"))?;
    let mut plain = decryptor
        .decrypt(identities.iter().map(|identity| &**identity))
        .map_err(|e| unwrap_io(e, "cannot decrypt"))?;

    let file =
        File::create(output).with_context(|| format!("cannot create {}", output.display()))?;
    let mut out = BufWriter::new(file);
    // Every chunk is authenticated before it is handed over; the last one
    // also proves that nothing was cut off.
    let bytes = io::copy(&mut plain, &mut out).context("the data is damaged or was modified")?;
    drop(plain);
    let stats = source.finish()?;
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
    writeln!(io::stdout(), "{bytes} bytes recovered from {} video frames", stats.video_frames)?;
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
