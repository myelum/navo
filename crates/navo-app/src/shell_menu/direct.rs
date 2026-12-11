//! Direct background-worker `Properties` dispatch (`ShellExecuteExW` `"properties"`, zero COM enum).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};

use navo_core::Location;
use navo_ui::window_view::Reply;

pub(super) const PROPERTIES_VERB: &str = "properties";
const JOB_QUEUE_CAPACITY: usize = 64;

/// Validated direct Properties dispatch payload sent to the background apartment worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PropertiesDispatch {
    pub verb: &'static str,
    pub path: PathBuf,
    pub hwnd: Option<isize>,
}

pub(super) type DispatchFn = Arc<dyn Fn(PropertiesDispatch) -> Result<(), String> + Send + Sync>;

struct Job {
    request: PropertiesDispatch,
    reply: mpsc::SyncSender<Result<(), String>>,
}

/// Non-blocking dispatcher for direct OS `Properties` sheets on a dedicated worker thread.
pub(super) struct PropertiesService {
    jobs: Option<mpsc::SyncSender<Job>>,
}

impl PropertiesService {
    #[cfg(windows)]
    pub(super) fn platform() -> Self {
        Self::with_dispatch(Arc::new(|dispatch| {
            crate::launch::open_properties(&dispatch.path, dispatch.hwnd)
                .map_err(|error| error.to_string())
        }))
    }

    #[cfg(not(windows))]
    pub(super) fn platform() -> Self {
        Self::with_dispatch(Arc::new(|_| {
            Err(navo_l10n::tr("shell-menu-properties-unavailable"))
        }))
    }

    pub(super) fn with_dispatch(dispatch: DispatchFn) -> Self {
        let (tx, rx) = mpsc::sync_channel::<Job>(JOB_QUEUE_CAPACITY);
        let worker = std::thread::Builder::new()
            .name("navo-properties".to_owned())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let result = dispatch(job.request);
                    let _ = job.reply.send(result);
                }
            });
        let jobs = worker.ok().map(|_| tx);
        Self { jobs }
    }

    /// Validates `target` via `shell_form` and enqueues direct `"properties"` dispatch off-thread.
    pub(super) fn open_properties(&self, target: &Location, hwnd: Option<isize>) -> Reply<()> {
        let path = match super::path_of(target) {
            Ok(path) => path,
            Err(reason) => return super::refused(reason),
        };
        let Some(jobs) = &self.jobs else {
            return super::refused("properties worker unavailable".to_owned());
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let request = PropertiesDispatch {
            verb: PROPERTIES_VERB,
            path,
            hwnd,
        };
        match jobs.try_send(Job { request, reply: tx }) {
            Ok(()) => channel_reply(rx),
            Err(mpsc::TrySendError::Full(_)) => super::refused("properties worker busy".to_owned()),
            Err(mpsc::TrySendError::Disconnected(_)) => {
                super::refused("properties worker stopped".to_owned())
            }
        }
    }
}

fn channel_reply(rx: mpsc::Receiver<Result<(), String>>) -> Reply<()> {
    let cell = Mutex::new(Some(rx));
    Box::new(move || {
        let mut guard = cell
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let rx = guard.as_ref()?;
        match rx.try_recv() {
            Ok(answer) => {
                *guard = None;
                Some(answer)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                *guard = None;
                Some(Err("properties worker stopped".to_owned()))
            }
        }
    })
}
