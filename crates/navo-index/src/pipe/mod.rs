//! The index service's named-pipe protocol: client queries and the server that answers them.

mod builds;
mod cancel;
pub mod frames;
mod memory;
mod memory_wire;
mod session;
mod status;
mod status_v2;
mod status_wire;
mod totals;
#[cfg(not(windows))]
mod unix;
mod version;
#[cfg(windows)]
mod windows;

use std::sync::Arc;
use std::time::Instant;

use crate::latest::Latest;
pub use builds::{BuildReason, VolumeBuilds};
pub use cancel::CancelToken;
use cancel::Cancellation;
use session::StopOnDrop;
#[cfg(test)]
use session::{Pending, answer_request, prepare_hits};
#[cfg(not(windows))]
use unix as platform;
#[cfg(windows)]
use windows as platform;

pub const PIPE_NAME: &str = r"\\.\pipe\navo-index";
pub const LEGACY_PIPE_NAME: &str = r"\\.\pipe\ferrite-index";
pub const MAX_HITS: usize = 500;
pub const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(50);
pub const QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(200);

#[derive(Debug, thiserror::Error)]
pub enum PipeError {
    #[error("index service not available")]
    NotAvailable,
    #[error("index service timed out")]
    TimedOut,
    #[error("index pipe operation cancelled")]
    Cancelled,
    #[error("invalid installing user SID")]
    InvalidSid,
    #[error("unexpected index service response")]
    InvalidResponse,
    #[error(transparent)]
    Frame(#[from] frames::FrameError),
    #[error("index pipe I/O: {0}")]
    Io(#[from] std::io::Error),
}

pub use frames::{
    FolderTotals, FolderTotalsReply, Hit, MemoryPart, MemoryReport, Query, QueryTerm, RebuildReply,
    Reply, Request, Response, SIZES_UNKNOWN_PREFIX, Status, VolumeMemory, VolumeStatus,
};
pub use memory::Part;
pub use status_v2::{VolumeDetail, VolumeState};
pub use version::{SERVICE_REVISION, ServiceVersion, build_id};

pub use totals::folder_paths_within_limits;

impl Request {
    pub fn folder_paths(&self) -> Option<&[String]> {
        match self.terms.as_slice() {
            [QueryTerm::FolderTotalsV1(paths)] => Some(paths),
            _ => None,
        }
    }

    pub fn wants_rebuild(&self) -> bool {
        matches!(self.terms.as_slice(), [QueryTerm::RebuildV1])
    }

    fn within_limits(&self) -> bool {
        if let Some(paths) = self.folder_paths() {
            return folder_paths_within_limits(paths);
        }
        if self.wants_memory()
            || self.wants_status()
            || self.wants_status_v2()
            || self.wants_version()
            || self.wants_rebuild()
        {
            return true;
        }
        self.terms.len() <= 64
            && self.terms.iter().all(|term| match term {
                QueryTerm::Name(text) | QueryTerm::Path(text) => text.len() <= 1024,
                QueryTerm::FolderTotalsV1(_)
                | QueryTerm::MemoryV1
                | QueryTerm::StatusV1
                | QueryTerm::StatusV2
                | QueryTerm::VersionV1
                | QueryTerm::RebuildV1 => false,
                QueryTerm::Ext(extensions) => {
                    extensions.len() <= 1024
                        && extensions.iter().map(String::len).sum::<usize>()
                            + extensions.len().saturating_sub(1)
                            <= 1024
                }
            })
    }

    pub fn terms(&self) -> Vec<crate::search::Term<'_>> {
        self.terms
            .iter()
            .filter_map(|term| {
                Some(match term {
                    QueryTerm::Name(text) => crate::search::Term::Name(text),
                    QueryTerm::Path(text) => crate::search::Term::Path(text),
                    QueryTerm::Ext(extensions) => crate::search::Term::Ext(extensions),
                    QueryTerm::FolderTotalsV1(_)
                    | QueryTerm::MemoryV1
                    | QueryTerm::StatusV1
                    | QueryTerm::StatusV2
                    | QueryTerm::VersionV1
                    | QueryTerm::RebuildV1 => return None,
                })
            })
            .collect()
    }
}

pub struct Client {
    pipe: Option<platform::Pipe>,
    pending: Option<(u64, Instant)>,
}

impl Client {
    pub fn connect() -> Result<Self, PipeError> {
        Self::connect_at(PIPE_NAME)
    }

