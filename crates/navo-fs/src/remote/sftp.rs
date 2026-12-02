//! Private bounded Tokio runtime, pooled SFTP sessions, timeout/cancel racing, and root jail.
//! Keeps SSH transport state and host-key checks off the UI thread.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use navo_core::{FsError, Location};
use russh::client::Handle;
use russh::keys::PublicKeyOrCertificate;
use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::fs::File as SftpFile;
use russh_sftp::protocol::StatusCode;
use tokio::runtime::{Builder, Runtime};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::CancelToken;

use super::SftpConfig;
use super::auth::{authenticate, resolve_username};
use super::diagnostics::{OpError, Problems, map_op_error};
use super::host_keys::{HostKeyError, HostKeyPolicy, verify_host_key};
use super::uri::{SftpEndpoint, SftpUri, within_jail};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

/// Private Tokio runtime owned by [`super::SftpFs`], shut down with a 2-second bound on drop.
pub(super) struct SftpRuntime {
    runtime: Option<Runtime>,
}

impl SftpRuntime {
    pub(super) fn new() -> io::Result<Self> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(2)
            .thread_name("navo-sftp")
            .enable_io()
            .enable_time()
            .build()?;
        Ok(Self {
            runtime: Some(runtime),
        })
    }

    fn runtime(&self) -> io::Result<&Runtime> {
        self.runtime
            .as_ref()
            .ok_or_else(|| io::Error::other("SFTP runtime shut down"))
    }

    pub(super) fn block_on<F: Future>(&self, future: F) -> io::Result<F::Output> {
        Ok(self.runtime()?.block_on(future))
    }

    pub(super) fn handle(&self) -> io::Result<tokio::runtime::Handle> {
        Ok(self.runtime()?.handle().clone())
    }
}

impl Drop for SftpRuntime {
    fn drop(&mut self) {
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_timeout(SHUTDOWN_TIMEOUT);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct PoolKey {
    user: String,
    host: String,
    port: u16,
}

pub(super) struct PooledSession {
    pub(super) id: u64,
    pub(super) sftp: Arc<SftpSession>,
    _ssh: Arc<tokio::sync::Mutex<Handle<ClientHandler>>>,
    permits: Arc<Semaphore>,
}

struct PoolEntry {
    session: Arc<PooledSession>,
    last_used: Instant,
}

/// Bounded SSH/SFTP session pool keyed by `(user, host, port)`.
struct SessionPool {
    entries: Mutex<HashMap<PoolKey, PoolEntry>>,
    max_sessions: usize,
    idle_ttl: Duration,
}

impl SessionPool {
    fn new(max_sessions: usize, idle_ttl: Duration) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            max_sessions: max_sessions.max(1),
            idle_ttl,
        }
    }

    fn take_live(&self, key: &PoolKey) -> Option<Arc<PooledSession>> {
        let mut map = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        map.retain(|_, entry| now.duration_since(entry.last_used) <= self.idle_ttl);
        let entry = map.get_mut(key)?;
        entry.last_used = now;
        Some(Arc::clone(&entry.session))
    }

    fn insert(&self, key: PoolKey, session: Arc<PooledSession>) {
        let mut map = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        map.retain(|_, entry| now.duration_since(entry.last_used) <= self.idle_ttl);
        while map.len() >= self.max_sessions && !map.contains_key(&key) {
            let oldest = map
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(old_key) => {
                    map.remove(&old_key);
                }
                None => break,
            }
        }
        map.insert(
            key,
            PoolEntry {
                session,
                last_used: now,
            },
        );
    }

    fn evict(&self, key: &PoolKey, session_id: u64) {
        let mut map = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if map.get(key).is_some_and(|e| e.session.id == session_id) {
            map.remove(key);
        }
    }
}

struct ClientHandler {
    host: String,
    port: u16,
    policy: HostKeyPolicy,
    host_key_error: Arc<Mutex<Option<HostKeyError>>>,
}

