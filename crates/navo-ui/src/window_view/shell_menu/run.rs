//! Async shell-menu run state: lazy `Windows options` child, `Open with` lookup, nested fills,
//! and snapshot-bound shell calls.

use std::mem;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{Entity, FocusHandle, Pixels, Point, SharedString, Subscription};
use navo_core::shell_menu::{ItemId, MenuItem, ShellMenu, Submenu};
use navo_core::{Location, PaneId};
use navo_l10n::tr;

use super::merge;
use super::open_with::{self, OpenWithState};
use super::provider::{MenuTarget, Reply, ScreenSpot, ShellMenuProvider, ShellMenuSession};
use super::targets::{MenuCaps, MenuSnapshot};
use super::windows_child;
use crate::context_menu::ContextMenu;

const SLOW_AFTER: Duration = Duration::from_secs(2);

pub(super) enum Session {
    /// Local-only native root; no Windows shell session has been opened.
    Idle,
    Opening(Reply<Box<dyn ShellMenuSession>>),
    Ready(Box<dyn ShellMenuSession>),
    Missing(String),
}

pub(super) enum ShellCall {
    Invoke { id: ItemId, label: String },
    Classic,
}

impl ShellCall {
    fn label(&self) -> &str {
        match self {
            Self::Invoke { label, .. } => label,
            Self::Classic => "Classic menu",
        }
    }
}

#[derive(Default)]
pub(super) struct Step {
    pub submenus: Vec<(Vec<usize>, Submenu)>,
    pub errors: Vec<String>,
}

#[derive(Clone)]
pub(super) struct PendingView {
    pub anchor: Point<Pixels>,
    pub context: SharedString,
    pub restore: FocusHandle,
    pub has_classic: bool,
}

pub(super) struct MenuOpen {
    pub id: u64,
    pub show: PendingView,
    pub pane: PaneId,
    pub target: MenuTarget,
    pub snapshot: MenuSnapshot,
    pub caps: MenuCaps,
    pub extended: bool,
    pub auto_open_windows: bool,
    pub spot: ScreenSpot,
    pub root_items: Vec<MenuItem>,
    pub session: Session,
    pub open_with: Option<OpenWithState>,
    pub provider: Option<Rc<dyn ShellMenuProvider>>,
    pub opened: Instant,
}

struct Fill {
    path: Vec<usize>,
    reply: Reply<Submenu>,
    is_prefill: bool,
}

struct Call {
    label: String,
    reply: Reply<()>,
}

pub(in crate::window_view) struct MenuRun {
    pub(super) id: u64,
    pub(super) pane: PaneId,
    pub(in crate::window_view) target: MenuTarget,
    pub(super) snapshot: MenuSnapshot,
    pub(super) caps: MenuCaps,
    pub(super) view: Option<(Entity<ContextMenu>, Subscription)>,
    pub(super) show: Option<PendingView>,
    pub(super) auto_open_windows: bool,
    pub(in crate::window_view) polling: bool,
    extended: bool,
    spot: ScreenSpot,
    root_items: Vec<MenuItem>,
    session: Session,
    open_with: Option<OpenWithState>,
    provider: Option<Rc<dyn ShellMenuProvider>>,
    opened_at: Instant,
    is_slow: bool,
    fills: Vec<Fill>,
    to_prefill: Vec<Vec<usize>>,
    calls: Vec<Call>,
    waiting: Vec<ShellCall>,
}

impl MenuRun {
    pub(super) fn new(mut open: MenuOpen) -> Self {
        if matches!(open.session, Session::Opening(_)) {
            windows_child::sync_submenu(&mut open.root_items, &windows_child::loading_submenu());
        }
        Self {
            id: open.id,
            pane: open.pane,
            target: open.target,
            snapshot: open.snapshot,
            caps: open.caps,
            view: None,
            opened_at: open.opened,
            show: Some(open.show),
            auto_open_windows: open.auto_open_windows,
            polling: false,
            extended: open.extended,
            spot: open.spot,
            root_items: open.root_items,
            session: open.session,
            open_with: open.open_with,
            provider: open.provider,
            is_slow: false,
            fills: Vec::new(),
            to_prefill: Vec::new(),
            calls: Vec::new(),
            waiting: Vec::new(),
        }
    }

    pub(in crate::window_view) fn is_pending(&self) -> bool {
        self.show.is_some()
            || matches!(self.session, Session::Opening(_))
            || self
                .open_with
                .as_ref()
                .is_some_and(OpenWithState::is_loading)
            || !self.fills.is_empty()
            || !self.to_prefill.is_empty()
            || !self.calls.is_empty()
    }

    pub(super) fn is_done(&self) -> bool {
        self.view.is_none()
            && self.show.is_none()
            && self.calls.is_empty()
            && self.waiting.is_empty()
    }

    pub(super) fn first_menu(&self) -> ShellMenu {
        ShellMenu {
            items: self.root_items.clone(),
        }
    }