    pub(super) fn connect_at(name: &str) -> Result<Self, PipeError> {
        Ok(Self {
            pipe: Some(platform::Pipe::connect(name)?),
            pending: None,
        })
    }

    pub fn send_query(&mut self, query: &Query) -> Result<(), PipeError> {
        let deadline = Instant::now() + QUERY_TIMEOUT;
        let result = self
            .pipe
            .as_ref()
            .ok_or(PipeError::NotAvailable)?
            .write(query, Some(deadline));
        if result.is_err() {
            self.pipe.take();
            self.pending = None;
        } else {
            self.pending = Some((query.generation, deadline));
        }
        result
    }

    pub fn receive(&mut self, cancel: &impl Fn() -> bool) -> Result<Reply, PipeError> {
        self.pipe.as_ref().ok_or(PipeError::NotAvailable)?;
        let (generation, deadline) = self.pending.take().ok_or(PipeError::InvalidResponse)?;
        let result = self.read_reply(generation, deadline, cancel);
        if result
            .as_ref()
            .is_err_and(|error| !matches!(error, PipeError::Cancelled))
        {
            self.pipe.take();
        }
        result
    }

    /// Reads frames for one query until its reply is complete; a bad frame ends in an error.
    fn read_reply(
        &self,
        generation: u64,
        deadline: Instant,
        cancel: &impl Fn() -> bool,
    ) -> Result<Reply, PipeError> {
        let pipe = self.pipe.as_ref().ok_or(PipeError::NotAvailable)?;
        let mut state = ReplyState::default();
        loop {
            let frame = pipe.read(Some(deadline), &Cancellation::Poll(cancel))?;
            if let Some(reply) = accept(frame, generation, &mut state)? {
                return Ok(reply);
            }
        }
    }

    pub fn query(&mut self, query: &Query) -> Result<Reply, PipeError> {
        self.send_query(query)?;
        self.receive(&|| false)
    }
}

/// Collects the frames of one query generation until the answer is complete.
#[derive(Default)]
struct ReplyState {
    hits: Option<Vec<Hit>>,
    status: Option<Status>,
}

/// Decides one frame for `generation`: a finished reply, `None` while more frames are needed,
/// or `InvalidResponse` for a frame that does not belong to this answer.
fn accept(
    frame: Response,
    generation: u64,
    state: &mut ReplyState,
) -> Result<Option<Reply>, PipeError> {
    match frame {
        Response::Hits {
            generation: found,
            hits: batch,
        } if found == generation && state.hits.is_none() && batch.len() <= MAX_HITS => {
            state.hits = Some(batch);
        }
        Response::Status {
            generation: found,
            status: update,
        } if found == generation && state.status.is_none() => {
            state.status = Some(update);
        }
        Response::Hits {
            generation: old, ..
        }
        | Response::Status {
            generation: old, ..
        } if old < generation => {}
        Response::MemoryV1 {
            generation: found,
            report,
        } if found == generation => {
            return Ok(Some(Reply {
                memory: Some(report),
                ..Reply::default()
            }));
        }
        Response::MemoryV1 {
            generation: old, ..
        } if old < generation => {}
        Response::StatusV1 {
            generation: found,
            status,
        } if found == generation => {
            return Ok(Some(Reply {
                status,
                ..Reply::default()
            }));
        }
        Response::StatusV1 {
            generation: old, ..
        } if old < generation => {}
        Response::StatusV2 {
            generation: found,
            status,
            detail,
        } if found == generation => {
            return Ok(Some(Reply {
                status,
                status_detail: Some(detail),
                ..Reply::default()
            }));
        }
        Response::StatusV2 {
            generation: old, ..
        } if old < generation => {}
        Response::RebuildV1 {
            generation: found,
            reply,
        } if found == generation => {
            return Ok(Some(Reply {
                rebuild: Some(reply),
                ..Reply::default()
            }));
        }
        Response::RebuildV1 {
            generation: old, ..
        } if old < generation => {}
        _ => return Err(PipeError::InvalidResponse),
    }
    if state.hits.is_some() && state.status.is_some() {
        return Ok(Some(Reply {
            hits: state.hits.take().unwrap_or_default(),
            status: state.status.take().unwrap_or_default(),
            ..Reply::default()
        }));
    }
    Ok(None)
}

pub struct Server {
    pipes: Vec<platform::Pipe>,
}

impl Server {
    pub fn bind(installing_user_sid: &str) -> Result<Self, PipeError> {
        Self::bind_at(PIPE_NAME, installing_user_sid)
    }

