//! Bounded asynchronous Windows file-association cache and safe direct `.exe` launcher.

#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod windows_watch;

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};

use navo_ui::window_view::{OpenWithApp, OpenWithProvider, Reply};

const DEFAULT_CACHE_CAPACITY: usize = 128;
const MAX_APPS_PER_EXT: usize = 32;
const MAX_EXT_LEN: usize = 64;
const JOB_QUEUE_CAPACITY: usize = 64;

/// Executables that must never be offered or launched as `Open with` targets.
const BLOCKED_INTERPRETERS: &[&str] = &[
    "bash.exe",
    "cmd.exe",
    "conhost.exe",
    "cscript.exe",
    "mshta.exe",
    "msiexec.exe",
    "openwith.exe",
    "powershell.exe",
    "pwsh.exe",
    "regsvr32.exe",
    "rundll32.exe",
    "sh.exe",
    "wscript.exe",
    "wsl.exe",
];

/// Raw association entry discovered from Windows registry views before security filtering.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct RawAssociation {
    pub name: Option<String>,
    pub command: Option<String>,
    pub app_path: Option<String>,
    pub has_delegate_execute: bool,
}

/// Platform/test seam for enumerating raw registry entries and checking local executable files.
pub(super) trait AssociationBackend: Send + Sync + 'static {
    fn enumerate(&self, ext: &str) -> Vec<RawAssociation>;

    fn env_var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn file_exists(&self, path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|meta| meta.is_file())
    }

    fn search_path(&self, _exe_name: &str) -> Option<PathBuf> {
        None
    }
}

#[cfg(not(windows))]
struct EmptyBackend;
#[cfg(not(windows))]
impl AssociationBackend for EmptyBackend {
    fn enumerate(&self, _: &str) -> Vec<RawAssociation> {
        Vec::new()
    }
}

pub(super) type LaunchFn = Arc<dyn Fn(&Path, &[OsString]) -> Result<(), String> + Send + Sync>;

enum Job {
    Lookup {
        ext: String,
        generation: u64,
        reply: mpsc::SyncSender<Result<Vec<OpenWithApp>, String>>,
    },
    Launch {
        exe: PathBuf,
        args: Vec<OsString>,
        reply: mpsc::SyncSender<Result<(), String>>,
    },
}

pub(super) struct AssociationCache {
    capacity: usize,
    generation: u64,
    entries: HashMap<String, Vec<OpenWithApp>>,
    order: VecDeque<String>,
    registered: HashMap<String, PathBuf>,
}

impl AssociationCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            generation: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
            registered: HashMap::new(),
        }
    }

    fn generation(&self) -> u64 {
        self.generation
    }

    fn get(&mut self, ext: &str) -> Option<Vec<OpenWithApp>> {
        let apps = self.entries.get(ext)?.clone();
        self.touch(ext);
        Some(apps)
    }

    fn insert(&mut self, ext: String, apps: Vec<OpenWithApp>, generation: u64) {
        if generation != self.generation {
            return;
        }
        if !self.entries.contains_key(&ext)
            && self.entries.len() >= self.capacity
            && let Some(evicted) = self.order.pop_front()
        {
            self.entries.remove(&evicted);
        }
        for app in &apps {
            self.registered.insert(app.id.clone(), app.exe.clone());
        }
        self.touch(&ext);
        self.entries.insert(ext, apps);
    }

    fn registered_exe(&self, app_id: &str) -> Option<PathBuf> {
        self.registered.get(app_id).cloned()
    }

    pub(super) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.entries.clear();
        self.order.clear();
    }

    fn touch(&mut self, ext: &str) {
        if let Some(pos) = self.order.iter().position(|item| item == ext) {
            self.order.remove(pos);
        }
        self.order.push_back(ext.to_owned());
    }
}

pub(super) struct OpenWithService {
    cache: Arc<Mutex<AssociationCache>>,
    jobs: Option<mpsc::SyncSender<Job>>,
    #[cfg(windows)]
    _watcher: Option<windows_watch::AssocWatcher>,
}

