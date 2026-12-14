//! Keys and passphrases.
//!
//! Encryption is the age format. Secrets are read from key files, a
//! passphrase file or the terminal, never from the command line or the
//! environment, where other processes could see them.

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use age::secrecy::ExposeSecret;
pub use age::secrecy::SecretString;
pub use age::x25519::Recipient;
pub use age::{Encryptor, Identity};
use anyhow::{Context, Result, bail, ensure};

/// Upper bound on the scrypt cost accepted when decrypting. The cost is read
/// from the video, so without a bound a crafted video could keep the CPU
/// busy for hours. 2^22 is four times what age writes today.
const MAX_SCRYPT_LOG_N: u8 = 22;

/// Largest key file read; real ones are a few hundred bytes.
const MAX_KEY_FILE: usize = 1 << 20;

/// How a key file locked with a passphrase starts (an age file).
const LOCKED: &[u8] = b"age-encryption.org/v1\n";

/// An encryptor that a passphrase opens.
#[must_use]
pub fn passphrase_encryptor(passphrase: SecretString) -> age::Encryptor {
    age::Encryptor::with_user_passphrase(passphrase)
}

/// An encryptor that any of `keys` opens.
///
/// # Errors
///
/// When `keys` is empty.
pub fn recipients_encryptor(keys: &[age::x25519::Recipient]) -> Result<age::Encryptor> {
    let recipients = keys.iter().map(|r| -> &dyn age::Recipient { r });
    age::Encryptor::with_recipients(recipients).context("no public keys given")
}

/// Public keys from a file, one per line, such as the `.pub` file written by
/// [`generate`]. Blank lines and lines starting with `#` are ignored.
///
/// # Errors
///
/// When the file cannot be read, holds something else or holds no key.
pub fn read_recipients(path: &Path) -> Result<Vec<age::x25519::Recipient>> {
    let text =
        fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    let mut keys = Vec::new();
    for line in lines {
        let key = line.parse().map_err(|e: &str| {
            anyhow::anyhow!("{} holds something that is not a public key: {e}", path.display())
        })?;
        keys.push(key);
    }
    ensure!(!keys.is_empty(), "{} contains no public keys", path.display());
    Ok(keys)
}

/// What opens a video made with `passphrase`, however 0.6.0 may have read
/// it when the video was made: see [`passphrase_variants`]. The work the
/// video may ask for is capped, so a crafted video cannot keep the CPU busy
/// for hours.
#[must_use]
pub fn passphrase_identities(passphrase: SecretString) -> Vec<Box<dyn age::Identity>> {
    passphrases_identities(vec![passphrase])
}

/// The ways version 0.6.0 may have locked a video with what a person types:
/// a passphrase file that began with a byte order mark or ended in a lone
/// carriage return put those characters into the passphrase, which nobody
/// can type again. Most likely first.
fn passphrase_variants(passphrase: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for (mark, carriage) in [("", ""), ("\u{feff}", ""), ("", "\r"), ("\u{feff}", "\r")] {
        let variant = format!("{mark}{passphrase}{carriage}");
        if !all.contains(&variant) {
            all.push(variant);
        }
    }
    all
}

/// What opens a video made with any of `passphrases`, tried in order.
fn passphrases_identities(passphrases: Vec<SecretString>) -> Vec<Box<dyn age::Identity>> {
    let mut tried: Vec<String> = Vec::new();
    let mut each = Vec::new();
    for passphrase in passphrases {
        for variant in passphrase_variants(passphrase.expose_secret()) {
            if tried.contains(&variant) {
                continue;
            }
            let mut identity = age::scrypt::Identity::new(SecretString::from(variant.clone()));
            identity.set_max_work_factor(MAX_SCRYPT_LOG_N);
            each.push(identity);
            tried.push(variant);
        }
    }
    vec![Box::new(AnyPassphrase(each))]
}

/// Several passphrases as one identity. age treats a wrong passphrase as a
/// hard error because a file locked with one has no other recipient, so
/// trying them one identity at a time would stop at the first.
struct AnyPassphrase(Vec<age::scrypt::Identity>);

