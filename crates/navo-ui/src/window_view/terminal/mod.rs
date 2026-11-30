//! External terminal launcher and built-in terminal host owned by [`NavoWindow`].

mod layout;
mod popout;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::WindowHandle;
use navo_core::{Location, PaneId};
#[cfg(not(test))]
use navo_term::shells::{Probe, detect};
use navo_term::{ShellSpec, Size};

use super::NavoWindow;
use crate::prelude::*;
use crate::primitives::SplitterState;
use crate::settings::Values;
use crate::terminal::{
    DEFAULT_DRAWER_HEIGHT_PCT, DEFAULT_SIDE_WIDTH, SessionSpawner, SpawnOptions,
    TerminalAppearance, TerminalDrawer, TerminalDrawerConfig, TerminalPlacement, TerminalPrefs,
    TerminalSession, spawn_default_session,
};
use layout::{drawer_pct_to_ratio, side_px_to_ratio, user_home_dir};
use popout::PopoutHandle;

type Open = Arc<dyn Fn(&Location) -> Result<(), String> + Send + Sync>;

#[cfg(test)]
type TestSpawner = Rc<dyn Fn(Size, &mut Context<TerminalSession>) -> TerminalSession>;

/// Initial cell grid before the first layout measurement refines it.
const INITIAL_SIZE: Size = Size { cols: 80, rows: 24 };
/// Assumed initial window width before the first frame measures the actual viewport.
const INITIAL_VIEWPORT_W: f32 = 1280.0;

fn defer_placement(main: WindowHandle<NavoWindow>, next: TerminalPlacement, cx: &mut App) {
    defer_navo_action(main, cx, move |view, window, cx| {
        view.set_terminal_placement(next, window, cx);
    });
}

fn defer_navo_action(
    main: WindowHandle<NavoWindow>,
    cx: &mut App,
    f: impl FnOnce(&mut NavoWindow, &mut Window, &mut Context<NavoWindow>) + 'static,
) {
    cx.defer(move |cx| {
        let _ = super::settings_window::update_navo(&main, cx, f);
    });
}

/// Host hooks for launching the configured external terminal in a folder.
pub struct TerminalHooks {
    pub open: Open,
}

impl TerminalHooks {
    /// Returns a no-op hook reporting that external terminals are not configured.
    #[must_use]
    pub fn none() -> Self {
        Self {
            open: Arc::new(|_| Err(navo_l10n::tr("terminal-not-configured"))),
        }
    }
}

/// Per-window built-in terminal state: owns the multi-session drawer view, placement state,
/// drawer/side splitters, pop-out window handle, and module-off notice state (D161.1, D161.3).
pub(super) struct TerminalHost {
    pub(super) drawer: Option<Entity<TerminalDrawer>>,
    pub(super) drawer_splitter: Entity<SplitterState>,
    pub(super) side_splitter: Entity<SplitterState>,
    pub(super) last_side_viewport_w: Option<f32>,
    pub(super) placement: TerminalPlacement,
    popout: Option<PopoutHandle>,
    pub(super) is_open: bool,
    pub(super) off_notice: bool,
    #[cfg(test)]
    spawner: Option<TestSpawner>,
    #[cfg(test)]
    session_spawner: Option<SessionSpawner>,
    #[cfg(test)]
    detected_shells: Option<Vec<ShellSpec>>,
}

impl TerminalHost {
    /// Creates an empty terminal host without spawning any session or thread (D161.1).
    pub(super) fn new(values: &Values, cx: &mut App) -> Self {
        let ratio = drawer_pct_to_ratio(values.terminal_drawer_height());
        let default_ratio = drawer_pct_to_ratio(DEFAULT_DRAWER_HEIGHT_PCT);
        let drawer_splitter = cx.new(|_| SplitterState::with_default(ratio, default_ratio));
        let side_ratio = side_px_to_ratio(values.terminal_side_width(), INITIAL_VIEWPORT_W);
        let side_default = side_px_to_ratio(DEFAULT_SIDE_WIDTH, INITIAL_VIEWPORT_W);
        let side_splitter = cx.new(|_| SplitterState::with_default(side_ratio, side_default));
        Self {
            drawer: None,
            drawer_splitter,
            side_splitter,
            last_side_viewport_w: None,
            placement: TerminalPlacement::Drawer,
            popout: None,
            is_open: false,
            off_notice: false,
            #[cfg(test)]
            spawner: None,
            #[cfg(test)]
            session_spawner: None,
            #[cfg(test)]
            detected_shells: None,
        }
    }

