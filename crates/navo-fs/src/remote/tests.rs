//! Deterministic unit and in-process loopback SFTP integration tests.
//! Uses freshly generated ephemeral Ed25519 keys with zero static credentials.

use std::collections::HashMap;
use std::fs::{self, File as StdFile, OpenOptions};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use navo_core::{FsErrorKind, Location, OpKind, OperationPlan, ProviderPath, Step, Totals};
use russh::keys::ssh_key::LineEnding;
use russh::keys::ssh_key::private::Ed25519Keypair;
use russh::keys::{PrivateKey, PublicKey};
use russh::server::{Auth, ChannelOpenHandle, Msg, Server as _, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId};
use russh_sftp::extensions;
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Packet, SftpHandle, Status,
    StatusCode, Version,
};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::watch;
use zeroize::Zeroizing;

use crate::{
    CancelToken, CopyControl, EntryBatch, EntryKind, HeldFile, JobContext, JobLog, JobOutcome,
    LocalFs, Provider, ProviderOps, SourceOps, Sources, StepOutcome, StreamWrite,
    run_job_with_sources,
};

use super::*;

static KEY_COUNTER: AtomicU64 = AtomicU64::new(1);

fn ephemeral_ed25519() -> PrivateKey {
    let seq = KEY_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut hasher = blake3::Hasher::new();
    hasher.update(&std::process::id().to_le_bytes());
    hasher.update(&seq.to_le_bytes());
    hasher.update(&nanos.to_le_bytes());
    let hash = hasher.finalize();
    let keypair = Ed25519Keypair::from_seed(hash.as_bytes());
    PrivateKey::from(keypair)
}

