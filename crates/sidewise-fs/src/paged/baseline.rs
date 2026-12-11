use std::fs::{File, Metadata};
use std::io::{self, ErrorKind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::SystemTime;

use crate::FileIdentity;

use super::identity::{self, Stamp};

pub(super) struct Baseline {
    identity: Option<FileIdentity>,
    len: u64,
    modified: Option<SystemTime>,
    invalid: AtomicBool,
}

#[cfg(test)]
thread_local! {
    static FAIL_IDENTITY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Makes the next `Baseline::new` on this thread see a failed identity query.
#[cfg(test)]
pub(super) fn fail_next_identity() {
    FAIL_IDENTITY.with(|fail| fail.set(true));
}

fn capture_identity(file: &File) -> io::Result<Option<FileIdentity>> {
    #[cfg(test)]
    if FAIL_IDENTITY.with(|fail| fail.replace(false)) {
        return Err(io::Error::other("identity query failed"));
    }
    identity::of_file(file)
}

impl Baseline {
    /// Captures file identity, length and mtime without keeping a handle open.
    /// Fails when querying the identity errors so a same-size, same-time replacement cannot pass.
    pub(super) fn new(file: &File, metadata: &Metadata) -> io::Result<Self> {
        Ok(Self {
            identity: capture_identity(file)?,
            len: metadata.len(),
            modified: metadata.modified().ok(),
            invalid: AtomicBool::new(false),
        })
    }

    pub(super) fn identity(&self) -> Option<FileIdentity> {
        self.identity
    }

    pub(super) fn check(&self, path: &Path, revision: &AtomicU64) -> io::Result<bool> {
        if self.invalid.load(Ordering::Acquire) {
            return Ok(false);
        }
        let named = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                self.invalid.store(true, Ordering::Release);
                revision.fetch_add(1, Ordering::AcqRel);
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        let named_metadata = named.metadata()?;
        let named_identity = identity::of_file(&named)?;
        drop(named);
        let same = identity::same_identity(self.identity, named_identity);
        let previous = Stamp {
            len: self.len,
            modified: self.modified,
        };
        let current = Stamp {
            len: named_metadata.len(),
            modified: named_metadata.modified().ok(),
        };
        let replaced = identity::is_replaced(same, previous, current);
        let changed = replaced || current != previous || !named_metadata.is_file();
        if changed {
            self.invalid.store(true, Ordering::Release);
            revision.fetch_add(1, Ordering::AcqRel);
        }
        Ok(!changed)
    }
}
