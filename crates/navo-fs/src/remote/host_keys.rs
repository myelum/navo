//! Fail-closed SSH host-key verification against OpenSSH `known_hosts`.
//! Checks `@revoked` entries first and never auto-accepts or modifies `known_hosts`.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use russh::keys::known_hosts::check_known_hosts_path;
use russh::keys::ssh_key::known_hosts::{Entry, HostPatterns, Marker};
use russh::keys::ssh_key::{HashAlg, PublicKey};

use super::uri::DEFAULT_PORT;

/// Maximum `known_hosts` file size read during host-key verification (4 MiB).
pub const MAX_KNOWN_HOSTS_BYTES: u64 = 4 * 1024 * 1024;

/// Host-key trust policy for SFTP connections (always fail-closed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostKeyPolicy {
    /// Verify against an explicit `known_hosts` file, or `~/.ssh/known_hosts` when `None`.
    KnownHosts {
        /// Optional override path to a `known_hosts` file.
        path: Option<PathBuf>,
    },
}

impl Default for HostKeyPolicy {
    fn default() -> Self {
        Self::KnownHosts { path: None }
    }
}

/// Fail-closed host-key verification failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HostKeyError {
    /// Configured or default `known_hosts` file does not exist.
    #[error("known_hosts file not found: {}", path.display())]
    MissingFile { path: PathBuf },
    /// `known_hosts` file exceeds [`MAX_KNOWN_HOSTS_BYTES`].
    #[error("known_hosts file exceeds {limit} bytes: {}", path.display())]
    FileTooLarge { path: PathBuf, limit: u64 },
    /// `known_hosts` file could not be read or parsed.
    #[error("known_hosts read failed ({}): {detail}", path.display())]
    Unreadable { path: PathBuf, detail: String },
    /// A `@revoked` entry in `known_hosts` could not be parsed.
    #[error("malformed @revoked entry in {} at line {line}", path.display())]
    InvalidRevokedEntry { path: PathBuf, line: usize },
    /// Server presented a host key explicitly marked `@revoked`.
    #[error("host key for {host}:{port} is revoked ({fingerprint})")]
    Revoked {
        host: String,
        port: u16,
        fingerprint: String,
    },
    /// Server host key is not listed in `known_hosts`.
    #[error("unknown host key for {host}:{port} ({fingerprint})")]
    Unknown {
        host: String,
        port: u16,
        fingerprint: String,
    },
    /// Server host key does not match the recorded key in `known_hosts`.
    #[error("host key mismatch for {host}:{port} at line {line} ({fingerprint})")]
    Mismatch {
        host: String,
        port: u16,
        line: usize,
        fingerprint: String,
    },
}

/// Returns the default `~/.ssh/known_hosts` path for the current user, if resolvable.
#[must_use]
pub fn default_known_hosts_path() -> Option<PathBuf> {
    std::env::home_dir().map(|home| home.join(".ssh").join("known_hosts"))
}

/// Formats a server public key as an OpenSSH SHA-256 fingerprint (`SHA256:...`).
#[must_use]
pub fn sha256_fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

/// Verifies `server_key` for `(host, port)` strictly against `policy` without writing to disk.
pub fn verify_host_key(
    policy: &HostKeyPolicy,
    host: &str,
    port: u16,
    server_key: &PublicKey,
) -> Result<(), HostKeyError> {
    let path = resolve_path(policy)?;
    let contents = read_bounded_file(&path)?;
    let fingerprint = sha256_fingerprint(server_key);
    check_revoked(&contents, &path, host, port, server_key, &fingerprint)?;
    let bare_key = PublicKey::new(server_key.key_data().clone(), "");
    match check_known_hosts_path(host, port, &bare_key, &path) {
        Ok(true) => Ok(()),
        Ok(false) => Err(HostKeyError::Unknown {
            host: host.to_owned(),
            port,
            fingerprint,
        }),
        Err(russh::keys::Error::KeyChanged { line }) => Err(HostKeyError::Mismatch {
            host: host.to_owned(),
            port,
            line,
            fingerprint,
        }),
        Err(err) => Err(HostKeyError::Unreadable {
            path,
            detail: err.to_string(),
        }),
    }
}

