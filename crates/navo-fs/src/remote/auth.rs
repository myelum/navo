//! SFTP authentication: SSH agent, private key files, and optional one-shot password callback.
//! Secrets are zeroized on drop, redacted in `Debug`, and never logged.

use std::fmt;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(windows)]
use std::time::Duration;

use russh::client::Handle;
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::{HashAlg, PrivateKey, PrivateKeyWithHashAlg, decode_secret_key};
use zeroize::Zeroizing;

use super::uri::SftpEndpoint;

/// Maximum identities offered from an SSH agent per connect to avoid `MaxAuthTries` lockouts.
pub const MAX_AGENT_IDENTITIES: usize = 8;

/// Maximum private key file size read from disk (256 KiB).
pub const MAX_KEY_FILE_BYTES: u64 = 256 * 1024;

/// Default private key filenames probed under `~/.ssh/` when no explicit key files are configured.
const DEFAULT_KEY_NAMES: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];

/// Optional callback invoked once to supply a one-shot password (never persisted).
pub type PasswordCallback = Arc<dyn Fn(&SftpEndpoint) -> Option<Zeroizing<String>> + Send + Sync>;

/// Optional callback invoked to supply a passphrase for an encrypted private key file.
pub type PassphraseCallback = Arc<dyn Fn(&Path) -> Option<Zeroizing<String>> + Send + Sync>;

/// Wrapper for secret strings that zeroizes memory on drop and prints `[REDACTED]` in `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct RedactedSecret(Zeroizing<String>);

impl RedactedSecret {
    /// Wraps a plain string in a zeroizing, redacted container.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// Wraps an existing `Zeroizing<String>` without cloning.
    #[must_use]
    pub fn from_zeroizing(value: Zeroizing<String>) -> Self {
        Self(value)
    }

    /// Exposes the underlying secret strictly at the authentication boundary.
    #[must_use]
    pub fn expose(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for RedactedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Authentication method that succeeded for an SFTP session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMethod {
    /// Authenticated via local SSH agent.
    Agent,
    /// Authenticated via a private key file on disk.
    KeyFile,
    /// Authenticated via the optional one-shot password callback.
    Password,
}

impl AuthMethod {
    /// Short label for structured diagnostic logs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::KeyFile => "key_file",
            Self::Password => "password",
        }
    }
}

/// Authentication configuration for [`super::SftpFs`].
#[derive(Clone)]
pub struct AuthConfig {
    /// Default username used when the URI omits `user@` (falls back to OS username).
    pub default_user: Option<String>,
    /// Whether to try the local SSH agent first (default `true`).
    pub use_agent: bool,
    /// Explicit private key files to try; empty means probe `~/.ssh/id_{ed25519,ecdsa,rsa}`.
    pub key_files: Vec<PathBuf>,
    /// Optional callback for private key passphrases.
    pub passphrase_for_key: Option<PassphraseCallback>,
    /// Optional one-shot password callback (off by default, never persisted).
    pub password_callback: Option<PasswordCallback>,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            default_user: None,
            use_agent: true,
            key_files: Vec::new(),
            passphrase_for_key: None,
            password_callback: None,
        }
    }
}

impl fmt::Debug for AuthConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthConfig")
            .field("default_user", &self.default_user)
            .field("use_agent", &self.use_agent)
            .field("key_files", &self.key_files)
            .field(
                "passphrase_for_key",
                &self.passphrase_for_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "password_callback",
                &self.password_callback.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Authentication failure details (never contains secret material).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    /// Neither the URI, config, nor environment supplied a username.
    #[error("no SSH username configured")]
    MissingUser,
    /// On Unix, a private key file was readable or writable by group or others.
    #[error("private key {} has insecure mode {mode:o}", path.display())]
    InsecureKeyPermissions { path: PathBuf, mode: u32 },
    /// Private key file could not be read or parsed.
    #[error("could not read private key {}: {detail}", path.display())]
    KeyReadFailed { path: PathBuf, detail: String },
    /// Private key is encrypted and no valid passphrase was provided.
    #[error("private key {} is encrypted", path.display())]
    KeyEncrypted { path: PathBuf },
    /// All configured authentication methods were rejected by the server.
    #[error("authentication failed: {detail}")]
    AuthenticationFailed { detail: String },
    /// Underlying SSH transport error during authentication.
    #[error("SSH transport error during authentication: {0}")]
    Transport(String),
}