impl Identity for AnyPassphrase {
    fn unwrap_stanza(
        &self,
        stanza: &age_core::format::Stanza,
    ) -> Option<Result<age_core::format::FileKey, age::DecryptError>> {
        let mut failed = None;
        for identity in &self.0 {
            match identity.unwrap_stanza(stanza) {
                None => return None,
                Some(Err(age::DecryptError::DecryptionFailed)) => {
                    failed = Some(Err(age::DecryptError::DecryptionFailed));
                }
                other => return other,
            }
        }
        failed
    }
}

/// The keys in key files made by [`generate`]. A key file locked with a
/// passphrase is refused; use [`read_identities_asking`] for those.
///
/// # Errors
///
/// When a file cannot be read or holds no key.
pub fn read_identities(paths: &[PathBuf]) -> Result<Vec<Box<dyn age::Identity>>> {
    read_identities_asking(paths, &mut |path| {
        bail!("{} is locked with a passphrase", path.display())
    })
}

/// The keys in key files made by [`generate`], asking `ask` for the
/// passphrase of every file that is locked with one.
///
/// # Errors
///
/// When a file cannot be read, holds no key, or the passphrase is wrong.
pub fn read_identities_asking(
    paths: &[PathBuf],
    ask: &mut dyn FnMut(&Path) -> Result<SecretString>,
) -> Result<Vec<Box<dyn age::Identity>>> {
    let mut all: Vec<Box<dyn age::Identity>> = Vec::new();
    for path in paths {
        let bytes =
            fs::read(path).with_context(|| format!("cannot read key file {}", path.display()))?;
        ensure!(bytes.len() <= MAX_KEY_FILE, "{} is too large for a key file", path.display());
        let text = if bytes.starts_with(LOCKED) {
            let mut identity = age::scrypt::Identity::new(ask(path)?);
            identity.set_max_work_factor(MAX_SCRYPT_LOG_N);
            age::decrypt(&identity, &bytes)
                .map_err(|_| anyhow::anyhow!("wrong passphrase for {}", path.display()))?
        } else {
            bytes
        };
        let keys = age::IdentityFile::from_buffer(io::BufReader::new(&text[..]))
            .and_then(|file| file.into_identities().map_err(io::Error::other))
            .with_context(|| format!("invalid key file {}", path.display()))?;
        ensure!(!keys.is_empty(), "{} contains no keys", path.display());
        all.extend(keys.into_iter().map(|key| -> Box<dyn age::Identity> { key }));
    }
    Ok(all)
}

/// The first line of a file, as a passphrase: without a byte order mark and
/// without a trailing carriage return, which editors on Windows add and a
/// person cannot see or type. Version 0.6.0 kept them; [`passphrase_identities`]
/// still opens videos locked that way.
///
/// # Errors
///
/// When the file cannot be read or its first line is empty.
pub fn read_passphrase(path: &Path) -> Result<SecretString> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("cannot read passphrase file {}", path.display()))?;
    let raw = text.lines().next().unwrap_or_default();
    let clean = raw.strip_prefix('\u{feff}').unwrap_or(raw).trim_end_matches('\r');
    ensure!(!clean.is_empty(), "the first line of {} is empty", path.display());
    Ok(SecretString::from(clean.to_owned()))
}

