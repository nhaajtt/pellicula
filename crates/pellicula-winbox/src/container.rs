//! The identity a confined program runs as.

use std::fmt::Write as _;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::sys;

/// A fresh AppContainer, removed again when this is dropped.
pub(crate) struct Container {
    inner: sys::Profile,
}

impl Container {
    /// Make an AppContainer named for this process and moment, so that runs
    /// side by side never share rights.
    pub(crate) fn create() -> io::Result<Self> {
        let mut random = [0u8; 6];
        getrandom::fill(&mut random).map_err(io::Error::other)?;
        let mut suffix = String::new();
        for byte in random {
            let _ = write!(suffix, "{byte:02x}");
        }
        let name = format!("pellicula.{}.{suffix}", std::process::id());
        Ok(Self { inner: sys::Profile::create(&name)? })
    }

    pub(crate) fn profile(&self) -> &sys::Profile {
        &self.inner
    }

    /// The identity as text (`S-1-15-2-...`), as `icacls` writes it.
    pub(crate) fn sid(&self) -> &str {
        self.inner.sid_text()
    }

    /// Let the container use `path`. `rights` is what `icacls` accepts, such
    /// as `(R)` or `(OI)(CI)(RX)`. Returns a guard that takes the right away
    /// again.
    pub(crate) fn grant(&self, path: &Path, rights: &'static str) -> io::Result<Grant> {
        icacls(path, &["/grant", &format!("*{}:{rights}", self.sid())])?;
        Ok(Grant { path: path.to_owned(), sid: self.sid().to_owned() })
    }
}

/// A right given to a container, taken away on drop.
pub(crate) struct Grant {
    path: std::path::PathBuf,
    sid: String,
}

impl Drop for Grant {
    fn drop(&mut self) {
        let _ = icacls(&self.path, &["/remove", &format!("*{}", self.sid)]);
    }
}

fn icacls(path: &Path, args: &[&str]) -> io::Result<()> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let mut cmd = Command::new(Path::new(&root).join("System32").join("icacls.exe"));
    cmd.arg(path).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let status = cmd.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("icacls failed on {} ({status})", path.display())))
    }
}