/// Resolves the effective SSH username for `endpoint` using URI, config, then OS env.
pub fn resolve_username(endpoint: &SftpEndpoint, config: &AuthConfig) -> Result<String, AuthError> {
    if let Some(user) = &endpoint.user
        && !user.is_empty()
    {
        return Ok(user.clone());
    }
    if let Some(user) = &config.default_user
        && !user.is_empty()
    {
        return Ok(user.clone());
    }
    current_os_username().ok_or(AuthError::MissingUser)
}

/// Loads a private key from `path`, enforcing regular-file checks, Unix `0o077` mode, and size caps.
pub fn load_private_key(
    path: &Path,
    passphrase: Option<&Zeroizing<String>>,
) -> Result<PrivateKey, AuthError> {
    let text = read_bounded_key_text(path)?;
    decode_secret_key(text.as_str(), passphrase.map(|p| p.as_str())).map_err(|err| match err {
        russh::keys::Error::KeyIsEncrypted => AuthError::KeyEncrypted {
            path: path.to_path_buf(),
        },
        other => AuthError::KeyReadFailed {
            path: path.to_path_buf(),
            detail: other.to_string(),
        },
    })
}

fn read_bounded_key_text(path: &Path) -> Result<Zeroizing<String>, AuthError> {
    let key_err = |detail: String| AuthError::KeyReadFailed {
        path: path.to_path_buf(),
        detail,
    };
    let file = open_key_file(path).map_err(|err| key_err(err.to_string()))?;
    let meta = file.metadata().map_err(|err| key_err(err.to_string()))?;
    if !meta.is_file() {
        return Err(key_err("key path is not a regular file".to_owned()));
    }
    check_unix_key_mode(path, &meta)?;
    if meta.len() > MAX_KEY_FILE_BYTES {
        return Err(key_err(format!("key exceeds {MAX_KEY_FILE_BYTES} bytes")));
    }
    let mut raw = Zeroizing::new(Vec::new());
    file.take(MAX_KEY_FILE_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|err| key_err(err.to_string()))?;
    if raw.len() as u64 > MAX_KEY_FILE_BYTES {
        return Err(key_err(format!("key exceeds {MAX_KEY_FILE_BYTES} bytes")));
    }
    let text =
        String::from_utf8(std::mem::take(&mut *raw)).map_err(|err| key_err(err.to_string()))?;
    Ok(Zeroizing::new(text))
}

#[cfg(target_os = "linux")]
fn open_key_file(path: &Path) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
        .open(path)
}

#[cfg(not(target_os = "linux"))]
fn open_key_file(path: &Path) -> io::Result<std::fs::File> {
    std::fs::File::open(path)
}

/// Authenticates an established SSH handle in strict order: agent -> key files -> password callback.
pub(super) async fn authenticate<H: russh::client::Handler>(
    handle: &mut Handle<H>,
    endpoint: &SftpEndpoint,
    user: &str,
    config: &AuthConfig,
) -> Result<AuthMethod, AuthError> {
    let best_rsa_hash = handle
        .best_supported_rsa_hash()
        .await
        .ok()
        .flatten()
        .flatten();
    if config.use_agent && try_agent(handle, user, best_rsa_hash).await? {
        log_auth(endpoint, user, AuthMethod::Agent.as_str(), "ok");
        return Ok(AuthMethod::Agent);
    }
    let key_error = match try_key_files(handle, user, best_rsa_hash, config).await {
        Ok(true) => {
            log_auth(endpoint, user, AuthMethod::KeyFile.as_str(), "ok");
            return Ok(AuthMethod::KeyFile);
        }
        Ok(false) => None,
        Err(err @ AuthError::Transport(_)) => return Err(err),
        Err(err) => Some(err),
    };
    if let Some(callback) = &config.password_callback
        && try_password(handle, endpoint, user, callback).await?
    {
        log_auth(endpoint, user, AuthMethod::Password.as_str(), "ok");
        return Ok(AuthMethod::Password);
    }
    log_auth(endpoint, user, "none", "denied");
    Err(
        key_error.unwrap_or_else(|| AuthError::AuthenticationFailed {
            detail: "all authentication methods were rejected".to_owned(),
        }),
    )
}

