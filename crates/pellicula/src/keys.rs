//! Keys and passphrases.
//!
//! Encryption is the age format. Secrets are read from key files, a
//! passphrase file or the terminal, never from the command line or the
//! environment, where other processes could see them.

use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use age::secrecy::{ExposeSecret, SecretString};
use anyhow::{Context, Result, bail, ensure};
use clap::Args;

/// Upper bound on the scrypt cost accepted when decrypting. The cost is read
/// from the video, so without a bound a crafted video could keep the CPU
/// busy for hours. 2^22 is four times what age writes today.
const MAX_SCRYPT_LOG_N: u8 = 22;

/// Who may decrypt what is being encoded. With none of these, a passphrase
/// is asked for on the terminal.
#[derive(Args)]
#[group(required = false)]
pub(crate) struct SealArgs {
    /// Public key that may decrypt (age1...). May be given several times.
    #[arg(short, long, value_name = "KEY", conflicts_with_all = ["passphrase", "passphrase_file"])]
    recipient: Vec<age::x25519::Recipient>,
    /// File of public keys, one per line, such as the `.pub` file written by
    /// `keygen`. May be given several times.
    #[arg(short = 'R', long, value_name = "FILE", conflicts_with_all = ["passphrase", "passphrase_file"])]
    recipients_file: Vec<PathBuf>,
    /// Ask for a passphrase on the terminal (the default).
    #[arg(long, conflicts_with = "passphrase_file")]
    passphrase: bool,
    /// Read the passphrase from the first line of a file.
    #[arg(long, value_name = "FILE")]
    passphrase_file: Option<PathBuf>,
}

/// What to decrypt with. With none of these, a passphrase is asked for on
/// the terminal.
#[derive(Args)]
#[group(required = false)]
pub(crate) struct OpenArgs {
    /// Key file made by `keygen`. May be given several times.
    #[arg(short, long, value_name = "FILE", conflicts_with_all = ["passphrase", "passphrase_file"])]
    identity: Vec<PathBuf>,
    /// Ask for the passphrase on the terminal (the default).
    #[arg(long, conflicts_with = "passphrase_file")]
    passphrase: bool,
    /// Read the passphrase from the first line of a file.
    #[arg(long, value_name = "FILE")]
    passphrase_file: Option<PathBuf>,
}

impl SealArgs {
    pub(crate) fn encryptor(&self) -> Result<age::Encryptor> {
        let mut keys = self.recipient.clone();
        for path in &self.recipients_file {
            let text = fs::read_to_string(path)
                .with_context(|| format!("cannot read {}", path.display()))?;
            let lines =
                text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
            let before = keys.len();
            for line in lines {
                let key = line.parse().map_err(|e: &str| {
                    anyhow::anyhow!(
                        "{} holds something that is not a public key: {e}",
                        path.display()
                    )
                })?;
                keys.push(key);
            }
            ensure!(keys.len() > before, "{} contains no public keys", path.display());
        }
        if !keys.is_empty() {
            let recipients = keys.iter().map(|r| -> &dyn age::Recipient { r });
            return age::Encryptor::with_recipients(recipients).context("invalid recipients");
        }
        let passphrase = if let Some(file) = &self.passphrase_file {
            from_file(file)?
        } else {
            let first = prompt("Passphrase: ")?;
            let second = prompt("Passphrase again: ")?;
            ensure!(first.expose_secret() == second.expose_secret(), "passphrases differ");
            first
        };
        Ok(age::Encryptor::with_user_passphrase(passphrase))
    }
}

impl OpenArgs {
    pub(crate) fn identities(&self) -> Result<Vec<Box<dyn age::Identity>>> {
        if !self.identity.is_empty() {
            let mut all: Vec<Box<dyn age::Identity>> = Vec::new();
            for path in &self.identity {
                let name = path.to_str().context("key file path is not valid Unicode")?;
                let file = age::IdentityFile::from_file(name.to_owned())
                    .with_context(|| format!("cannot read key file {}", path.display()))?;
                let keys = file
                    .into_identities()
                    .with_context(|| format!("invalid key file {}", path.display()))?;
                ensure!(!keys.is_empty(), "{} contains no keys", path.display());
                all.extend(keys.into_iter().map(|key| -> Box<dyn age::Identity> { key }));
            }
            return Ok(all);
        }
        let passphrase = match &self.passphrase_file {
            Some(file) => from_file(file)?,
            None => prompt("Passphrase: ")?,
        };
        let mut identity = age::scrypt::Identity::new(passphrase);
        identity.set_max_work_factor(MAX_SCRYPT_LOG_N);
        Ok(vec![Box::new(identity)])
    }
}

fn prompt(label: &str) -> Result<SecretString> {
    ensure!(
        io::stdin().is_terminal(),
        "no terminal to ask for a passphrase; use --passphrase-file"
    );
    let text = rpassword::prompt_password(label).context("cannot read the passphrase")?;
    ensure!(!text.is_empty(), "the passphrase is empty");
    Ok(SecretString::from(text))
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
pub(crate) fn generate(path: &Path) -> Result<String> {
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
