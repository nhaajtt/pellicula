//! Keys and passphrases.
//!
//! Encryption is the age format. Secrets are read from key files, a
//! passphrase file or the terminal, never from the command line or the
//! environment, where other processes could see them.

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

/// What opens a video made with `passphrase`. The work the video may ask
/// for is capped, so a crafted video cannot keep the CPU busy for hours.
#[must_use]
pub fn passphrase_identities(passphrase: SecretString) -> Vec<Box<dyn age::Identity>> {
    let mut identity = age::scrypt::Identity::new(passphrase);
    identity.set_max_work_factor(MAX_SCRYPT_LOG_N);
    vec![Box::new(identity)]
}

/// The keys in key files made by [`generate`].
///
/// # Errors
///
/// When a file cannot be read or holds no key.
pub fn read_identities(paths: &[PathBuf]) -> Result<Vec<Box<dyn age::Identity>>> {
    let mut all: Vec<Box<dyn age::Identity>> = Vec::new();
    for path in paths {
        let name = path.to_str().context("key file path is not valid Unicode")?;
        let file = age::IdentityFile::from_file(name.to_owned())
            .with_context(|| format!("cannot read key file {}", path.display()))?;
        let keys = file
            .into_identities()
            .with_context(|| format!("invalid key file {}", path.display()))?;
        ensure!(!keys.is_empty(), "{} contains no keys", path.display());
        all.extend(keys.into_iter().map(|key| -> Box<dyn age::Identity> { key }));
    }
    Ok(all)
}

/// The first line of a file, as a passphrase.
///
/// # Errors
///
/// When the file cannot be read or its first line is empty.
pub fn read_passphrase(path: &Path) -> Result<SecretString> {
    from_file(path)
}

fn from_file(path: &Path) -> Result<SecretString> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("cannot read passphrase file {}", path.display()))?;
    let line = text.lines().next().unwrap_or_default();
    ensure!(!line.is_empty(), "the first line of {} is empty", path.display());
    Ok(SecretString::from(line.to_owned()))
}

/// Create a new key file, and next to it a `.pub` file holding the public
/// key. Returns the public key.
///
/// # Errors
///
/// When either file exists or cannot be written. A key file is never
/// overwritten.
pub fn generate(path: &Path) -> Result<String> {
    let identity = age::x25519::Identity::generate();
    let public = identity.to_public().to_string();
    let mut public_name = path.file_name().context("key file has no name")?.to_os_string();
    public_name.push(".pub");
    let public_path = path.with_file_name(public_name);
    ensure!(!path.exists(), "{} already exists; a key file is never overwritten", path.display());
    ensure!(!public_path.exists(), "{} already exists", public_path.display());

    let mut options = OpenOptions::new();
    options.write(true).create_new(true); // never replace an existing key
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            bail!("{} already exists; a key file is never overwritten", path.display())
        }
        Err(e) => return Err(e).with_context(|| format!("cannot create {}", path.display())),
    };
    writeln!(file, "# pellicula key, in age format")?;
    writeln!(file, "# public key: {public}")?;
    writeln!(file, "{}", identity.to_string().expose_secret())?;
    file.sync_all()?;
    fs::write(&public_path, format!("{public}\n"))
        .with_context(|| format!("cannot write {}", public_path.display()))?;
    Ok(public)
}