impl russh::client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key = server_public_key.public_key();
        match verify_host_key(&self.policy, &self.host, self.port, &key) {
            Ok(()) => Ok(true),
            Err(err) => {
                let mut slot = self
                    .host_key_error
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                *slot = Some(err);
                Ok(false)
            }
        }
    }
}

/// Core SFTP client engine shared by [`super::SftpFs`] methods.
pub(super) struct Engine {
    pub(super) config: SftpConfig,
    pub(super) jail: Option<String>,
    pub(super) runtime: SftpRuntime,
    pool: SessionPool,
    pub(super) problems: Arc<Problems>,
}

impl Engine {
    pub(super) fn new(
        config: SftpConfig,
        jail: Option<String>,
        problems: Arc<Problems>,
    ) -> io::Result<Self> {
        let runtime = SftpRuntime::new()?;
        let pool = SessionPool::new(config.max_sessions, config.idle_ttl);
        Ok(Self {
            config,
            jail,
            runtime,
            pool,
            problems,
        })
    }

    pub(super) fn maybe_evict(&self, key: &PoolKey, session_id: u64, err: &OpError) {
        if err.is_transport_failure() {
            self.pool.evict(key, session_id);
        }
    }

    pub(super) fn map_error(&self, location: &Location, err: OpError) -> FsError {
        map_op_error(&self.problems, location, err)
    }

    pub(super) async fn acquire_session(
        &self,
        endpoint: &SftpEndpoint,
        cancel: &CancelToken,
    ) -> Result<(PoolKey, Arc<PooledSession>, OwnedSemaphorePermit), OpError> {
        let user = resolve_username(endpoint, &self.config.auth).map_err(OpError::Auth)?;
        let key = PoolKey {
            user: user.clone(),
            host: endpoint.host.clone(),
            port: endpoint.port,
        };
        let session = match self.pool.take_live(&key) {
            Some(live) => live,
            None => {
                let fresh = run_bounded(
                    self.connect_session(endpoint, &user),
                    self.config.connect_timeout,
                    cancel,
                )
                .await?;
                let arc = Arc::new(fresh);
                self.pool.insert(key.clone(), Arc::clone(&arc));
                arc
            }
        };
        let permit = run_bounded(
            async {
                Arc::clone(&session.permits)
                    .acquire_owned()
                    .await
                    .map_err(|_| OpError::Connect("session semaphore closed".to_owned()))
            },
            self.config.op_timeout,
            cancel,
        )
        .await?;
        Ok((key, session, permit))
    }