    pub(super) fn shutdown(&mut self, cx: &mut App) {
        if let Some(popout) = self.popout.take() {
            let _ = cx.update_window(popout.handle, |_, window, _| window.remove_window());
        }
        if let Some(drawer) = self.drawer.take() {
            drawer.update(cx, |drawer, cx| drawer.shutdown_all(cx));
        }
        self.is_open = false;
        self.placement = TerminalPlacement::Drawer;
    }

    fn sync_height(&self, pct: u16, cx: &mut App) {
        let target = drawer_pct_to_ratio(pct);
        self.drawer_splitter.update(cx, |state, cx| {
            if (state.ratio() - target).abs() > 0.005 {
                state.set_ratio(target);
                cx.notify();
            }
        });
    }
}

impl NavoWindow {
    /// Launches the user's configured external terminal in the active pane's local folder.
    pub(super) fn open_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.browser.state();
        let pane = state.focused_pane();
        let folder = state.active_tab().location().clone();
        if !folder.is_local() {
            let error = navo_l10n::tr("terminal-local-only");
            return self.report_pane_error(pane, error.into());
        }
        let open = self.terminal.open.clone();
        self.run_off_thread(
            Box::new(move || {
                let opened = open(&folder);
                Box::new(move |view, _, _| view.terminal_started(pane, opened))
            }),
            window,
            cx,
        );
    }

    fn terminal_started(&mut self, pane: PaneId, opened: Result<(), String>) {
        if let Err(error) = opened {
            self.report_pane_error(pane, error.into());
        }
    }

    /// Handles `Ctrl+\``: shows the module-off notice when disabled, brings the pop-out window
    /// to front when popped out, or cycles hidden -> show+focus -> re-focus -> hide when docked.
    pub(super) fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.values.terminal_module_on() {
            self.terminal_host.off_notice = true;
            cx.notify();
            return;
        }
        self.terminal_host.off_notice = false;
        if self.terminal_host.is_open && self.terminal_host.placement == TerminalPlacement::Window {
            if !self.activate_terminal_popout(cx) {
                self.open_terminal_popout(window, cx);
            }
            return;
        }
        if !self.terminal_host.is_open {
            self.show_and_focus_terminal(window, cx);
            return;
        }
        if self.is_terminal_focused_inner(window, cx) {
            self.hide_terminal(window, cx);
        } else {
            self.focus_terminal_drawer(window, cx);
        }
    }

    /// Handles clicking the title-bar Terminal button: activates pop-out if popped out,
    /// opens+focuses when hidden, hides when docked and open.
    pub(super) fn toggle_terminal_button(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.values.terminal_module_on() {
            self.terminal_host.off_notice = true;
            cx.notify();
            return;
        }
        if self.terminal_host.is_open && self.terminal_host.placement == TerminalPlacement::Window {
            if !self.activate_terminal_popout(cx) {
                self.open_terminal_popout(window, cx);
            }
            return;
        }
        if self.terminal_host.is_open {
            self.hide_terminal(window, cx);
        } else {
            self.show_and_focus_terminal(window, cx);
        }
    }

    /// Cycles terminal placement `Drawer -> Side -> Window -> Drawer` (`Ctrl+Shift+M`).
    pub(super) fn cycle_terminal_placement(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.values.terminal_module_on() || !self.terminal_host.is_open {
            return;
        }
        let next = self.terminal_host.placement.next();
        self.set_terminal_placement(next, window, cx);
    }

    /// Moves the live terminal sessions to `target` without restarting or cloning any backend.
    pub(super) fn set_terminal_placement(
        &mut self,
        target: TerminalPlacement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.values.terminal_module_on() {
            return;
        }
        self.ensure_terminal_drawer(window, cx);
        self.terminal_host.is_open = true;
        if self.terminal_host.placement == target
            && (target != TerminalPlacement::Window || self.terminal_host.popout.is_some())
        {
            if target == TerminalPlacement::Window {
                self.activate_terminal_popout(cx);
            } else {
                self.focus_terminal_drawer(window, cx);
            }
            return;
        }

        if target != TerminalPlacement::Window {
            self.close_terminal_popout_only(cx);
        }
        self.terminal_host.placement = target;
        if let Some(drawer) = &self.terminal_host.drawer {
            drawer.update(cx, |drawer, cx| drawer.set_placement(target, cx));
        }

        match target {
            TerminalPlacement::Drawer => {
                window.activate_window();
                self.focus_terminal_drawer(window, cx);
            }
            TerminalPlacement::Side => {
                self.sync_side_splitter_for_viewport(window, cx);
                window.activate_window();
                self.focus_terminal_drawer(window, cx);
            }
            TerminalPlacement::Window => {
                self.focus_core_pane(window, cx);
                self.open_terminal_popout(window, cx);
            }
        }
        self.cached.refresh_title(cx);
        cx.notify();
    }

    pub(super) fn show_and_focus_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_terminal_drawer(window, cx);
        self.terminal_host.is_open = true;
        if self.terminal_host.placement == TerminalPlacement::Window {
            self.open_terminal_popout(window, cx);
        } else {
            if self.terminal_host.placement == TerminalPlacement::Side {
                self.sync_side_splitter_for_viewport(window, cx);
            }
            self.focus_terminal_drawer(window, cx);
        }
        self.cached.refresh_title(cx);
        cx.notify();
    }

    fn hide_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_terminal_popout_only(cx);
        self.terminal_host.is_open = false;
        self.focus_core_pane(window, cx);
        self.cached.refresh_title(cx);
        cx.notify();
    }

    fn close_empty_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_terminal_popout_only(cx);
        self.terminal_host.drawer = None;
        self.terminal_host.is_open = false;
        self.terminal_host.placement = TerminalPlacement::Drawer;
        window.activate_window();
        self.focus_core_pane(window, cx);
        self.cached.refresh_title(cx);
        cx.notify();
    }

    /// Shuts down any pop-out window and running terminal sessions when Navo itself closes.
    pub(super) fn close_terminal_on_app_exit(&mut self, cx: &mut App) {
        self.terminal_host.shutdown(cx);
    }

    /// Returns whether any built-in terminal session currently has a live running shell process.
    pub(super) fn has_running_terminal_sessions(&self, cx: &App) -> bool {
        self.terminal_host
            .drawer
            .as_ref()
            .is_some_and(|drawer| drawer.read(cx).has_running_sessions(cx))
    }

    pub(super) fn focus_terminal_drawer(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(drawer) = &self.terminal_host.drawer {
            let handle = drawer.read(cx).focus_handle();
            window.focus(&handle, cx);
            cx.notify();
        }
    }

    fn is_terminal_focused_inner(&self, window: &Window, cx: &App) -> bool {
        self.terminal_host
            .drawer
            .as_ref()
            .is_some_and(|drawer| drawer.read(cx).is_focused(window))
    }

    fn ensure_terminal_drawer(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.terminal_host.drawer.is_some() {
            return;
        }
        let main = WindowHandle::<Self>::new(window.window_handle().window_id());
        let detected_shells = self.detected_terminal_shells();
        let configured_shell: SharedString = self.values.terminal_shell().to_owned().into();
        let spawner = self.terminal_session_spawner();
        let initial_session =
            self.spawn_initial_session(&configured_shell, &detected_shells, &spawner, cx);
        let owner_cwd = cx.weak_entity();
        let config = TerminalDrawerConfig {
            initial_session,
            detected_shells,
            configured_shell,
            scrollback: self.values.terminal_scrollback(),
            spawner,
            cwd_provider: Rc::new(move |cx| {
                owner_cwd
                    .upgrade()
                    .map(|view| view.read(cx).terminal_start_folder())
                    .unwrap_or_default()
            }),
            sync_target: self.active_sync_folder(),
            on_hide: Rc::new(move |_, cx| {
                defer_navo_action(main, cx, |view, window, cx| view.hide_terminal(window, cx));
            }),
            on_empty: Rc::new(move |_, cx| {
                defer_navo_action(main, cx, |view, window, cx| {
                    view.close_empty_terminal(window, cx);
                });
            }),
        };
        let prefs = self.terminal_prefs();
        let appearance = self.terminal_appearance();
        let opacity = self.values.terminal_opacity();
        let placement = self.terminal_host.placement;
        let drawer = cx.new(|cx| {
            let mut drawer = TerminalDrawer::with_config(config, cx);
            drawer.set_prefs(prefs, cx);
            drawer.set_appearance(appearance, cx);
            drawer.set_placement(placement, cx);
            drawer.set_popout_opacity(opacity, cx);
            drawer.set_on_placement(move |next, _, cx| defer_placement(main, next, cx));
            drawer
        });
        self.terminal_host.drawer = Some(drawer);
    }

    fn terminal_prefs(&self) -> TerminalPrefs {
        TerminalPrefs {
            copy_on_select: self.values.terminal_copy_on_select(),
            ctrl_c_copies: self.values.terminal_ctrl_c_copies(),
            bell: self.values.terminal_bell(),
            prompt_marks: self.values.terminal_prompt_marks(),
        }
    }

    fn terminal_appearance(&self) -> TerminalAppearance {
        TerminalAppearance {
            font: SharedString::from(self.values.terminal_font().to_owned()),
            font_size: self.values.terminal_font_size(),
            line_height: self.values.terminal_line_height(),
            cursor: self.values.terminal_cursor(),
            blink: self.values.terminal_blink(),
            scheme: self.values.terminal_scheme(),
            keep_readable: self.values.terminal_keep_readable(),
            padding: self.values.terminal_padding(),
        }
    }

    #[cfg(test)]
    fn detected_terminal_shells(&self) -> Vec<ShellSpec> {
        if let Some(shells) = &self.terminal_host.detected_shells {
            return shells.clone();
        }
        vec![ShellSpec {
            kind: navo_term::ShellKind::Other,
            program: PathBuf::from("fake-shell"),
            args: Vec::new(),
            label: String::from("Fake"),
        }]
    }

    #[cfg(not(test))]
    fn detected_terminal_shells(&self) -> Vec<ShellSpec> {
        detect(&Probe::system(Vec::new()))
    }

    #[cfg(test)]
    fn terminal_session_spawner(&self) -> SessionSpawner {
        if let Some(spawner) = &self.terminal_host.session_spawner {
            return Rc::clone(spawner);
        }
        Rc::new(|_, _, _, sink| {
            let (backend, _handle) = navo_term::FakeBackend::new(sink);
            Ok(navo_term::Session::with_backend(Box::new(backend)))
        })
    }

    #[cfg(not(test))]
    fn terminal_session_spawner(&self) -> SessionSpawner {
        crate::terminal::real_spawner()
    }

    fn spawn_initial_session(
        &self,
        configured: &str,
        detected: &[ShellSpec],
        spawner: &SessionSpawner,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalSession> {
        #[cfg(test)]
        if let Some(make) = self.terminal_host.spawner.clone() {
            return cx.new(|cx| make(INITIAL_SIZE, cx));
        }
        let options = SpawnOptions {
            cwd: self.terminal_start_folder(),
            size: INITIAL_SIZE,
            scrollback: self.values.terminal_scrollback(),
            spawner: Rc::clone(spawner),
        };
        spawn_default_session(configured, detected, &options, cx)
    }

    fn terminal_start_folder(&self) -> PathBuf {
        match self.values.terminal_start_in() {
            navo_store::TerminalStart::Home => {
                user_home_dir().unwrap_or_else(|| self.active_local_folder())
            }
            navo_store::TerminalStart::Pane => self.active_local_folder(),
        }
    }

    fn active_local_folder(&self) -> PathBuf {
        self.active_sync_folder()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
    }

    fn active_sync_folder(&self) -> Option<PathBuf> {
        let folder = self.browser.state().active_tab().location();
        folder
            .is_local()
            .then(|| PathBuf::from(folder.path().display().to_string()))
    }

    fn active_selected_local_paths(&self) -> Vec<PathBuf> {
        let pane = self.browser.state().focused_pane();
        self.menu_targets(pane)
            .map(|targets| {
                targets
                    .items
                    .into_iter()
                    .filter(Location::is_local)
                    .map(|loc| PathBuf::from(loc.path().display().to_string()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Returns whether `pane`'s path bar should display the `"Terminal syncs here"` chip.
    pub(super) fn shows_terminal_sync_chip(&self, pane: PaneId) -> bool {
        let state = self.browser.state();
        self.values.terminal_module_on()
            && self.terminal_host.is_open
            && state.focused_pane() == pane
            && state
                .pane(pane)
                .is_some_and(|p| p.active().location().is_local())
    }

    /// Keeps the open terminal drawer's Sync target aligned with the active pane's local folder.
    pub(super) fn sync_terminal_target(&self, cx: &mut Context<Self>) {
        if !self.terminal_host.is_open {
            return;
        }
        let Some(drawer) = &self.terminal_host.drawer else {
            return;
        };
        let target = self.active_sync_folder();
        if drawer.read(cx).sync_target() != target.as_deref() {
            drawer.update(cx, |drawer, cx| drawer.set_sync_target(target, cx));
        }
    }

    /// Handles `Ctrl+Shift+H`: syncs the active terminal session to the active pane's folder.
    pub(super) fn sync_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.values.terminal_module_on() || !self.terminal_host.is_open {
            return;
        }
        let Some(drawer) = self.terminal_host.drawer.clone() else {
            return;
        };
        let Some(folder) = self.active_sync_folder() else {
            return;
        };
        if self.terminal_host.placement == TerminalPlacement::Window
            && self.sync_terminal_in_popout(&drawer, &folder, cx)
        {
            return;
        }
        drawer.update(cx, |drawer, cx| drawer.sync_active_to(&folder, window, cx));
    }

    /// Handles `Ctrl+Shift+Enter`: writes the active pane's selected paths quoted into the terminal
    /// without ever sending Enter.
    pub(super) fn insert_terminal_path(&mut self, cx: &mut Context<Self>) {
        if !self.values.terminal_module_on() || !self.terminal_host.is_open {
            return;
        }
        let Some(drawer) = self.terminal_host.drawer.clone() else {
            return;
        };
        let paths = self.active_selected_local_paths();
        if paths.is_empty() {
            return;
        }
        drawer.update(cx, |drawer, cx| drawer.insert_paths(&paths, cx));
    }

    /// Applies updated terminal module, shell, opacity, scrollback, and layout settings.
    pub(super) fn sync_terminal_settings(&mut self, window: &Window, cx: &mut App) {
        if !self.values.terminal_module_on() {
            self.terminal_host.shutdown(cx);
        } else {
            self.terminal_host.off_notice = false;
            self.apply_drawer_settings(cx);
        }
        self.terminal_host
            .sync_height(self.values.terminal_drawer_height(), cx);
        self.sync_side_splitter_for_viewport(window, cx);
        self.cached.refresh_title(cx);
    }

    fn apply_drawer_settings(&self, cx: &mut App) {
        let Some(drawer) = &self.terminal_host.drawer else {
            return;
        };
        let shell: SharedString = self.values.terminal_shell().to_owned().into();
        let prefs = self.terminal_prefs();
        let appearance = self.terminal_appearance();
        let opacity = self.values.terminal_opacity();
        let scrollback = self.values.terminal_scrollback();
        drawer.update(cx, |drawer, cx| {
            drawer.set_configured_shell(shell, cx);
            drawer.set_scrollback(scrollback);
            drawer.set_prefs(prefs, cx);
            drawer.set_appearance(appearance, cx);
            drawer.set_popout_opacity(opacity, cx);
        });
        if let Some(popout) = &self.terminal_host.popout {
            popout
                .view
                .update(cx, |view, cx| view.set_opacity(opacity, cx));
        }
    }

    #[cfg(test)]
    pub(crate) fn set_terminal_spawner(&mut self, spawner: TestSpawner) {
        self.terminal_host.spawner = Some(spawner);
    }

    #[cfg(test)]
    pub(crate) fn set_terminal_session_spawner(&mut self, spawner: SessionSpawner) {
        self.terminal_host.session_spawner = Some(spawner);
    }

    #[cfg(test)]
    pub(crate) fn set_terminal_detected_shells(&mut self, shells: Vec<ShellSpec>) {
        self.terminal_host.detected_shells = Some(shells);
    }

    #[cfg(test)]
    pub(crate) fn terminal_configured_shell(&self) -> &str {
        self.values.terminal_shell()
    }

    #[cfg(test)]
    pub(crate) fn terminal_drawer_prompt_marks(&self, cx: &App) -> Option<bool> {
        let drawer = self.terminal_host.drawer.as_ref()?;
        Some(drawer.read(cx).prefs().prompt_marks)
    }

    #[cfg(test)]
    pub(crate) fn has_terminal_session(&self) -> bool {
        self.terminal_host.drawer.is_some()
    }

    #[cfg(test)]
    pub(crate) fn is_terminal_open(&self) -> bool {
        self.terminal_host.is_open
    }

    #[cfg(test)]
    pub(crate) fn terminal_placement(&self) -> TerminalPlacement {
        self.terminal_host.placement
    }

    #[cfg(test)]
    pub(crate) fn terminal_active_session_id(&self, cx: &App) -> Option<u64> {
        let drawer = self.terminal_host.drawer.as_ref()?;
        let session = drawer.read(cx).active_session()?;
        Some(session.read(cx).id())
    }

    #[cfg(test)]
    pub(crate) fn terminal_active_visible_text(&self, cx: &App) -> String {
        let Some(drawer) = self.terminal_host.drawer.as_ref() else {
            return String::new();
        };
        let Some(session) = drawer.read(cx).active_session() else {
            return String::new();
        };
        let snap = session.read(cx).take_render_snapshot();
        snap.rows
            .iter()
            .map(|row| row.iter().map(|cell| cell.c).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[cfg(test)]
    pub(crate) fn is_terminal_focused(&self, window: &Window, cx: &App) -> bool {
        self.is_terminal_focused_inner(window, cx)
    }

    #[cfg(test)]
    pub(crate) fn terminal_side_splitter_ratio(&self, cx: &App) -> f32 {
        self.terminal_host.side_splitter.read(cx).ratio()
    }

    #[cfg(test)]
    pub(crate) fn terminal_active_history_len(&self, cx: &App) -> Option<usize> {
        let drawer = self.terminal_host.drawer.as_ref()?;
        let session = drawer.read(cx).active_session()?;
        Some(session.read(cx).grid_metrics().history)
    }

    #[cfg(test)]
    pub(crate) fn terminal_drawer_entity(&self) -> Option<Entity<TerminalDrawer>> {
        self.terminal_host.drawer.clone()
    }

    #[cfg(test)]
    pub(crate) fn apply_test_setting(
        &mut self,
        change: crate::settings::Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_setting(change, window, cx);
    }

    #[cfg(test)]
    pub(crate) fn replace_test_values(&mut self, values: Values, window: &Window, cx: &mut App) {
        self.set_values(values, window, cx);
    }
}