impl OpenWithService {
    #[cfg(windows)]
    pub(super) fn windows() -> Self {
        let backend: Arc<dyn AssociationBackend> = Arc::new(windows::WindowsAssociationBackend);
        let mut service =
            Self::with_backend(backend, Arc::new(spawn_direct), DEFAULT_CACHE_CAPACITY);
        service._watcher = windows_watch::AssocWatcher::start(service.cache.clone());
        service
    }

    #[cfg(not(windows))]
    pub(super) fn empty() -> Self {
        Self::with_backend(
            Arc::new(EmptyBackend),
            Arc::new(spawn_direct),
            DEFAULT_CACHE_CAPACITY,
        )
    }

    pub(super) fn with_backend(
        backend: Arc<dyn AssociationBackend>,
        launcher: LaunchFn,
        capacity: usize,
    ) -> Self {
        let cache = Arc::new(Mutex::new(AssociationCache::new(capacity)));
        let (tx, rx) = mpsc::sync_channel(JOB_QUEUE_CAPACITY);
        let worker_cache = cache.clone();
        let spawned = std::thread::Builder::new()
            .name("navo-open-with".to_owned())
            .spawn(move || run_worker(rx, worker_cache, backend, launcher));
        let jobs = spawned.ok().map(|_| tx);
        Self {
            cache,
            jobs,
            #[cfg(windows)]
            _watcher: None,
        }
    }
}

fn send_job<T: Clone + 'static>(
    jobs: Option<&mpsc::SyncSender<Job>>,
    make: impl FnOnce(mpsc::SyncSender<Result<T, String>>) -> Job,
) -> Reply<T> {
    let Some(jobs) = jobs else {
        return ready_reply(Err("open-with worker unavailable".to_owned()));
    };
    let (tx, rx) = mpsc::sync_channel(1);
    match jobs.try_send(make(tx)) {
        Ok(()) => channel_reply(rx),
        Err(mpsc::TrySendError::Full(_)) => ready_reply(Err("open-with worker busy".to_owned())),
        Err(mpsc::TrySendError::Disconnected(_)) => {
            ready_reply(Err("open-with worker stopped".to_owned()))
        }
    }
}

impl OpenWithProvider for OpenWithService {
    fn cached_open_with(&self, ext: &str) -> Option<Vec<OpenWithApp>> {
        let normalized = normalize_extension(ext)?;
        lock(&self.cache).get(&normalized)
    }

    fn lookup_open_with(&self, ext: &str) -> Reply<Vec<OpenWithApp>> {
        let Some(normalized) = normalize_extension(ext) else {
            return ready_reply(Ok(Vec::new()));
        };
        let generation = {
            let mut guard = lock(&self.cache);
            if let Some(cached) = guard.get(&normalized) {
                return ready_reply(Ok(cached));
            }
            guard.generation()
        };
        send_job(self.jobs.as_ref(), |reply| Job::Lookup {
            ext: normalized,
            generation,
            reply,
        })
    }

    fn invalidate_open_with(&self) {
        lock(&self.cache).invalidate();
    }

    fn launch_open_with(&self, app_id: &str, targets: &[PathBuf]) -> Reply<()> {
        let [target] = targets else {
            let reason = if targets.is_empty() {
                "no target files to open"
            } else {
                "open with supports only a single file"
            };
            return ready_reply(Err(reason.to_owned()));
        };
        let Some(exe) = lock(&self.cache).registered_exe(app_id) else {
            return ready_reply(Err("application is no longer registered".to_owned()));
        };
        let args = prepare_target_args(std::slice::from_ref(target));
        send_job(self.jobs.as_ref(), |reply| Job::Launch { exe, args, reply })
    }
}

