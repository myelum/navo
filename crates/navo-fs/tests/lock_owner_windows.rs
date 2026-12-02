#![cfg(windows)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test helpers fail the test on a broken fixture"
)]

mod support;

use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

use navo_core::FsErrorKind;
use navo_fs::{LocalFs, ProviderOps};
use support::location_of;

struct LockOwner(Child);

impl Drop for LockOwner {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_until_locked(owner: &mut LockOwner) {
    let stdout = owner.0.stdout.take().unwrap();
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line).unwrap();
    assert_eq!(
        line.trim(),
        "locked",
        "the lock owner could not open the file"
    );
}

fn spawn_lock_owner(path: &std::path::Path) -> LockOwner {
    let mut owner = LockOwner(
        Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$ErrorActionPreference='Stop'; $f=[IO.File]::Open($env:NAVO_LOCK_TEST_PATH,'Open','ReadWrite','None'); [Console]::Out.WriteLine('locked'); [Console]::Out.Flush(); Start-Sleep 30",
            ])
            .env("NAVO_LOCK_TEST_PATH", path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    wait_until_locked(&mut owner);
    owner
}

#[test]
fn sharing_violation_names_the_child_holding_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("locked.txt");
    fs::write(&path, b"locked").unwrap();
    let owner = spawn_lock_owner(&path);

    let failure = LocalFs::new().remove_file(&location_of(&path)).unwrap_err();
    assert_eq!(failure.kind, FsErrorKind::SharingViolation);
    let holder = failure
        .holders
        .iter()
        .find(|holder| holder.pid == owner.0.id())
        .expect("the error must identify the child holding the file");
    assert!(!holder.name.is_empty());
    assert!(failure.message().contains(&holder.name));
}

#[test]
fn recycle_sharing_violation_names_the_child_holding_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("locked.txt");
    fs::write(&path, b"locked").unwrap();
    let owner = spawn_lock_owner(&path);

    let failure = LocalFs::new().recycle(&location_of(&path)).unwrap_err();
    assert_eq!(failure.kind, FsErrorKind::SharingViolation);
    let holder = failure
        .holders
        .iter()
        .find(|holder| holder.pid == owner.0.id())
        .expect("recycle must identify the child holding the file");
    assert!(!holder.name.is_empty());
    assert!(failure.message().contains(&holder.name));
}