fn write_private_key(dir: &Path, name: &str, key: &PrivateKey) -> PathBuf {
    let path = dir.join(name);
    let pem = key.to_openssh(LineEnding::LF).unwrap();
    fs::write(&path, pem.as_bytes()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    path
}

fn write_known_hosts(dir: &Path, name: &str, lines: &[String]) -> PathBuf {
    let path = dir.join(name);
    let body = format!("{}\n", lines.join("\n"));
    fs::write(&path, body).unwrap();
    path
}

fn local_location(path: &Path) -> Location {
    Location::local(ProviderPath::from_text(&path.to_string_lossy())).unwrap()
}

// ============================================================================
// Unit tests: URI, known_hosts, redaction, Unix permissions, jail
// ============================================================================

#[test]
fn uri_round_trips_dns_ipv4_ipv6_and_ports() {
    let cases = [
        (
            SftpEndpoint::new(None, "files.example.com", 22),
            "/docs/report.txt",
            "sftp://files.example.com/docs/report.txt",
        ),
        (
            SftpEndpoint::new(Some("alice".to_owned()), "127.0.0.1", 2222),
            "/srv/data",
            "sftp://alice@127.0.0.1:2222/srv/data",
        ),
        (
            SftpEndpoint::new(Some("bob".to_owned()), "::1", 2222),
            "/",
            "sftp://bob@[::1]:2222/",
        ),
        (
            SftpEndpoint::new(None, "::1", 22),
            "/var/log",
            "sftp://[::1]/var/log",
        ),
    ];
    for (endpoint, path, expected) in cases {
        let loc = location(&endpoint, path).unwrap();
        assert_eq!(loc.as_str(), expected);
        let parsed = parse_location(&loc).unwrap();
        assert_eq!(parsed.endpoint, endpoint);
        assert_eq!(parsed.path, path);
    }
}

#[test]
fn uri_rejects_passwords_traversal_control_chars_and_overlong() {
    let pwd_loc = Location::new("sftp://alice:secret@example.com/home").unwrap();
    assert_eq!(parse_location(&pwd_loc), Err(UriError::PasswordInUri));

    for bad in [
        "sftp:///etc/passwd",
        "sftp://example.com/../etc/passwd",
        "sftp://example.com/a/./b",
        "sftp://example.com/a\\b",
        "sftp://example.com/a?x=1",
        "sftp://example.com/a#frag",
        "sftp://example.com/a\x01b",
        "sftp://example.com:0/a",
        "sftp://::1/a",
    ] {
        let loc = Location::new(bad).unwrap();
        assert!(
            parse_location(&loc).is_err(),
            "expected rejection for {bad}"
        );
    }

    let overlong = format!("sftp://example.com/{}", "a".repeat(MAX_URI_BYTES));
    let overlong_loc = Location::new(overlong).unwrap();
    assert!(matches!(
        parse_location(&overlong_loc),
        Err(UriError::TooLong { .. })
    ));

    let deep = format!(
        "sftp://example.com/{}",
        vec!["d"; MAX_PATH_COMPONENTS + 1].join("/")
    );
    let deep_loc = Location::new(deep).unwrap();
    assert!(matches!(
        parse_location(&deep_loc),
        Err(UriError::TooManyComponents { .. })
    ));

    let local = Location::local(ProviderPath::from_text("/tmp/file")).unwrap();
    assert_eq!(parse_location(&local), Err(UriError::WrongProvider));
}

#[test]
fn known_hosts_accepts_plain_port_comma_and_hashed_entries() {
    let dir = TempDir::new().unwrap();
    let k1 = ephemeral_ed25519();
    let k2 = ephemeral_ed25519();
    let k3 = ephemeral_ed25519();
    // Known OpenSSH |1| hash for "example.com" (port 22) from RFC/russh test vector.
    let hashed_key_b64 =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF";
    let hashed_pub: PublicKey = hashed_key_b64.parse().unwrap();

    let path = write_known_hosts(
        dir.path(),
        "known_hosts",
        &[
            format!(
                "plain.example.test {}",
                k1.public_key().to_openssh().unwrap()
            ),
            format!(
                "[custom.example.test]:2222 {}",
                k2.public_key().to_openssh().unwrap()
            ),
            format!(
                "alpha.test,beta.test {}",
                k3.public_key().to_openssh().unwrap()
            ),
            format!(
                "|1|O33ESRMWPVkMYIwJ1Uw+n877jTo=|nuuC5vEqXlEZ/8BXQR7m619W6Ak= {hashed_key_b64}"
            ),
        ],
    );
    let before = fs::read(&path).unwrap();
    let policy = HostKeyPolicy::KnownHosts {
        path: Some(path.clone()),
    };

    verify_host_key(&policy, "plain.example.test", 22, k1.public_key()).unwrap();
    verify_host_key(&policy, "custom.example.test", 2222, k2.public_key()).unwrap();
    verify_host_key(&policy, "beta.test", 22, k3.public_key()).unwrap();
    verify_host_key(&policy, "example.com", 22, &hashed_pub).unwrap();
    // Verification must never modify known_hosts.
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn known_hosts_fails_closed_on_missing_unknown_mismatch_revoked_and_oversized() {
    let dir = TempDir::new().unwrap();
    let good = ephemeral_ed25519();
    let other = ephemeral_ed25519();
    let revoked = ephemeral_ed25519();

    let missing_policy = HostKeyPolicy::KnownHosts {
        path: Some(dir.path().join("does_not_exist")),
    };
    assert!(matches!(
        verify_host_key(&missing_policy, "127.0.0.1", 2222, good.public_key()),
        Err(HostKeyError::MissingFile { .. })
    ));

    // File with both a normal entry AND a @revoked entry for `revoked`: @revoked MUST win.
    let kh = write_known_hosts(
        dir.path(),
        "known_hosts",
        &[
            format!(
                "[127.0.0.1]:2222 {}",
                good.public_key().to_openssh().unwrap()
            ),
            format!(
                "[127.0.0.1]:2223 {}",
                revoked.public_key().to_openssh().unwrap()
            ),
            format!(
                "@revoked * {} compromised-comment",
                revoked.public_key().to_openssh().unwrap()
            ),
        ],
    );
    let policy = HostKeyPolicy::KnownHosts { path: Some(kh) };

    assert!(matches!(
        verify_host_key(&policy, "unknown.test", 22, good.public_key()),
        Err(HostKeyError::Unknown { fingerprint, .. }) if fingerprint.starts_with("SHA256:")
    ));
    assert!(matches!(
        verify_host_key(&policy, "127.0.0.1", 2222, other.public_key()),
        Err(HostKeyError::Mismatch { line: 1, .. })
    ));
    assert!(matches!(
        verify_host_key(&policy, "127.0.0.1", 2223, revoked.public_key()),
        Err(HostKeyError::Revoked { .. })
    ));

    let oversized = dir.path().join("huge_known_hosts");
    let f = StdFile::create(&oversized).unwrap();
    f.set_len(MAX_KNOWN_HOSTS_BYTES + 1).unwrap();
    let huge_policy = HostKeyPolicy::KnownHosts {
        path: Some(oversized),
    };
    assert!(matches!(
        verify_host_key(&huge_policy, "127.0.0.1", 22, good.public_key()),
        Err(HostKeyError::FileTooLarge { .. })
    ));
}

#[test]
fn debug_redacts_secrets_and_callbacks() {
    let secret = RedactedSecret::new("super-secret-passphrase");
    assert_eq!(format!("{secret:?}"), "[REDACTED]");
    assert!(!format!("{secret:?}").contains("super-secret"));

    let cfg = SftpConfig {
        auth: AuthConfig {
            default_user: Some("alice".to_owned()),
            passphrase_for_key: Some(Arc::new(|_| Some(Zeroizing::new("pass1".to_owned())))),
            password_callback: Some(Arc::new(|_| Some(Zeroizing::new("pass2".to_owned())))),
            ..AuthConfig::default()
        },
        ..SftpConfig::default()
    };
    let rendered = format!("{cfg:?}");
    assert!(rendered.contains("[REDACTED]"));
    assert!(!rendered.contains("pass1"));
    assert!(!rendered.contains("pass2"));
}

#[cfg(unix)]
#[test]
fn unix_rejects_world_or_group_readable_private_keys() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let key = ephemeral_ed25519();
    let path = write_private_key(dir.path(), "id_ed25519", &key);
    assert!(load_private_key(&path, None).is_ok());

    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        load_private_key(&path, None),
        Err(AuthError::InsecureKeyPermissions { mode: 0o644, .. })
    ));
}

#[test]
fn jail_containment_handles_exact_child_and_prefix_collisions() {
    assert!(within_jail("/srv/sftp", "/srv/sftp"));
    assert!(within_jail("/srv/sftp/docs/a.txt", "/srv/sftp"));
    assert!(!within_jail("/srv/sftp2/a.txt", "/srv/sftp"));
    assert!(!within_jail("/etc/passwd", "/srv/sftp"));
    assert!(within_jail("/anything", "/"));
}

// ============================================================================
// In-process loopback russh + russh-sftp server for deterministic E2E proofs
// ============================================================================

struct ServerKnobs {
    inject_hostile_names: Mutex<Vec<String>>,
    stall_tx: watch::Sender<bool>,
    stall_entered: Mutex<Option<std::sync::mpsc::SyncSender<()>>>,
    close_state: (Mutex<usize>, Condvar),
    realpath_overrides: Mutex<HashMap<String, String>>,
}

impl Default for ServerKnobs {
    fn default() -> Self {
        let (stall_tx, _) = watch::channel(false);
        Self {
            inject_hostile_names: Mutex::new(Vec::new()),
            stall_tx,
            stall_entered: Mutex::new(None),
            close_state: (Mutex::new(0), Condvar::new()),
            realpath_overrides: Mutex::new(HashMap::new()),
        }
    }
}

impl ServerKnobs {
    fn enable_stall(&self, on_enter: Option<std::sync::mpsc::SyncSender<()>>) {
        *self.stall_entered.lock().unwrap() = on_enter;
        self.stall_tx.send_replace(true);
    }

