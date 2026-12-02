//! GPUI model entity wrapping one live [`navo_term::Session`] and its [`navo_term::grid::Grid`].
//!
//! Output from the PTY thread sets the grid's dirty flag and sends on a 1-slot bounded wake
//! channel; a foreground task snapshots once per wake and notifies GPUI views (D161.3, R3).

mod blocks;
mod shells;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::{App, AppContext as _, Context, Entity, SharedString, Task};
use navo_term::grid::{Grid, Modes, SelectionMode, Side, Snapshot, Viewport};
use navo_term::{
    Backend, PromptState, Session, ShellKind, ShellSpec, Sink, Size, SyncWait, TermError,
    quote_insert_paths,
};

use super::palette::theme_rgb;
use crate::primitives::TabStatus;
use crate::tokens;

pub use shells::{
    MissingShellInfo, SessionSpawner, ShellChoice, SpawnOptions, default_shell_index, real_spawner,
    resolve_configured_shell, spawn_default_session, spawn_specific_session,
};

/// Monotonic session id counter for stable tab/session identity within a process.
static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

/// Lifecycle state of one [`TerminalSession`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionState {
    Running,
    Exited(Option<u32>),
    MissingShell(MissingShellInfo),
}

/// One terminal session owned by the main window (D161.3).
pub struct TerminalSession {
    id: u64,
    label: SharedString,
    shell: Option<ShellSpec>,
    cwd: PathBuf,
    missing: Option<MissingShellInfo>,
    size: Size,
    viewport: Viewport,
    grid: Arc<Grid>,
    session: Option<Session>,
    snapshot: Arc<Snapshot>,
    snapshot_rendered: AtomicBool,
    seen_bell_count: u64,
    bell_marked: bool,
    last_drag_anchor: Option<(usize, usize, Side)>,
    wake_task: Option<Task<()>>,
}

struct SessionInit {
    label: SharedString,
    shell: Option<ShellSpec>,
    cwd: PathBuf,
    missing: Option<MissingShellInfo>,
    size: Size,
    grid: Arc<Grid>,
    session: Option<Session>,
}

impl SessionInit {
    fn running(
        shell: ShellSpec,
        cwd: PathBuf,
        size: Size,
        grid: Arc<Grid>,
        session: Session,
    ) -> Self {
        Self {
            label: shell.label.clone().into(),
            shell: Some(shell),
            cwd,
            missing: None,
            size,
            grid,
            session: Some(session),
        }
    }
}

impl TerminalSession {
    /// Spawns a real shell session in `cwd`, creating its GPUI entity only if spawning succeeds.
    pub fn spawn_entity(
        shell: &ShellSpec,
        cwd: &Path,
        size: Size,
        scrollback: usize,
        cx: &mut App,
    ) -> Result<Entity<Self>, TermError> {
        let spawner = real_spawner();
        let (grid, rx) = build_grid(size, scrollback);
        let session = spawner(shell, cwd, size, grid.clone())?;
        let init = SessionInit::running(shell.clone(), cwd.to_path_buf(), size, grid, session);
        Ok(cx.new(|cx| Self::finish(init, rx, cx)))
    }

    /// Spawns a real shell session in `cwd`, waking GPUI on the foreground executor when dirty.
    pub fn spawn(
        shell: &ShellSpec,
        cwd: &Path,
        size: Size,
        scrollback: usize,
        cx: &mut Context<Self>,
    ) -> Result<Self, TermError> {
        Self::spawn_with(shell, cwd, size, scrollback, &real_spawner(), cx)
    }

    /// Spawns a shell session using `spawner` in `cwd`.
    pub fn spawn_with(
        shell: &ShellSpec,
        cwd: &Path,
        size: Size,
        scrollback: usize,
        spawner: &SessionSpawner,
        cx: &mut Context<Self>,
    ) -> Result<Self, TermError> {
        let (grid, rx) = build_grid(size, scrollback);
        let session = spawner(shell, cwd, size, grid.clone())?;
        let init = SessionInit::running(shell.clone(), cwd.to_path_buf(), size, grid, session);
        Ok(Self::finish(init, rx, cx))
    }

    /// Creates a placeholder session in the missing-shell empty state without starting a PTY.
    pub fn missing_shell(
        missing: impl Into<SharedString>,
        fallback: Option<ShellSpec>,
        cwd: PathBuf,
        size: Size,
        scrollback: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        let missing: SharedString = missing.into();
        let label = if missing.is_empty() {
            SharedString::from(navo_l10n::tr("terminal-status-missing"))
        } else {
            missing.clone()
        };
        let (grid, rx) = build_grid(size, scrollback);
        let info = MissingShellInfo { missing, fallback };
        let init = SessionInit {
            label,
            shell: None,
            cwd,
            missing: Some(info),
            size,
            grid,
            session: None,
        };
        Self::finish(init, rx, cx)
    }

