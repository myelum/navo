//! Read/write SFTP filesystem provider with fail-closed host keys and bounded concurrency.
//! Implements [`Provider`], [`SourceOps`], and [`ProviderOps`] for `sftp://` locations.

mod auth;
mod diagnostics;
mod host_keys;
mod sftp;
mod stream;
mod uri;

#[cfg(test)]
mod tests;

pub use auth::{
    AuthConfig, AuthError, AuthMethod, MAX_AGENT_IDENTITIES, MAX_KEY_FILE_BYTES,
    PassphraseCallback, PasswordCallback, RedactedSecret, load_private_key, resolve_username,
};
pub use diagnostics::SftpProblem;
pub use host_keys::{
    HostKeyError, HostKeyPolicy, MAX_KNOWN_HOSTS_BYTES, default_known_hosts_path,
    sha256_fingerprint, verify_host_key,
};
pub use uri::{
    DEFAULT_PORT, MAX_PATH_COMPONENTS, MAX_URI_BYTES, SftpEndpoint, SftpUri, UriError,
    build_location, is_safe_entry_name, normalize_jail, parse_location, within_jail,
};

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use navo_core::{FsError, FsErrorKind, Location, ProviderId};
use russh_sftp::protocol::OpenFlags;

use crate::{
    CancelToken, Capabilities, CopyControl, EntryKind, FileDetails, FileIdentity, FileStamp,
    FsEntry, ListSink, OwnedCopy, Provider, ProviderOps, SourceContent, SourceIdentity,
    SourceMetadata, SourceOps, StreamWrite, TempCreated,
};

use diagnostics::{OpError, Problems, fs_err};
use sftp::{Engine, rename_posix_or_fallback};
use stream::{attrs_to_details, attrs_to_entry, unix_secs_to_system_time};

/// Returns the [`ProviderId`] for SFTP locations (`"sftp"`).
#[must_use]
pub fn provider_id() -> ProviderId {
    match ProviderId::new("sftp") {
        Ok(id) => id,
        Err(_) => ProviderId::local(),
    }
}

/// Builds a validated `sftp://` [`Location`] from an endpoint and remote POSIX path.
pub fn location(endpoint: &SftpEndpoint, remote_path: &str) -> Result<Location, UriError> {
    build_location(endpoint, remote_path)
}

/// Configuration for [`SftpFs`].
#[derive(Debug, Clone)]
pub struct SftpConfig {
    /// Fail-closed host-key verification policy (defaults to `~/.ssh/known_hosts`).
    pub host_keys: HostKeyPolicy,
    /// Authentication order and optional credential callbacks.
    pub auth: AuthConfig,
    /// When `true`, refuses all mutating operations with [`FsErrorKind::NotSupportedYet`].
    pub read_only: bool,
    /// Optional absolute POSIX directory restricting all resolved paths via SFTP `realpath`.
    pub root_jail: Option<String>,
    /// Maximum time to establish TCP + SSH handshake + authentication + SFTP init (default 15 s).
    pub connect_timeout: Duration,
    /// Maximum time for metadata, listing, and mutation RPCs (default 15 s).
    pub op_timeout: Duration,
    /// Maximum time per 64 KiB read/write chunk on file streams (default 30 s).
    pub stream_timeout: Duration,
    /// Idle duration before pooled sessions are evicted (default 120 s).
    pub idle_ttl: Duration,
    /// Maximum concurrent pooled sessions (default 8).
    pub max_sessions: usize,
    /// Maximum in-flight RPCs per pooled session (default 8).
    pub max_inflight_per_session: usize,
}

impl Default for SftpConfig {
    fn default() -> Self {
        Self {
            host_keys: HostKeyPolicy::default(),
            auth: AuthConfig::default(),
            read_only: false,
            root_jail: None,
            connect_timeout: Duration::from_secs(15),
            op_timeout: Duration::from_secs(15),
            stream_timeout: Duration::from_secs(30),
            idle_ttl: Duration::from_secs(120),
            max_sessions: 8,
            max_inflight_per_session: 8,
        }
    }
}

/// Read/write SFTP filesystem provider backed by a private bounded Tokio runtime.
pub struct SftpFs {
    engine: Engine,
    problems: Arc<Problems>,
}

impl SftpFs {
    /// Creates an SFTP provider with the given configuration and validates `root_jail`.
    pub fn new(config: SftpConfig) -> Result<Self, FsError> {
        let jail = match &config.root_jail {
            Some(raw) => {
                Some(normalize_jail(raw).map_err(|_| FsError::new(FsErrorKind::NameInvalid))?)
            }
            None => None,
        };
        let problems = Arc::new(Problems::default());
        let engine = Engine::new(config, jail, Arc::clone(&problems))
            .map_err(|_| FsError::new(FsErrorKind::Unknown))?;
        Ok(Self { engine, problems })
    }

    /// Creates an SFTP provider with default fail-closed settings.
    pub fn with_defaults() -> Result<Self, FsError> {
        Self::new(SftpConfig::default())
    }

