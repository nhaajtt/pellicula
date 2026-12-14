//! A minimal archive of files and directories that is safe to extract.
//!
//! The format stores names and contents and nothing else: no links, no
//! permissions, no device files, no absolute paths. What it cannot express
//! cannot be used against the machine that extracts it.
//!
//! ```text
//! archive = "PLAR" 0x01 entry* 0x00
//! entry   = 0x01 path                      ; directory
//!         | 0x02 path size:u64 bytes       ; file
//! path    = len:u16 utf8                   ; components joined by '/'
//! ```
//!
//! Integers are big endian. A directory is always listed before anything
//! inside it. Extraction additionally refuses names that are unsafe on any
//! common system; see [`check_component`].

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

pub mod container2;

const MAGIC: &[u8; 5] = b"PLAR\x01";
const TAG_END: u8 = 0;
const TAG_DIR: u8 = 1;
const TAG_FILE: u8 = 2;

/// Longest path, in bytes, an archive may contain.
pub const MAX_PATH: usize = 1024;
/// Longest single name, in bytes.
pub const MAX_COMPONENT: usize = 255;
/// Deepest nesting of directories.
pub const MAX_DEPTH: usize = 64;
/// Most entries (files and directories) an archive may hold when it is read.
/// Every name is remembered to catch duplicates, so this bounds memory.
pub const MAX_ENTRIES: u64 = 500_000;
/// Most bytes of names, added up, an archive may hold when it is read.
pub const MAX_NAME_BYTES: u64 = 64 * 1024 * 1024;

/// Why packing or unpacking stopped.
#[derive(Debug)]
#[non_exhaustive]
pub enum ArchiveError {
    /// Reading or writing failed.
    Io {
        /// What was being done.
        what: String,
        /// The underlying error.
        source: io::Error,
    },
    /// A name cannot be stored or must not be extracted.
    UnsafeName {
        /// The offending path or name.
        name: String,
        /// What is wrong with it.
        why: &'static str,
    },
    /// The bytes are not a valid archive.
    Malformed(&'static str),
    /// Two entries would end up at the same place.
    Duplicate(String),
    /// The contents exceed the size limit given to [`unpack`].
    TooLarge {
        /// Bytes of file contents the archive declares, up to the entry that
        /// went over the limit.
        declared: u64,
        /// The limit.
        limit: u64,
    },
    /// The archive holds more entries, or longer names, than [`MAX_ENTRIES`]
    /// and [`MAX_NAME_BYTES`] allow.
    TooManyEntries,
    /// The place to extract into already exists.
    DestinationExists(PathBuf),
    /// A file changed size while it was being read.
    Changed(PathBuf),
    /// The container uses a feature a newer Pellicula wrote that this one does not know.
    Newer,
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { what, source } => write!(f, "{what}: {source}"),
            Self::UnsafeName { name, why } => write!(f, "unsafe name {name:?}: {why}"),
            Self::Malformed(why) => write!(f, "not a valid archive: {why}"),
            Self::Duplicate(name) => write!(f, "{name:?} appears more than once"),
            Self::TooLarge { declared, limit } => {
                write!(
                    f,
                    "the contents declare {declared} bytes, over the size limit of {limit} bytes"
                )
            }
            Self::TooManyEntries => f.write_str("the archive holds too many entries"),
            Self::DestinationExists(path) => write!(f, "{} already exists", path.display()),
            Self::Changed(path) => write!(f, "{} changed while being read", path.display()),
            Self::Newer => {
                f.write_str("this video was made by a newer Pellicula; get a newer Pellicula")
            }
        }
    }
}

impl std::error::Error for ArchiveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

fn io_at(what: &str, path: &Path) -> impl FnOnce(io::Error) -> ArchiveError {
    let what = format!("{what} {}", path.display());
    move |source| ArchiveError::Io { what, source }
}

fn io_stream(what: &'static str) -> impl FnOnce(io::Error) -> ArchiveError {
    move |source| match source.kind() {
        io::ErrorKind::UnexpectedEof => ArchiveError::Malformed("ends too early"),
        _ => ArchiveError::Io { what: what.to_owned(), source },
    }
}

