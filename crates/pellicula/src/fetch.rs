//! Downloading a video from a host with `yt-dlp`.
//!
//! `yt-dlp` is a separate program, run with the user's configuration ignored
//! so that it does exactly what is asked here and nothing else.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};

/// Arguments for one download: the video-only stream of the wanted height
/// with the highest bitrate, or the closest below it.
fn arguments(url: &str, output: &Path, height: u16) -> Result<Vec<OsString>> {
    ensure!(url.starts_with("https://"), "the address must start with https://");
    ensure!(
        !url.chars().any(|c| c.is_whitespace() || c.is_control()),
        "the address contains spaces or control characters"
    );
    // `%` starts a field in yt-dlp's output template; double it to keep it literal.
    let template = output.to_str().context("output path is not valid Unicode")?.replace('%', "%%");
    let format = format!("bv[height={height}]/bv[height<={height}]");
    let fixed = ["--no-config", "--no-playlist", "--no-exec", "--format-sort", "br", "--format"];
    let mut args: Vec<OsString> = fixed.iter().map(OsString::from).collect();
    args.extend([format.into(), "--output".into(), template.into(), "--".into(), url.into()]);
    Ok(args)
}

/// Download the video at `url` to `output`.
pub(crate) fn fetch(program: &OsStr, url: &str, output: &Path, height: u16) -> Result<()> {
    let status = Command::new(program)
        .args(arguments(url, output, height)?)
        .status()
        .with_context(|| {
            format!(
                "cannot run {}; install yt-dlp or pass --yt-dlp <path>",
                Path::new(program).display()
            )
        })?;
    if !status.success() {
        bail!("yt-dlp failed ({status})");
    }
    ensure!(output.is_file(), "yt-dlp reported success but wrote no file");
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_address_is_always_the_last_argument_after_a_separator() {
        let args =
            arguments("https://example.com/watch?v=-oops", Path::new("50%.mp4"), 720).unwrap();
        let text: Vec<&str> = args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(text[text.len() - 2..], ["--", "https://example.com/watch?v=-oops"]);
        assert!(text.contains(&"bv[height=720]/bv[height<=720]"));
        assert!(text.contains(&"50%%.mp4"));
        assert_eq!(text[0], "--no-config");
    }

    #[test]
    fn only_plain_https_addresses_are_accepted() {
        for bad in [
            "http://example.com/v",
            "file:///etc/passwd",
            "--exec=calc",
            "ytsearch:cats",
            "https://example.com/a b",
            "https://example.com/a\nb",
            "",
        ] {
            assert!(arguments(bad, Path::new("o.mp4"), 1080).is_err(), "{bad:?} was accepted");
        }
    }
}
