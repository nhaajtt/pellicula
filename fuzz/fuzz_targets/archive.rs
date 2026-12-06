//! Arbitrary bytes as an archive: no panic, and nothing is ever created
//! outside the destination directory.
#![no_main]

use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

use libfuzzer_sys::fuzz_target;

static RUN: AtomicU64 = AtomicU64::new(0);

fuzz_target!(|data: &[u8]| {
    let run = RUN.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("pellicula-fuzz-{}-{run}", std::process::id()));
    fs::create_dir(&root).expect("fresh scratch directory");
    let _ = pellicula_archive::unpack(data, &root.join("out"), 1 << 20);
    let escaped = fs::read_dir(&root)
        .expect("scratch directory is readable")
        .filter_map(Result::ok)
        .any(|entry| entry.file_name() != "out");
    fs::remove_dir_all(&root).expect("scratch directory is removable");
    assert!(!escaped, "something was created outside the destination");
});
