//! The program end to end, through real `FFmpeg` encodes.
//!
//! These tests need `ffmpeg` on the path. Without it they are skipped, unless
//! `PELLICULA_REQUIRE_FFMPEG` is set, which CI does so that a missing tool
//! cannot hide a failure.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, clippy::as_conversions)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn have_ffmpeg() -> bool {
    let found = Command::new("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success());
    assert!(
        found || std::env::var_os("PELLICULA_REQUIRE_FFMPEG").is_none(),
        "ffmpeg is required but was not found"
    );
    found
}

fn pellicula(args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pellicula")).args(args).current_dir(dir).output().unwrap()
}

fn ffmpeg(args: &[&str], dir: &Path) {
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg {args:?}");
}

/// A fresh directory per test, removed when the guard is dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn noise(len: usize) -> Vec<u8> {
    let mut x = 0x9E37_79B9_u32;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

const SMALL_GROUPS: [&str; 4] = ["--group-data", "20", "--group-parity", "6"];

#[test]
fn a_file_survives_a_low_bitrate_transcode_and_a_720p_round_trip() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("transcode");
    let dir = &scratch.0;
    let data = noise(150_000);
    fs::write(dir.join("in.bin"), &data).unwrap();

    let out = pellicula(&[&["encode", "in.bin", "a.mp4"][..], &SMALL_GROUPS].concat(), dir);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    // Straight back.
    assert!(pellicula(&["decode", "a.mp4", "direct.bin"], dir).status.success());
    assert_eq!(fs::read(dir.join("direct.bin")).unwrap(), data);

    // What a host does: a much lower bitrate...
    ffmpeg(
        &[
            "-i", "a.mp4", "-c:v", "libx264", "-b:v", "2000k", "-maxrate", "3000k", "-bufsize",
            "4000k", "low.mp4",
        ],
        dir,
    );
    assert!(
        fs::metadata(dir.join("low.mp4")).unwrap().len()
            < fs::metadata(dir.join("a.mp4")).unwrap().len()
    );
    let out = pellicula(&["decode", "low.mp4", "low.bin"], dir);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(fs::read(dir.join("low.bin")).unwrap(), data);

    // ...and a smaller picture in another container.
    ffmpeg(
        &["-i", "a.mp4", "-vf", "scale=-2:720", "-c:v", "libx264", "-b:v", "3000k", "small.mkv"],
        dir,
    );
    let out = pellicula(&["decode", "small.mkv", "small.bin"], dir);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(fs::read(dir.join("small.bin")).unwrap(), data);
}

#[test]
fn failures_leave_no_output_and_existing_files_are_kept() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("failures");
    let dir = &scratch.0;
    fs::write(dir.join("in.bin"), noise(60_000)).unwrap();
    let encode = [&["encode", "in.bin", "a.mp4", "--hold", "1"][..], &SMALL_GROUPS].concat();
    assert!(pellicula(&encode, dir).status.success());

    // Refuses to overwrite without --force, and says so.
    let again = pellicula(&encode, dir);
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("--force"));
    assert!(pellicula(&[&encode[..], &["--force"]].concat(), dir).status.success());

    // A video cut short, here inside its only group: an error that says
    // what is missing, and nothing at the output path.
    ffmpeg(&["-i", "a.mp4", "-frames:v", "10", "-c:v", "libx264", "-crf", "12", "cut.mp4"], dir);
    let out = pellicula(&["decode", "cut.mp4", "cut.bin"], dir);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("is lost"));
    assert!(!dir.join("cut.bin").exists());
    assert!(!dir.join("cut.bin.partial").exists());

    // A video with no data in it.
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=s=1280x720:d=1", "-c:v", "libx264", "plain.mp4"], dir);
    let out = pellicula(&["decode", "plain.mp4", "plain.bin"], dir);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no pellicula data"));
    assert!(!dir.join("plain.bin").exists());

    // Something that is not a video at all.
    let out = pellicula(&["decode", "in.bin", "junk.bin"], dir);
    assert!(!out.status.success());
    assert!(!dir.join("junk.bin").exists());

    // Invalid options are rejected before any work.
    for bad in [
        &["--cell", "5"][..],
        &["--group-data", "0"],
        &["--group-data", "250", "--group-parity", "10"],
    ] {
        let out = pellicula(&[&["encode", "in.bin", "x.mp4"][..], bad].concat(), dir);
        assert!(!out.status.success(), "{bad:?} was accepted");
        assert!(!dir.join("x.mp4").exists());
    }
}
