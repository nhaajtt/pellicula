//! The format 2 container: write, read, and refuse what it must.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::as_conversions
)]

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use pellicula_archive::ArchiveError;
use pellicula_archive::container2::{
    self, Index, Meta, extra_bytes, padded_len, trailer_in_last_chunk,
};

const ID: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

struct Tmp(PathBuf);

impl Tmp {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("pellicula-c2-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn noise(n: usize) -> Vec<u8> {
    let mut x = 0x1234_5678u32;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        })
        .collect()
}

fn tree(root: &Path) {
    let dir = root.join("album");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("text.txt"), b"hello hello hello hello\n".repeat(500)).unwrap();
    fs::write(dir.join("noise.bin"), noise(100_000)).unwrap();
    fs::write(dir.join("empty"), b"").unwrap();
    fs::write(dir.join("sub").join("b.txt"), b"second").unwrap();
    let old = fs::File::options().write(true).open(dir.join("text.txt")).unwrap();
    old.set_modified(UNIX_EPOCH + Duration::from_secs(1_500_000_000)).unwrap();
}

fn make(root: &Path, times: bool) -> Vec<u8> {
    let plan = container2::plan(&root.join("album"), times).unwrap();
    let mut out = Vec::new();
    container2::write(&plan, ID, &mut out).unwrap();
    out
}

#[test]
fn round_trips_with_times_and_checks_every_part() {
    let t = Tmp::new("round");
    tree(&t.0);
    let bytes = make(&t.0, true);
    assert!(trailer_in_last_chunk(bytes.len() as u64));
    assert_eq!(bytes.len() as u64, padded_len(bytes.len() as u64));
    let out = t.0.join("out");
    let s = container2::unpack(&bytes[..], Some(&out), u64::MAX, Some(ID), |_, _| {}).unwrap();
    assert_eq!((s.files, s.dirs), (4, 2));
    assert_eq!(
        fs::read(out.join("album/text.txt")).unwrap(),
        b"hello hello hello hello\n".repeat(500)
    );
    assert_eq!(fs::read(out.join("album/noise.bin")).unwrap(), noise(100_000));
    assert_eq!(fs::read(out.join("album/sub/b.txt")).unwrap(), b"second");
    let when = fs::metadata(out.join("album/text.txt")).unwrap().modified().unwrap();
    assert_eq!(when, UNIX_EPOCH + Duration::from_secs(1_500_000_000));
    // the stream id must match
    let again = t.0.join("again");
    assert!(
        container2::unpack(&bytes[..], Some(&again), u64::MAX, Some([9; 8]), |_, _| {}).is_err()
    );
}

#[test]
fn no_times_leaves_them_out_and_restore_still_works() {
    let t = Tmp::new("notimes");
    tree(&t.0);
    let with = make(&t.0, true);
    let without = make(&t.0, false);
    assert!(without.len() <= with.len());
    container2::unpack(&without[..], Some(&t.0.join("out")), u64::MAX, None, |_, _| {}).unwrap();
    let mut idx = Cursor::new(without.clone());
    let index = Index::open(&mut idx, without.len() as u64, Some(ID)).unwrap();
    index
        .entries(&mut idx, |e| {
            assert_eq!(e.meta.mtime, None);
            Ok(())
        })
        .unwrap();
}