/// Create a new key file, and next to it a `.pub` file holding the public
/// key. Returns the public key. With a `passphrase` the key file is locked
/// with it (an age file that the `age` tool opens too).
///
/// Both files appear together or not at all: they are written under
/// temporary names, readable by the user alone, and linked into place only
/// when both are complete.
///
/// # Errors
///
/// When either file exists or cannot be written. A key file is never
/// overwritten.
pub fn generate(path: &Path, passphrase: Option<SecretString>) -> Result<String> {
    let identity = age::x25519::Identity::generate();
    let public = identity.to_public().to_string();
    let mut public_name = path.file_name().context("key file has no name")?.to_os_string();
    public_name.push(".pub");
    let public_path = path.with_file_name(public_name);
    ensure!(!path.exists(), "{} already exists; a key file is never overwritten", path.display());
    ensure!(!public_path.exists(), "{} already exists", public_path.display());

    let mut text = format!("# pellicula key, in age format\n# public key: {public}\n").into_bytes();
    text.extend(identity.to_string().expose_secret().as_bytes());
    text.push(b'\n');
    let secret = match passphrase {
        Some(passphrase) => age::encrypt(&age::scrypt::Recipient::new(passphrase), &text)
            .context("cannot lock the key file")?,
        None => text,
    };

    let temp_key = temp_beside(path)?;
    let temp_public = temp_beside(&public_path)?;
    let written = write_private(&temp_key, &secret)
        .and_then(|()| {
            fs::write(&temp_public, format!("{public}\n"))
                .with_context(|| format!("cannot write {}", temp_public.display()))
        })
        .and_then(|()| link_new(&temp_key, path))
        .and_then(|()| {
            link_new(&temp_public, &public_path).inspect_err(|_| {
                let _ = fs::remove_file(path);
            })
        });
    let _ = fs::remove_file(&temp_key);
    let _ = fs::remove_file(&temp_public);
    written?;
    Ok(public)
}

/// A name for a temporary file next to `path`.
fn temp_beside(path: &Path) -> Result<PathBuf> {
    let mut random = [0u8; 6];
    getrandom::fill(&mut random).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    let mut suffix = String::new();
    for byte in random {
        let _ = write!(suffix, "{byte:02x}");
    }
    let mut name = path.file_name().context("file has no name")?.to_os_string();
    name.push(format!(".{suffix}.tmp"));
    Ok(path.with_file_name(name))
}

/// Create `path` new, readable by the user alone from the first byte, and
/// write `bytes` to it.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file =
        options.open(path).with_context(|| format!("cannot create {}", path.display()))?;
    #[cfg(windows)]
    user_only(path)?;
    file.write_all(bytes)?;
    file.sync_all().with_context(|| format!("cannot write {}", path.display()))
}

/// Remove every right to `path` but the current user's. Windows gives a new
/// file the rights of its folder, which often include other accounts.
#[cfg(windows)]
fn user_only(path: &Path) -> Result<()> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let user = std::env::var("USERNAME").context("cannot tell which user this is")?;
    let mut cmd = std::process::Command::new(Path::new(&root).join("System32").join("icacls.exe"));
    cmd.arg(path).arg("/inheritance:r").arg("/grant:r").arg(format!("{user}:(F)"));
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
    crate::sandbox::quiet(&mut cmd);
    let status = cmd.status().context("cannot restrict the key file to your account")?;
    ensure!(status.success(), "cannot restrict {} to your account", path.display());
    Ok(())
}