    async fn connect_session(
        &self,
        endpoint: &SftpEndpoint,
        user: &str,
    ) -> Result<PooledSession, OpError> {
        let host_key_error = Arc::new(Mutex::new(None));
        let handler = ClientHandler {
            host: endpoint.host.clone(),
            port: endpoint.port,
            policy: self.config.host_keys.clone(),
            host_key_error: Arc::clone(&host_key_error),
        };
        let ssh_cfg = Arc::new(russh::client::Config {
            inactivity_timeout: Some(self.config.idle_ttl),
            ..Default::default()
        });
        let mut handle =
            match russh::client::connect(ssh_cfg, endpoint.socket_addr_pair(), handler).await {
                Ok(h) => h,
                Err(err) => {
                    if let Some(hk_err) = host_key_error
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .take()
                    {
                        return Err(OpError::HostKey(hk_err));
                    }
                    return Err(OpError::Connect(err.to_string()));
                }
            };
        authenticate(&mut handle, endpoint, user, &self.config.auth)
            .await
            .map_err(OpError::Auth)?;
        let channel = handle
            .channel_open_session()
            .await
            .map_err(|e| OpError::Connect(e.to_string()))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| OpError::Connect(e.to_string()))?;
        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(OpError::Sftp)?;
        let rpc_secs = self
            .config
            .stream_timeout
            .max(self.config.op_timeout)
            .as_secs()
            .max(1);
        sftp.set_timeout(rpc_secs);
        Ok(PooledSession {
            id: NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed),
            sftp: Arc::new(sftp),
            _ssh: Arc::new(tokio::sync::Mutex::new(handle)),
            permits: Arc::new(Semaphore::new(self.config.max_inflight_per_session.max(1))),
        })
    }

    pub(super) async fn open_remote_file(
        &self,
        uri: &SftpUri,
        cancel: &CancelToken,
    ) -> Result<(Arc<PooledSession>, OwnedSemaphorePermit, SftpFile), OpError> {
        let (key, session, permit) = self.acquire_session(&uri.endpoint, cancel).await?;
        let opened = run_bounded(
            async {
                self.check_jail(&session.sftp, &uri.path, true).await?;
                session.sftp.open(&uri.path).await.map_err(OpError::Sftp)
            },
            self.config.op_timeout,
            cancel,
        )
        .await;
        match opened {
            Ok(file) => Ok((session, permit, file)),
            Err(err) => {
                self.maybe_evict(&key, session.id, &err);
                Err(err)
            }
        }
    }

    pub(super) fn run_op<T, F, Fut>(
        &self,
        endpoint: &SftpEndpoint,
        at: &Location,
        cancel: &CancelToken,
        op: F,
    ) -> Result<T, FsError>
    where
        F: FnOnce(Arc<SftpSession>) -> Fut,
        Fut: Future<Output = Result<T, OpError>>,
    {
        let timeout = self.config.op_timeout;
        let outcome = self
            .runtime
            .block_on(async {
                let (key, session, _permit) = self.acquire_session(endpoint, cancel).await?;
                let result = run_bounded(op(Arc::clone(&session.sftp)), timeout, cancel).await;
                if let Err(ref err) = result {
                    self.maybe_evict(&key, session.id, err);
                }
                result
            })
            .map_err(OpError::Io)
            .and_then(|res| res);
        outcome.map_err(|err| self.map_error(at, err))
    }

    pub(super) async fn check_jail(
        &self,
        sftp: &SftpSession,
        path: &str,
        existing_required: bool,
    ) -> Result<(), OpError> {
        let Some(jail) = &self.jail else {
            return Ok(());
        };
        match sftp.canonicalize(path).await {
            Ok(canon) => verify_inside_jail(&canon, jail),
            Err(SftpError::Status(status)) if status.status_code == StatusCode::NoSuchFile => {
                let canon_parent = sftp
                    .canonicalize(parent_of(path))
                    .await
                    .map_err(OpError::Sftp)?;
                verify_inside_jail(&canon_parent, jail)?;
                if existing_required {
                    Err(OpError::Sftp(SftpError::Status(status)))
                } else {
                    Ok(())
                }
            }
            Err(err) => Err(OpError::Sftp(err)),
        }
    }
}

pub(super) async fn rename_posix_or_fallback(
    sftp: &SftpSession,
    from: &str,
    to: &str,
) -> Result<(), OpError> {
    if sftp.posix_rename(from, to).await.map_err(OpError::Sftp)? {
        return Ok(());
    }
    sftp.rename(from, to).await.map_err(OpError::Sftp)
}

pub(super) async fn run_bounded<T, F>(
    future: F,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<T, OpError>
where
    F: Future<Output = Result<T, OpError>>,
{
    if cancel.is_cancelled() {
        return Err(OpError::Cancelled);
    }
    tokio::select! {
        biased;
        () = wait_for_cancel(cancel.clone()) => Err(OpError::Cancelled),
        res = tokio::time::timeout(timeout, future) => match res {
            Ok(inner) => inner,
            Err(_) => Err(OpError::Timeout),
        },
    }
}

pub(super) async fn wait_for_cancel(cancel: CancelToken) {
    while !cancel.is_cancelled() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn verify_inside_jail(canonical: &str, jail: &str) -> Result<(), OpError> {
    if within_jail(canonical, jail) {
        Ok(())
    } else {
        Err(OpError::OutsideJail {
            path: canonical.to_owned(),
            jail: jail.to_owned(),
        })
    }
}

fn parent_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(idx) => &path[..idx],
    }
}
