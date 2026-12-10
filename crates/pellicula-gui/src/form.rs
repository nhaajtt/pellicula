//! What the app decides without drawing anything: where helper programs
//! are, what names to suggest, and whether a form is ready to start.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// A helper program: next to this app if it was shipped there, else
/// whatever the system finds under `name`.
pub(crate) fn find_tool(name: &str, beside: Option<&Path>) -> OsString {
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_owned() };
    beside
        .map(|dir| dir.join(&file))
        .filter(|path| path.is_file())
        .map_or_else(|| OsString::from(name), PathBuf::into_os_string)
}

/// `notes.mp4` beside the file `notes.txt` or the folder `notes`.
pub(crate) fn video_for(input: &Path) -> PathBuf {
    let stem = if input.is_dir() { input.file_name() } else { input.file_stem() };
    let stem = stem.map_or_else(|| "video".into(), |s| s.to_string_lossy().into_owned());
    free_name(&input.with_file_name(format!("{stem}.mp4")))
}

/// A new folder named after the video, beside it: `notes` for `notes.mp4`
/// and for the parts `notes.001.mp4`, `notes.002.mp4`.
pub(crate) fn folder_for(video: &Path) -> PathBuf {
    let stem = video.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let base = match stem.rsplit_once('.') {
        Some((base, number)) if number.len() == 3 && number.bytes().all(|b| b.is_ascii_digit()) => {
            base
        }
        _ => stem.as_str(),
    };
    free_name(&video.with_file_name(if base.is_empty() { "files" } else { base }))
}

/// `path`, or `name (2).ext`, `name (3).ext` and so on, whichever is free.
pub(crate) fn free_name(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_owned();
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..10_000)
        .map(|n| path.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|candidate| !candidate.exists())
        .unwrap_or_else(|| path.to_owned())
}

/// Videos in the order their parts belong in.
pub(crate) fn in_order(mut videos: Vec<PathBuf>) -> Vec<PathBuf> {
    videos.sort();
    videos.dedup();
    videos
}

/// Why a form cannot start yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Missing {
    Input,
    Videos,
    Output,
    OutputExists,
    Password,
    PasswordsDiffer,
    KeyFile,
    Address,
}

/// How the data is locked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lock {
    Password,
    KeyFile,
}

/// The encode form is ready when there is an input, a place for the video
/// and a way to lock it.
pub(crate) fn encode_ready(
    input: Option<&Path>,
    output: &str,
    lock: Lock,
    passwords: (&str, &str),
    key: Option<&Path>,
) -> Result<(), Missing> {
    if !input.is_some_and(Path::exists) {
        return Err(Missing::Input);
    }
    if output.trim().is_empty() {
        return Err(Missing::Output);
    }
    lock_ready(lock, passwords, key, true)
}

/// The decode form is ready when there are videos, a new folder and a key.
pub(crate) fn decode_ready(
    videos: &[PathBuf],
    output: Option<&str>,
    lock: Lock,
    password: &str,
    key: Option<&Path>,
) -> Result<(), Missing> {
    if videos.is_empty() || !videos.iter().all(|v| v.is_file()) {
        return Err(Missing::Videos);
    }
    if let Some(output) = output {
        if output.trim().is_empty() {
            return Err(Missing::Output);
        }
        if Path::new(output.trim()).exists() {
            return Err(Missing::OutputExists);
        }
    }
    lock_ready(lock, (password, password), key, false)
}

/// The download form is ready with an `https://` address and a new file.
pub(crate) fn download_ready(url: &str, output: &str) -> Result<(), Missing> {
    if !url.trim().starts_with("https://") {
        return Err(Missing::Address);
    }
    if output.trim().is_empty() {
        return Err(Missing::Output);
    }
    if Path::new(output.trim()).exists() {
        return Err(Missing::OutputExists);
    }
    Ok(())
}

fn lock_ready(
    lock: Lock,
    (first, again): (&str, &str),
    key: Option<&Path>,
    twice: bool,
) -> Result<(), Missing> {
    match lock {
        Lock::Password if first.is_empty() => Err(Missing::Password),
        Lock::Password if twice && first != again => Err(Missing::PasswordsDiffer),
        Lock::Password => Ok(()),
        Lock::KeyFile if key.is_some_and(Path::is_file) => Ok(()),
        Lock::KeyFile => Err(Missing::KeyFile),
    }
}

/// `1.5 MB` and so on, in powers of 1024.
pub(crate) fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut unit = 0;
    let mut scaled = u128::from(bytes) * 10;
    while scaled >= 10 * 1024 && unit < UNITS.len() - 1 {
        scaled /= 1024;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{}.{} {}", scaled / 10, scaled % 10, UNITS[unit])
    }
}