/// What was packed or unpacked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// Regular files.
    pub files: u64,
    /// Directories.
    pub dirs: u64,
    /// Total size of the files in bytes.
    pub bytes: u64,
    /// Things left out while packing because the format cannot hold them:
    /// links and special files.
    pub skipped: Vec<PathBuf>,
}

/// Check one name of a path.
///
/// Refused: empty names, `.` and `..`, separators and drive or stream
/// markers (`/ \ :`), control characters, characters Windows forbids
/// (`< > " | ? *`), names ending in a dot or a space, names longer than
/// [`MAX_COMPONENT`] bytes, and Windows device names such as `CON` or
/// `NUL.txt`.
///
/// # Errors
///
/// A short description of the first problem found.
pub fn check_component(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err("empty name");
    }
    if name == "." || name == ".." {
        return Err("relative directory name");
    }
    if name.len() > MAX_COMPONENT {
        return Err("name too long");
    }
    if name.chars().any(|c| c.is_control() || r#"/\:<>"|?*"#.contains(c)) {
        return Err("forbidden character");
    }
    if name.ends_with(['.', ' ']) {
        return Err("ends with a dot or a space");
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ').to_ascii_uppercase();
    let numbered = |prefix: &str| {
        // Windows also reserves COM and LPT with a superscript digit.
        stem.strip_prefix(prefix).is_some_and(|rest| {
            let mut chars = rest.chars();
            matches!(chars.next(), Some('1'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'))
                && chars.next().is_none()
        })
    };
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || numbered("COM")
        || numbered("LPT")
    {
        return Err("reserved device name");
    }
    Ok(())
}

/// Longest full path, destination included, that is extracted. Windows
/// programs such as Explorer fail beyond 259 characters whatever the file
/// system allows, so a file nobody can open is refused up front.
#[cfg(windows)]
const MAX_EXTRACTED_PATH: usize = 259;
#[cfg(not(windows))]
const MAX_EXTRACTED_PATH: usize = 4000;

fn check_extracted_length(dest: &Path, stored: &str) -> Result<(), ArchiveError> {
    let full = dest.as_os_str().len().saturating_add(1).saturating_add(stored.len());
    if full > MAX_EXTRACTED_PATH {
        return Err(ArchiveError::UnsafeName {
            name: stored.to_owned(),
            why: "the full path would be too long here; extract nearer the top of a drive",
        });
    }
    Ok(())
}

fn check_path(path: &str) -> Result<(), ArchiveError> {
    let unsafe_name = |why| ArchiveError::UnsafeName { name: path.to_owned(), why };
    if path.len() > MAX_PATH {
        return Err(unsafe_name("path too long"));
    }
    if path.split('/').count() > MAX_DEPTH {
        return Err(unsafe_name("nested too deeply"));
    }
    path.split('/').try_for_each(check_component).map_err(unsafe_name)
}

/// Write `input`, a file or a directory tree, as an archive.
///
/// The archive contains the last name of `input` and everything below it.
/// Links and special files are skipped and listed in the summary.
///
/// # Errors
///
/// [`ArchiveError::UnsafeName`] if a name could not be extracted safely
/// elsewhere, [`ArchiveError::Changed`] if a file changes size while read,
/// or [`ArchiveError::Io`].
pub fn pack<W: Write>(input: &Path, out: W) -> Result<Summary, ArchiveError> {
    let absolute = fs::canonicalize(input).map_err(io_at("cannot find", input))?;
    let name = absolute
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| ArchiveError::UnsafeName {
            name: input.display().to_string(),
            why: "no usable file name",
        })?
        .to_owned();
    let mut packer = Packer { out: BufWriter::new(out), summary: Summary::default() };
    packer.out.write_all(MAGIC).map_err(io_stream("cannot write the archive"))?;
    packer.add(&absolute, &name)?;
    packer.out.write_all(&[TAG_END]).map_err(io_stream("cannot write the archive"))?;
    packer.out.flush().map_err(io_stream("cannot write the archive"))?;
    Ok(packer.summary)
}

struct Packer<W: Write> {
    out: BufWriter<W>,
    summary: Summary,
}

impl<W: Write> Packer<W> {
    fn header(&mut self, tag: u8, stored: &str) -> Result<(), ArchiveError> {
        check_path(stored)?;
        let len = u16::try_from(stored.len()).map_err(|_| ArchiveError::UnsafeName {
            name: stored.to_owned(),
            why: "path too long",
        })?;
        let write = |out: &mut BufWriter<W>| {
            out.write_all(&[tag])?;
            out.write_all(&len.to_be_bytes())?;
            out.write_all(stored.as_bytes())
        };
        write(&mut self.out).map_err(io_stream("cannot write the archive"))
    }

    fn add(&mut self, path: &Path, stored: &str) -> Result<(), ArchiveError> {
        // `symlink_metadata` does not follow links, so a link is seen as a link.
        let meta = fs::symlink_metadata(path).map_err(io_at("cannot read", path))?;
        if meta.is_dir() {
            self.header(TAG_DIR, stored)?;
            self.summary.dirs += 1;
            let mut names = Vec::new();
            for entry in fs::read_dir(path).map_err(io_at("cannot list", path))? {
                let entry = entry.map_err(io_at("cannot list", path))?;
                let name =
                    entry.file_name().into_string().map_err(|raw| ArchiveError::UnsafeName {
                        name: raw.to_string_lossy().into_owned(),
                        why: "not valid Unicode",
                    })?;
                names.push(name);
            }
            names.sort_unstable(); // the same tree always gives the same archive
            for name in names {
                self.add(&path.join(&name), &format!("{stored}/{name}"))?;
            }
        } else if meta.is_file() {
            self.header(TAG_FILE, stored)?;
            let size = meta.len();
            self.out
                .write_all(&size.to_be_bytes())
                .map_err(io_stream("cannot write the archive"))?;
            let file = File::open(path).map_err(io_at("cannot open", path))?;
            // One byte more than promised would mean the file grew.
            let copied = io::copy(&mut file.take(size.saturating_add(1)), &mut self.out)
                .map_err(io_at("cannot read", path))?;
            if copied != size {
                return Err(ArchiveError::Changed(path.to_owned()));
            }
            self.summary.files += 1;
            self.summary.bytes += size;
        } else {
            self.summary.skipped.push(path.to_owned());
        }
        Ok(())
    }
}

fn read_array<const N: usize>(input: &mut impl Read) -> Result<[u8; N], ArchiveError> {
    let mut buf = [0u8; N];
    input.read_exact(&mut buf).map_err(io_stream("cannot read the archive"))?;
    Ok(buf)
}

/// Extract an archive into `dest`, which must not exist yet.
///
/// Every name is checked before anything is created, files are never
/// overwritten, and nothing is created outside `dest`. `max_bytes` bounds the
/// total size of extracted files.
///
/// The archive must be the whole of `input`: bytes after its end are an error.
///
/// # Errors
///
/// Any [`ArchiveError`]. On error `dest` may hold a partial tree; the caller
/// decides whether to remove it.
pub fn unpack<R: Read>(input: R, dest: &Path, max_bytes: u64) -> Result<Summary, ArchiveError> {
    walk(input, Some(dest), max_bytes, |_, _| {})
}

/// Read an archive without extracting it, calling `visit` with the path of
/// every entry and, for a file, its size. Every rule of [`unpack`] is
/// enforced, so an archive that lists cleanly also extracts.
///
/// # Errors
///
/// As [`unpack`], except those about the destination.
pub fn list<R: Read>(
    input: R,
    visit: impl FnMut(&str, Option<u64>),
) -> Result<Summary, ArchiveError> {
    walk(input, None, u64::MAX, visit)
}

fn walk<R: Read>(
    input: R,
    dest: Option<&Path>,
    max_bytes: u64,
    mut visit: impl FnMut(&str, Option<u64>),
) -> Result<Summary, ArchiveError> {
    let mut input = BufReader::new(input);
    if &read_array::<5>(&mut input)? != MAGIC {
        return Err(ArchiveError::Malformed("wrong signature"));
    }
    if let Some(dest) = dest {
        match fs::create_dir(dest) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return Err(ArchiveError::DestinationExists(dest.to_owned()));
            }
            Err(e) => return Err(io_at("cannot create", dest)(e)),
        }
    }

    let mut summary = Summary::default();
    // Compared without regard to case, because many file systems do the same.
    let mut seen: HashSet<String> = HashSet::new();
    let mut dirs: HashSet<String> = HashSet::new();
    let mut buf = vec![0u8; 64 * 1024];
    let (mut entries, mut name_bytes) = (0u64, 0u64);
    loop {
        let [tag] = read_array(&mut input)?;
        if tag == TAG_END {
            let mut extra = [0u8; 1];
            return match input.read(&mut extra).map_err(io_stream("cannot read the archive"))? {
                0 => Ok(summary),
                _ => Err(ArchiveError::Malformed("data after the end")),
            };
        }
        if tag != TAG_DIR && tag != TAG_FILE {
            return Err(ArchiveError::Malformed("unknown entry type"));
        }
        let len = usize::from(u16::from_be_bytes(read_array(&mut input)?));
        if len > MAX_PATH {
            return Err(ArchiveError::Malformed("path too long"));
        }
        let mut raw = vec![0u8; len];
        input.read_exact(&mut raw).map_err(io_stream("cannot read the archive"))?;
        let stored =
            String::from_utf8(raw).map_err(|_| ArchiveError::Malformed("path is not UTF-8"))?;
        check_path(&stored)?;
        entries += 1;
        name_bytes += u64::try_from(stored.len()).unwrap_or(u64::MAX);
        if entries > MAX_ENTRIES || name_bytes > MAX_NAME_BYTES {
            return Err(ArchiveError::TooManyEntries);
        }
        if let Some(dest) = dest {
            check_extracted_length(dest, &stored)?;
        }

        let folded = stored.to_lowercase();
        if !seen.insert(folded.clone()) {
            return Err(ArchiveError::Duplicate(stored));
        }
        // The parent must be a directory this archive created: nothing is
        // ever written through a path that was not made here.
        if let Some((parent, _)) = folded.rsplit_once('/') {
            if !dirs.contains(parent) {
                return Err(ArchiveError::Malformed("entry outside a listed directory"));
            }
        }
        let target =
            dest.map(|dest| stored.split('/').fold(dest.to_owned(), |path, part| path.join(part)));

        if tag == TAG_DIR {
            if let Some(target) = &target {
                fs::create_dir(target).map_err(io_at("cannot create", target))?;
            }
            visit(&stored, None);
            dirs.insert(folded);
            summary.dirs += 1;
            continue;
        }
        let size = u64::from_be_bytes(read_array(&mut input)?);
        summary.bytes = summary.bytes.checked_add(size).filter(|&total| total <= max_bytes).ok_or(
            ArchiveError::TooLarge {
                declared: summary.bytes.saturating_add(size),
                limit: max_bytes,
            },
        )?;
        visit(&stored, Some(size));
        copy_contents(&mut input, target.as_deref(), size, &mut buf)?;
        summary.files += 1;
    }
}

/// Move `size` bytes of file contents from `input` to a new file at `target`,
/// or past them when only listing.
fn copy_contents<R: Read>(
    input: &mut BufReader<R>,
    target: Option<&Path>,
    size: u64,
    buf: &mut [u8],
) -> Result<(), ArchiveError> {
    let mut file = match target {
        Some(target) => Some((
            BufWriter::new(
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(target)
                    .map_err(io_at("cannot create", target))?,
            ),
            target,
        )),
        None => None,
    };
    let mut left = size;
    while left > 0 {
        let want = usize::try_from(left).map_or(buf.len(), |l| l.min(buf.len()));
        let chunk = buf.get_mut(..want).unwrap_or_default();
        input.read_exact(chunk).map_err(io_stream("cannot read the archive"))?;
        if let Some((file, target)) = &mut file {
            file.write_all(chunk).map_err(io_at("cannot write", target))?;
        }
        left -= u64::try_from(want).unwrap_or(left);
    }
    if let Some((file, target)) = &mut file {
        file.flush().map_err(io_at("cannot write", target))?;
    }
    Ok(())
}
