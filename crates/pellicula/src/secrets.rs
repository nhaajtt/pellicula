//! Key and passphrase options of the command line.
//!
//! Secrets are read from key files, a passphrase file or the terminal, never
//! from the command line or the environment, where other processes could
//! see them.

use std::io::{self, IsTerminal};
use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use clap::Args;
use pellicula::keys::{self, Identity, Recipient, SecretString};

use crate::help::KEYS;

/// Who may decrypt what is being encoded. With none of these, a passphrase
/// is asked for on the terminal.
#[derive(Args)]
#[group(required = false)]
pub(crate) struct SealArgs {
    /// Public key that may decrypt (age1...). May be given several times.
    #[arg(short, long, value_name = "KEY", conflicts_with_all = ["passphrase", "passphrase_file"], help_heading = KEYS)]
    recipient: Vec<Recipient>,
    /// File of public keys, one per line, such as the `.pub` file written by
    /// `keygen`. May be given several times.
    #[arg(short = 'R', long, value_name = "FILE", conflicts_with_all = ["passphrase", "passphrase_file"], help_heading = KEYS)]
    recipients_file: Vec<PathBuf>,
    /// Ask for a passphrase on the terminal (the default). It is never
    /// taken from the command line, where other programs could see it.
    #[arg(short, long, conflicts_with = "passphrase_file", help_heading = KEYS)]
    passphrase: bool,
    /// Read the passphrase from the first line of a file.
    #[arg(short = 'P', long, value_name = "FILE", help_heading = KEYS)]
    passphrase_file: Option<PathBuf>,
}

/// What to decrypt with. With none of these, a passphrase is asked for on
/// the terminal.
#[derive(Args)]
#[group(required = false)]
pub(crate) struct OpenArgs {
    /// Key file made by `keygen`. May be given several times.
    #[arg(short, long, value_name = "FILE", conflicts_with_all = ["passphrase", "passphrase_file"], help_heading = KEYS)]
    identity: Vec<PathBuf>,
    /// Ask for the passphrase on the terminal (the default). It is never
    /// taken from the command line, where other programs could see it.
    #[arg(short, long, conflicts_with = "passphrase_file", help_heading = KEYS)]
    passphrase: bool,
    /// Read the passphrase from the first line of a file.
    #[arg(short = 'P', long, value_name = "FILE", help_heading = KEYS)]
    passphrase_file: Option<PathBuf>,
}

impl SealArgs {
    pub(crate) fn encryptor(&self) -> Result<keys::Encryptor> {
        let mut all = self.recipient.clone();
        for path in &self.recipients_file {
            all.extend(keys::read_recipients(path)?);
        }
        if !all.is_empty() {
            return keys::recipients_encryptor(&all);
        }
        let passphrase = if let Some(file) = &self.passphrase_file {
            keys::read_passphrase(file)?
        } else {
            new_passphrase("Passphrase: ", "Passphrase again: ")?
        };
        Ok(keys::passphrase_encryptor(passphrase))
    }
}

impl OpenArgs {
    /// Whether a key or passphrase was asked for on the command line.
    pub(crate) fn given(&self) -> bool {
        !self.identity.is_empty() || self.passphrase || self.passphrase_file.is_some()
    }

    pub(crate) fn identities(&self) -> Result<Vec<Box<dyn Identity>>> {
        if !self.identity.is_empty() {
            let ask = &mut |path: &std::path::Path| {
                prompt(&format!("Passphrase for {}: ", path.display()))
            };
            return keys::read_identities_asking(&self.identity, ask);
        }
        let passphrase = match &self.passphrase_file {
            Some(file) => keys::read_passphrase(file)?,
            None => prompt("Passphrase: ")?,
        };
        Ok(keys::passphrase_identities(passphrase))
    }
}

/// Ask for a new passphrase twice.
pub(crate) fn new_passphrase(first: &str, again: &str) -> Result<SecretString> {
    use age::secrecy::ExposeSecret;
    let one = prompt(first)?;
    let two = prompt(again)?;
    ensure!(one.expose_secret() == two.expose_secret(), "passphrases differ");
    Ok(one)
}

/// Ask for a secret on the terminal without showing it.
pub(crate) fn prompt(label: &str) -> Result<SecretString> {
    ensure!(
        io::stdin().is_terminal(),
        "no terminal to ask for a passphrase; use --passphrase-file"
    );
    let text = rpassword::prompt_password(label).context("cannot read the passphrase")?;
    ensure!(!text.is_empty(), "the passphrase is empty");
    Ok(SecretString::from(text))
}