async fn try_agent<H: russh::client::Handler>(
    handle: &mut Handle<H>,
    user: &str,
    best_rsa_hash: Option<HashAlg>,
) -> Result<bool, AuthError> {
    let Some(mut agent) = connect_agent().await else {
        return Ok(false);
    };
    let Ok(identities) = agent.request_identities().await else {
        return Ok(false);
    };
    for identity in identities.into_iter().take(MAX_AGENT_IDENTITIES) {
        let accepted = match identity {
            AgentIdentity::PublicKey { key, .. } => {
                let hash_alg = key.algorithm().is_rsa().then_some(best_rsa_hash).flatten();
                handle
                    .authenticate_publickey_with(user, key, hash_alg, &mut agent)
                    .await
                    .is_ok_and(|res| res.success())
            }
            AgentIdentity::Certificate { certificate, .. } => {
                let hash_alg = certificate
                    .algorithm()
                    .is_rsa()
                    .then_some(best_rsa_hash)
                    .flatten();
                handle
                    .authenticate_certificate_with(user, certificate, hash_alg, &mut agent)
                    .await
                    .is_ok_and(|res| res.success())
            }
        };
        if accepted {
            return Ok(true);
        }
    }
    Ok(false)
}

type DynamicAgent = AgentClient<Box<dyn AgentStream + Send + Unpin>>;

#[cfg(unix)]
async fn connect_agent() -> Option<DynamicAgent> {
    AgentClient::connect_env()
        .await
        .ok()
        .map(AgentClient::dynamic)
}

#[cfg(windows)]
async fn connect_agent() -> Option<DynamicAgent> {
    const PIPE: &str = r"\\.\pipe\openssh-ssh-agent";
    let pipe_attempt = tokio::time::timeout(
        Duration::from_secs(1),
        AgentClient::connect_named_pipe(PIPE),
    )
    .await;
    if let Ok(Ok(client)) = pipe_attempt {
        return Some(client.dynamic());
    }
    AgentClient::connect_pageant()
        .await
        .ok()
        .map(AgentClient::dynamic)
}

#[cfg(not(any(unix, windows)))]
async fn connect_agent() -> Option<DynamicAgent> {
    None
}

async fn try_key_files<H: russh::client::Handler>(
    handle: &mut Handle<H>,
    user: &str,
    best_rsa_hash: Option<HashAlg>,
    config: &AuthConfig,
) -> Result<bool, AuthError> {
    let explicit = !config.key_files.is_empty();
    let paths = if explicit {
        config.key_files.clone()
    } else {
        default_key_paths()
    };
    let mut first_err: Option<AuthError> = None;
    for path in paths {
        if !explicit && !path.exists() {
            continue;
        }
        let passphrase = config.passphrase_for_key.as_ref().and_then(|cb| cb(&path));
        let key = match load_private_key(&path, passphrase.as_ref()) {
            Ok(key) => key,
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err);
                }
                continue;
            }
        };
        let hash_alg = key.algorithm().is_rsa().then_some(best_rsa_hash).flatten();
        let key_with_alg = PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg);
        let res = handle
            .authenticate_publickey(user, key_with_alg)
            .await
            .map_err(|err| AuthError::Transport(err.to_string()))?;
        if res.success() {
            return Ok(true);
        }
    }
    match first_err {
        Some(err) => Err(err),
        None => Ok(false),
    }
}

async fn try_password<H: russh::client::Handler>(
    handle: &mut Handle<H>,
    endpoint: &SftpEndpoint,
    user: &str,
    callback: &PasswordCallback,
) -> Result<bool, AuthError> {
    let Some(secret) = callback(endpoint) else {
        return Ok(false);
    };
    let res = handle
        .authenticate_password(user, secret.as_str())
        .await
        .map_err(|err| AuthError::Transport(err.to_string()))?;
    Ok(res.success())
}

fn default_key_paths() -> Vec<PathBuf> {
    let Some(home) = std::env::home_dir() else {
        return Vec::new();
    };
    let ssh_dir = home.join(".ssh");
    DEFAULT_KEY_NAMES
        .iter()
        .map(|name| ssh_dir.join(name))
        .collect()
}

fn current_os_username() -> Option<String> {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|name| !name.is_empty())
}

#[cfg(unix)]
fn check_unix_key_mode(path: &Path, meta: &std::fs::Metadata) -> Result<(), AuthError> {
    use std::os::unix::fs::PermissionsExt;
    let mode = meta.permissions().mode();
    if mode & 0o077 != 0 {
        return Err(AuthError::InsecureKeyPermissions {
            path: path.to_path_buf(),
            mode: mode & 0o777,
        });
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_unix_key_mode(_path: &Path, _meta: &std::fs::Metadata) -> Result<(), AuthError> {
    Ok(())
}

fn log_auth(endpoint: &SftpEndpoint, user: &str, method: &str, outcome: &str) {
    tracing::info!(
        host = %endpoint.host,
        port = endpoint.port,
        user = %user,
        method = %method,
        outcome = %outcome,
        "sftp auth"
    );
}