    pub(super) fn windows_path(&self) -> Option<Vec<usize>> {
        windows_child::path_in(&self.root_items)
    }

    pub(super) fn start(&mut self, call: ShellCall) -> Option<String> {
        let reply = match &self.session {
            Session::Idle | Session::Missing(_) if matches!(call, ShellCall::Classic) => {
                return self.classic_for();
            }
            Session::Idle => {
                let Some(provider) = self.provider.clone() else {
                    return Some(format!("{}: {}", call.label(), super::NO_SHELL));
                };
                super::tester::set_active_menu(Some(self.id));
                self.session = Session::Opening(provider.open(&self.target, self.extended));
                self.waiting.push(call);
                return None;
            }
            Session::Opening(_) if self.is_slow && matches!(call, ShellCall::Classic) => {
                let error = self.classic_for();
                self.session = Session::Missing(super::NO_SHELL.to_owned());
                return error;
            }
            Session::Opening(_) => {
                self.waiting.push(call);
                return None;
            }
            Session::Missing(message) => return Some(format!("{}: {message}", call.label())),
            Session::Ready(session) => match &call {
                ShellCall::Invoke { id, .. } => session.invoke(id, self.spot),
                ShellCall::Classic => session.classic(self.spot),
            },
        };
        self.calls.push(Call {
            label: call.label().to_owned(),
            reply,
        });
        None
    }

    /// Dispatches the OS Properties sheet directly without opening a COM shell-menu session.
    pub(super) fn start_properties(&mut self, target: &Location) -> Option<String> {
        let label = tr("shell-menu-properties");
        let Some(provider) = &self.provider else {
            return Some(format!("{label}: {}", super::NO_SHELL));
        };
        super::tester::set_active_menu(Some(self.id));
        let reply = provider.open_properties(target, self.spot.window);
        self.calls.push(Call { label, reply });
        None
    }

    fn classic_for(&mut self) -> Option<String> {
        let label = ShellCall::Classic.label().to_owned();
        let Some(provider) = &self.provider else {
            return Some(format!("{label}: {}", super::NO_SHELL));
        };
        super::tester::set_active_menu(Some(self.id));
        let reply = provider.classic_for(&self.target, self.extended, self.spot);
        self.calls.push(Call { label, reply });
        None
    }

    /// Starts loading `Windows options` when the user opens that lazy child submenu.
    pub(super) fn open_windows_options(&mut self, path: &[usize], now: Instant) -> Option<Submenu> {
        if self.windows_path().as_deref() != Some(path) {
            return None;
        }
        if !matches!(self.session, Session::Idle | Session::Missing(_)) {
            return None;
        }
        self.begin_windows_open(now)
    }

    /// Restarts loading `Windows options` strictly inside its child submenu when slow or failed.
    pub(super) fn retry_windows_options(&mut self, now: Instant) -> Option<(Vec<usize>, Submenu)> {
        let can_retry = matches!(self.session, Session::Missing(_))
            || (self.is_slow && matches!(self.session, Session::Opening(_)));
        if !can_retry {
            return None;
        }
        let path = self.windows_path()?;
        let submenu = self.begin_windows_open(now)?;
        Some((path, submenu))
    }

    fn begin_windows_open(&mut self, now: Instant) -> Option<Submenu> {
        let provider = self.provider.clone()?;
        super::tester::child_request(self.id, "windows_options");
        self.session = Session::Opening(provider.open(&self.target, self.extended));
        self.opened_at = now;
        self.is_slow = false;
        self.fills.clear();
        self.to_prefill.clear();
        let loading = windows_child::loading_submenu();
        windows_child::sync_submenu(&mut self.root_items, &loading);
        Some(loading)
    }

    /// A nested shell submenu the user opened: asked now, or promoted ahead of prefills.
    pub(super) fn fill(&mut self, path: &[usize]) {
        let Session::Ready(session) = &self.session else {
            return;
        };
        let Some(shell_path) = windows_child::shell_path(&self.root_items, path) else {
            return;
        };
        match self.fills.iter_mut().find(|fill| fill.path == path) {
            Some(fill) if fill.is_prefill => {
                fill.reply = session.fill(&shell_path);
                fill.is_prefill = false;
            }
            Some(_) => {}
            None => self.fills.push(Fill {
                path: path.to_vec(),
                reply: session.fill(&shell_path),
                is_prefill: false,
            }),
        }
    }

    /// Runs once the menu shows and the Windows session is ready: prefills nested lazy submenus
    /// only while shell worker health permits read-ahead.
    pub(super) fn start_prefills(&mut self) {
        let Session::Ready(session) = &self.session else {
            return;
        };
        if self
            .provider
            .as_ref()
            .is_some_and(|provider| !provider.health().can_read_ahead)
        {
            self.to_prefill.clear();
            return;
        }
        for path in mem::take(&mut self.to_prefill) {
            let is_asked = self.fills.iter().any(|fill| fill.path == path);
            if let (false, Some(shell_path)) =
                (is_asked, windows_child::shell_path(&self.root_items, &path))
            {
                self.fills.push(Fill {
                    reply: session.prefill(&shell_path),
                    path,
                    is_prefill: true,
                });
            }
        }
    }