    /// Returns the most recent diagnostic problem recorded for `location`, if any.
    #[must_use]
    pub fn last_problem(&self, location: &Location) -> Option<SftpProblem> {
        self.problems.last(location)
    }

    /// Opens a remote file for streaming read with an uncancellable token.
    pub fn open_read(&self, location: &Location) -> Result<Box<dyn Read + Send>, FsError> {
        self.open_read_with_cancel(location, &CancelToken::new())
    }

    /// Opens a remote file for streaming read bound to `cancel` and drop-cancellation.
    pub fn open_read_with_cancel(
        &self,
        location: &Location,
        cancel: &CancelToken,
    ) -> Result<Box<dyn Read + Send>, FsError> {
        let uri = self.parse(location)?;
        self.engine.open_read(&uri, location, cancel)
    }

    fn parse(&self, location: &Location) -> Result<SftpUri, FsError> {
        match parse_location(location) {
            Ok(uri) => {
                self.problems.clear(location);
                Ok(uri)
            }
            Err(err) => {
                let kind = match err {
                    UriError::WrongProvider => FsErrorKind::NotFound,
                    UriError::TooLong { .. } | UriError::TooManyComponents { .. } => {
                        FsErrorKind::PathTooLong
                    }
                    _ => FsErrorKind::NameInvalid,
                };
                self.problems.record(
                    location,
                    SftpProblem::BadUri {
                        detail: err.to_string(),
                    },
                );
                Err(fs_err(kind, location))
            }
        }
    }

    fn require_writable(&self, location: &Location) -> Result<(), FsError> {
        if self.engine.config.read_only {
            self.problems.record(location, SftpProblem::ReadOnly);
            return Err(fs_err(FsErrorKind::NotSupportedYet, location));
        }
        Ok(())
    }

    fn rename_impl(
        &self,
        source: &Location,
        target: &Location,
        atomic: bool,
    ) -> Result<(), FsError> {
        self.require_writable(source)?;
        let src = self.parse(source)?;
        let dst = self.parse(target)?;
        if src.endpoint != dst.endpoint {
            return Err(fs_err(FsErrorKind::NotSupportedYet, target));
        }
        let cancel = CancelToken::new();
        self.engine
            .run_op(&src.endpoint, source, &cancel, |sftp| async move {
                self.engine.check_jail(&sftp, &src.path, true).await?;
                self.engine.check_jail(&sftp, &dst.path, false).await?;
                if atomic {
                    rename_posix_or_fallback(&sftp, &src.path, &dst.path).await
                } else {
                    sftp.rename(&src.path, &dst.path)
                        .await
                        .map_err(OpError::Sftp)
                }
            })
    }

    fn source_meta(
        &self,
        location: &Location,
        cancel: &CancelToken,
    ) -> Result<SourceMetadata, FsError> {
        let uri = self.parse(location)?;
        let attrs = self.engine.stat(&uri, location, cancel)?;
        let entry = attrs_to_entry(uri.file_name(), &attrs);
        Ok(SourceMetadata {
            kind: entry.kind,
            identity: SourceIdentity::Stamp(FileStamp {
                size: entry.size,
                modified_ms: entry.modified_ms,
            }),
            modified: attrs.mtime.and_then(unix_secs_to_system_time),
        })
    }
}

impl Provider for SftpFs {
    fn id(&self) -> ProviderId {
        provider_id()
    }

    fn capabilities(&self) -> Capabilities {
        let writable = !self.engine.config.read_only;
        Capabilities {
            write: writable,
            watch: false,
            recycle: false,
            rename: writable,
        }
    }

    fn list(
        &self,
        folder: &Location,
        sink: &mut dyn ListSink,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        let uri = self.parse(folder)?;
        self.engine.list(&uri, folder, sink, cancel)
    }

    fn metadata(&self, location: &Location) -> Result<FsEntry, FsError> {
        let uri = self.parse(location)?;
        let attrs = self.engine.stat(&uri, location, &CancelToken::new())?;
        Ok(attrs_to_entry(uri.file_name(), &attrs))
    }

    fn details(&self, location: &Location) -> Result<FileDetails, FsError> {
        let uri = self.parse(location)?;
        let attrs = self.engine.stat(&uri, location, &CancelToken::new())?;
        Ok(attrs_to_details(uri.file_name(), &attrs))
    }
}

impl SourceOps for SftpFs {
    fn id(&self) -> ProviderId {
        provider_id()
    }

    fn metadata(&self, location: &Location) -> Result<SourceMetadata, FsError> {
        self.source_meta(location, &CancelToken::new())
    }

    fn metadata_with_cancel(
        &self,
        location: &Location,
        cancel: &CancelToken,
    ) -> Result<SourceMetadata, FsError> {
        self.source_meta(location, cancel)
    }

    fn open_read(&self, location: &Location) -> Result<Box<dyn Read + Send>, FsError> {
        Self::open_read(self, location)
    }