    pub(super) fn bind_at(name: &str, sid: &str) -> Result<Self, PipeError> {
        Ok(Self {
            pipes: platform::Pipe::bind_instances(name, sid)?,
        })
    }

    /// Serves connections until cancelled; malformed or truncated frames drop only their connection.
    pub fn serve(
        &mut self,
        handler: &(impl Fn(&Request, &CancelToken) -> Reply + Sync),
        cancel: &CancelToken,
    ) -> Result<(), PipeError> {
        let stopped = CancelToken::new();
        std::thread::scope(|scope| {
            let mut workers = Vec::new();
            for pipe in &self.pipes {
                let stopped = &stopped;
                workers.push(scope.spawn(move || serve_instance(pipe, handler, cancel, stopped)));
            }
            let mut result = Ok(());
            for worker in workers {
                let next = worker
                    .join()
                    .map_err(|_| PipeError::NotAvailable)
                    .and_then(|result| result);
                result = result.and(next);
            }
            result
        })
    }
}

const ACCEPT_BACKOFF_START: std::time::Duration = std::time::Duration::from_millis(100);
const ACCEPT_BACKOFF_MAX: std::time::Duration = std::time::Duration::from_secs(5);

fn next_backoff(delay: std::time::Duration, max: std::time::Duration) -> std::time::Duration {
    (delay * 2).min(max)
}

fn pause(delay: std::time::Duration, tokens: &[&CancelToken]) {
    let end = Instant::now() + delay;
    while Instant::now() < end && !tokens.iter().any(|token| token.is_cancelled()) {
        std::thread::sleep(
            end.saturating_duration_since(Instant::now())
                .min(std::time::Duration::from_millis(20)),
        );
    }
}

fn serve_instance(
    pipe: &impl session::Transport,
    handler: &(impl Fn(&Request, &CancelToken) -> Reply + Sync),
    cancel: &CancelToken,
    stopped: &CancelToken,
) -> Result<(), PipeError> {
    serve_instance_with(
        pipe,
        handler,
        (cancel, stopped),
        (ACCEPT_BACKOFF_START, ACCEPT_BACKOFF_MAX),
    )
}

fn serve_instance_with(
    pipe: &impl session::Transport,
    handler: &(impl Fn(&Request, &CancelToken) -> Reply + Sync),
    (cancel, stopped): (&CancelToken, &CancelToken),
    backoff: (std::time::Duration, std::time::Duration),
) -> Result<(), PipeError> {
    let _stop = StopOnDrop(stopped.clone());
    std::thread::scope(|scope| {
        let answers = Arc::new(Latest::default());
        let jobs = Arc::clone(&answers);
        let answering = scope.spawn(move || session::answer_jobs(jobs, handler));
        let gone = || answering.is_finished();
        let close = CloseOnDrop(&answers);
        let served = accept_sessions(pipe, (&answers, &gone), &[cancel, stopped], backoff);
        drop(close);
        let joined = answering.join().map_err(|_| PipeError::NotAvailable);
        served.and(joined)
    })
}

/// Closes the answer mailbox while the scope unwinds, so a panic before the
/// normal close cannot leave the idle worker waiting forever.
struct CloseOnDrop<'a>(&'a Latest<session::Job>);

impl Drop for CloseOnDrop<'_> {
    fn drop(&mut self) {
        self.0.close();
    }
}

fn accept_sessions(
    pipe: &impl session::Transport,
    (answers, answer_gone): (&Latest<session::Job>, &dyn Fn() -> bool),
    tokens: &[&CancelToken],
    (start, max): (std::time::Duration, std::time::Duration),
) -> Result<(), PipeError> {
    let mut delay = start;
    let mut failing = false;
    loop {
        if answer_gone() {
            tracing::error!("index pipe answer thread stopped; closing this pipe instance");
            return Err(PipeError::NotAvailable);
        }
        match pipe.accept(&Cancellation::Tokens(tokens)) {
            Err(PipeError::Cancelled) => return Ok(()),
            Err(error) => {
                if !failing {
                    tracing::error!(%error, "index pipe accept failed; retrying");
                    failing = true;
                }
                let _ = pipe.disconnect();
                pause(delay, tokens);
                delay = next_backoff(delay, max);
                continue;
            }
            Ok(()) => {
                failing = false;
                delay = start;
            }
        }
        let result = session::serve_session(pipe, answers, tokens);
        if let Err(error) = result.and(pipe.disconnect()) {
            tracing::debug!(%error, "index pipe client disconnected");
        }
    }
}

#[cfg(test)]
mod rebuild_tests;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests;