    /// Starts an off-thread `Open with` lookup if `path` names that submenu; returns the inline
    /// loading submenu so frame 1 paints without delay.
    pub(super) fn open_with_submenu(&mut self, path: &[usize]) -> Option<Submenu> {
        if open_with::path_in(&self.root_items).as_deref() != Some(path) {
            return None;
        }
        let open_with = self.open_with.as_mut()?;
        let provider = self.provider.as_deref()?.open_with()?;
        if !open_with.start_lookup(provider) {
            return None;
        }
        super::tester::child_request(self.id, "open_with");
        let loading = open_with::loading_submenu();
        open_with::sync_submenu(&mut self.root_items, &loading);
        Some(loading)
    }

    pub(super) fn start_open_with_launch(
        &mut self,
        app_id: &str,
        label: &str,
        targets: &[PathBuf],
    ) -> Option<String> {
        let Some(open_with) = self
            .provider
            .as_deref()
            .and_then(ShellMenuProvider::open_with)
        else {
            return Some(format!("{label}: {}", super::NO_SHELL));
        };
        let reply = open_with.launch_open_with(app_id, targets);
        self.calls.push(Call {
            label: label.to_owned(),
            reply,
        });
        None
    }

    pub(super) fn poll(&mut self, now: Instant) -> Step {
        let mut step = Step::default();
        self.poll_session(&mut step);
        if !self.is_slow
            && matches!(self.session, Session::Opening(_))
            && now >= self.opened_at + SLOW_AFTER
        {
            self.is_slow = true;
            self.set_windows_submenu(&mut step, windows_child::slow_submenu());
        }
        self.poll_open_with(&mut step);
        self.poll_fills(&mut step);
        self.poll_calls(&mut step);
        if self.view.is_some() {
            self.start_prefills();
        }
        step
    }

    fn set_windows_submenu(&mut self, step: &mut Step, submenu: Submenu) {
        windows_child::sync_submenu(&mut self.root_items, &submenu);
        if let Some(path) = self.windows_path() {
            step.submenus.push((path, submenu));
        }
    }

    fn poll_open_with(&mut self, step: &mut Step) {
        let Some(submenu) = self.open_with.as_mut().and_then(OpenWithState::poll) else {
            return;
        };
        let count = match &submenu {
            Submenu::Filled(items) => items.len(),
            _ => 0,
        };
        super::tester::child_complete(self.id, "open_with", count, true);
        open_with::sync_submenu(&mut self.root_items, &submenu);
        if let Some(path) = open_with::path_in(&self.root_items) {
            step.submenus.push((path, submenu));
        }
    }

    fn poll_session(&mut self, step: &mut Step) {
        let Session::Opening(reply) = &self.session else {
            return;
        };
        let Some(answer) = reply() else {
            return;
        };
        match answer {
            Ok(session) if session.menu().has_named_item() => {
                let items = session.menu().items.clone();
                super::tester::child_complete(self.id, "windows_options", items.len(), true);
                if (self.view.is_some() || self.show.is_some())
                    && let Some(path) = self.windows_path()
                {
                    self.to_prefill = merge::lazy_paths(&items, &path);
                }
                self.set_windows_submenu(step, Submenu::Filled(items));
                self.session = Session::Ready(session);
            }
            Ok(session) => {
                super::tester::child_complete(self.id, "windows_options", 0, true);
                self.set_windows_submenu(step, windows_child::empty_submenu());
                self.session = Session::Ready(session);
            }
            Err(message) => {
                super::tester::child_complete(self.id, "windows_options", 0, false);
                self.session = Session::Missing(message);
                self.set_windows_submenu(step, windows_child::failed_submenu());
            }
        }
        for call in mem::take(&mut self.waiting) {
            step.errors.extend(self.start(call));
        }
    }

    fn poll_fills(&mut self, step: &mut Step) {
        for fill in mem::take(&mut self.fills) {
            match (fill.reply)() {
                None | Some(Ok(Submenu::Loading)) => self.fills.push(fill),
                Some(Ok(Submenu::Filled(items))) => {
                    self.to_prefill
                        .extend(merge::lazy_paths(&items, &fill.path));
                    step.submenus.push((fill.path, Submenu::Filled(items)));
                }
                Some(Ok(other)) => step.submenus.push((fill.path, other)),
                Some(Err(_)) => step.submenus.push((fill.path, Submenu::Failed)),
            }
        }
    }

    fn poll_calls(&mut self, step: &mut Step) {
        self.calls.retain(|call| match (call.reply)() {
            None => true,
            Some(Ok(())) => false,
            Some(Err(message)) => {
                step.errors.push(format!("{}: {message}", call.label));
                false
            }
        });
    }
}
