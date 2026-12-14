//! A confined program can use only what it was given.
#![cfg(windows)]
#![allow(clippy::unwrap_used)]

use std::ffi::OsString;
use std::fs::{self, File};
use std::net::TcpListener;
use std::os::windows::io::AsHandle;
use std::path::{Path, PathBuf};

use pellicula_winbox::{Spec, run};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let place =
            std::env::temp_dir().join(format!("pellicula-winbox-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&place);
        fs::create_dir_all(&place).unwrap();
        Self(place)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Run the probe confined with the given files; what it printed.
fn probe(dir: &Dir, read: &[PathBuf], write: &[PathBuf], args: &[&str]) -> (u32, String) {
    // The probe lives in a folder of its own: the folder it is in is opened
    // to it, and the build folder holds far more.
    let home = dir.0.join("bin");
    fs::create_dir_all(&home).unwrap();
    let program = home.join("probe.exe");
    if !program.exists() {
        fs::copy(env!("CARGO_BIN_EXE_pellicula-winbox-probe"), &program).unwrap();
    }
    let out_path =
        dir.0.join(format!("out-{}.txt", args.join("_").replace(['\\', ':', '/', '.'], "")));
    let out = File::create(&out_path).unwrap();
    let nothing = File::open("NUL").unwrap();
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let code = run(&Spec {
        program: &program,
        args: &args,
        read,
        write,
        stdin: nothing.as_handle(),
        stdout: out.as_handle(),
        stderr: out.as_handle(),
    })
    .unwrap();
    (code, fs::read_to_string(out_path).unwrap().trim().to_owned())
}

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn the_program_runs_and_can_read_only_the_file_it_was_given() {
    let dir = Dir::new("read");
    let given = dir.0.join("given.txt");
    let neighbour = dir.0.join("neighbour.txt");
    fs::write(&given, "hello").unwrap();
    fs::write(&neighbour, "secret").unwrap();

    assert_eq!(probe(&dir, &[], &[], &["alive"]), (0, "alive".to_owned()));
    let (_, said) = probe(&dir, std::slice::from_ref(&given), &[], &["read", s(&given)]);
    assert_eq!(said, "read 5 bytes");
    let (_, said) = probe(&dir, std::slice::from_ref(&given), &[], &["read", s(&neighbour)]);
    assert!(said.starts_with("read failed"), "{said}");
    // And nothing stays open to it afterwards.
    let (_, said) = probe(&dir, &[], &[], &["read", s(&given)]);
    assert!(said.starts_with("read failed"), "{said}");
}

#[test]
fn only_the_granted_file_can_be_written() {
    let dir = Dir::new("write");
    let target = dir.0.join("target.bin");
    let neighbour = dir.0.join("neighbour.bin");
    fs::write(&target, "old").unwrap();
    fs::write(&neighbour, "old").unwrap();
    let (_, said) = probe(&dir, &[], std::slice::from_ref(&target), &["write", s(&target)]);
    assert_eq!(said, "write done");
    assert_eq!(fs::read_to_string(&target).unwrap(), "changed");
    let (_, said) = probe(&dir, &[], std::slice::from_ref(&target), &["write", s(&neighbour)]);
    assert!(said.starts_with("write failed"), "{said}");
    assert_eq!(fs::read_to_string(&neighbour).unwrap(), "old");
}

#[test]
fn the_program_cannot_open_a_socket() {
    let dir = Dir::new("net");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (_, said) = probe(&dir, &[], &[], &["connect", &address]);
    assert!(said.starts_with("connect failed"), "{said}");
}

#[test]
fn the_program_cannot_start_another_program() {
    let dir = Dir::new("spawn");
    let root = std::env::var("SystemRoot").unwrap();
    let cmd = format!("{root}\\System32\\cmd.exe");
    let (_, said) = probe(&dir, &[], &[], &["spawn", &cmd]);
    assert!(said.starts_with("spawn failed"), "{said}");
}