    fn release_stall(&self) {
        self.stall_tx.send_replace(false);
        let _ = self.stall_entered.lock().unwrap().take();
    }

    fn close_count(&self) -> usize {
        *self.close_state.0.lock().unwrap()
    }

    fn record_close(&self) {
        let (lock, cv) = &self.close_state;
        *lock.lock().unwrap() += 1;
        cv.notify_all();
    }

    fn wait_for_close_above(&self, before: usize, timeout: Duration) -> bool {
        let (lock, cv) = &self.close_state;
        let guard = lock.lock().unwrap();
        let (guard, _) = cv
            .wait_timeout_while(guard, timeout, |count| *count <= before)
            .unwrap();
        *guard > before
    }
}

struct TestSftpServer {
    _runtime: tokio::runtime::Runtime,
    _root: TempDir,
    root_path: PathBuf,
    addr: SocketAddr,
    host_pub: PublicKey,
    client_key: PrivateKey,
    knobs: Arc<ServerKnobs>,
}

impl TestSftpServer {
    fn start(expected_user: &str, expected_password: Option<&str>) -> Self {
        let root = TempDir::new().unwrap();
        let root_path = root.path().to_path_buf();
        let host_key = ephemeral_ed25519();
        let host_pub = host_key.public_key().clone();
        let client_key = ephemeral_ed25519();
        let knobs = Arc::new(ServerKnobs::default());

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();

        let (addr_tx, addr_rx) = std::sync::mpsc::sync_channel(1);
        let state = Arc::new(SshServerState {
            root: root_path.clone(),
            expected_user: expected_user.to_owned(),
            expected_key: client_key.public_key().clone(),
            expected_password: expected_password.map(str::to_owned),
            knobs: Arc::clone(&knobs),
        });

        runtime.spawn(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let _ = addr_tx.send(addr);
            let config = Arc::new(russh::server::Config {
                auth_rejection_time: Duration::from_millis(5),
                auth_rejection_time_initial: Some(Duration::from_millis(0)),
                keys: vec![host_key],
                ..Default::default()
            });
            let mut server = LoopbackSshServer { state };
            let _ = server.run_on_socket(config, &listener).await;
        });

        let addr = addr_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        Self {
            _runtime: runtime,
            _root: root,
            root_path,
            addr,
            host_pub,
            client_key,
            knobs,
        }
    }

    fn endpoint(&self, user: &str) -> SftpEndpoint {
        SftpEndpoint::new(Some(user.to_owned()), "127.0.0.1", self.addr.port())
    }

    fn known_hosts_line(&self) -> String {
        format!(
            "[127.0.0.1]:{} {}",
            self.addr.port(),
            self.host_pub.to_openssh().unwrap()
        )
    }

    fn make_client(&self, temp: &Path, user: &str) -> SftpFs {
        let kh = write_known_hosts(temp, "known_hosts", &[self.known_hosts_line()]);
        let key_path = write_private_key(temp, "id_ed25519", &self.client_key);
        SftpFs::new(SftpConfig {
            host_keys: HostKeyPolicy::KnownHosts { path: Some(kh) },
            auth: AuthConfig {
                default_user: Some(user.to_owned()),
                use_agent: false,
                key_files: vec![key_path],
                ..AuthConfig::default()
            },
            ..SftpConfig::default()
        })
        .unwrap()
    }
}

impl Drop for TestSftpServer {
    fn drop(&mut self) {
        self.knobs.release_stall();
    }
}

struct SshServerState {
    root: PathBuf,
    expected_user: String,
    expected_key: PublicKey,
    expected_password: Option<String>,
    knobs: Arc<ServerKnobs>,
}

#[derive(Clone)]
struct LoopbackSshServer {
    state: Arc<SshServerState>,
}

impl russh::server::Server for LoopbackSshServer {
    type Handler = LoopbackSshSession;

    fn new_client(&mut self, _: Option<SocketAddr>) -> Self::Handler {
        LoopbackSshSession {
            state: Arc::clone(&self.state),
            channels: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
        }
    }
}

struct LoopbackSshSession {
    state: Arc<SshServerState>,
    channels: Arc<tokio::sync::Mutex<HashMap<ChannelId, Channel<Msg>>>>,
}