#[test]
fn lists_and_extracts_one_file_through_the_table() {
    let t = Tmp::new("one");
    tree(&t.0);
    let bytes = make(&t.0, true);
    let total = bytes.len() as u64;
    let mut r = Cursor::new(bytes);
    let index = Index::open(&mut r, total, Some(ID)).unwrap();
    let mut found = None;
    let mut names = Vec::new();
    let n = index
        .entries(&mut r, |e| {
            names.push(e.path.clone());
            if e.path == "album/noise.bin" {
                found = Some(e);
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(n, 6);
    assert_eq!(
        names,
        [
            "album",
            "album/empty",
            "album/noise.bin",
            "album/sub",
            "album/sub/b.txt",
            "album/text.txt"
        ]
    );
    let target = t.0.join("one.bin");
    index.extract(&mut r, &found.unwrap(), &target).unwrap();
    assert_eq!(fs::read(target).unwrap(), noise(100_000));
}

#[test]
fn the_padding_rule_keeps_the_trailer_in_the_last_chunk_for_every_length() {
    for len in 1..(1u64 << 26) {
        let padded = padded_len(len);
        assert!(padded >= len);
        assert!(trailer_in_last_chunk(padded), "length {len} pads to {padded}");
    }
    // a hand-made container whose last chunk would hold fewer than 16 bytes is refused
    assert!(!trailer_in_last_chunk(65_536 + 15));
    assert!(trailer_in_last_chunk(65_536 + 16));
    assert!(trailer_in_last_chunk(65_536));
}

/// Assemble a container by hand: entries are (path, extra bytes without the length prefix).
fn assemble(entries: &[(&str, &[u8])], count_claim: Option<u32>) -> Vec<u8> {
    let mut out = b"PLC2\0\0\0\0".to_vec();
    out.extend_from_slice(&ID);
    let mut toc = b"PLT2".to_vec();
    toc.extend_from_slice(&count_claim.unwrap_or(entries.len() as u32).to_be_bytes());
    for (path, items) in entries {
        let offset = out.len() as u64;
        let mut extra = (items.len() as u16).to_be_bytes().to_vec();
        extra.extend_from_slice(items);
        out.push(2);
        out.push(0);
        out.extend_from_slice(&(path.len() as u16).to_be_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&extra);
        out.extend_from_slice(&0u64.to_be_bytes());
        out.extend_from_slice(&0u64.to_be_bytes());
        toc.extend_from_slice(&[2, 0]);
        toc.extend_from_slice(&(path.len() as u16).to_be_bytes());
        toc.extend_from_slice(path.as_bytes());
        toc.extend_from_slice(&extra);
        toc.extend_from_slice(&0u64.to_be_bytes());
        toc.extend_from_slice(&0u64.to_be_bytes());
        toc.extend_from_slice(&offset.to_be_bytes());
    }
    let toc_offset = out.len() as u64;
    out.extend_from_slice(&toc);
    let total = out.len() as u64 + 16;
    out.resize(out.len() + (padded_len(total) - total) as usize, 0);
    out.extend_from_slice(b"PLE2");
    out.extend_from_slice(&toc_offset.to_be_bytes());
    out.extend_from_slice(&(toc.len() as u32).to_be_bytes());
    out
}

fn open_list(bytes: &[u8]) -> Result<u64, ArchiveError> {
    let mut r = Cursor::new(bytes.to_vec());
    let index = Index::open(&mut r, bytes.len() as u64, Some(ID))?;
    index.entries(&mut r, |_| Ok(()))
}

#[test]
fn unknown_extra_types_are_skipped_below_128_and_refused_from_128() {
    let time = [1u8, 0, 8, 0, 0, 0, 0, 0, 0, 0, 5];
    assert_eq!(open_list(&assemble(&[("a", &time)], None)).unwrap(), 1);
    let mut with_unknown = time.to_vec();
    with_unknown.extend_from_slice(&[77, 0, 2, 0xAA, 0xBB]); // an unknown hint after the time
    assert_eq!(open_list(&assemble(&[("a", &with_unknown)], None)).unwrap(), 1);
    let mut newer = time.to_vec();
    newer.extend_from_slice(&[130, 0, 0]);
    assert!(matches!(open_list(&assemble(&[("a", &newer)], None)), Err(ArchiveError::Newer)));
    // out of order, repeated, wrong length, executable with a value
    for bad in [
        &[2u8, 0, 0, 1, 0, 8, 0, 0, 0, 0, 0, 0, 0, 5][..],
        &[1, 0, 8, 0, 0, 0, 0, 0, 0, 0, 5, 1, 0, 8, 0, 0, 0, 0, 0, 0, 0, 5],
        &[1, 0, 4, 0, 0, 0, 5],
        &[2, 0, 1, 7],
    ] {
        assert!(
            matches!(open_list(&assemble(&[("a", bad)], None)), Err(ArchiveError::Malformed(_))),
            "{bad:?}"
        );
    }
    // an extra over 4 KiB
    let big = vec![77u8; 0]
        .into_iter()
        .chain([77u8, 0x10, 0x01])
        .chain(vec![0u8; 0x1001])
        .collect::<Vec<u8>>();
    assert!(open_list(&assemble(&[("a", &big)], None)).is_err());
}

#[test]
fn hostile_tables_are_refused_before_anything_is_allocated_by_their_claims() {
    // a table that claims 4 billion entries
    assert!(matches!(
        open_list(&assemble(&[("a", &[])], Some(u32::MAX))),
        Err(ArchiveError::TooManyEntries)
    ));
    // a count that does not match the length
    assert!(open_list(&assemble(&[("a", &[]), ("b", &[])], Some(5))).is_err());
    // a trailer that points outside
    let mut bytes = assemble(&[("a", &[])], None);
    let n = bytes.len();
    bytes[n - 12..n - 4].copy_from_slice(&u64::MAX.to_be_bytes());
    assert!(open_list(&bytes).is_err());
    // nothing but a head
    assert!(open_list(b"PLC2\0\0\0\0\x01\x02\x03\x04\x05\x06\x07\x08").is_err());
    // duplicate paths ignoring case, a path with '..'
    assert!(matches!(
        open_list(&assemble(&[("a", &[]), ("A", &[])], None)),
        Err(ArchiveError::Duplicate(_))
    ));
    assert!(open_list(&assemble(&[("..", &[])], None)).is_err());
}

#[test]
fn damage_to_a_whole_container_is_refused_not_trusted() {
    let t = Tmp::new("tamper");
    tree(&t.0);
    let good = make(&t.0, true);
    // flip one byte at a spread of places: every result is an error or the same files, never a panic
    for (n, at) in (0..good.len()).step_by(good.len() / 97 + 1).enumerate() {
        let mut bytes = good.clone();
        bytes[at] ^= 0x55;
        let dest = t.0.join(format!("t{n}"));
        let _ = container2::unpack(&bytes[..], Some(&dest), u64::MAX, Some(ID), |_, _| {});
    }
    // nonzero padding, data after the trailer, a changed table
    let mut bytes = good.clone();
    let end = bytes.len();
    let toc_len = u32::from_be_bytes(bytes[end - 4..].try_into().unwrap()) as usize;
    let toc_off = u64::from_be_bytes(bytes[end - 12..end - 4].try_into().unwrap()) as usize;
    let pad_at = toc_off + toc_len;
    if pad_at + 16 < end {
        bytes[pad_at] = 1;
        assert!(
            container2::unpack(&bytes[..], Some(&t.0.join("p1")), u64::MAX, Some(ID), |_, _| {})
                .is_err()
        );
    }
    let mut bytes = good.clone();
    bytes.push(0);
    assert!(
        container2::unpack(&bytes[..], Some(&t.0.join("p2")), u64::MAX, Some(ID), |_, _| {})
            .is_err()
    );
    let mut bytes = good;
    bytes[toc_off + 12] ^= 0xFF;
    assert!(
        container2::unpack(&bytes[..], Some(&t.0.join("p3")), u64::MAX, Some(ID), |_, _| {})
            .is_err()
    );
}

#[test]
fn extra_bytes_match_the_specification() {
    let e = extra_bytes(Meta { mtime: Some(1_700_000_000), exe: true }, false);
    assert_eq!(&e[..2], &[0, 14]);
    assert_eq!(&e[2..5], &[1, 0, 8]);
    assert_eq!(&e[13..], &[2, 0, 0]);
    assert_eq!(extra_bytes(Meta::default(), false), [0, 0]);
    assert_eq!(extra_bytes(Meta { mtime: None, exe: true }, true), [0, 0]);
}
