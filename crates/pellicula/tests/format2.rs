//! Format 2 through the whole program: encode, list, verify, decode, re-encode, cut.
//! Needs `ffmpeg`; skipped without it unless `PELLICULA_REQUIRE_FFMPEG` is set.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, clippy::as_conversions)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, UNIX_EPOCH};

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

fn ok(args: &[&str], dir: &Path) -> String {
    let out = pellicula(args, dir);
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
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

fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut x = 0x9E37_79B9_u32 ^ seed;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

fn make_album(dir: &Path) {
    let album = dir.join("album");
    fs::create_dir_all(album.join("deep/er")).unwrap();
    fs::write(album.join("a.bin"), noise(200_000, 1)).unwrap();
    fs::write(album.join("deep/text.txt"), "text, text, text\n".repeat(4000)).unwrap();
    fs::write(album.join("deep/er/empty"), b"").unwrap();
    fs::File::options()
        .write(true)
        .open(album.join("deep/text.txt"))
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_400_000_000))
        .unwrap();
    fs::write(dir.join("pw.txt"), "format two passphrase\n").unwrap();
}

fn same_tree(a: &Path, b: &Path) {
    for rel in ["a.bin", "deep/text.txt", "deep/er/empty"] {
        assert_eq!(fs::read(a.join(rel)).unwrap(), fs::read(b.join(rel)).unwrap(), "{rel}");
    }
}

const SETTINGS: [&str; 8] =
    ["--format", "2", "-s", "safe", "--group-data", "20", "--group-parity", "6"];

fn encode(dir: &Path, extra: &[&str]) {
    let mut args = vec!["encode", "album", "a.mp4", "-P", "pw.txt"];
    args.extend(SETTINGS);
    args.extend(extra);
    ok(&args, dir);
}

#[test]
fn a_format_2_video_lists_verifies_and_decodes_with_times() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-roundtrip");
    make_album(&s.0);
    encode(&s.0, &["--depth", "3"]);
    let listed = ok(&["list", "a.mp4", "-P", "pw.txt"], &s.0);
    assert!(listed.contains("album/deep/text.txt") && listed.contains("3 files"), "{listed}");
    let verified = ok(&["verify", "a.mp4"], &s.0);
    assert!(verified.contains("ok") || verified.len() > 1, "{verified}");
    ok(&["decode", "a.mp4", "restored", "-P", "pw.txt"], &s.0);
    same_tree(&s.0.join("album"), &s.0.join("restored/album"));
    let when = fs::metadata(s.0.join("restored/album/deep/text.txt")).unwrap().modified().unwrap();
    assert_eq!(when, UNIX_EPOCH + Duration::from_secs(1_400_000_000));
}

#[test]
fn no_times_stores_none_and_a_wrong_key_opens_nothing() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-notimes");
    make_album(&s.0);
    encode(&s.0, &["--no-times"]);
    ok(&["decode", "a.mp4", "restored", "-P", "pw.txt"], &s.0);
    same_tree(&s.0.join("album"), &s.0.join("restored/album"));
    fs::write(s.0.join("wrong.txt"), "another passphrase\n").unwrap();
    let out = pellicula(&["decode", "a.mp4", "nothing", "-P", "wrong.txt"], &s.0);
    assert!(!out.status.success());
    assert!(!s.0.join("nothing").exists() && !s.0.join("nothing.partial").exists());
}

#[test]
fn survives_a_re_encode_and_a_cut_at_the_start() {
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new("f2-damage");
    make_album(&s.0);
    encode(&s.0, &["--depth", "3"]);
    // a re-encode at a bitrate the safe setting keeps
    ffmpeg(
        &["-i", "a.mp4", "-c:v", "libx264", "-b:v", "3M", "-pix_fmt", "yuv420p", "re.mp4"],
        &s.0,
    );
    ok(&["decode", "re.mp4", "from-re", "-P", "pw.txt"], &s.0);
    same_tree(&s.0.join("album"), &s.0.join("from-re/album"));
    // the first second (10 frames of the video at hold 3) cut away
    ffmpeg(
        &[
            "-ss", "1", "-i", "a.mp4", "-c:v", "libx264", "-crf", "12", "-pix_fmt", "yuv420p",
            "cut.mp4",
        ],
        &s.0,
    );
    ok(&["decode", "cut.mp4", "from-cut", "-P", "pw.txt"], &s.0);
    same_tree(&s.0.join("album"), &s.0.join("from-cut/album"));
}