    /// Creates a session backed by a caller-supplied backend (for deterministic headless tests).
    pub fn with_backend(
        label: impl Into<SharedString>,
        size: Size,
        scrollback: usize,
        make_backend: impl FnOnce(Arc<dyn Sink>) -> Box<dyn Backend>,
        cx: &mut Context<Self>,
    ) -> Self {
        let label: SharedString = label.into();
        let spec = ShellSpec {
            kind: ShellKind::Other,
            program: PathBuf::from(label.as_ref()),
            args: Vec::new(),
            label: label.to_string(),
        };
        let (grid, rx) = build_grid(size, scrollback);
        let session = Session::with_backend(make_backend(grid.clone()));
        let init = SessionInit::running(spec, PathBuf::new(), size, grid, session);
        Self::finish(init, rx, cx)
    }

    /// Creates a session backed by a [`navo_term::FakeBackend`] for deterministic headless tests.
    #[cfg(test)]
    pub fn with_fake(size: Size, cx: &mut Context<Self>) -> (Self, navo_term::FakeHandle) {
        let mut handle_out = None;
        let session = Self::with_backend(
            "Fake",
            size,
            navo_term::grid::DEFAULT_SCROLLBACK,
            |sink| {
                let (backend, handle) = navo_term::FakeBackend::new(sink);
                handle_out = Some(handle);
                Box::new(backend)
            },
            cx,
        );
        let handle = handle_out.expect("make_backend runs synchronously");
        (session, handle)
    }

