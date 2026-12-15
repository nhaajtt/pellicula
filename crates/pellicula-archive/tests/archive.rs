//! Round trips, and archives written by hand to attack the extractor.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, clippy::as_conversions)]

use std::fs;
use std::path::{Path, PathBuf};

use pellicula_archive::{ArchiveError, check_component, list, pack, unpack};

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("archive-{name}"));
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

/// Every file below `root`, as (relative path with '/', contents), sorted.
fn tree(root: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, Option<Vec<u8>>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = format!("{prefix}{}", entry.file_name().to_str().unwrap());
            if entry.file_type().unwrap().is_dir() {
                out.push((name.clone(), None));
                walk(&entry.path(), &format!("{name}/"), out);
            } else {
                out.push((name, Some(fs::read(entry.path()).unwrap())));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, "", &mut out);
    out.sort();
    out
}

#[test]
fn a_directory_tree_round_trips() {
    let scratch = Scratch::new("tree");
    let src = scratch.0.join("photos");
    fs::create_dir_all(src.join("2026/trip to Huế")).unwrap();
    fs::create_dir_all(src.join("empty")).unwrap();
    fs::write(src.join("readme.txt"), b"hello").unwrap();
    fs::write(src.join("zero"), b"").unwrap();
    fs::write(src.join("2026/trip to Huế/ảnh.raw"), vec![7u8; 300_000]).unwrap();

    let mut archive = Vec::new();
    let packed = pack(&src, &mut archive).unwrap();
    assert_eq!((packed.files, packed.dirs, packed.bytes), (3, 4, 300_005));
    assert_eq!(packed.skipped.len(), 0);

    // Packing is deterministic.
    let mut again = Vec::new();
    pack(&src, &mut again).unwrap();
    assert_eq!(archive, again);

    let dest = scratch.0.join("out");
    let unpacked = unpack(&archive[..], &dest, u64::MAX).unwrap();
    assert_eq!((unpacked.files, unpacked.dirs, unpacked.bytes), (3, 4, 300_005));
    assert_eq!(tree(&dest.join("photos")), tree(&src));
}

#[test]
fn a_single_file_keeps_its_name() {
    let scratch = Scratch::new("single");
    fs::write(scratch.0.join("notes.md"), b"# notes").unwrap();
    let mut archive = Vec::new();
    pack(&scratch.0.join("notes.md"), &mut archive).unwrap();
    let dest = scratch.0.join("out");
    unpack(&archive[..], &dest, u64::MAX).unwrap();
    assert_eq!(fs::read(dest.join("notes.md")).unwrap(), b"# notes");
}

#[cfg(unix)]
#[test]
fn links_are_left_out_and_reported() {
    let scratch = Scratch::new("links");
    let src = scratch.0.join("src");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("real"), b"x").unwrap();
    std::os::unix::fs::symlink("/etc/passwd", src.join("link")).unwrap();
    let mut archive = Vec::new();
    let summary = pack(&src, &mut archive).unwrap();
    assert_eq!(summary.files, 1);
    assert_eq!(summary.skipped.len(), 1);
    let dest = scratch.0.join("out");
    unpack(&archive[..], &dest, u64::MAX).unwrap();
    assert!(!dest.join("src/link").exists());
}

fn entry(tag: u8, path: &str, data: Option<&[u8]>) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend((path.len() as u16).to_be_bytes());
    out.extend(path.as_bytes());
    if let Some(data) = data {
        out.extend((data.len() as u64).to_be_bytes());
        out.extend(data);
    }
    out
}

fn archive(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"PLAR\x01".to_vec();
    for e in entries {
        out.extend(e);
    }
    out.push(0);
    out
}

/// Unpack a hand-made archive; return the error and check nothing escaped.
fn attack(name: &str, bytes: &[u8]) -> ArchiveError {
    let scratch = Scratch::new(name);
    let dest = scratch.0.join("out");
    let error = unpack(bytes, &dest, 1 << 20).unwrap_err();
    let outside: Vec<_> = fs::read_dir(&scratch.0)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n != "out")
        .collect();
    assert!(outside.is_empty(), "{name}: wrote outside the destination: {outside:?}");
    error
}

#[test]
fn paths_that_leave_the_destination_are_refused() {
    for (i, path) in [
        "../evil",
        "..",
        "a/../../evil",
        "/etc/passwd",
        "\\evil",
        "a\\..\\evil",
        "C:evil",
        "C:/evil",
        "a//b",
        "a/./b",
        "",
        "a/",
        "evil:stream",
        "nul",
        "NUL.txt",
        "con",
        "com1.log",
        "LPT9",
        "aux.h",
        "trailing.",
        "trailing ",
        "bad\nname",
        "what?",
        "a*b",
    ]
    .iter()
    .enumerate()
    {
        let bytes = archive(&[entry(2, path, Some(b"x"))]);
        let error = attack(&format!("path-{i}"), &bytes);
        assert!(
            matches!(error, ArchiveError::UnsafeName { .. } | ArchiveError::Malformed(_)),
            "{path:?} gave {error}"
        );
    }
}