    fn open_into(
        &self,
        location: &Location,
        (_temp, _created): (&Location, TempCreated<'_>),
        cancel: &CancelToken,
    ) -> Result<SourceContent, FsError> {
        self.open_read_with_cancel(location, cancel)
            .map(SourceContent::Stream)
    }
}

impl ProviderOps for SftpFs {
    fn hide_retained(&self, location: &Location, _identity: FileIdentity) -> Result<(), FsError> {
        Err(fs_err(FsErrorKind::NotSupportedYet, location))
    }

    fn copy_file_owned(
        &self,
        request: OwnedCopy<'_>,
        _control: CopyControl<'_>,
    ) -> Result<u64, FsError> {
        Err(fs_err(FsErrorKind::NotSupportedYet, request.target))
    }

    fn remove_owned_file(
        &self,
        location: &Location,
        _identity: FileIdentity,
    ) -> Result<(), FsError> {
        Err(fs_err(FsErrorKind::NotSupportedYet, location))
    }

    fn supports_atomic_rename(&self) -> bool {
        !self.engine.config.read_only
    }

    fn rename_atomic(&self, source: &Location, target: &Location) -> Result<(), FsError> {
        self.rename_impl(source, target, true)
    }

    fn write_new(
        &self,
        request: StreamWrite<'_>,
        control: CopyControl<'_>,
    ) -> Result<u64, FsError> {
        self.require_writable(request.target)?;
        let uri = self.parse(request.target)?;
        self.engine.write_new(&uri, request, control)
    }

    fn create_folder(&self, location: &Location) -> Result<(), FsError> {
        self.require_writable(location)?;
        let uri = self.parse(location)?;
        let cancel = CancelToken::new();
        self.engine
            .run_op(&uri.endpoint, location, &cancel, |sftp| async move {
                self.engine.check_jail(&sftp, &uri.path, false).await?;
                sftp.create_dir(&uri.path).await.map_err(OpError::Sftp)
            })
    }

    fn create_file(&self, location: &Location) -> Result<(), FsError> {
        self.require_writable(location)?;
        let uri = self.parse(location)?;
        let cancel = CancelToken::new();
        self.engine
            .run_op(&uri.endpoint, location, &cancel, |sftp| async move {
                self.engine.check_jail(&sftp, &uri.path, false).await?;
                let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
                let file = sftp
                    .open_with_flags(&uri.path, flags)
                    .await
                    .map_err(OpError::Sftp)?;
                file.close().await.map_err(OpError::Io)
            })
    }

    fn copy_file(
        &self,
        source: &Location,
        target: &Location,
        progress: &mut dyn FnMut(u64),
        cancel: &CancelToken,
    ) -> Result<u64, FsError> {
        self.require_writable(target)?;
        let src_meta = self.source_meta(source, cancel)?;
        if src_meta.kind != EntryKind::File {
            return Err(fs_err(FsErrorKind::NotSupportedYet, source));
        }
        let mut reader = self.open_read_with_cancel(source, cancel)?;
        self.write_new(
            StreamWrite {
                bytes: reader.as_mut(),
                source,
                target,
                created: None,
                modified: src_meta.modified,
            },
            CopyControl { progress, cancel },
        )
    }

    fn rename(&self, source: &Location, target: &Location) -> Result<(), FsError> {
        self.rename_impl(source, target, false)
    }

    fn replace(&self, source: &Location, target: &Location) -> Result<(), FsError> {
        self.rename_impl(source, target, true)
    }

    fn remove_file(&self, location: &Location) -> Result<(), FsError> {
        self.require_writable(location)?;
        let uri = self.parse(location)?;
        let cancel = CancelToken::new();
        self.engine
            .run_op(&uri.endpoint, location, &cancel, |sftp| async move {
                self.engine.check_jail(&sftp, &uri.path, true).await?;
                sftp.remove_file(&uri.path).await.map_err(OpError::Sftp)
            })
    }

    fn remove_link(&self, location: &Location) -> Result<(), FsError> {
        self.remove_file(location)
    }

    fn remove_empty_folder(&self, location: &Location) -> Result<(), FsError> {
        self.require_writable(location)?;
        let uri = self.parse(location)?;
        let cancel = CancelToken::new();
        self.engine
            .run_op(&uri.endpoint, location, &cancel, |sftp| async move {
                self.engine.check_jail(&sftp, &uri.path, true).await?;
                sftp.remove_dir(&uri.path).await.map_err(OpError::Sftp)
            })
    }

    fn recycle(&self, location: &Location) -> Result<(), FsError> {
        Err(fs_err(FsErrorKind::NotSupportedYet, location))
    }

    fn canonical(&self, location: &Location) -> Result<Option<Location>, FsError> {
        let uri = self.parse(location)?;
        let cancel = CancelToken::new();
        let canonical =
            self.engine
                .run_op(&uri.endpoint, location, &cancel, |sftp| async move {
                    self.engine.check_jail(&sftp, &uri.path, true).await?;
                    sftp.canonicalize(&uri.path).await.map_err(OpError::Sftp)
                })?;
        let built = build_location(&uri.endpoint, &canonical)
            .map_err(|_| fs_err(FsErrorKind::NameInvalid, location))?;
        Ok(Some(built))
    }
}
