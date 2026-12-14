//! Is everything here that the programs need, and does it work together?

use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};

use crate::ops::{self, EncodeJob, Preset};
use crate::{Meter, keys, probe, sandbox};

/// How one part is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Works.
    Good,
    /// Nothing is wrong, but worth knowing.
    Note,
    /// Missing or broken.
    Bad,
}

/// What was found out about one part.
#[derive(Debug)]
pub struct Finding {
    /// The part, such as `FFmpeg`.
    pub part: &'static str,
    /// Whether it works.
    pub state: State,
    /// Its version, or what is wrong and what that prevents.
    pub detail: String,
}

/// Look at every part and store and recover a small file. Uses no network.
#[must_use]
pub fn examine(ffmpeg: &OsStr, yt_dlp: &OsStr) -> Vec<Finding> {
    let good = |part, detail| Finding { part, state: State::Good, detail };
    let found = |part, version: Option<String>, missing: &str| match version {
        Some(version) => good(part, version),
        None => Finding { part, state: State::Bad, detail: missing.to_owned() },
    };
    let encoders = output(ffmpeg, &["-hide_banner", "-encoders"]).unwrap_or_default();
    let x264 = encoders.contains("libx264").then(|| "the encoder is there".to_owned());
    vec![
        match version(ffmpeg, "-version", 2) {
            Some(version) if !is_recent(ffmpeg) => {
                let detail = format!("{version} is too old; 5.1 or newer is needed");
                Finding { part: "FFmpeg", state: State::Bad, detail }
            }
            version => found("FFmpeg", version, "not found; nothing works without it"),
        },
        found("libx264", x264, "FFmpeg was built without it, so videos cannot be made"),
        found(
            "ffprobe",
            version(&probe::ffprobe_for(ffmpeg), "-version", 2),
            "not found; reading a video shows no progress",
        ),
        match decoders(ffmpeg) {
            Some(names) if names.is_empty() => Finding {
                part: "decoders",
                state: State::Note,
                detail:
                    "no software AV1 decoder (libdav1d or libaom); videos a host re-encoded to \
                         AV1 cannot be read"
                        .to_owned(),
            },
            Some(names) => good("decoders", format!("AV1 is read with {}", names.join(", "))),
            None => Finding {
                part: "decoders",
                state: State::Note,
                detail: "could not list the decoders".to_owned(),
            },
        },
        match trial(ffmpeg) {
            Ok(bytes) => good("trial", format!("{bytes} bytes stored in a video and recovered")),
            Err(e) => Finding { part: "trial", state: State::Bad, detail: format!("{e:#}") },
        },
        found(
            "yt-dlp",
            version(yt_dlp, "--version", 0),
            "not found; videos cannot be downloaded from a host",
        ),
        found(
            "Deno",
            version(OsStr::new("deno"), "--version", 1),
            "not found; yt-dlp needs it for YouTube",
        ),
        if sandbox::works(ffmpeg) {
            good("sandbox", "FFmpeg runs confined".to_owned())
        } else {
            let detail = "this system cannot confine FFmpeg".to_owned();
            Finding { part: "sandbox", state: State::Note, detail }
        },
    ]
}

/// The software AV1 decoders this FFmpeg has; `None` if it cannot say.
fn decoders(ffmpeg: &OsStr) -> Option<Vec<&'static str>> {
    let listing = output(ffmpeg, &["-hide_banner", "-decoders"])?;
    let has = |name: &str| listing.lines().any(|l| l.split_whitespace().nth(1) == Some(name));
    Some(["libdav1d", "libaom-av1"].into_iter().filter(|n| has(n)).collect())
}

/// What `program` prints, if it runs and succeeds.
fn output(program: &OsStr, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    let out = sandbox::quiet(&mut cmd).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Whether FFmpeg has the newest option that is used, from version 5.1.
fn is_recent(ffmpeg: &OsStr) -> bool {
    output(ffmpeg, &["-hide_banner", "-h", "long"]).is_some_and(|help| help.contains("-fps_mode"))
}

/// Word number `word` of what `program` says about its version.
fn version(program: &OsStr, flag: &str, word: usize) -> Option<String> {
    output(program, &[flag])?.split_whitespace().nth(word).map(str::to_owned)
}

/// Store a small file in a video and get it back; its size.
fn trial(ffmpeg: &OsStr) -> Result<usize> {
    let scratch = Scratch::new()?;
    let place = |name: &str| scratch.0.join(name);
    // Any bytes do; these do not repeat with the width of a picture.
    let data: Vec<u8> = (0_u32..40_000).map(|i| (i * i / 7).to_le_bytes()[1]).collect();
    fs::write(place("file"), &data)?;
    keys::generate(&place("key"), None, keys::KeyKind::Hybrid)?;
    let job = EncodeJob::new(place("file"), place("video.mp4"), Preset::Fast);
    let recipients = keys::read_recipients(&place("key.pub"))?;
    ops::encode(ffmpeg, &job, keys::recipients_encryptor(&recipients)?, &Meter::new())?;
    let identities = keys::read_identities(&[place("key")])?;
    let videos = [place("video.mp4")];
    ops::decode(ffmpeg, &videos, &place("out"), &identities, u64::MAX, &Meter::new())?;
    ensure!(fs::read(place("out/file"))? == data, "the recovered file differs");
    Ok(data.len())
}

/// A new directory of our own, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self> {
        let mut name = [0; 8];
        getrandom::fill(&mut name).context("no random numbers")?;
        let name = format!("pellicula-doctor-{:016x}", u64::from_le_bytes(name));
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).with_context(|| format!("cannot create {}", path.display()))?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_programs_are_reported_and_leave_nothing_behind() {
        let nowhere = OsStr::new("no-such-program-anywhere");
        assert_eq!(version(nowhere, "--version", 0), None);
        sandbox::set_mode(sandbox::Mode::Off);
        assert!(trial(nowhere).unwrap_err().to_string().contains("no-such-program"));
        let path = {
            let scratch = Scratch::new().unwrap();
            fs::write(scratch.0.join("x"), b"x").unwrap();
            scratch.0.clone()
        };
        assert!(!path.exists());
    }
}