/// Give `temp` the final name `to`, failing if `to` exists. A hard link does
/// both at once; where the file system has none, fall back to checking and
/// renaming.
fn link_new(temp: &Path, to: &Path) -> Result<()> {
    match fs::hard_link(temp, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            bail!("{} already exists; a key file is never overwritten", to.display())
        }
        Err(_) => {
            ensure!(!to.exists(), "{} already exists", to.display());
            fs::rename(temp, to).with_context(|| format!("cannot create {}", to.display()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byte_order_mark_and_carriage_returns_are_not_part_of_the_passphrase() {
        let dir = Dir::new();
        let read = |text: &str| {
            fs::write(dir.0.join("p"), text).unwrap();
            read_passphrase(&dir.0.join("p")).map(|p| p.expose_secret().to_owned())
        };
        assert_eq!(read("hunter2\n").unwrap(), "hunter2");
        assert_eq!(read("hunter2\r\nsecond").unwrap(), "hunter2");
        assert_eq!(read("\u{feff}hunter2\r\n").unwrap(), "hunter2");
        assert_eq!(read("hunter2\r").unwrap(), "hunter2");
        assert!(read("\r\n").is_err());
        assert!(read("\u{feff}\n").is_err());
    }

    #[test]
    fn a_video_locked_with_the_old_reading_still_opens() {
        use std::io::{Read, Write};
        // 0.6.0 locked the line as stored, byte order mark included; the
        // person types what they see.
        let old = SecretString::from("\u{feff}hunter2".to_owned());
        let mut locked = Vec::new();
        let mut out = age::Encryptor::with_user_passphrase(old).wrap_output(&mut locked).unwrap();
        out.write_all(b"data").unwrap();
        out.finish().unwrap();

        let identities = passphrase_identities(SecretString::from("hunter2".to_owned()));
        let decryptor = age::Decryptor::new(&locked[..]).unwrap();
        let mut plain = Vec::new();
        decryptor
            .decrypt(identities.iter().map(|i| &**i))
            .unwrap()
            .read_to_end(&mut plain)
            .unwrap();
        assert_eq!(plain, b"data");
    }

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Self {
            let place = temp_beside(&std::env::temp_dir().join("pellicula-keys")).unwrap();
            fs::create_dir(&place).unwrap();
            Self(place)
        }
        fn names(&self) -> Vec<String> {
            let mut all: Vec<_> = fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            all.sort();
            all
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn keygen_leaves_the_pair_and_nothing_else() {
        let dir = Dir::new();
        let public = generate(&dir.0.join("k"), None).unwrap();
        assert_eq!(dir.names(), ["k", "k.pub"]);
        assert_eq!(read_recipients(&dir.0.join("k.pub")).unwrap()[0].to_string(), public);
        assert_eq!(read_identities(&[dir.0.join("k")]).unwrap().len(), 1);
    }

    #[test]
    fn keygen_with_either_file_present_creates_neither_and_changes_nothing() {
        let dir = Dir::new();
        fs::write(dir.0.join("k.pub"), "mine").unwrap();
        assert!(generate(&dir.0.join("k"), None).is_err());
        assert_eq!(dir.names(), ["k.pub"]);
        assert_eq!(fs::read_to_string(dir.0.join("k.pub")).unwrap(), "mine");
        // The second step failing after the first succeeded must not leave
        // a lone key file: link the key, then fail on the public file.
        let temp = dir.0.join("t");
        fs::write(&temp, "x").unwrap();
        assert!(link_new(&temp, &dir.0.join("k.pub")).is_err());
        assert_eq!(fs::read_to_string(dir.0.join("k.pub")).unwrap(), "mine");
    }

    #[test]
    fn a_locked_key_file_opens_only_with_its_passphrase() {
        let dir = Dir::new();
        let path = dir.0.join("k");
        generate(&path, Some(SecretString::from("open sesame".to_owned()))).unwrap();
        assert!(fs::read(&path).unwrap().starts_with(LOCKED));
        assert!(read_identities(std::slice::from_ref(&path)).is_err());
        let wrong = read_identities_asking(std::slice::from_ref(&path), &mut |_| {
            Ok(SecretString::from("nope".to_owned()))
        });
        assert!(wrong.is_err());
        let right = read_identities_asking(&[path], &mut |_| {
            Ok(SecretString::from("open sesame".to_owned()))
        });
        assert_eq!(right.unwrap().len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn the_key_file_is_for_its_owner_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Dir::new();
        generate(&dir.0.join("k"), None).unwrap();
        let mode = fs::metadata(dir.0.join("k")).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }

    #[cfg(windows)]
    #[test]
    fn the_key_file_is_for_its_owner_alone() {
        let dir = Dir::new();
        let path = dir.0.join("k");
        generate(&path, None).unwrap();
        let root = std::env::var_os("SystemRoot").unwrap();
        let shown = std::process::Command::new(Path::new(&root).join("System32/icacls.exe"))
            .arg(&path)
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&shown.stdout).into_owned();
        let user = std::env::var("USERNAME").unwrap();
        let entries: Vec<_> = shown.lines().filter(|l| l.contains(":(")).collect();
        assert_eq!(entries.len(), 1, "{shown}");
        assert!(entries[0].contains(&user), "{shown}");
    }
}
