//! The program end to end, through real `FFmpeg` encodes.
//!
//! These tests need `ffmpeg` on the path. Without it they are skipped, unless
//! `PELLICULA_REQUIRE_FFMPEG` is set, which CI does so that a missing tool
//! cannot hide a failure.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, clippy::as_conversions)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use pellicula_codec::{EncodeParams, Layout, StreamEncoder};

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

/// Create `name` as a key file in `dir` and return its public key.
fn keygen(dir: &Path, name: &str) -> String {
    let out = pellicula(&["keygen", name], dir);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).unwrap();
    text.trim().strip_prefix("public key: ").unwrap().to_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Draw `bytes` as a video without going through the program, so that tests
/// can store streams the program itself would never write.
fn video_of(bytes: &[u8], dir: &Path, name: &str) {
    let params = EncodeParams {
        layout: Layout::from_profile(8).unwrap(),
        group_data: 20,
        group_parity: 6,
        stream_id: [7; 8],
    };
    let mut encoder = StreamEncoder::new(bytes, params).unwrap();
    let mut child = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "gray"])
        .args(["-video_size", "1920x1080", "-framerate", "30", "-i", "pipe:0"])
        .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "12", "-pix_fmt", "yuv420p", name])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    while let Some(frame) = encoder.next_frame().unwrap() {
        stdin.write_all(&frame).unwrap();
    }
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

fn seal(plain: &[u8], public: &str) -> Vec<u8> {
    let recipient: age::x25519::Recipient = public.parse().unwrap();
    let recipients: [&dyn age::Recipient; 1] = [&recipient];
    let encryptor = age::Encryptor::with_recipients(recipients.into_iter()).unwrap();
    let mut sealed = Vec::new();
    let mut writer = encryptor.wrap_output(&mut sealed).unwrap();
    writer.write_all(plain).unwrap();
    writer.finish().unwrap();
    sealed
}

#[test]
fn a_file_survives_a_low_bitrate_transcode_and_a_720p_round_trip() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("transcode");
    let dir = &scratch.0;
    let data = noise(150_000);
    fs::write(dir.join("in.bin"), &data).unwrap();

    let public = keygen(dir, "key.txt");
    let out = pellicula(
        &[&["encode", "in.bin", "a.mp4", "-r", &public][..], &SMALL_GROUPS].concat(),
        dir,
    );
    assert!(out.status.success(), "{}", stderr(&out));

    // Straight back.
    assert!(pellicula(&["decode", "a.mp4", "direct.bin", "-i", "key.txt"], dir).status.success());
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
    let out = pellicula(&["decode", "low.mp4", "low.bin", "-i", "key.txt"], dir);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(fs::read(dir.join("low.bin")).unwrap(), data);

    // ...and a smaller picture in another container.
    ffmpeg(
        &["-i", "a.mp4", "-vf", "scale=-2:720", "-c:v", "libx264", "-b:v", "3000k", "small.mkv"],
        dir,
    );
    let out = pellicula(&["decode", "small.mkv", "small.bin", "-i", "key.txt"], dir);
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
    let public = keygen(dir, "key.txt");
    let encode =
        [&["encode", "in.bin", "a.mp4", "--hold", "1", "-r", &public][..], &SMALL_GROUPS].concat();
    assert!(pellicula(&encode, dir).status.success());

    // Refuses to overwrite without --force, and says so.
    let again = pellicula(&encode, dir);
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("--force"));
    assert!(pellicula(&[&encode[..], &["--force"]].concat(), dir).status.success());

    // A video cut short, here inside its only group: an error that says
    // what is missing, and nothing at the output path.
    ffmpeg(&["-i", "a.mp4", "-frames:v", "10", "-c:v", "libx264", "-crf", "12", "cut.mp4"], dir);
    let out = pellicula(&["decode", "cut.mp4", "cut.bin", "-i", "key.txt"], dir);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("is lost"));
    assert!(!dir.join("cut.bin").exists());
    assert!(!dir.join("cut.bin.partial").exists());

    // A video with no data in it.
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=s=1280x720:d=1", "-c:v", "libx264", "plain.mp4"], dir);
    let out = pellicula(&["decode", "plain.mp4", "plain.bin", "-i", "key.txt"], dir);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no pellicula data"));
    assert!(!dir.join("plain.bin").exists());

    // Something that is not a video at all.
    let out = pellicula(&["decode", "in.bin", "junk.bin", "-i", "key.txt"], dir);
    assert!(!out.status.success());
    assert!(!dir.join("junk.bin").exists());

    // Invalid options are rejected before any work.
    for bad in [
        &["--cell", "5"][..],
        &["--group-data", "0"],
        &["--group-data", "250", "--group-parity", "10"],
    ] {
        let out =
            pellicula(&[&["encode", "in.bin", "x.mp4", "-r", &public][..], bad].concat(), dir);
        assert!(!out.status.success(), "{bad:?} was accepted");
        assert!(!dir.join("x.mp4").exists());
    }
}

