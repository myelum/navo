//! Transport-agnostic stdio JSON-RPC LSP client (`initialize`, `didOpen`, `didChange`,
//! `publishDiagnostics`, `hover`, `definition`, `shutdown`, `exit`). Uses strictly bounded
//! channels, capped frame sizes, per-request timeouts, and guaranteed process kill on drop.

use std::collections::HashMap;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use navo_ui::window_view::{DiagnosticsSink, LspHover, LspLocation, LspPosition, LspSession};
use serde_json::Value;

use super::framing::{self, FrameError, MAX_MESSAGE_BYTES};
use super::process::LspProcess;
use super::protocol;
use crate::editor_tools::ToolError;

/// Maximum queued outbound JSON-RPC messages before applying backpressure.
const OUTBOUND_CAPACITY: usize = 64;

/// Maximum simultaneous in-flight JSON-RPC requests awaiting server responses.
const MAX_IN_FLIGHT: usize = 64;

/// Failure reasons returned by the opt-in LSP client.
#[derive(Debug, thiserror::Error)]
pub enum LspError {
    #[error("LSP executable refused: {0:?}")]
    Guard(ToolError),
    #[error("failed to start LSP server: {0}")]
    Spawn(String),
    #[error("LSP framing error: {0}")]
    Frame(#[from] FrameError),
    #[error("LSP server error ({code}): {message}")]
    Server { code: i64, message: String },
    #[error("LSP request '{0}' timed out")]
    Timeout(&'static str),
    #[error("LSP outbound message queue is full")]
    QueueFull,
    #[error("LSP in-flight request limit ({MAX_IN_FLIGHT}) reached")]
    TooManyInFlight,
    #[error("LSP connection is closed")]
    Closed,
}

/// Timeouts governing handshake, interactive requests and graceful shutdown.
#[derive(Debug, Clone, Copy)]
pub struct LspTimeouts {
    pub initialize: Duration,
    pub request: Duration,
    pub shutdown: Duration,
    pub exit_grace: Duration,
}

impl Default for LspTimeouts {
    fn default() -> Self {
        Self {
            initialize: Duration::from_secs(5),
            request: Duration::from_secs(3),
            shutdown: Duration::from_millis(500),
            exit_grace: Duration::from_millis(200),
        }
    }
}

/// Initial document metadata sent during the `initialize` + `didOpen` handshake.
pub struct LspDocumentInit {
    pub root_uri: String,
    pub doc_uri: String,
    pub language_id: String,
    pub text: String,
    pub on_diagnostics: DiagnosticsSink,
}

#[derive(Default)]
struct PendingState {
    closed: bool,
    waiters: HashMap<u64, SyncSender<Result<Value, LspError>>>,
}

impl PendingState {
    fn fail_all(&mut self) {
        self.closed = true;
        for (_, waiter) in self.waiters.drain() {
            let _ = waiter.try_send(Err(LspError::Closed));
        }
    }
}

type OutboundSlot = Arc<Mutex<Option<SyncSender<Vec<u8>>>>>;

/// One active stdio JSON-RPC LSP session bound to a single open document.
/// Dropping `LspClient` performs graceful `shutdown`/`exit` and kills its subprocess tree.
pub struct LspClient {
    doc_uri: String,
    next_id: AtomicU64,
    outbound: OutboundSlot,
    pending: Arc<Mutex<PendingState>>,
    closed: AtomicBool,
    timeouts: LspTimeouts,
    process: Mutex<Option<LspProcess>>,
    writer_thread: Mutex<Option<JoinHandle<()>>>,
    reader_thread: Mutex<Option<JoinHandle<()>>>,
}

impl LspClient {
    /// Spawns a validated LSP server executable and runs `initialize` -> `initialized` -> `didOpen`.
    pub fn spawn(
        exe: &Path,
        args: &[String],
        cwd: &Path,
        init: LspDocumentInit,
        timeouts: LspTimeouts,
    ) -> Result<Self, LspError> {
        let (process, stdin, stdout) = LspProcess::spawn(exe, args, cwd)?;
        Self::from_io(stdin, stdout, Some(process), init, timeouts)
    }

    /// Connects an LSP client over arbitrary `Write` + `Read` streams (real subprocess pipes or
    /// in-process pipes in tests) and runs `initialize` -> `initialized` -> `didOpen`.
    pub fn from_io<W, R>(
        writer: W,
        reader: R,
        process: Option<LspProcess>,
        init: LspDocumentInit,
        timeouts: LspTimeouts,
    ) -> Result<Self, LspError>
    where
        W: Write + Send + 'static,
        R: Read + Send + 'static,
    {
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(OUTBOUND_CAPACITY);
        let outbound: OutboundSlot = Arc::new(Mutex::new(Some(tx)));
        let pending = Arc::new(Mutex::new(PendingState::default()));

        let writer_thread = spawn_writer(writer, rx, Arc::clone(&pending))?;
        let reader_thread = spawn_reader(
            reader,
            init.doc_uri.clone(),
            init.on_diagnostics,
            Arc::clone(&pending),
            Arc::clone(&outbound),
        )?;

        let client = Self {
            doc_uri: init.doc_uri.clone(),
            next_id: AtomicU64::new(1),
            outbound,
            pending,
            closed: AtomicBool::new(false),
            timeouts,
            process: Mutex::new(process),
            writer_thread: Mutex::new(Some(writer_thread)),
            reader_thread: Mutex::new(Some(reader_thread)),
        };

        client.handshake(&init.root_uri, &init.language_id, &init.text)?;
        Ok(client)
    }

    /// Sends `textDocument/didChange` with the full document text for `version`.
    pub fn notify_change(&self, version: i32, text: &str) -> Result<(), LspError> {
        let msg = protocol::did_change_notification(&self.doc_uri, version, text);
        self.send_json(&msg)
    }

    /// Requests `textDocument/hover` at `position` with a bounded timeout.
    pub fn hover(&self, position: LspPosition) -> Result<Option<LspHover>, LspError> {
        let id = self.alloc_id();
        let req = protocol::hover_request(id, &self.doc_uri, position);
        let result = self.request(id, "textDocument/hover", &req, self.timeouts.request)?;
        Ok(protocol::parse_hover_result(&result))
    }

    /// Requests `textDocument/definition` at `position` with a bounded timeout.
    pub fn definition(&self, position: LspPosition) -> Result<Vec<LspLocation>, LspError> {
        let id = self.alloc_id();
        let req = protocol::definition_request(id, &self.doc_uri, position);
        let result = self.request(id, "textDocument/definition", &req, self.timeouts.request)?;
        Ok(protocol::parse_definition_result(&result))
    }

    /// Returns the spawned server PID when backed by a child process (tests only).
    #[cfg(test)]
    #[must_use]
    pub fn child_pid(&self) -> Option<u32> {
        self.process
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(LspProcess::id)
    }

    /// Performs idempotent graceful shutdown (`didClose`, `shutdown`, `exit`), closes stdin,
    /// kills any stubborn server process tree, and joins worker threads cleanly.
    pub fn shutdown(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.send_json(&protocol::did_close_notification(&self.doc_uri));
        let shutdown_id = self.alloc_id();
        let _ = self.request(
            shutdown_id,
            "shutdown",
            &protocol::shutdown_request(shutdown_id),
            self.timeouts.shutdown,
        );
        let _ = self.send_json(&protocol::exit_notification());

        // Drop the outbound sender first so the writer thread closes server stdin.
        let _ = self
            .outbound
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();

        let had_process = {
            let mut proc_guard = self.process.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(mut process) = proc_guard.take() {
                process.terminate(self.timeouts.exit_grace);
                true
            } else {
                false
            }
        };

        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .fail_all();

        if let Some(handle) = self
            .writer_thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = handle.join();
        }
        if had_process
            && let Some(handle) = self
                .reader_thread
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
        {
            let _ = handle.join();
        }
    }

    fn handshake(&self, root_uri: &str, language_id: &str, text: &str) -> Result<(), LspError> {
        let init_id = self.alloc_id();
        let init_req = protocol::initialize_request(init_id, root_uri);
        self.request(init_id, "initialize", &init_req, self.timeouts.initialize)?;
        self.send_json(&protocol::initialized_notification())?;
        self.send_json(&protocol::did_open_notification(
            &self.doc_uri,
            language_id,
            1,
            text,
        ))
    }

    fn alloc_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn send_json(&self, value: &Value) -> Result<(), LspError> {
        let payload = serde_json::to_vec(value).map_err(FrameError::from)?;
        enqueue_frame(&self.outbound, payload)
    }

    fn request(
        &self,
        id: u64,
        method: &'static str,
        value: &Value,
        timeout: Duration,
    ) -> Result<Value, LspError> {
        let (tx, rx) = mpsc::sync_channel::<Result<Value, LspError>>(1);
        {
            let mut state = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            if state.closed {
                return Err(LspError::Closed);
            }
            if state.waiters.len() >= MAX_IN_FLIGHT {
                return Err(LspError::TooManyInFlight);
            }
            state.waiters.insert(id, tx);
        }
        if let Err(error) = self.send_json(value) {
            self.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .waiters
                .remove(&id);
            return Err(error);
        }
        match rx.recv_timeout(timeout) {
            Ok(reply) => reply,
            Err(RecvTimeoutError::Timeout) => {
                self.pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .waiters
                    .remove(&id);
                Err(LspError::Timeout(method))
            }
            Err(RecvTimeoutError::Disconnected) => Err(LspError::Closed),
        }
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl LspSession for LspClient {
    fn did_change(&self, version: i32, text: String) {
        if let Err(error) = self.notify_change(version, &text) {
            tracing::debug!(%error, version, "lsp didChange failed");
        }
    }

    fn hover(&self, position: LspPosition) -> Result<Option<LspHover>, String> {
        LspClient::hover(self, position).map_err(|error| error.to_string())
    }

    fn definition(&self, position: LspPosition) -> Result<Vec<LspLocation>, String> {
        LspClient::definition(self, position).map_err(|error| error.to_string())
    }
}

fn enqueue_frame(outbound: &OutboundSlot, payload: Vec<u8>) -> Result<(), LspError> {
    let guard = outbound.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(sender) = guard.as_ref() else {
        return Err(LspError::Closed);
    };
    match sender.try_send(payload) {
        Ok(()) => Ok(()),
        Err(TrySendError::Full(_)) => Err(LspError::QueueFull),
        Err(TrySendError::Disconnected(_)) => Err(LspError::Closed),
    }
}

fn spawn_writer<W: Write + Send + 'static>(
    mut writer: W,
    rx: mpsc::Receiver<Vec<u8>>,
    pending: Arc<Mutex<PendingState>>,
) -> Result<JoinHandle<()>, LspError> {
    thread::Builder::new()
        .name("navo-lsp-writer".to_owned())
        .spawn(move || {
            for payload in rx {
                if framing::write_frame(&mut writer, &payload).is_err() {
                    pending
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .fail_all();
                    break;
                }
            }
        })
        .map_err(|error| LspError::Spawn(error.to_string()))
}

fn spawn_reader<R: Read + Send + 'static>(
    reader: R,
    doc_uri: String,
    on_diagnostics: DiagnosticsSink,
    pending: Arc<Mutex<PendingState>>,
    outbound: OutboundSlot,
) -> Result<JoinHandle<()>, LspError> {
    thread::Builder::new()
        .name("navo-lsp-reader".to_owned())
        .spawn(move || {
            let mut buffered = BufReader::new(reader);
            loop {
                match framing::read_json(&mut buffered, MAX_MESSAGE_BYTES) {
                    Ok(Some(msg)) => {
                        dispatch_incoming(&msg, &doc_uri, &on_diagnostics, &pending, &outbound);
                    }
                    Ok(None) => break,
                    Err(error) => {
                        tracing::debug!(%error, "lsp reader stopped on framing error");
                        break;
                    }
                }
            }
            pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .fail_all();
        })
        .map_err(|error| LspError::Spawn(error.to_string()))
}

fn dispatch_incoming(
    message: &Value,
    doc_uri: &str,
    on_diagnostics: &DiagnosticsSink,
    pending: &Mutex<PendingState>,
    outbound: &OutboundSlot,
) {
    let method = message.get("method").and_then(Value::as_str);
    let id = message.get("id");
    match (method, id) {
        (Some(_), Some(req_id)) => {
            // Reply to server-initiated requests (e.g. client/registerCapability) with null so
            // the server never stalls waiting on us.
            if let Ok(bytes) = serde_json::to_vec(&protocol::null_response(req_id)) {
                let _ = enqueue_frame(outbound, bytes);
            }
        }
        (Some("textDocument/publishDiagnostics"), None) => {
            if let Some(params) = message.get("params")
                && let Some(diagnostics) = protocol::parse_publish_diagnostics(params, doc_uri)
            {
                on_diagnostics(diagnostics);
            }
        }
        (Some(_), None) => {}
        (None, Some(resp_id)) => resolve_response(resp_id, message, pending),
        (None, None) => {}
    }
}

fn resolve_response(resp_id: &Value, message: &Value, pending: &Mutex<PendingState>) {
    let Some(id) = resp_id.as_u64() else {
        return;
    };
    let waiter = pending
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .waiters
        .remove(&id);
    let Some(waiter) = waiter else {
        return;
    };
    let outcome = if let Some(error) = message.get("error") {
        let code = error.get("code").and_then(Value::as_i64).unwrap_or(-32603);
        let text = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown LSP error")
            .to_owned();
        Err(LspError::Server {
            code,
            message: text,
        })
    } else {
        Ok(message.get("result").cloned().unwrap_or(Value::Null))
    };
    let _ = waiter.try_send(outcome);
}
