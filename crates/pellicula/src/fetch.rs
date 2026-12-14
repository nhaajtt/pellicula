//! Downloading a video from a host with `yt-dlp`.
//!
//! `yt-dlp` is a separate program, run with the user's configuration ignored
//! so that it does exactly what is asked here and nothing else.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};

use crate::sandbox;

/// Arguments for one download: the video-only stream of the wanted height
/// with the highest bitrate, or the closest below it, not AV1 if anything
/// else is offered.
fn arguments(url: &str, output: &Path, height: u16) -> Result<Vec<OsString>> {
    ensure!(url.starts_with("https://"), "the address must start with https://");
    ensure!(
        !url.chars().any(|c| c.is_whitespace() || c.is_control()),
        "the address contains spaces or control characters"
    );
    // `%` starts a field in yt-dlp's output template; double it to keep it literal.
    let template = output.to_str().context("output path is not valid Unicode")?.replace('%', "%%");
    // Anything but AV1 first: in the survival matrix (docs/HOSTS.md) SVT-AV1
    // never gave a readable video, H.264 and VP9 did. AV1 is taken only when
    // the host offers nothing else.
    let format = format!(
        "bv[height={height}][vcodec!^=av01]/bv[height<={height}][vcodec!^=av01]\
         /bv[height={height}]/bv[height<={height}]"
    );
    let fixed = ["--no-config", "--no-playlist", "--no-exec", "--format-sort", "br", "--format"];
    let mut args: Vec<OsString> = fixed.iter().map(OsString::from).collect();
    args.extend([format.into(), "--output".into(), template.into(), "--".into(), url.into()]);
    Ok(args)
}

/// Download the video at `url` to `output`.
pub(crate) fn fetch(program: &OsStr, url: &str, output: &Path, height: u16) -> Result<()> {
    let mut cmd = Command::new(program);
    cmd.args(arguments(url, output, height)?).stdin(Stdio::null());
    // Without a console nobody sees yt-dlp's messages; keep them for errors.
    let hidden = sandbox::windows_hidden();
    if hidden {
        sandbox::quiet(&mut cmd).stdout(Stdio::null()).stderr(Stdio::piped());
    }
    let mut child = cmd.spawn().with_context(|| {
        format!(
            "cannot run {}; install yt-dlp or pass --yt-dlp <path>",
            Path::new(program).display()
        )
    })?;
    let mut said = String::new();
    if let Some(stderr) = child.stderr.take() {
        let _ = stderr.take(64 * 1024).read_to_string(&mut said);
    }
    let status = child.wait().context("waiting for yt-dlp")?;
    if !status.success() {
        let last = said.lines().rev().find(|l| l.starts_with("ERROR")).unwrap_or_default();
        bail!("yt-dlp failed ({status}) {last}");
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
        assert!(text.contains(&concat!(
            "bv[height=720][vcodec!^=av01]/bv[height<=720][vcodec!^=av01]",
            "/bv[height=720]/bv[height<=720]"
        )));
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
