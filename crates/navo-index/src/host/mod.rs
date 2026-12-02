mod lookup;
mod scan;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, PoisonError, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use navo_core::{Location, ProviderPath};
use navo_fs::{
    CancelToken, IoQueue, JobSlot, OwnerGuard, Priority, Provider, WatchEvent, volume_of,
};

use crate::file::{self, FileError, Header};
use crate::latest::Latest;
use crate::table::NameTable;
use crate::walker::{Exclusions, Limits, Progress};

const POLL: Duration = Duration::from_millis(100);
type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

#[derive(Clone)]
pub struct HostOptions {
    pub provider: Arc<dyn Provider>,
    pub queue: Arc<IoQueue>,
    pub root: Location,
    pub snapshot: PathBuf,
    pub limits: Limits,
}

#[derive(Debug, Clone, Default)]
pub struct HostStatus {
    pub entries: usize,
    pub progress: Option<Progress>,
    pub errors: Vec<String>,
}

enum Message {
    Watch(WatchEvent),
    Stop,
    #[cfg(test)]
    Barrier(Sender<()>),
}

pub struct Host {
    table: Arc<RwLock<NameTable>>,
    statuses: Arc<Latest<HostStatus>>,
    sender: Sender<Message>,
    cancel: CancelToken,
    owner: Option<OwnerGuard>,
    thread: Option<JoinHandle<()>>,
}

impl Host {
    pub fn start(options: HostOptions) -> std::io::Result<Self> {
        Self::start_with_clock(options, Arc::new(Instant::now))
    }

    fn start_with_clock(options: HostOptions, clock: Clock) -> std::io::Result<Self> {
        let (sender, events) = mpsc::channel();
        let statuses = Arc::new(Latest::default());
        let table = Arc::new(RwLock::new(NameTable::new()));
        let cancel = CancelToken::new();
        let owner = options.queue.owner();
        let exclusions = Exclusions::compile(&options.limits.exclude, options.root.folds_case());
        let worker = Worker {
            status: HostStatus::default(),
            slot: JobSlot {
                volume: volume_of(&options.root),
                priority: Priority::Idle,
                owner: owner.id(),
            },
            options,
            exclusions,
            clock,
            events,
            statuses: Arc::clone(&statuses),
            table: Arc::clone(&table),
            cancel: cancel.clone(),
            dirty: None,
            rescan: Vec::new(),
            retrying: false,
        };
        let worker_sender = sender.clone();
        let thread = thread::Builder::new()
            .name("walk-index-host".into())
            .spawn(move || worker.run(worker_sender))?;
        Ok(Self {
            table,
            statuses,
            sender,
            cancel,
            owner: Some(owner),
            thread: Some(thread),
        })
    }

    pub fn table(&self) -> Arc<RwLock<NameTable>> {
        Arc::clone(&self.table)
    }