    fn finish(init: SessionInit, mut rx: mpsc::Receiver<()>, cx: &mut Context<Self>) -> Self {
        init.grid
            .set_theme_rgb(theme_rgb(&tokens::current(cx).terminal));
        let viewport = Viewport::default();
        let snapshot = Arc::new(init.grid.snapshot(viewport));
        let seen_bell_count = init.grid.bell_count();
        let wake_task =
            cx.spawn(
                async move |this, cx| {
                    while rx.next().await.is_some() && this.update(cx, Self::on_wake).is_ok() {}
                },
            );
        Self {
            id: NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed),
            label: init.label,
            shell: init.shell,
            cwd: init.cwd,
            missing: init.missing,
            size: init.size,
            viewport,
            grid: init.grid,
            session: init.session,
            snapshot,
            snapshot_rendered: AtomicBool::new(false),
            seen_bell_count,
            bell_marked: false,
            last_drag_anchor: None,
            wake_task: Some(wake_task),
        }
    }

    fn refresh_snapshot(&mut self) {
        let mut next = self.grid.snapshot(self.viewport);
        if !self.snapshot_rendered.swap(false, Ordering::AcqRel)
            && !self.snapshot.damaged.is_empty()
        {
            next.damaged.extend_from_slice(&self.snapshot.damaged);
            next.damaged.sort_unstable();
            next.damaged.dedup();
        }
        self.snapshot = Arc::new(next);
    }

    fn on_wake(&mut self, cx: &mut Context<Self>) {
        let cwd_changed = self
            .session
            .as_ref()
            .and_then(Session::synced_cwd)
            .is_some_and(|cwd| {
                let changed = self.cwd != cwd;
                if changed {
                    self.cwd = cwd;
                }
                changed
            });
        let dirty = self.grid.is_dirty();
        if dirty {
            self.refresh_snapshot();
        }
        if dirty || cwd_changed {
            cx.notify();
        }
    }

    /// Stable process-local identifier for this session.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Latest grid snapshot without marking it rendered (for inspection and tests).
    pub fn snapshot(&self) -> Arc<Snapshot> {
        Arc::clone(&self.snapshot)
    }

    /// Latest grid snapshot for painting, marking accumulated row damage as delivered to the view.
    pub fn take_render_snapshot(&self) -> Arc<Snapshot> {
        self.snapshot_rendered.store(true, Ordering::Release);
        Arc::clone(&self.snapshot)
    }

    /// Active terminal input modes (application cursor, bracketed paste).
    pub fn modes(&self) -> Modes {
        self.grid.modes()
    }

    /// Process exit status once the shell ends (`Some(None)` if status was unavailable).
    pub fn exit_code(&self) -> Option<Option<u32>> {
        self.grid.exit()
    }

    /// Current session lifecycle state.
    pub fn state(&self) -> SessionState {
        if let Some(info) = &self.missing {
            return SessionState::MissingShell(info.clone());
        }
        if let Some(code) = self.grid.exit() {
            return SessionState::Exited(code);
        }
        SessionState::Running
    }

    /// Optional 14 px tab status indicator for this session.
    pub fn tab_status(&self) -> Option<TabStatus> {
        match self.state() {
            SessionState::MissingShell(_) => Some(TabStatus::Warning),
            SessionState::Exited(_) => Some(TabStatus::Exited),
            SessionState::Running => {
                if self.bell_marked {
                    return Some(TabStatus::Bell);
                }
                let session = self.session.as_ref()?;
                if matches!(session.prompt(), PromptState::Running { .. }) {
                    Some(TabStatus::Dot)
                } else if session.last_exit_code().is_some_and(|code| code != 0) {
                    Some(TabStatus::Failed)
                } else {
                    None
                }
            }
        }
    }

    /// Consumes any new BEL events received since the previous check.
    pub fn take_bell_rang(&mut self) -> bool {
        let count = self.grid.bell_count();
        if count > self.seen_bell_count {
            self.seen_bell_count = count;
            true
        } else {
            false
        }
    }

    /// Marks or clears the unread bell dot on this session's tab (never flashes).
    pub fn set_bell_marked(&mut self, marked: bool, cx: &mut Context<Self>) {
        if self.bell_marked != marked {
            self.bell_marked = marked;
            cx.notify();
        }
    }

    /// Current terminal size in cells.
    pub fn size(&self) -> Size {
        self.size
    }

    /// Human-readable shell label.
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// Working folder this session started in.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// Shell specification currently running (or last run) in this session.
    pub fn shell(&self) -> Option<&ShellSpec> {
        self.shell.as_ref()
    }

    /// Compact tab title combining shell label and working folder leaf name.
    pub fn tab_label(&self) -> SharedString {
        let synced = self.session.as_ref().and_then(Session::synced_cwd);
        let folder = folder_leaf(synced.as_deref().unwrap_or(&self.cwd));
        match folder {
            Some(leaf) if !leaf.is_empty() => format!("{} · {leaf}", self.label).into(),
            _ => self.label.clone(),
        }
    }

    /// Starts a pointer selection on visible cell `(row, col)` and `side`.
    pub fn start_selection(
        &mut self,
        (row, col, side): (usize, usize, Side),
        mode: SelectionMode,
        cx: &mut Context<Self>,
    ) {
        self.last_drag_anchor = Some((row, col, side));
        self.grid.start_selection(row, col, side, mode);
        self.refresh_snapshot();
        cx.notify();
    }

    /// Extends the active pointer selection to visible cell `(row, col)` and `side`.
    /// Returns `false` (skipping redundant grid/snapshot work) when the anchor did not change.
    pub fn update_selection(
        &mut self,
        (row, col, side): (usize, usize, Side),
        cx: &mut Context<Self>,
    ) -> bool {
        let anchor = (row, col, side);
        if self.last_drag_anchor == Some(anchor) {
            return false;
        }
        self.last_drag_anchor = Some(anchor);
        self.grid.update_selection(row, col, side);
        self.refresh_snapshot();
        cx.notify();
        true
    }

    /// Finishes an active pointer drag so the next drag starts with a fresh anchor cache.
    pub fn end_selection(&mut self) {
        self.last_drag_anchor = None;
    }

    /// Clears any active selection and repaints affected rows.
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) -> bool {
        self.last_drag_anchor = None;
        let had = self.grid.clear_selection();
        if had {
            self.refresh_snapshot();
            cx.notify();
        }
        had
    }

    /// Selects all non-empty scrollback and screen content.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.last_drag_anchor = None;
        self.grid.select_all();
        self.refresh_snapshot();
        cx.notify();
    }

    /// Returns the currently selected text, or `None` if nothing is selected.
    pub fn selected_text(&self) -> Option<String> {
        self.grid.selected_text()
    }

    /// Returns whether a non-empty text selection is active without allocating text.
    pub fn has_selection(&self) -> bool {
        self.grid.has_selection()
    }

    /// Clears the visible screen, scrollback history, OSC 133 marks, and any selection.
    pub fn clear_screen(&mut self, cx: &mut Context<Self>) {
        self.last_drag_anchor = None;
        self.viewport.offset = 0;
        self.grid.clear();
        if let Some(session) = &self.session {
            session.clear_marks();
        }
        self.refresh_snapshot();
        cx.notify();
    }

    /// Restarts an exited session in its original folder, keeping scrollback and inserting a muted
    /// separator row.
    pub fn restart(
        &mut self,
        spawner: &SessionSpawner,
        cx: &mut Context<Self>,
    ) -> Result<(), TermError> {
        let Some(shell) = self.shell.clone() else {
            return Err(TermError::ShellMissing(self.label.to_string()));
        };
        self.session.take();
        self.grid.clear_exit();
        let separator = navo_l10n::tr("terminal-restart-separator");
        let banner = format!("\r\n\x1b[2m{separator}\x1b[0m\r\n");
        self.grid.output(banner.as_bytes());
        let next = spawner(&shell, &self.cwd, self.size, self.grid.clone())?;
        self.session = Some(next);
        self.missing = None;
        self.bell_marked = false;
        self.refresh_snapshot();
        cx.notify();
        Ok(())
    }

    /// Starts `fallback` inside a missing-shell session without mutating any saved setting.
    pub fn launch_fallback(
        &mut self,
        fallback: ShellSpec,
        spawner: &SessionSpawner,
        cx: &mut Context<Self>,
    ) -> Result<(), TermError> {
        self.session.take();
        self.grid.clear_exit();
        let next = spawner(&fallback, &self.cwd, self.size, self.grid.clone())?;
        self.label = fallback.label.clone().into();
        self.shell = Some(fallback);
        self.missing = None;
        self.session = Some(next);
        self.refresh_snapshot();
        cx.notify();
        Ok(())
    }

    /// Sends raw input bytes to the terminal backend.
    pub fn send_bytes(&mut self, bytes: &[u8]) -> Result<(), TermError> {
        if bytes.is_empty() {
            return Ok(());
        }
        let session = self.session.as_mut().ok_or(TermError::Exited)?;
        session.write(bytes)
    }

    /// Shell kind backing this session (for quoting sync commands and inserted paths).
    pub fn shell_kind(&self) -> ShellKind {
        self.session
            .as_ref()
            .map(Session::shell_kind)
            .or_else(|| self.shell.as_ref().map(|spec| spec.kind))
            .unwrap_or(ShellKind::Other)
    }

    /// Why syncing this session to `folder` must wait right now, or `None` if ready.
    pub fn sync_reason(&self, folder: &Path) -> Option<SyncWait> {
        if !matches!(self.state(), SessionState::Running) {
            return None;
        }
        self.session.as_ref()?.sync_reason(folder)
    }

    /// Whether the shell is at a clean trusted prompt and already known to be in `folder`.
    pub fn is_synced_to(&self, folder: &Path) -> bool {
        matches!(self.state(), SessionState::Running)
            && self
                .session
                .as_ref()
                .is_some_and(|session| session.is_synced_to(folder))
    }

    /// Requests a manual folder sync to `folder` through `navo-term`'s serialized writer.
    pub fn sync_to(
        &mut self,
        folder: &Path,
        cx: &mut Context<Self>,
    ) -> Result<Option<SyncWait>, TermError> {
        let session = self.session.as_ref().ok_or(TermError::Exited)?;
        let result = session.sync_cwd(folder);
        cx.notify();
        result
    }

    /// Quotes `paths` for this session's shell and writes them to the PTY without sending Enter.
    pub fn insert_paths(
        &mut self,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) -> Result<bool, TermError> {
        if paths.is_empty() || !matches!(self.state(), SessionState::Running) {
            return Ok(false);
        }
        let Ok(quoted) = quote_insert_paths(self.shell_kind(), paths) else {
            return Ok(false);
        };
        if quoted.is_empty() {
            return Ok(false);
        }
        self.send_bytes(quoted.as_bytes())?;
        cx.notify();
        Ok(true)
    }

    /// Resizes the grid and backend, ignoring zero dimensions or unchanged sizes (R4).
    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<(), TermError> {
        if cols == 0 || rows == 0 {
            return Ok(());
        }
        let next = Size { cols, rows };
        if next == self.size {
            return Ok(());
        }
        self.grid.resize(next);
        self.size = next;
        if let Some(session) = self.session.as_mut() {
            session.resize(next)?;
        }
        self.refresh_snapshot();
        Ok(())
    }

    /// Updates the RGB colours reported to shells querying OSC 10/11/12.
    pub fn set_theme_rgb(&self, colors: &tokens::TerminalColors) {
        self.grid.set_theme_rgb(theme_rgb(colors));
    }

    /// Ends the session cleanly without blocking the UI thread, releasing reply channels,
    /// wake tasks, scrollback buffers, and the cached render snapshot.
    pub fn shutdown(&mut self) {
        self.session.take();
        self.wake_task.take();
        self.grid.detach();
        self.snapshot = Arc::new(Snapshot::default());
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn folder_leaf(path: &Path) -> Option<String> {
    if path.as_os_str().is_empty() {
        return None;
    }
    if let Some(name) = path.file_name() {
        let text = name.to_string_lossy();
        if !text.is_empty() {
            return Some(text.into_owned());
        }
    }
    let display = path.display().to_string();
    (!display.is_empty()).then_some(display)
}

fn build_grid(size: Size, scrollback: usize) -> (Arc<Grid>, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel::<()>(1);
    let tx = Mutex::new(tx);
    let grid = Arc::new(Grid::new(size, scrollback, move || {
        let mut sender = tx.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = sender.try_send(());
    }));
    (grid, rx)
}