fn resolve_path(policy: &HostKeyPolicy) -> Result<PathBuf, HostKeyError> {
    match policy {
        HostKeyPolicy::KnownHosts { path: Some(path) } => Ok(path.clone()),
        HostKeyPolicy::KnownHosts { path: None } => {
            default_known_hosts_path().ok_or_else(|| HostKeyError::MissingFile {
                path: PathBuf::from("~/.ssh/known_hosts"),
            })
        }
    }
}

fn read_bounded_file(path: &Path) -> Result<String, HostKeyError> {
    let file = File::open(path).map_err(|err| map_open_err(path, &err))?;
    let meta = file.metadata().map_err(|err| HostKeyError::Unreadable {
        path: path.to_path_buf(),
        detail: err.to_string(),
    })?;
    if meta.len() > MAX_KNOWN_HOSTS_BYTES {
        return Err(HostKeyError::FileTooLarge {
            path: path.to_path_buf(),
            limit: MAX_KNOWN_HOSTS_BYTES,
        });
    }
    let mut bytes = Vec::new();
    file.take(MAX_KNOWN_HOSTS_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| HostKeyError::Unreadable {
            path: path.to_path_buf(),
            detail: err.to_string(),
        })?;
    if bytes.len() as u64 > MAX_KNOWN_HOSTS_BYTES {
        return Err(HostKeyError::FileTooLarge {
            path: path.to_path_buf(),
            limit: MAX_KNOWN_HOSTS_BYTES,
        });
    }
    String::from_utf8(bytes).map_err(|err| HostKeyError::Unreadable {
        path: path.to_path_buf(),
        detail: err.to_string(),
    })
}

fn map_open_err(path: &Path, err: &std::io::Error) -> HostKeyError {
    if err.kind() == ErrorKind::NotFound {
        HostKeyError::MissingFile {
            path: path.to_path_buf(),
        }
    } else {
        HostKeyError::Unreadable {
            path: path.to_path_buf(),
            detail: err.to_string(),
        }
    }
}

fn check_revoked(
    contents: &str,
    path: &Path,
    host: &str,
    port: u16,
    server_key: &PublicKey,
    fingerprint: &str,
) -> Result<(), HostKeyError> {
    let host_port = format_host_port(host, port);
    for (idx, raw_line) in contents.lines().enumerate() {
        let stripped = raw_line.split('#').next().unwrap_or("").trim();
        if !is_revoked_line(stripped) {
            continue;
        }
        let normalized = normalize_spaces(stripped);
        let entry =
            Entry::from_str(&normalized).map_err(|_| HostKeyError::InvalidRevokedEntry {
                path: path.to_path_buf(),
                line: idx + 1,
            })?;
        if entry.marker() != Some(&Marker::Revoked)
            || entry.public_key().key_data() != server_key.key_data()
        {
            continue;
        }
        if patterns_match_revoked(entry.host_patterns(), &host_port, host) {
            return Err(HostKeyError::Revoked {
                host: host.to_owned(),
                port,
                fingerprint: fingerprint.to_owned(),
            });
        }
    }
    Ok(())
}

fn is_revoked_line(line: &str) -> bool {
    line.strip_prefix("@revoked")
        .is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

fn normalize_spaces(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn format_host_port(host: &str, port: u16) -> String {
    if port == DEFAULT_PORT {
        host.to_owned()
    } else {
        format!("[{host}]:{port}")
    }
}

fn patterns_match_revoked(patterns: &HostPatterns, host_port: &str, host: &str) -> bool {
    match patterns {
        // Any hashed @revoked line with the exact compromised public key fails closed.
        HostPatterns::HashedName { .. } => true,
        HostPatterns::Patterns(list) => matches_pattern_list(list, host_port, host),
    }
}

fn matches_pattern_list(patterns: &[String], host_port: &str, host: &str) -> bool {
    let mut matched = false;
    for pattern in patterns {
        if let Some(negated) = pattern.strip_prefix('!') {
            if glob_match(negated, host_port) || glob_match(negated, host) {
                return false;
            }
        } else if glob_match(pattern, host_port) || (pattern == "*" && !host.is_empty()) {
            matched = true;
        }
    }
    matched
}

/// Iterative glob matcher supporting `*` and `?` for OpenSSH host patterns.
fn glob_match(pattern: &str, text: &str) -> bool {
    let (p, t) = (pattern.as_bytes(), text.as_bytes());
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut backtrack) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            pi += 1;
            backtrack = ti;
        } else if let Some(s) = star {
            pi = s + 1;
            backtrack += 1;
            ti = backtrack;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}