fn run_worker(
    rx: mpsc::Receiver<Job>,
    cache: Arc<Mutex<AssociationCache>>,
    backend: Arc<dyn AssociationBackend>,
    launcher: LaunchFn,
) {
    while let Ok(job) = rx.recv() {
        match job {
            Job::Lookup {
                ext,
                generation,
                reply,
            } => {
                let raw = backend.enumerate(&ext);
                let apps = resolve_associations(&raw, backend.as_ref());
                lock(&cache).insert(ext, apps.clone(), generation);
                let _ = reply.send(Ok(apps));
            }
            Job::Launch { exe, args, reply } => {
                let outcome = match validate_executable(&exe, backend.as_ref()) {
                    Some(valid) => launcher(&valid, &args),
                    None => Err("application executable is no longer available".to_owned()),
                };
                let _ = reply.send(outcome);
            }
        }
    }
}

fn spawn_direct(exe: &Path, args: &[OsString]) -> Result<(), String> {
    std::process::Command::new(exe)
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn ready_reply<T: Clone + 'static>(value: Result<T, String>) -> Reply<T> {
    Box::new(move || Some(value.clone()))
}

fn channel_reply<T: 'static>(rx: mpsc::Receiver<Result<T, String>>) -> Reply<T> {
    let cell = Mutex::new(Some(rx));
    Box::new(move || {
        let mut guard = lock(&cell);
        let rx = guard.as_ref()?;
        match rx.try_recv() {
            Ok(answer) => {
                *guard = None;
                Some(answer)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                *guard = None;
                Some(Err("open-with worker stopped".to_owned()))
            }
        }
    })
}

/// Normalizes an extension string into lowercase `.ext` form, rejecting malformed inputs.
pub(super) fn normalize_extension(ext: &str) -> Option<String> {
    let trimmed = ext.trim();
    let bare = trimmed.strip_prefix('.').unwrap_or(trimmed);
    if bare.is_empty() || bare.len() > MAX_EXT_LEN {
        return None;
    }
    let invalid = |c: char| {
        c.is_control()
            || c.is_whitespace()
            || matches!(
                c,
                '.' | '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
            )
    };
    if bare.chars().any(invalid) {
        return None;
    }
    Some(format!(".{}", bare.to_ascii_lowercase()))
}

/// Filters, validates, and deduplicates raw registry associations into safe `OpenWithApp` records.
pub(super) fn resolve_associations(
    raw: &[RawAssociation],
    backend: &dyn AssociationBackend,
) -> Vec<OpenWithApp> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for entry in raw {
        if apps.len() >= MAX_APPS_PER_EXT {
            break;
        }
        let Some(app) = resolve_entry(entry, backend) else {
            continue;
        };
        if seen.insert(app.id.clone()) {
            apps.push(app);
        }
    }
    apps
}

fn resolve_entry(entry: &RawAssociation, backend: &dyn AssociationBackend) -> Option<OpenWithApp> {
    let has_command = entry
        .command
        .as_deref()
        .is_some_and(|cmd| !cmd.trim().is_empty());
    let has_app_path = entry
        .app_path
        .as_deref()
        .is_some_and(|path| !path.trim().is_empty());
    if entry.has_delegate_execute && !has_command && !has_app_path {
        return None;
    }
    let candidate = entry
        .command
        .as_deref()
        .and_then(|cmd| extract_executable_path(cmd, backend))
        .or_else(|| {
            entry
                .app_path
                .as_deref()
                .and_then(|path| extract_executable_path(path, backend))
        })?;
    let exe = validate_executable(&candidate, backend)?;
    let id = canonical_app_id(&exe);
    let name = display_name(entry.name.as_deref(), &exe);
    Some(OpenWithApp { id, name, exe })
}

