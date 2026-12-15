//! The Python reader (`reference/decode2.py`, written from the document alone) on format 2 videos
//! of several interleave depths `D` (the program writes the depths 1, 7, 11 and 13 only): a stream shorter than one superblock (where
//! the number of groups is a rule of its own) and a long one, whole and with a hole that the groups
//! have to repair. The program and the Python reader must give back the same files.
//! Needs `ffmpeg` and the reference Python (`PELLICULA_REFERENCE_PYTHON`); skipped without them
//! unless the gate demands them.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, clippy::as_conversions)]

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use common::{Scratch, cut_out, have_ffmpeg, noise, ok, pellicula, read_all, reference_python};

fn album(dir: &Path, bytes: usize, seed: u32) -> Vec<(String, Vec<u8>)> {
    let files = vec![
        ("a.bin".to_owned(), noise(bytes, seed)),
        ("t.txt".to_owned(), "words, words\n".repeat(300).into_bytes()),
    ];
    for (name, data) in &files {
        let path = dir.join("album").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    fs::write(dir.join("pw.txt"), "format two passphrase\n").unwrap();
    files
}

fn names(dir: &Path) -> Vec<(String, Vec<u8>)> {
    read_all(dir)
        .into_iter()
        .map(|(p, b)| (p.strip_prefix("album/").unwrap_or(&p).to_owned(), b))
        .collect()
}

fn python_reads(
    dir: &Path,
    python: &std::ffi::OsStr,
    video: &str,
    out: &str,
) -> Vec<(String, Vec<u8>)> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reference/decode2.py");
    let run = Command::new(python)
        .arg("-I")
        .arg(script)
        .args([video, out, "--passphrase-file", "pw.txt"])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(run.status.success(), "{video}: {}", String::from_utf8_lossy(&run.stderr));
    names(&dir.join(out))
}

fn rust_reads(dir: &Path, video: &str, out: &str) -> Vec<(String, Vec<u8>)> {
    let run = pellicula(&["decode", video, out, "-P", "pw.txt"], dir);
    assert!(run.status.success(), "{video}: {}", String::from_utf8_lossy(&run.stderr));
    names(&dir.join(out))
}

/// One depth, one size: encode, read whole with both readers, then cut one second out of the
/// middle (10 body frames at the safe setting, within `D * m` = 18 for every `D` used here, with m = 6)
/// and read again with both.
fn one(depth: u32, bytes: usize, hole: bool) {
    let Some(python) = reference_python() else { return };
    if !have_ffmpeg() {
        return;
    }
    let s = Scratch::new(&format!("f2-python-{depth}-{bytes}"));
    let mut want = album(&s.0, bytes, depth);
    want.sort();
    let depth = depth.to_string();
    ok(
        &[
            "encode",
            "album",
            "a.mp4",
            "-P",
            "pw.txt",
            "--format",
            "2",
            "-s",
            "safe",
            "--group-data",
            "10",
            "--group-parity",
            "6",
            "--no-leader",
            "--depth",
            &depth,
        ],
        &s.0,
    );
    let mut videos = vec![("a.mp4", "whole")];
    if hole {
        cut_out(&s.0, "2.0", "2.99", "cut.mp4");
        videos.push(("cut.mp4", "with a hole"));
    }
    for (video, what) in videos {
        let (out_p, out_r) = (format!("py-{video}"), format!("rs-{video}"));
        let py = python_reads(&s.0, &python, video, &out_p);
        let rs = rust_reads(&s.0, video, &out_r);
        assert!(py == want, "D={depth} {what}: the Python reader gives other files");
        assert!(rs == want, "D={depth} {what}: the program gives other files");
    }
}

#[test]
fn python_reads_a_short_depth_with_a_hole_repaired() {
    one(7, 120_000, true);
}

#[test]
fn python_reads_a_stream_shorter_than_one_superblock() {
    // 80 KB is about 25 frames: fewer than the 50 of a full superblock at D = 7, k = 10
    one(7, 80_000, false);
}

#[test]
fn python_reads_a_long_stream_at_a_deep_depth() {
    one(13, 400_000, true);
}