#[test]
fn structural_tricks_are_refused() {
    let dir = |p: &str| entry(1, p, None);
    let file = |p: &str| entry(2, p, Some(b"data"));

    // A file inside a directory the archive never created.
    let e = attack("orphan", &archive(&[file("ghost/file")]));
    assert!(matches!(e, ArchiveError::Malformed(_)), "{e}");
    // A file used as a directory.
    let e = attack("file-as-dir", &archive(&[file("a"), file("a/b")]));
    assert!(matches!(e, ArchiveError::Malformed(_)), "{e}");
    // The same name twice, and names that differ only by case.
    let e = attack("twice", &archive(&[file("a"), file("a")]));
    assert!(matches!(e, ArchiveError::Duplicate(_)), "{e}");
    let e = attack("case", &archive(&[dir("Docs"), file("docs")]));
    assert!(matches!(e, ArchiveError::Duplicate(_)), "{e}");
    // Too deep.
    let deep = vec!["d"; 65].join("/");
    let e = attack("deep", &archive(&[dir(&deep)]));
    assert!(matches!(e, ArchiveError::UnsafeName { .. }), "{e}");
}

#[test]
fn damaged_and_oversized_archives_are_refused() {
    let good = archive(&[entry(2, "a", Some(&[1; 100]))]);
    assert!(matches!(attack("magic", b"PLAR\x02\x00"), ArchiveError::Malformed(_)));
    assert!(matches!(attack("empty", b""), ArchiveError::Malformed(_)));
    assert!(matches!(attack("tag", &archive(&[entry(9, "a", None)])), ArchiveError::Malformed(_)));
    assert!(matches!(attack("no-end", &good[..good.len() - 1]), ArchiveError::Malformed(_)));
    assert!(matches!(attack("short", &good[..good.len() - 50]), ArchiveError::Malformed(_)));
    let mut trailing = good.clone();
    trailing.push(0);
    assert!(matches!(attack("trailing", &trailing), ArchiveError::Malformed(_)));
    let mut non_utf8 = archive(&[entry(2, "ab", Some(b"x"))]);
    non_utf8[8] = 0xFF;
    assert!(matches!(attack("utf8", &non_utf8), ArchiveError::Malformed(_)));

    // A size field far beyond the limit is refused before any byte is written.
    let mut huge = b"PLAR\x01".to_vec();
    huge.extend([2, 0, 1, b'a']);
    huge.extend(u64::MAX.to_be_bytes());
    assert!(matches!(attack("huge", &huge), ArchiveError::TooLarge { .. }));
    // Many files that are each allowed but together are not.
    let many: Vec<_> =
        (0..12).map(|i| entry(2, &format!("f{i}"), Some(&vec![0; 100_000]))).collect();
    assert!(matches!(attack("sum", &archive(&many)), ArchiveError::TooLarge { .. }));
}

#[test]
fn an_existing_destination_is_never_touched() {
    let scratch = Scratch::new("exists");
    let dest = scratch.0.join("out");
    fs::create_dir(&dest).unwrap();
    fs::write(dest.join("keep"), b"mine").unwrap();
    let bytes = archive(&[entry(2, "keep", Some(b"theirs"))]);
    assert!(matches!(unpack(&bytes[..], &dest, u64::MAX), Err(ArchiveError::DestinationExists(_))));
    assert_eq!(fs::read(dest.join("keep")).unwrap(), b"mine");
}

#[test]
fn component_rules() {
    for ok in
        ["a", "notes.md", ".hidden", "ảnh đẹp.jpg", "com10", "console", "nul0", "a.b.c", "COM"]
    {
        assert_eq!(check_component(ok), Ok(()), "{ok:?}");
    }
    for bad in [
        "",
        ".",
        "..",
        "a/b",
        "a\\b",
        "a:b",
        "x\0y",
        "CON",
        "prn.txt",
        "Aux",
        "COM1",
        "lpt1.x",
        "a.",
        "a ",
        "<",
        "\u{7f}",
        "COM\u{b9}",
        "com\u{b2}.txt",
        "LPT\u{b3}",
    ] {
        assert!(check_component(bad).is_err(), "{bad:?}");
    }
    assert!(check_component(&"x".repeat(255)).is_ok());
    assert!(check_component(&"x".repeat(256)).is_err());
}