fn extract_executable_path(raw: &str, backend: &dyn AssociationBackend) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| matches!(c, '\0' | '\r' | '\n')) {
        return None;
    }
    let expanded = expand_env_vars(trimmed, backend);
    let token = if let Some(rest) = expanded.strip_prefix('"') {
        let end = rest.find('"')?;
        rest[..end].trim().to_owned()
    } else {
        extract_unquoted_exe(&expanded, backend)?
    };
    if token.is_empty() || token.contains('%') || token.contains('"') {
        return None;
    }
    if token.contains(['\\', '/']) {
        Some(PathBuf::from(token))
    } else {
        backend.search_path(&token)
    }
}

fn extract_unquoted_exe(text: &str, backend: &dyn AssociationBackend) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let mut offset = 0;
    while let Some(pos) = lower[offset..].find(".exe") {
        let end = offset + pos + 4;
        let boundary = text
            .as_bytes()
            .get(end)
            .is_none_or(|b| matches!(b, b' ' | b'\t'));
        if boundary {
            let candidate = text[..end].trim();
            if !candidate.contains('"')
                && (!candidate.contains(['\\', '/']) || backend.file_exists(Path::new(candidate)))
            {
                return Some(candidate.to_owned());
            }
        }
        offset = end;
    }
    text.split_whitespace().next().map(str::to_owned)
}

fn expand_env_vars(input: &str, backend: &dyn AssociationBackend) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push('%');
            out.push_str(after);
            return out;
        };
        let name = &after[..end];
        let is_var = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '(' | ')' | ' '));
        if is_var && let Some(value) = backend.env_var(name) {
            out.push_str(&value);
        } else {
            out.push('%');
            out.push_str(name);
            out.push('%');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn validate_executable(path: &Path, backend: &dyn AssociationBackend) -> Option<PathBuf> {
    let text = path.to_str()?;
    if text.is_empty() || text.chars().any(char::is_control) {
        return None;
    }
    if !is_local_absolute(text) {
        return None;
    }
    if text.split(['\\', '/']).any(|seg| seg == "..") {
        return None;
    }
    let file_name = path_file_name(text)?;
    let lower_name = file_name.to_ascii_lowercase();
    if !lower_name.ends_with(".exe") || lower_name == ".exe" {
        return None;
    }
    if BLOCKED_INTERPRETERS.contains(&lower_name.as_str()) {
        return None;
    }
    backend.file_exists(path).then(|| path.to_path_buf())
}

fn is_local_absolute(text: &str) -> bool {
    // Reject UNC network paths so Open With never stalls on SMB or executes remote binaries.
    if text.starts_with(r"\\") || text.starts_with("//") {
        return false;
    }
    let bytes = text.as_bytes();
    let is_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    is_drive || text.starts_with('/')
}

fn path_file_name(text: &str) -> Option<&str> {
    text.rsplit(['\\', '/']).next().filter(|s| !s.is_empty())
}

fn canonical_app_id(exe: &Path) -> String {
    let plain = super::without_verbatim(exe.as_os_str().to_owned());
    let text = plain.to_string_lossy();
    if text.as_bytes().get(1) == Some(&b':') {
        text.replace('/', "\\").to_lowercase()
    } else {
        text.to_lowercase()
    }
}

fn display_name(hint: Option<&str>, exe: &Path) -> String {
    if let Some(label) = hint
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('@'))
    {
        return label.to_owned();
    }
    let text = exe.to_string_lossy();
    let file_name = path_file_name(&text).unwrap_or("Application");
    file_name
        .get(..file_name.len().saturating_sub(4))
        .filter(|stem| !stem.is_empty())
        .unwrap_or(file_name)
        .to_owned()
}

fn prepare_target_args(targets: &[PathBuf]) -> Vec<OsString> {
    targets
        .iter()
        .map(|target| {
            let plain = super::without_verbatim(target.as_os_str().to_owned());
            let lossy = plain.to_string_lossy();
            let safe_plain = lossy.encode_utf16().count() <= super::SHELL_MAX
                && !lossy.split(['\\', '/']).any(super::is_renamed_by_win32);
            if safe_plain {
                plain
            } else {
                target.as_os_str().to_owned()
            }
        })
        .collect()
}
