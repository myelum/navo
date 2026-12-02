//! SFTP diagnostic problem ring and internal-to-`FsError` error translation.
//! Records structured per-location failure reasons alongside [`FsError`].

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use navo_core::{FsError, FsErrorKind, Location};
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::StatusCode;

use super::auth::AuthError;
use super::host_keys::HostKeyError;

const MAX_PROBLEMS: usize = 64;

/// Diagnostic detail recorded per [`Location`] for UI display alongside [`FsError`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SftpProblem {
    /// Mutation refused because the provider is configured read-only.
    ReadOnly,
    /// URI failed syntax, length, credential, or traversal validation.
    BadUri { detail: String },
    /// Configured `known_hosts` file does not exist.
    HostKeyMissingFile { path: PathBuf },
    /// Configured `known_hosts` file exceeds the 4 MiB safety cap.
    HostKeyFileTooLarge { path: PathBuf, limit: u64 },
    /// Remote host key is not recorded in `known_hosts`.
    HostKeyUnknown {
        host: String,
        port: u16,
        fingerprint: String,
    },
    /// Remote host key conflicts with the key recorded in `known_hosts`.
    HostKeyMismatch {
        host: String,
        port: u16,
        line: usize,
        fingerprint: String,
    },
    /// Remote host key is explicitly marked `@revoked` in `known_hosts`.
    HostKeyRevoked {
        host: String,
        port: u16,
        fingerprint: String,
    },
    /// Other host-key verification error.
    HostKeyError { detail: String },
    /// SSH authentication failed.
    AuthFailed { detail: String },
    /// Resolved remote path escaped the configured `root_jail`.
    OutsideRootJail { path: String, jail: String },
    /// Directory listing dropped a server-returned filename containing `/` or `\0`.
    UnsafeEntrySkipped { name: String },
    /// Directory listing reached the maximum entry cap.
    Truncated { limit: usize },
    /// Target path already exists (non-overwriting write or copy refused).
    AlreadyExists,
    /// Server returned an SFTP status or transport error.
    RemoteError { code: u32, message: String },
}

/// Bounded ring of per-location diagnostics mirroring `ArchiveFs`.
#[derive(Default)]
pub(super) struct Problems {
    inner: Mutex<ProblemsInner>,
}

#[derive(Default)]
struct ProblemsInner {
    entries: HashMap<Location, SftpProblem>,
    order: VecDeque<Location>,
}

impl Problems {
    pub(super) fn record(&self, location: &Location, problem: SftpProblem) {
        let mut inner = self.lock();
        inner.entries.insert(location.clone(), problem);
        inner.order.retain(|old| old != location);
        inner.order.push_back(location.clone());
        while inner.entries.len() > MAX_PROBLEMS {
            if let Some(old) = inner.order.pop_front() {
                inner.entries.remove(&old);
            }
        }
    }

    pub(super) fn last(&self, location: &Location) -> Option<SftpProblem> {
        self.lock().entries.get(location).cloned()
    }

    pub(super) fn clear(&self, location: &Location) {
        let mut inner = self.lock();
        inner.entries.remove(location);
        inner.order.retain(|old| old != location);
    }