impl russh::server::Handler for LoopbackSshSession {
    type Error = russh::Error;

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        if user == self.state.expected_user
            && key.public_key.key_data() == self.state.expected_key.key_data()
        {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if user == self.state.expected_user
            && self.state.expected_password.as_deref() == Some(password)
        {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.lock().await.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn channel_eof(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.close(channel)?;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel_id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if name == "sftp"
            && let Some(channel) = self.channels.lock().await.remove(&channel_id)
        {
            session.channel_success(channel_id)?;
            let handler = LocalDirSftp {
                root: self.state.root.clone(),
                knobs: Arc::clone(&self.state.knobs),
                next_handle: 1,
                files: HashMap::new(),
                dirs: HashMap::new(),
            };
            russh_sftp::server::run(channel.into_stream(), handler).await;
        } else {
            session.channel_failure(channel_id)?;
        }
        Ok(())
    }
}

struct LocalDirSftp {
    root: PathBuf,
    knobs: Arc<ServerKnobs>,
    next_handle: u64,
    files: HashMap<SftpHandle, StdFile>,
    dirs: HashMap<SftpHandle, Vec<File>>,
}

impl LocalDirSftp {
    fn alloc_handle(&mut self) -> SftpHandle {
        let id = self.next_handle;
        self.next_handle += 1;
        SftpHandle::from(format!("h{id}"))
    }

    fn resolve(&self, remote: &str) -> PathBuf {
        let trimmed = remote.trim_start_matches('/');
        if trimmed.is_empty() {
            self.root.clone()
        } else {
            self.root.join(trimmed)
        }
    }

    async fn maybe_stall(&self) {
        let mut rx = self.knobs.stall_tx.subscribe();
        if !*rx.borrow_and_update() {
            return;
        }
        if let Some(tx) = self.knobs.stall_entered.lock().unwrap().take() {
            let _ = tx.send(());
        }
        let _ = rx.wait_for(|stalled| !*stalled).await;
    }
}

fn meta_to_attrs(meta: &fs::Metadata) -> FileAttributes {
    let mut attrs = FileAttributes::empty();
    attrs.size = Some(meta.len());
    let mode = if meta.is_dir() {
        0o040755
    } else if meta.file_type().is_symlink() {
        0o120777
    } else {
        0o100644
    };
    attrs.permissions = Some(mode);
    if let Ok(mtime) = meta.modified()
        && let Ok(dur) = mtime.duration_since(UNIX_EPOCH)
    {
        attrs.mtime = u32::try_from(dur.as_secs()).ok();
    }
    attrs
}

fn map_fs_io_err(err: &std::io::Error) -> StatusCode {
    match err.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

fn ok_status(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".to_owned(),
        language_tag: "en-US".to_owned(),
    }
}

fn decode_two_strings(data: &[u8]) -> Option<(String, String)> {
    let (first, rest) = decode_sftp_str(data)?;
    let (second, _) = decode_sftp_str(rest)?;
    Some((first, second))
}

fn decode_sftp_str(data: &[u8]) -> Option<(String, &[u8])> {
    let len = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize;
    let body = data.get(4..4 + len)?;
    let text = std::str::from_utf8(body).ok()?.to_owned();
    Some((text, &data[4 + len..]))
}

impl russh_sftp::server::Handler for LocalDirSftp {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(
        &mut self,
        _version: u32,
        _extensions: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        let mut version = Version::new();
        version
            .extensions
            .insert(extensions::POSIX_RENAME.to_owned(), "1".to_owned());
        Ok(version)
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: OpenFlags,
        _attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        self.maybe_stall().await;
        let path = self.resolve(&filename);
        let mut opts = OpenOptions::new();
        opts.read(pflags.contains(OpenFlags::READ));
        opts.write(pflags.contains(OpenFlags::WRITE));
        opts.truncate(pflags.contains(OpenFlags::TRUNCATE));
        if pflags.contains(OpenFlags::CREATE) && pflags.contains(OpenFlags::EXCLUDE) {
            opts.create_new(true);
        } else if pflags.contains(OpenFlags::CREATE) {
            opts.create(true);
        }
        let file = opts.open(&path).map_err(|e| map_fs_io_err(&e))?;
        let handle = self.alloc_handle();
        self.files.insert(handle.clone(), file);
        Ok(Handle { id, handle })
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, Self::Error> {
        self.files.remove(&handle);
        self.dirs.remove(&handle);
        self.knobs.record_close();
        Ok(ok_status(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        self.maybe_stall().await;
        let file = self.files.get_mut(&handle).ok_or(StatusCode::Failure)?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| map_fs_io_err(&e))?;
        let mut buf = vec![0u8; (len as usize).min(64 * 1024)];
        let n = file.read(&mut buf).map_err(|e| map_fs_io_err(&e))?;
        if n == 0 {
            return Err(StatusCode::Eof);
        }
        buf.truncate(n);
        Ok(Data { id, data: buf })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        let file = self.files.get_mut(&handle).ok_or(StatusCode::Failure)?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| map_fs_io_err(&e))?;
        file.write_all(&data).map_err(|e| map_fs_io_err(&e))?;
        Ok(ok_status(id))
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        self.maybe_stall().await;
        let meta = fs::symlink_metadata(self.resolve(&path)).map_err(|e| map_fs_io_err(&e))?;
        Ok(Attrs {
            id,
            attrs: meta_to_attrs(&meta),
        })
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        self.maybe_stall().await;
        let meta = fs::metadata(self.resolve(&path)).map_err(|e| map_fs_io_err(&e))?;
        Ok(Attrs {
            id,
            attrs: meta_to_attrs(&meta),
        })
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        if !self.resolve(&path).exists() {
            return Err(StatusCode::NoSuchFile);
        }
        Ok(ok_status(id))
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, Self::Error> {
        self.maybe_stall().await;
        let dir_path = self.resolve(&path);
        let mut entries = vec![
            File::new(".", FileAttributes::dummy()),
            File::new("..", FileAttributes::dummy()),
        ];
        for entry in fs::read_dir(&dir_path).map_err(|e| map_fs_io_err(&e))? {
            let entry = entry.map_err(|e| map_fs_io_err(&e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let meta = entry.metadata().map_err(|e| map_fs_io_err(&e))?;
            entries.push(File::new(name, meta_to_attrs(&meta)));
        }
        for hostile in self.knobs.inject_hostile_names.lock().unwrap().iter() {
            entries.push(File::new(hostile.clone(), FileAttributes::dummy()));
        }
        let handle = self.alloc_handle();
        self.dirs.insert(handle.clone(), entries);
        Ok(Handle { id, handle })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, Self::Error> {
        let Some(files) = self.dirs.get_mut(&handle) else {
            return Err(StatusCode::Failure);
        };
        if files.is_empty() {
            return Err(StatusCode::Eof);
        }
        let take = files.len().min(64);
        let batch: Vec<File> = files.drain(..take).collect();
        Ok(Name { id, files: batch })
    }

    async fn remove(&mut self, id: u32, filename: String) -> Result<Status, Self::Error> {
        fs::remove_file(self.resolve(&filename)).map_err(|e| map_fs_io_err(&e))?;
        Ok(ok_status(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        fs::create_dir(self.resolve(&path)).map_err(|e| map_fs_io_err(&e))?;
        Ok(ok_status(id))
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
        fs::remove_dir(self.resolve(&path)).map_err(|e| map_fs_io_err(&e))?;
        Ok(ok_status(id))
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        self.maybe_stall().await;
        if let Some(mapped) = self.knobs.realpath_overrides.lock().unwrap().get(&path) {
            return Ok(Name {
                id,
                files: vec![File::dummy(mapped.clone())],
            });
        }
        let resolved = self.resolve(&path);
        if !resolved.exists() {
            return Err(StatusCode::NoSuchFile);
        }
        let norm = if path.starts_with('/') {
            path
        } else {
            format!("/{path}")
        };
        Ok(Name {
            id,
            files: vec![File::dummy(norm)],
        })
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: String,
        newpath: String,
    ) -> Result<Status, Self::Error> {
        let from = self.resolve(&oldpath);
        let to = self.resolve(&newpath);
        if to.exists() {
            return Err(StatusCode::Failure);
        }
        fs::rename(from, to).map_err(|e| map_fs_io_err(&e))?;
        Ok(ok_status(id))
    }

    async fn extended(
        &mut self,
        id: u32,
        request: String,
        data: Vec<u8>,
    ) -> Result<Packet, Self::Error> {
        if request == extensions::POSIX_RENAME
            && let Some((oldpath, newpath)) = decode_two_strings(&data)
        {
            fs::rename(self.resolve(&oldpath), self.resolve(&newpath))
                .map_err(|e| map_fs_io_err(&e))?;
            return Ok(Packet::Status(ok_status(id)));
        }
        Err(StatusCode::OpUnsupported)
    }
}

// ============================================================================
// End-to-end loopback tests
// ============================================================================

#[derive(Default)]
struct TestJobLog;

impl JobLog for TestJobLog {
    fn step(&mut self, _seq: u32, _outcome: StepOutcome) -> Result<(), navo_core::FsError> {
        Ok(())
    }

    fn undone(&mut self, _seq: u32, _outcome: StepOutcome) -> Result<(), navo_core::FsError> {
        Ok(())
    }

    fn journal_held(&mut self, _held: &HeldFile) -> Result<bool, navo_core::FsError> {
        Ok(false)
    }
}

fn client_with_known_hosts(kh_path: PathBuf, key_path: PathBuf) -> SftpFs {
    SftpFs::new(SftpConfig {
        host_keys: HostKeyPolicy::KnownHosts {
            path: Some(kh_path),
        },
        auth: AuthConfig {
            use_agent: false,
            key_files: vec![key_path],
            ..AuthConfig::default()
        },
        ..SftpConfig::default()
    })
    .unwrap()
}

#[test]
fn e2e_fail_closed_host_keys_unknown_mismatch_revoked_and_missing() {
    let server = TestSftpServer::start("alice", None);
    let temp = TempDir::new().unwrap();
    let key_path = write_private_key(temp.path(), "id_ed25519", &server.client_key);
    let loc = location(&server.endpoint("alice"), "/").unwrap();

    // 1. Missing known_hosts
    let fs_missing = client_with_known_hosts(temp.path().join("missing"), key_path.clone());
    assert_eq!(
        Provider::metadata(&fs_missing, &loc).unwrap_err().kind,
        FsErrorKind::AccessDenied
    );
    assert!(matches!(
        fs_missing.last_problem(&loc),
        Some(SftpProblem::HostKeyMissingFile { .. })
    ));

    // 2. Empty known_hosts -> unknown host
    let empty_kh = write_known_hosts(temp.path(), "empty_kh", &[]);
    let fs_unknown = client_with_known_hosts(empty_kh, key_path.clone());
    assert_eq!(
        Provider::metadata(&fs_unknown, &loc).unwrap_err().kind,
        FsErrorKind::AccessDenied
    );
    assert!(matches!(
        fs_unknown.last_problem(&loc),
        Some(SftpProblem::HostKeyUnknown { .. })
    ));

    // 3. Wrong key recorded -> mismatch
    let wrong_host = ephemeral_ed25519();
    let mismatch_kh = write_known_hosts(
        temp.path(),
        "mismatch_kh",
        &[format!(
            "[127.0.0.1]:{} {}",
            server.addr.port(),
            wrong_host.public_key().to_openssh().unwrap()
        )],
    );
    let fs_mismatch = client_with_known_hosts(mismatch_kh, key_path.clone());
    assert_eq!(
        Provider::metadata(&fs_mismatch, &loc).unwrap_err().kind,
        FsErrorKind::AccessDenied
    );
    assert!(matches!(
        fs_mismatch.last_problem(&loc),
        Some(SftpProblem::HostKeyMismatch { .. })
    ));

    // 4. @revoked key -> revoked even when also listed normally
    let revoked_kh = write_known_hosts(
        temp.path(),
        "revoked_kh",
        &[
            server.known_hosts_line(),
            format!("@revoked {}", server.known_hosts_line()),
        ],
    );
    let fs_revoked = client_with_known_hosts(revoked_kh, key_path);
    assert_eq!(
        Provider::metadata(&fs_revoked, &loc).unwrap_err().kind,
        FsErrorKind::AccessDenied
    );
    assert!(matches!(
        fs_revoked.last_problem(&loc),
        Some(SftpProblem::HostKeyRevoked { .. })
    ));
}

#[test]
fn e2e_key_auth_wrong_key_refusal_and_optional_password_callback() {
    let server = TestSftpServer::start("alice", Some("ephemeral-test-pw"));
    let temp = TempDir::new().unwrap();
    let kh = write_known_hosts(temp.path(), "known_hosts", &[server.known_hosts_line()]);
    let loc = location(&server.endpoint("alice"), "/").unwrap();

    // Valid key auth succeeds.
    let valid_fs = server.make_client(temp.path(), "alice");
    assert_eq!(
        Provider::metadata(&valid_fs, &loc).unwrap().kind,
        EntryKind::Folder
    );

    // Wrong key is refused cleanly.
    let wrong_key = write_private_key(temp.path(), "wrong_key", &ephemeral_ed25519());
    let wrong_fs = SftpFs::new(SftpConfig {
        host_keys: HostKeyPolicy::KnownHosts {
            path: Some(kh.clone()),
        },
        auth: AuthConfig {
            use_agent: false,
            key_files: vec![wrong_key],
            ..AuthConfig::default()
        },
        ..SftpConfig::default()
    })
    .unwrap();
    assert_eq!(
        Provider::metadata(&wrong_fs, &loc).unwrap_err().kind,
        FsErrorKind::AccessDenied
    );
    assert!(matches!(
        wrong_fs.last_problem(&loc),
        Some(SftpProblem::AuthFailed { .. })
    ));

    // Optional one-shot password callback succeeds when enabled.
    let pw_fs = SftpFs::new(SftpConfig {
        host_keys: HostKeyPolicy::KnownHosts { path: Some(kh) },
        auth: AuthConfig {
            use_agent: false,
            key_files: vec![temp.path().join("nonexistent_key")],
            password_callback: Some(Arc::new(|_| {
                Some(Zeroizing::new("ephemeral-test-pw".to_owned()))
            })),
            ..AuthConfig::default()
        },
        ..SftpConfig::default()
    })
    .unwrap();
    assert_eq!(
        Provider::metadata(&pw_fs, &loc).unwrap().kind,
        EntryKind::Folder
    );
}

#[test]
fn e2e_batched_list_metadata_and_hostile_name_drop() {
    let server = TestSftpServer::start("alice", None);
    let temp = TempDir::new().unwrap();
    for idx in 0..300 {
        fs::write(server.root_path.join(format!("file_{idx:03}.txt")), b"hi").unwrap();
    }
    *server.knobs.inject_hostile_names.lock().unwrap() =
        vec!["../evil".to_owned(), "a/b".to_owned()];

    let sftp = server.make_client(temp.path(), "alice");
    let root = location(&server.endpoint("alice"), "/").unwrap();
    let mut batches: Vec<EntryBatch> = Vec::new();
    sftp.list(
        &root,
        &mut |batch: EntryBatch| {
            batches.push(batch);
            ControlFlow::Continue(())
        },
        &CancelToken::new(),
    )
    .unwrap();

    assert_eq!(batches.len(), 2);
    assert_eq!(batches[0].entries.len(), 256);
    assert!(!batches[0].last);
    assert_eq!(batches[1].entries.len(), 44);
    assert!(batches[1].last);

    let names: Vec<String> = batches
        .into_iter()
        .flat_map(|b| b.entries)
        .map(|e| e.name.to_text())
        .collect();
    assert_eq!(names.len(), 300);
    assert!(!names.iter().any(|n| n.contains('/') || n == ".."));
    assert!(matches!(
        sftp.last_problem(&root),
        Some(SftpProblem::UnsafeEntrySkipped { .. })
    ));

    let one = location(&server.endpoint("alice"), "/file_000.txt").unwrap();
    let meta = Provider::metadata(&sftp, &one).unwrap();
    assert_eq!(meta.kind, EntryKind::File);
    assert_eq!(meta.size, 2);
    let details = sftp.details(&one).unwrap();
    assert_eq!(details.size, 2);
}

#[test]
fn e2e_streaming_source_ops_copy_out_and_reader_drop_cancel() {
    let server = TestSftpServer::start("alice", None);
    let temp = TempDir::new().unwrap();
    let payload: Vec<u8> = (0..(320 * 1024)).map(|i| (i % 251) as u8).collect();
    fs::write(server.root_path.join("big.bin"), &payload).unwrap();

    let sftp = Arc::new(server.make_client(temp.path(), "alice"));
    let source = location(&server.endpoint("alice"), "/big.bin").unwrap();
    let target_path = temp.path().join("copied.bin");

    // Copy out via cross-provider job engine (SourceOps -> LocalFs).
    let plan = OperationPlan {
        kind: OpKind::Copy,
        steps: vec![Step::CopyFile {
            source: source.clone(),
            target: local_location(&target_path),
            size: payload.len() as u64,
        }],
        totals: Totals {
            files: 1,
            folders: 0,
            bytes: payload.len() as u64,
        },
        conflicts: Vec::new(),
        risks: Vec::new(),
    };
    let sources = Sources::new().with(Arc::clone(&sftp) as Arc<dyn SourceOps>);
    let local = LocalFs::new();
    let mut log = TestJobLog;
    let cancel = CancelToken::new();
    let mut on_progress = |_: &crate::Progress| {};
    let mut ctx = JobContext {
        ops: &local,
        log: &mut log,
        cancel: &cancel,
        progress: &mut on_progress,
    };
    let outcome = run_job_with_sources(&plan, &[], &mut ctx, &sources);
    assert_eq!(outcome, JobOutcome::Done);
    assert_eq!(fs::read(&target_path).unwrap(), payload);

    // Drop reader mid-stream and confirm remote SFTP handle closes promptly.
    let closes_before = server.knobs.close_count();
    let mut reader = sftp.open_read(&source).unwrap();
    let mut head = [0u8; 4096];
    reader.read_exact(&mut head).unwrap();
    assert_eq!(&head[..], &payload[..4096]);
    drop(reader);

    assert!(
        server
            .knobs
            .wait_for_close_above(closes_before, Duration::from_secs(2)),
        "dropping SftpReader did not close the remote SFTP handle in time"
    );
}

#[test]
fn e2e_mutations_atomic_write_rename_copy_and_remove() {
    let server = TestSftpServer::start("alice", None);
    let temp = TempDir::new().unwrap();
    let sftp = server.make_client(temp.path(), "alice");
    let ep = server.endpoint("alice");

    let dir_loc = location(&ep, "/work").unwrap();
    let file_a = location(&ep, "/work/a.txt").unwrap();
    let file_b = location(&ep, "/work/b.txt").unwrap();
    let file_c = location(&ep, "/work/c.txt").unwrap();

    sftp.create_folder(&dir_loc).unwrap();
    assert!(server.root_path.join("work").is_dir());

    sftp.create_file(&file_a).unwrap();
    assert!(server.root_path.join("work/a.txt").is_file());

    let mut data = Cursor::new(b"hello atomic sftp".to_vec());
    let mut progress_total = 0u64;
    let written = sftp
        .write_new(
            StreamWrite {
                bytes: &mut data,
                source: &file_a,
                target: &file_b,
                created: None,
                modified: None,
            },
            CopyControl {
                progress: &mut |n| progress_total += n,
                cancel: &CancelToken::new(),
            },
        )
        .unwrap();
    assert_eq!(written, 17);
    assert_eq!(progress_total, 17);
    assert_eq!(
        fs::read(server.root_path.join("work/b.txt")).unwrap(),
        b"hello atomic sftp"
    );
    // No leftover .navo-part-* temp files.
    for entry in fs::read_dir(server.root_path.join("work")).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.starts_with(".navo-part-"), "leftover temp: {name}");
    }

    sftp.rename(&file_b, &file_c).unwrap();
    assert!(!server.root_path.join("work/b.txt").exists());
    assert_eq!(
        fs::read(server.root_path.join("work/c.txt")).unwrap(),
        b"hello atomic sftp"
    );

    let mut copied = 0u64;
    sftp.copy_file(&file_c, &file_b, &mut |n| copied += n, &CancelToken::new())
        .unwrap();
    assert_eq!(copied, 17);
    assert_eq!(
        fs::read(server.root_path.join("work/b.txt")).unwrap(),
        b"hello atomic sftp"
    );

    assert_eq!(
        sftp.recycle(&file_c).unwrap_err().kind,
        FsErrorKind::NotSupportedYet
    );
    assert_eq!(sftp.canonical(&file_c).unwrap(), Some(file_c.clone()));

    sftp.remove_file(&file_a).unwrap();
    sftp.remove_file(&file_b).unwrap();
    sftp.remove_file(&file_c).unwrap();
    sftp.remove_empty_folder(&dir_loc).unwrap();
    assert!(!server.root_path.join("work").exists());
}

#[test]
fn e2e_read_only_mode_refuses_mutations() {
    let server = TestSftpServer::start("alice", None);
    let temp = TempDir::new().unwrap();
    let dir_loc = location(&server.endpoint("alice"), "/work").unwrap();
    let ro = SftpFs::new(SftpConfig {
        read_only: true,
        host_keys: HostKeyPolicy::KnownHosts {
            path: Some(write_known_hosts(
                temp.path(),
                "ro_kh",
                &[server.known_hosts_line()],
            )),
        },
        auth: AuthConfig {
            use_agent: false,
            key_files: vec![write_private_key(temp.path(), "ro_key", &server.client_key)],
            ..AuthConfig::default()
        },
        ..SftpConfig::default()
    })
    .unwrap();
    assert!(!ro.capabilities().write);
    assert_eq!(
        ro.create_folder(&dir_loc).unwrap_err().kind,
        FsErrorKind::NotSupportedYet
    );
    assert_eq!(ro.last_problem(&dir_loc), Some(SftpProblem::ReadOnly));
}

#[test]
fn e2e_cancel_token_and_short_op_timeout_abort_stalled_handler() {
    let server = TestSftpServer::start("alice", None);
    let temp = TempDir::new().unwrap();
    let kh = write_known_hosts(temp.path(), "known_hosts", &[server.known_hosts_line()]);
    let key_path = write_private_key(temp.path(), "id_ed25519", &server.client_key);

    let sftp = SftpFs::new(SftpConfig {
        host_keys: HostKeyPolicy::KnownHosts { path: Some(kh) },
        auth: AuthConfig {
            use_agent: false,
            key_files: vec![key_path],
            ..AuthConfig::default()
        },
        op_timeout: Duration::from_millis(150),
        ..SftpConfig::default()
    })
    .unwrap();
    let root = location(&server.endpoint("alice"), "/").unwrap();
    // Establish pooled session before enabling stall.
    assert_eq!(
        Provider::metadata(&sftp, &root).unwrap().kind,
        EntryKind::Folder
    );

    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    server.knobs.enable_stall(Some(entered_tx));

    // 1. CancelToken aborts within < 250 ms once the RPC enters the stalled handler.
    let cancel = CancelToken::new();
    let cancel_bg = cancel.clone();
    let cancel_thread = std::thread::spawn(move || {
        if entered_rx.recv_timeout(Duration::from_secs(5)).is_ok() {
            cancel_bg.cancel();
        }
    });
    let start = Instant::now();
    let err = sftp
        .list(&root, &mut |_| ControlFlow::Continue(()), &cancel)
        .unwrap_err();
    let elapsed = start.elapsed();
    let _ = server.knobs.stall_entered.lock().unwrap().take();
    cancel_thread.join().unwrap();
    assert_eq!(err.kind, FsErrorKind::Cancelled);
    assert!(
        elapsed < Duration::from_millis(250),
        "cancel took {elapsed:?} (>= 250ms)"
    );

    // 2. Short op_timeout returns FsErrorKind::Timeout.
    let start = Instant::now();
    let err = Provider::metadata(&sftp, &root).unwrap_err();
    assert_eq!(err.kind, FsErrorKind::Timeout);
    assert!(start.elapsed() < Duration::from_secs(2));

    server.knobs.release_stall();
}

#[test]
fn e2e_root_jail_refuses_symlink_escape() {
    let server = TestSftpServer::start("alice", None);
    let temp = TempDir::new().unwrap();
    fs::create_dir(server.root_path.join("jail")).unwrap();
    fs::write(server.root_path.join("jail/ok.txt"), b"safe").unwrap();
    fs::write(server.root_path.join("outside.txt"), b"secret").unwrap();
    server
        .knobs
        .realpath_overrides
        .lock()
        .unwrap()
        .insert("/jail/escape_link".to_owned(), "/etc/passwd".to_owned());

    let sftp = SftpFs::new(SftpConfig {
        host_keys: HostKeyPolicy::KnownHosts {
            path: Some(write_known_hosts(
                temp.path(),
                "known_hosts",
                &[server.known_hosts_line()],
            )),
        },
        auth: AuthConfig {
            use_agent: false,
            key_files: vec![write_private_key(
                temp.path(),
                "id_ed25519",
                &server.client_key,
            )],
            ..AuthConfig::default()
        },
        root_jail: Some("/jail".to_owned()),
        ..SftpConfig::default()
    })
    .unwrap();

    let ep = server.endpoint("alice");
    let ok_loc = location(&ep, "/jail/ok.txt").unwrap();
    assert_eq!(Provider::metadata(&sftp, &ok_loc).unwrap().size, 4);

    let outside_loc = location(&ep, "/outside.txt").unwrap();
    assert_eq!(
        Provider::metadata(&sftp, &outside_loc).unwrap_err().kind,
        FsErrorKind::AccessDenied
    );
    assert!(matches!(
        sftp.last_problem(&outside_loc),
        Some(SftpProblem::OutsideRootJail { .. })
    ));

    let escape_loc = location(&ep, "/jail/escape_link").unwrap();
    assert_eq!(
        Provider::metadata(&sftp, &escape_loc).unwrap_err().kind,
        FsErrorKind::AccessDenied
    );
    assert!(matches!(
        sftp.last_problem(&escape_loc),
        Some(SftpProblem::OutsideRootJail { .. })
    ));
}

#[test]
fn e2e_write_new_cleans_up_temp_file_on_cancel() {
    struct CancelAfterFirstChunk {
        sent: bool,
        cancel: CancelToken,
    }

    impl Read for CancelAfterFirstChunk {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if !self.sent {
                self.sent = true;
                let n = buf.len().min(64 * 1024);
                buf[..n].fill(b'z');
                self.cancel.cancel();
                Ok(n)
            } else {
                Ok(0)
            }
        }
    }

    let server = TestSftpServer::start("alice", None);
    let temp = TempDir::new().unwrap();
    let sftp = server.make_client(temp.path(), "alice");
    let ep = server.endpoint("alice");
    let target = location(&ep, "/aborted.bin").unwrap();
    let cancel = CancelToken::new();
    let mut reader = CancelAfterFirstChunk {
        sent: false,
        cancel: cancel.clone(),
    };
    let err = sftp
        .write_new(
            StreamWrite {
                bytes: &mut reader,
                source: &target,
                target: &target,
                created: None,
                modified: None,
            },
            CopyControl {
                progress: &mut |_| {},
                cancel: &cancel,
            },
        )
        .unwrap_err();
    assert_eq!(err.kind, FsErrorKind::Cancelled);
    assert!(!server.root_path.join("aborted.bin").exists());
    let leftovers: Vec<_> = fs::read_dir(&server.root_path)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
}

#[test]
fn e2e_write_new_and_copy_file_refuse_existing_target() {
    let server = TestSftpServer::start("alice", None);
    let temp = TempDir::new().unwrap();
    let sftp = server.make_client(temp.path(), "alice");
    let ep = server.endpoint("alice");
    let src = location(&ep, "/src.txt").unwrap();
    let existing = location(&ep, "/existing.txt").unwrap();
    fs::write(server.root_path.join("src.txt"), b"replacement").unwrap();
    fs::write(server.root_path.join("existing.txt"), b"original").unwrap();

    let mut data = Cursor::new(b"overwrite attempt".to_vec());
    let write_res = sftp.write_new(
        StreamWrite {
            bytes: &mut data,
            source: &src,
            target: &existing,
            created: None,
            modified: None,
        },
        CopyControl {
            progress: &mut |_| {},
            cancel: &CancelToken::new(),
        },
    );
    assert!(
        write_res.is_err(),
        "write_new must refuse to overwrite an existing target"
    );
    assert_eq!(
        sftp.last_problem(&existing),
        Some(SftpProblem::AlreadyExists)
    );
    assert_eq!(
        fs::read(server.root_path.join("existing.txt")).unwrap(),
        b"original"
    );

    let copy_res = sftp.copy_file(&src, &existing, &mut |_| {}, &CancelToken::new());
    assert!(
        copy_res.is_err(),
        "copy_file must refuse to overwrite an existing target"
    );
    assert_eq!(
        sftp.last_problem(&existing),
        Some(SftpProblem::AlreadyExists)
    );
    assert_eq!(
        fs::read(server.root_path.join("existing.txt")).unwrap(),
        b"original"
    );

    for entry in fs::read_dir(&server.root_path).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.starts_with(".navo-part-"), "leftover temp: {name}");
    }
}

#[test]
fn auth_load_private_key_rejects_non_regular_files_without_blocking() {
    let temp = TempDir::new().unwrap();
    let dir_path = temp.path().join("key_dir");
    fs::create_dir(&dir_path).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir_path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let dir_err = load_private_key(&dir_path, None).unwrap_err();
    assert!(
        matches!(dir_err, AuthError::KeyReadFailed { .. }),
        "expected KeyReadFailed for dir, got {dir_err:?}"
    );
    #[cfg(unix)]
    assert!(
        matches!(dir_err, AuthError::KeyReadFailed { ref detail, .. } if detail.contains("regular file")),
        "expected regular-file error for dir on unix, got {dir_err:?}"
    );

    #[cfg(target_os = "linux")]
    {
        let fifo_path = temp.path().join("key.fifo");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo_path,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
        let fifo_err = load_private_key(&fifo_path, None).unwrap_err();
        assert!(
            matches!(fifo_err, AuthError::KeyReadFailed { ref detail, .. } if detail.contains("regular file")),
            "expected regular-file error for fifo, got {fifo_err:?}"
        );
    }
}
