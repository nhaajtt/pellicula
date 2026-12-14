//! Damaged and hostile video files through the whole program.
//!
//! A real video is mutated (bytes flipped, ranges zeroed or swapped, box
//! sizes made enormous, the end cut off, garbage inserted) and given to
//! `verify` and `decode`. Whatever the file holds, the program must finish
//! in time without a panic, and `decode` must either restore exactly what
//! was stored or fail and leave nothing behind.
//!
//! `PELLICULA_MUTATIONS` sets how many files are tried (24 by default; a
//! long run uses hundreds) and `PELLICULA_MEMORY_MB`, on Linux with
//! `prlimit` installed, caps the address space of the program and of FFmpeg.
//! Needs `ffmpeg`; skipped without it unless `PELLICULA_REQUIRE_FFMPEG` is set.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, clippy::as_conversions)]

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Longest a single run may take.
const TIME_LIMIT: Duration = Duration::from_secs(60);

fn have_ffmpeg() -> bool {
    let found = Command::new("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success());
    assert!(
        found || std::env::var_os("PELLICULA_REQUIRE_FFMPEG").is_none(),
        "ffmpeg is required but was not found"
    );
    found
}

/// A small deterministic random number generator.
struct Rng(u64);

impl Rng {
    fn step(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.step() % n.max(1) as u64) as usize
    }
}

/// Where the names of boxes (or elements) that carry sizes are found.
fn box_positions(bytes: &[u8]) -> Vec<usize> {
    let names: [&[u8]; 8] =
        [b"moov", b"mdat", b"trak", b"stbl", b"stsz", b"stco", b"stts", b"mdia"];
    bytes
        .windows(4)
        .enumerate()
        .filter(|(at, w)| *at >= 4 && names.contains(w))
        .map(|(at, _)| at - 4)
        .collect()
}

fn mutate(original: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut bytes = original.to_vec();
    let len = bytes.len();
    match rng.below(7) {
        0 => {
            for _ in 0..=rng.below(8) {
                let at = rng.below(len);
                bytes[at] ^= 1 << rng.below(8);
            }
        }
        1 => {
            let at = rng.below(len);
            let n = 64 + rng.below(4096);
            bytes[at..(at + n).min(len)].fill(0);
        }
        2 => {
            // Make the size of a box or table enormous, or zero.
            let boxes = box_positions(&bytes);
            let at = boxes.get(rng.below(boxes.len())).copied().unwrap_or(0);
            let size: u32 = [0, 1, u32::MAX, 0x7FFF_FFFF, 8][rng.below(5)];
            bytes[at..at + 4].copy_from_slice(&size.to_be_bytes());
        }
        3 => bytes.truncate(1 + rng.below(len - 1)),
        4 => {
            let (a, n) = (rng.below(len), 100 + rng.below(20_000));
            let piece: Vec<u8> = bytes[a..(a + n).min(len)].to_vec();
            let at = rng.below(len);
            bytes.splice(at..at, piece);
        }
        5 => {
            let at = rng.below(len);
            let junk: Vec<u8> = (0..=rng.below(5000)).map(|_| rng.step() as u8).collect();
            bytes.splice(at..at, junk);
        }
        _ => {
            let n = 200 + rng.below(5000);
            let (a, b) = (rng.below(len.saturating_sub(n)), rng.below(len.saturating_sub(n)));
            for i in 0..n {
                bytes.swap(a + i, b + i);
            }
        }
    }
    bytes
}

/// Run the program on `args`, killing it when it takes too long.
fn run(args: &[&str], dir: &Path) -> (Option<i32>, String, Duration) {
    let me = env!("CARGO_BIN_EXE_pellicula");
    let mut command =
        match std::env::var("PELLICULA_MEMORY_MB").ok().filter(|_| cfg!(target_os = "linux")) {
            Some(mb) => {
                let mut c = Command::new("prlimit");
                c.arg(format!("--as={}", mb.parse::<u64>().unwrap() << 20)).arg("--").arg(me);
                c
            }
            None => Command::new(me),
        };
    let mut child = command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let mut stderr = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut stderr, &mut text);
        text
    });
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return (status.code(), reader.join().unwrap(), start.elapsed());
        }
        if start.elapsed() > TIME_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            return (None, format!("{args:?} did not finish in {TIME_LIMIT:?}"), start.elapsed());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn damaged_and_hostile_videos_end_in_time_without_a_panic_or_partial_output() {
    if !have_ffmpeg() {
        return;
    }
    let count: usize =
        std::env::var("PELLICULA_MUTATIONS").ok().and_then(|n| n.parse().ok()).unwrap_or(24);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mutated-mp4");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("album")).unwrap();
    let data: Vec<u8> =
        (0u32..30_000).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    fs::write(dir.join("album/data.bin"), &data).unwrap();
    fs::write(dir.join("pw.txt"), "mutation test\n").unwrap();
    let (code, said, _) = run(&["encode", "album", "good.mp4", "-P", "pw.txt", "-s", "safe"], &dir);
    assert_eq!(code, Some(0), "{said}");
    let original = fs::read(dir.join("good.mp4")).unwrap();

    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut restored, mut refused) = (0, 0);
    for case in 0..count {
        let bytes = mutate(&original, &mut rng);
        let name = format!("m{case}.mp4");
        fs::write(dir.join(&name), &bytes).unwrap();
        let out = format!("out{case}");
        for args in [vec!["verify", &name], vec!["decode", &name, &out, "-P", "pw.txt", "-M", "10"]]
        {
            let (code, said, took) = run(&args, &dir);
            assert!(
                matches!(code, Some(0 | 1)),
                "case {case} ({args:?}): ended with {code:?} after {took:?}: {said}"
            );
            assert!(!said.contains("panicked"), "case {case} ({args:?}): {said}");
        }
        let restored_file = dir.join(&out).join("album/data.bin");
        if restored_file.exists() {
            assert_eq!(fs::read(&restored_file).unwrap(), data, "case {case}: wrong data accepted");
            restored += 1;
        } else {
            assert!(!dir.join(&out).exists(), "case {case}: partial output left behind");
            refused += 1;
        }
        let _ = fs::remove_file(dir.join(&name));
        let _ = fs::remove_dir_all(dir.join(&out));
    }
    let mut report = std::io::stderr();
    writeln!(report, "{count} mutated files: {restored} restored exactly, {refused} refused")
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
}