/// `1:02:03` or `2:03`.
pub(crate) fn duration(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Seconds left, from the time taken so far and thousandths done.
pub(crate) fn remaining(elapsed_secs: u64, per_mille: u16) -> Option<u64> {
    (20..1000)
        .contains(&per_mille)
        .then(|| elapsed_secs * u64::from(1000 - per_mille) / u64::from(per_mille))
}

/// Bytes of regular files under `path`, for showing what was picked.
pub(crate) fn tree_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    std::fs::read_dir(path).map_or(0, |entries| {
        entries.filter_map(Result::ok).map(|entry| tree_size(&entry.path())).sum()
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::fs;

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("pellicula-gui-{name}-{}", std::process::id()));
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

    #[test]
    fn helper_programs_shipped_beside_the_app_win_over_the_path() {
        let dir = Scratch::new("tools");
        assert_eq!(find_tool("ffmpeg", Some(&dir.0)), OsString::from("ffmpeg"));
        assert_eq!(find_tool("ffmpeg", None), OsString::from("ffmpeg"));
        let file = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
        fs::write(dir.0.join(file), b"").unwrap();
        assert_eq!(find_tool("ffmpeg", Some(&dir.0)), dir.0.join(file).into_os_string());
    }

    #[test]
    fn suggested_names_sit_beside_the_input_and_never_clash() {
        let dir = Scratch::new("names");
        let file = dir.0.join("report.pdf");
        fs::write(&file, b"x").unwrap();
        assert_eq!(video_for(&file), dir.0.join("report.mp4"));
        fs::write(dir.0.join("report.mp4"), b"x").unwrap();
        assert_eq!(video_for(&file), dir.0.join("report (2).mp4"));
        let folder = dir.0.join("notes");
        fs::create_dir(&folder).unwrap();
        assert_eq!(video_for(&folder), dir.0.join("notes.mp4"));
        assert_eq!(folder_for(&dir.0.join("notes.002.mp4")), dir.0.join("notes (2)"));
        assert_eq!(folder_for(&dir.0.join("clip.mp4")), dir.0.join("clip"));
        assert_eq!(folder_for(&dir.0.join("v1.25.mp4")), dir.0.join("v1.25"));
        assert_eq!(folder_for(&dir.0.join(".mp4")), dir.0.join(".mp4"));
        assert_eq!(
            in_order(vec!["b.002.mp4".into(), "b.001.mp4".into(), "b.002.mp4".into()]),
            [PathBuf::from("b.001.mp4"), "b.002.mp4".into()]
        );
    }

    #[test]
    fn forms_say_what_is_missing_first() {
        let dir = Scratch::new("forms");
        let file = dir.0.join("a.bin");
        fs::write(&file, b"x").unwrap();
        let key = dir.0.join("k.pub");
        let (pw, none) = (("pw", "pw"), None);
        let input = Some(file.as_path());

        assert_eq!(encode_ready(None, "o.mp4", Lock::Password, pw, none), Err(Missing::Input));
        assert_eq!(encode_ready(input, " ", Lock::Password, pw, none), Err(Missing::Output));
        let empty = ("", "");
        assert_eq!(encode_ready(input, "o", Lock::Password, empty, none), Err(Missing::Password));
        let differ = ("pw", "pW");
        assert_eq!(
            encode_ready(input, "o", Lock::Password, differ, none),
            Err(Missing::PasswordsDiffer)
        );
        assert_eq!(encode_ready(input, "o", Lock::Password, pw, none), Ok(()));
        let missing_key = Some(key.as_path());
        assert_eq!(
            encode_ready(input, "o", Lock::KeyFile, empty, missing_key),
            Err(Missing::KeyFile)
        );
        fs::write(&key, b"age1").unwrap();
        assert_eq!(encode_ready(input, "o", Lock::KeyFile, empty, missing_key), Ok(()));

        let videos = vec![file.clone()];
        assert_eq!(decode_ready(&[], None, Lock::Password, "pw", none), Err(Missing::Videos));
        let gone = vec![dir.0.join("gone.mp4")];
        assert_eq!(decode_ready(&gone, None, Lock::Password, "pw", none), Err(Missing::Videos));
        assert_eq!(
            decode_ready(&videos, Some(""), Lock::Password, "pw", none),
            Err(Missing::Output)
        );
        let taken = dir.0.to_string_lossy().into_owned();
        assert_eq!(
            decode_ready(&videos, Some(&taken), Lock::Password, "pw", none),
            Err(Missing::OutputExists)
        );
        assert_eq!(decode_ready(&videos, None, Lock::Password, "", none), Err(Missing::Password));
        assert_eq!(decode_ready(&videos, Some("new"), Lock::Password, "pw", none), Ok(()));
        assert_eq!(decode_ready(&videos, None, Lock::KeyFile, "", missing_key), Ok(()));

        assert_eq!(download_ready("http://x", "o.mp4"), Err(Missing::Address));
        assert_eq!(download_ready("https://x", ""), Err(Missing::Output));
        assert_eq!(download_ready("https://x", &taken), Err(Missing::OutputExists));
        assert_eq!(download_ready(" https://x ", "o.mp4"), Ok(()));
    }

    #[test]
    fn numbers_read_naturally() {
        assert_eq!(size(1023), "1023 B");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(size(5 << 40), "5.0 TB");
        assert_eq!(duration(65), "1:05");
        assert_eq!(duration(3723), "1:02:03");
        assert_eq!(remaining(10, 500), Some(10));
        assert_eq!(remaining(10, 10), None);
        assert_eq!(remaining(10, 1000), None);
        let dir = Scratch::new("size");
        fs::create_dir(dir.0.join("sub")).unwrap();
        fs::write(dir.0.join("sub/a"), [0u8; 7]).unwrap();
        fs::write(dir.0.join("b"), [0u8; 3]).unwrap();
        assert_eq!(tree_size(&dir.0), 10);
        assert_eq!(tree_size(&dir.0.join("nothing")), 0);
    }
}