#[test]
fn listing_shows_every_entry_and_writes_nothing() {
    let dir = Scratch::new("listing");
    let root = dir.0.join("album");
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::write(root.join("a.txt"), b"hello").unwrap();
    fs::write(root.join("sub/b.bin"), vec![1u8; 70_000]).unwrap();
    let mut packed = Vec::new();
    pack(&root, &mut packed).unwrap();

    let before = fs::read_dir(&dir.0).unwrap().count();
    let mut seen = Vec::new();
    let summary = list(&packed[..], |path, size| seen.push((path.to_owned(), size))).unwrap();
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), before);
    assert_eq!((summary.files, summary.dirs, summary.bytes), (2, 2, 70_005));
    assert_eq!(
        seen,
        [
            ("album".to_owned(), None),
            ("album/a.txt".to_owned(), Some(5)),
            ("album/sub".to_owned(), None),
            ("album/sub/b.bin".to_owned(), Some(70_000)),
        ]
    );

    // The rules of extraction apply to listing too.
    assert!(list(&packed[..packed.len() - 1], |_, _| {}).is_err());
    let hostile = archive(&[entry(1, "..", None)]);
    assert!(matches!(list(&hostile[..], |_, _| {}), Err(ArchiveError::UnsafeName { .. })));
}

/// Directory entries for nested names of the given lengths, outermost first.
fn nested(lengths: &[usize]) -> (Vec<Vec<u8>>, String) {
    let mut path = String::new();
    let mut entries = Vec::new();
    for &length in lengths {
        if !path.is_empty() {
            path.push('/');
        }
        path.push_str(&"n".repeat(length));
        entries.push(entry(1, &path, None));
    }
    (entries, path)
}

#[test]
fn the_path_limits_are_exact() {
    // 1024 bytes is the longest path; one more is refused before it is examined.
    let (entries, path) = nested(&[255, 255, 255, 254, 1]);
    assert_eq!(path.len(), 1024);
    assert_eq!(list(&archive(&entries)[..], |_, _| {}).unwrap().dirs, 5);
    let (entries, path) = nested(&[255, 255, 255, 255, 1]);
    assert_eq!(path.len(), 1025);
    assert!(matches!(
        list(&archive(&entries)[..], |_, _| {}),
        Err(ArchiveError::Malformed("path too long"))
    ));

    // 64 levels is the deepest nesting.
    let (entries, _) = nested(&[1; 64]);
    assert_eq!(list(&archive(&entries)[..], |_, _| {}).unwrap().dirs, 64);
    let (entries, _) = nested(&[1; 65]);
    assert!(matches!(
        list(&archive(&entries)[..], |_, _| {}),
        Err(ArchiveError::UnsafeName { why: "nested too deeply", .. })
    ));
}

#[test]
fn errors_describe_themselves_and_keep_their_cause() {
    use std::error::Error;
    let dir = Scratch::new("errors");
    let nowhere = dir.0.join("missing/parent/out");
    let failed = unpack(&archive(&[])[..], &nowhere, u64::MAX).unwrap_err();
    assert!(failed.to_string().contains("cannot create"), "{failed}");
    assert!(failed.source().is_some());
    assert!(!matches!(failed, ArchiveError::DestinationExists(_)));
    let odd = ArchiveError::Malformed("the reason");
    assert!(odd.to_string().contains("the reason"));
    assert!(odd.source().is_none());
    assert!(ArchiveError::Duplicate("twice.txt".into()).to_string().contains("twice.txt"));
    assert!(ArchiveError::TooLarge { declared: 2, limit: 1 }.to_string().len() > 10);
}

#[test]
fn too_many_entries_are_refused_before_they_cost_memory() {
    let mut bytes = b"PLAR\x01".to_vec();
    for i in 0..=pellicula_archive::MAX_ENTRIES {
        bytes.extend(entry(2, &format!("f{i}"), Some(b"")));
    }
    bytes.push(0);
    let error = list(&bytes[..], |_, _| {}).unwrap_err();
    assert!(matches!(error, ArchiveError::TooManyEntries), "{error}");
}

#[test]
fn a_path_nobody_could_open_later_is_refused_before_it_is_created() {
    let scratch = Scratch::new("long");
    let dest = scratch.0.join("out");
    let deep = (0..16).map(|_| "d".repeat(250)).collect::<Vec<_>>();
    let mut entries = Vec::new();
    for depth in 1..=deep.len() {
        entries.push(entry(1, &deep[..depth].join("/"), None));
    }
    let bytes = archive(&entries);
    // Each name is short, but from the fifth entry on the path is longer than
    // MAX_PATH. Where the file system stops it first (Windows, at 260 bytes)
    // that is an I/O error; where it does not, the reader refuses the length
    // of the entry before anything of it is created.
    let error = unpack(&bytes[..], &dest, 1 << 20).unwrap_err();
    assert!(
        matches!(
            error,
            ArchiveError::UnsafeName { .. }
                | ArchiveError::Io { .. }
                | ArchiveError::Malformed("path too long")
        ),
        "{error}"
    );
    let mut deepest = dest.clone();
    for part in &deep[..4] {
        deepest.push(part);
    }
    assert!(!deepest.join(&deep[4]).exists(), "the path that is too long was created");
}