    fn lock(&self) -> MutexGuard<'_, ProblemsInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Internal failure classification mapped to [`FsError`] + [`SftpProblem`] at the boundary.
#[derive(Debug)]
pub(super) enum OpError {
    HostKey(HostKeyError),
    Auth(AuthError),
    OutsideJail { path: String, jail: String },
    AlreadyExists,
    Sftp(SftpError),
    Connect(String),
    Io(io::Error),
    Timeout,
    Cancelled,
}

impl OpError {
    pub(super) fn is_transport_failure(&self) -> bool {
        match self {
            Self::Timeout | Self::Connect(_) => true,
            Self::Sftp(err) => is_sftp_transport_error(err),
            _ => false,
        }
    }
}

fn is_sftp_transport_error(err: &SftpError) -> bool {
    match err {
        SftpError::IO(_)
        | SftpError::Timeout
        | SftpError::UnexpectedPacket
        | SftpError::UnexpectedBehavior(_) => true,
        SftpError::Status(status) => matches!(
            status.status_code,
            StatusCode::NoConnection | StatusCode::ConnectionLost
        ),
        SftpError::Limited(_) => false,
    }
}

pub(super) fn map_op_error(problems: &Problems, location: &Location, err: OpError) -> FsError {
    match err {
        OpError::HostKey(hk) => {
            problems.record(location, problem_from_host_key(hk));
            fs_err(FsErrorKind::AccessDenied, location)
        }
        OpError::Auth(auth) => {
            problems.record(
                location,
                SftpProblem::AuthFailed {
                    detail: auth.to_string(),
                },
            );
            fs_err(FsErrorKind::AccessDenied, location)
        }
        OpError::OutsideJail { path, jail } => {
            problems.record(location, SftpProblem::OutsideRootJail { path, jail });
            fs_err(FsErrorKind::AccessDenied, location)
        }
        OpError::AlreadyExists => {
            problems.record(location, SftpProblem::AlreadyExists);
            fs_err(FsErrorKind::Unknown, location)
        }
        OpError::Timeout => fs_err(FsErrorKind::Timeout, location),
        OpError::Cancelled => fs_err(FsErrorKind::Cancelled, location),
        OpError::Connect(detail) => {
            problems.record(
                location,
                SftpProblem::RemoteError {
                    code: 0,
                    message: detail,
                },
            );
            fs_err(FsErrorKind::NetworkLost, location)
        }
        OpError::Io(io_err) => fs_err(map_io_kind(io_err.kind()), location),
        OpError::Sftp(sftp_err) => map_sftp_error(problems, location, sftp_err),
    }
}

fn map_sftp_error(problems: &Problems, location: &Location, err: SftpError) -> FsError {
    let kind = match &err {
        SftpError::Timeout => FsErrorKind::Timeout,
        SftpError::IO(_) | SftpError::UnexpectedPacket | SftpError::UnexpectedBehavior(_) => {
            FsErrorKind::NetworkLost
        }
        SftpError::Limited(_) => FsErrorKind::Unknown,
        SftpError::Status(status) => {
            problems.record(
                location,
                SftpProblem::RemoteError {
                    code: status.status_code as u32,
                    message: status.error_message.clone(),
                },
            );
            map_status_code(status.status_code)
        }
    };
    fs_err(kind, location)
}

fn map_status_code(code: StatusCode) -> FsErrorKind {
    match code {
        StatusCode::NoSuchFile => FsErrorKind::NotFound,
        StatusCode::PermissionDenied => FsErrorKind::AccessDenied,
        StatusCode::NoConnection | StatusCode::ConnectionLost => FsErrorKind::NetworkLost,
        StatusCode::OpUnsupported => FsErrorKind::NotSupportedYet,
        StatusCode::BadMessage => FsErrorKind::NameInvalid,
        StatusCode::Ok | StatusCode::Eof | StatusCode::Failure => FsErrorKind::Unknown,
    }
}

fn map_io_kind(kind: io::ErrorKind) -> FsErrorKind {
    match kind {
        io::ErrorKind::NotFound => FsErrorKind::NotFound,
        io::ErrorKind::PermissionDenied => FsErrorKind::AccessDenied,
        io::ErrorKind::TimedOut => FsErrorKind::Timeout,
        io::ErrorKind::Interrupted => FsErrorKind::Cancelled,
        _ => FsErrorKind::Unknown,
    }
}

fn problem_from_host_key(err: HostKeyError) -> SftpProblem {
    match err {
        HostKeyError::MissingFile { path } => SftpProblem::HostKeyMissingFile { path },
        HostKeyError::FileTooLarge { path, limit } => {
            SftpProblem::HostKeyFileTooLarge { path, limit }
        }
        HostKeyError::Unknown {
            host,
            port,
            fingerprint,
        } => SftpProblem::HostKeyUnknown {
            host,
            port,
            fingerprint,
        },
        HostKeyError::Mismatch {
            host,
            port,
            line,
            fingerprint,
        } => SftpProblem::HostKeyMismatch {
            host,
            port,
            line,
            fingerprint,
        },
        HostKeyError::Revoked {
            host,
            port,
            fingerprint,
        } => SftpProblem::HostKeyRevoked {
            host,
            port,
            fingerprint,
        },
        other => SftpProblem::HostKeyError {
            detail: other.to_string(),
        },
    }
}

pub(super) fn fs_err(kind: FsErrorKind, location: &Location) -> FsError {
    FsError {
        location: Some(location.clone()),
        ..FsError::new(kind)
    }
}
