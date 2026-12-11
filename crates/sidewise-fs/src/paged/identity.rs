use std::fs::File;
use std::io;
use std::time::SystemTime;

use crate::FileIdentity;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    pub len: u64,
    pub modified: Option<SystemTime>,
}

/// Compares two optional file identities; returns `None` when either side lacks a stable ID.
pub(super) fn same_identity(
    previous: Option<FileIdentity>,
    current: Option<FileIdentity>,
) -> Option<bool> {
    Some(previous? == current?)
}

pub(super) fn is_replaced(same_identity: Option<bool>, previous: Stamp, current: Stamp) -> bool {
    match same_identity {
        Some(same) => !same,
        None => previous != current,
    }
}

/// True when a live stat proves replacement or truncation rather than an in-place append.
/// Without stable file IDs, pure growth is deferred to tail-byte checks.
pub(super) fn is_live_rewrite(
    same_identity: Option<bool>,
    previous: Stamp,
    current: Stamp,
) -> bool {
    match same_identity {
        Some(same) => !same,
        None => {
            current.len < previous.len
                || (current.len == previous.len && current.modified != previous.modified)
        }
    }
}

#[cfg(any(unix, windows))]
pub(super) fn of_file(file: &File) -> io::Result<Option<FileIdentity>> {
    crate::native::identity::from_file(file)
}

#[cfg(not(any(unix, windows)))]
pub(super) fn of_file(_: &File) -> io::Result<Option<FileIdentity>> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, SystemTime};

    use super::{Stamp, is_live_rewrite, is_replaced};

    fn stamp(path: &std::path::Path) -> Stamp {
        let meta = fs::metadata(path).unwrap();
        Stamp {
            len: meta.len(),
            modified: meta.modified().ok(),
        }
    }

    #[test]
    fn without_identity_a_different_size_or_time_means_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (dir.path().join("one.log"), dir.path().join("two.log"));
        fs::write(&one, b"first").unwrap();
        fs::write(&two, b"second file").unwrap();
        let held = stamp(&one);
        assert!(!is_replaced(None, held, stamp(&one)));
        assert!(is_replaced(None, held, stamp(&two)));
        fs::write(&two, b"fifth").unwrap();
        let later = SystemTime::now() + Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(&two)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert!(is_replaced(None, held, stamp(&two)));
    }

    #[test]
    fn a_different_file_with_the_same_size_and_time_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("one.log");
        fs::write(&path, b"first").unwrap();
        let held = stamp(&path);
        assert!(is_replaced(Some(false), held, held));
    }

    #[test]
    fn the_same_file_grown_in_place_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("one.log");
        fs::write(&path, b"first").unwrap();
        let held = stamp(&path);
        fs::write(&path, b"first and more").unwrap();
        assert!(!is_replaced(Some(true), held, stamp(&path)));
    }

    #[test]
    fn without_identity_live_growth_defers_to_tail_check_while_truncation_is_a_rewrite() {
        let now = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(10));
        let later = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(20));
        let prev = Stamp {
            len: 100,
            modified: now,
        };
        assert!(!is_live_rewrite(
            None,
            prev,
            Stamp {
                len: 120,
                modified: later
            }
        ));
        assert!(is_live_rewrite(
            None,
            prev,
            Stamp {
                len: 50,
                modified: later
            }
        ));
        assert!(is_live_rewrite(
            None,
            prev,
            Stamp {
                len: 100,
                modified: later
            }
        ));
    }
}