    pub fn try_status(&self) -> Option<HostStatus> {
        self.statuses.take()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.cancel.cancel();
        drop(self.owner.take());
        let _ = self.sender.send(Message::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Worker {
    options: HostOptions,
    exclusions: Exclusions,
    clock: Clock,
    table: Arc<RwLock<NameTable>>,
    events: Receiver<Message>,
    statuses: Arc<Latest<HostStatus>>,
    cancel: CancelToken,
    slot: JobSlot,
    status: HostStatus,
    dirty: Option<Instant>,
    /// Roots a merge could not finish, waiting for one more walk.
    rescan: Vec<Location>,
    /// Whether the running scan is that one more walk, so a second failure is not queued again.
    retrying: bool,
}

impl Worker {
    fn run(mut self, sender: Sender<Message>) {
        self.load();
        let watch = self.options.provider.watch_tree_names(
            &self.options.root,
            Box::new(move |event| {
                let _ = sender.send(Message::Watch(event));
            }),
        );
        if let Err(error) = &watch {
            self.error(format!("watching root: {}", error.message()));
        }
        self.scan();
        let mut pending: Option<Message> = None;
        while !self.cancel.is_cancelled() {
            let next = match pending.take() {
                Some(message) => Ok(message),
                None => self.events.recv_timeout(POLL),
            };
            match next {
                Ok(Message::Stop) => break,
                Ok(Message::Watch(event)) => pending = self.handle_watch_batch(event),
                #[cfg(test)]
                Ok(Message::Barrier(reply)) => {
                    self.save_due();
                    let _ = reply.send(());
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            self.save_due();
            self.scan_queued();
        }
        drop(watch);
        while let Ok(message) = self.events.try_recv() {
            if let Message::Watch(event) = message {
                self.update(event);
            }
        }
        self.save();
    }

    fn handle_watch_batch(&mut self, first: WatchEvent) -> Option<Message> {
        let mut overflow = false;
        let mut changes = Vec::new();
        let mut failed = Vec::new();
        let mut push = |event: WatchEvent| match event {
            WatchEvent::Overflow => overflow = true,
            WatchEvent::Changed(batch) => changes.extend(batch),
            WatchEvent::Failed(error) => failed.push(error),
        };
        push(first);
        let mut control = None;
        while let Ok(message) = self.events.try_recv() {
            match message {
                Message::Watch(event) => push(event),
                other => {
                    control = Some(other);
                    break;
                }
            }
        }
        for error in failed {
            self.update(WatchEvent::Failed(error));
        }
        if overflow {
            self.scan();
        } else if !changes.is_empty() {
            self.update(WatchEvent::Changed(changes));
        }
        control
    }

    fn load(&mut self) {
        match file::load(&self.options.snapshot) {
            Ok((header, mut table)) if header.root == self.options.root.as_str() => {
                let excluded: Vec<_> = table
                    .iter()
                    .filter_map(|(id, name)| {
                        self.excluded_entry(self.location(&table, id), name)
                            .then_some(id)
                    })
                    .collect();
                for id in excluded {
                    table.remove(id);
                }
                *self.table.write().unwrap_or_else(PoisonError::into_inner) = table;
            }
            Err(FileError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => self.error("loading index: snapshot root differs".into()),
            Err(error) => self.error(format!("loading index: {error}")),
        }
        self.publish();
    }

    fn windows(&self) -> bool {
        self.options.root.is_local() && self.slot.volume.as_str() != "/"
    }

    fn resolve(&self, path: &ProviderPath) -> Option<Location> {
        let mut location = self.options.root.clone();
        let name = location.name().map(|name| name.to_text());
        if self
            .exclusions
            .matches_or_inside(&location, name.as_deref().unwrap_or_default())
        {
            return None;
        }
        let text = path.to_text();
        let parts: Vec<_> = text
            .split(|ch| ch == '/' || (self.windows() && ch == '\\'))
            .collect();
        if parts.len() > 256 {
            return None;
        }
        for part in parts {
            location = location.join(&ProviderPath::from_text(part)).ok()?;
            if self.excluded(&location, part) {
                return None;
            }
        }
        Some(location)
    }

    fn excluded(&self, location: &Location, name: &str) -> bool {
        self.exclusions.matches(location, name)
    }

    fn excluded_entry(&self, location: Option<Location>, name: &str) -> bool {
        location.is_none_or(|loc| self.exclusions.matches_or_inside(&loc, name))
    }

    fn location(&self, table: &NameTable, id: u32) -> Option<Location> {
        if id == 0 {
            return Some(self.options.root.clone());
        }
        let path = table.path_with(id, if self.windows() { '\\' } else { '/' })?;
        let provider = self.options.root.provider().clone();
        Location::with_provider(provider, ProviderPath::from_text(&path)).ok()
    }

    fn save_due(&mut self) {
        let Some(at) = self.dirty else {
            return;
        };
        if (self.clock)().saturating_duration_since(at) >= Duration::from_secs(30) {
            self.save();
        }
    }

    fn save(&mut self) {
        if self.dirty.is_none() {
            return;
        }
        let result: Result<(), FileError> = (|| {
            if let Some(parent) = self.options.snapshot.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let header = Header {
                root: self.options.root.as_str().to_owned(),
                volume_serial: 0,
                journal_id: 0,
                next_usn: 0,
                built_at: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|time| time.as_secs() as i64)
                    .unwrap_or_default(),
            };
            let table = self.table.read().unwrap_or_else(PoisonError::into_inner);
            file::save(&self.options.snapshot, &header, &table)
        })();
        self.dirty = result.is_err().then(|| (self.clock)());
        if let Err(error) = result {
            self.error(format!("saving index: {error}"));
            self.publish();
        }
    }

    fn error(&mut self, error: String) {
        if !self.status.errors.contains(&error) {
            self.status.errors.push(error);
        }
    }

    fn publish(&mut self) {
        let table = self.table.read().unwrap_or_else(PoisonError::into_inner);
        self.status.entries = table.len();
        self.statuses.publish(self.status.clone());
    }
}

#[cfg(test)]
mod tests;