#[test]
fn only_the_right_key_or_passphrase_opens_a_video() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("keys");
    let dir = &scratch.0;
    let data = noise(40_000);
    fs::write(dir.join("in.bin"), &data).unwrap();
    let ours = keygen(dir, "ours.txt");
    let friend = keygen(dir, "friend.txt");
    keygen(dir, "stranger.txt");

    // A key file is never replaced, and is not world-readable where that can be set.
    let again = pellicula(&["keygen", "ours.txt"], dir);
    assert!(!again.status.success());
    assert!(stderr(&again).contains("never overwritten"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(dir.join("ours.txt")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // Encoding without saying who may read it is refused.
    let out = pellicula(&["encode", "in.bin", "open.mp4"], dir);
    assert!(!out.status.success());
    assert!(!dir.join("open.mp4").exists());

    let fast = ["--hold", "1", "--group-data", "20", "--group-parity", "6"];
    let out = pellicula(
        &[&["encode", "in.bin", "two.mp4", "-r", &ours, "-r", &friend][..], &fast].concat(),
        dir,
    );
    assert!(out.status.success(), "{}", stderr(&out));

    for key in ["ours.txt", "friend.txt"] {
        let name = format!("{key}.bin");
        let out = pellicula(&["decode", "two.mp4", &name, "-i", key], dir);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(fs::read(dir.join(&name)).unwrap(), data);
    }
    let out = pellicula(&["decode", "two.mp4", "stolen.bin", "-i", "stranger.txt"], dir);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("cannot decrypt"), "{}", stderr(&out));
    assert!(!dir.join("stolen.bin").exists());
    assert!(!dir.join("stolen.bin.partial").exists());

    // Passphrases, from a file.
    fs::write(dir.join("pass.txt"), "correct horse battery staple\n").unwrap();
    fs::write(dir.join("wrong.txt"), "incorrect horse\n").unwrap();
    let out = pellicula(
        &[&["encode", "in.bin", "pass.mp4", "--passphrase-file", "pass.txt"][..], &fast].concat(),
        dir,
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let out = pellicula(&["decode", "pass.mp4", "pass.bin", "--passphrase-file", "pass.txt"], dir);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(fs::read(dir.join("pass.bin")).unwrap(), data);
    let out = pellicula(&["decode", "pass.mp4", "no.bin", "--passphrase-file", "wrong.txt"], dir);
    assert!(!out.status.success());
    assert!(!dir.join("no.bin").exists());
    // With no terminal attached, asking for a passphrase fails instead of hanging.
    let out = pellicula(&["decode", "pass.mp4", "no.bin", "--passphrase"], dir);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--passphrase-file"));
}

#[test]
fn a_modified_or_shortened_stream_is_rejected_and_writes_nothing() {
    if !have_ffmpeg() {
        return;
    }
    let scratch = Scratch::new("tamper");
    let dir = &scratch.0;
    let data = noise(200_000);
    let public = keygen(dir, "key.txt");
    let sealed = seal(&data, &public);

    // A stream made by the age library itself opens: the stored format is plain age.
    video_of(&sealed, dir, "good.mp4");
    let out = pellicula(&["decode", "good.mp4", "good.bin", "-i", "key.txt"], dir);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(fs::read(dir.join("good.bin")).unwrap(), data);

    // One flipped bit deep in the stream, in frames that are otherwise perfect.
    let mut flipped = sealed.clone();
    flipped[150_000] ^= 0x01;
    video_of(&flipped, dir, "flipped.mp4");
    let out = pellicula(&["decode", "flipped.mp4", "flipped.bin", "-i", "key.txt"], dir);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("damaged or was modified"), "{}", stderr(&out));
    assert!(!dir.join("flipped.bin").exists());
    assert!(!dir.join("flipped.bin.partial").exists());

    // The end cut off exactly at a chunk boundary, so every remaining chunk is genuine.
    let header = sealed.len() - (data.len() + data.len().div_ceil(65536) * 16);
    let cut = &sealed[..header + 65536 + 16];
    video_of(cut, dir, "cut.mp4");
    let out = pellicula(&["decode", "cut.mp4", "cut.bin", "-i", "key.txt"], dir);
    assert!(!out.status.success(), "a truncated stream was accepted");
    assert!(stderr(&out).contains("damaged or was modified"), "{}", stderr(&out));
    assert!(!dir.join("cut.bin").exists());

    // Bytes that are not an age stream at all.
    video_of(&noise(50_000), dir, "noise.mp4");
    let out = pellicula(&["decode", "noise.mp4", "noise.bin", "-i", "key.txt"], dir);
    assert!(!out.status.success());
    assert!(!dir.join("noise.bin").exists());
}
