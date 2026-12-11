//! The application window owns browser panes, shared chrome and subscribed screen entities.

mod app_menu;
pub mod button_bar;
mod cached_views;
mod chrome_state;
mod clipboard;
mod clipboard_palette;
mod closing;
mod command_center;
mod compare_files;
mod compare_host;
mod compare_keys;
mod compare_view;
mod crash;
mod diagnostics_refresh;
mod dialog_input;
mod drag_hover;
mod drive_menu;
mod drives;
mod drop;
mod drop_external;
mod drop_menu;
mod drop_platform;
mod editor;
mod find_tab;
mod find_window;
mod first_keys;
mod fkeys;
mod font_settings;
mod git_badges;
mod git_menu;
mod git_previews;
mod git_throttle;
mod hand_off;
mod help;
mod hints;
mod index_activity;
mod input_trace;
mod jobs;
mod keys;
mod lane;
mod layout;
mod layout_mode;
mod layout_switcher;
mod list_columns;
mod list_state;
mod multi_rename;
mod operate;
mod pane;
mod pane_header;
mod pane_strip;
mod pane_swap;
mod pane_title;
mod path_edit;
#[cfg(feature = "tester")]
mod perf_recording;
#[cfg(not(feature = "tester"))]
#[path = "perf_off.rs"]
mod perf_recording;
mod placement;
mod preset_edit;
mod preview;
mod prompt;
mod recent_sheet;
mod render;
mod rest;
mod search_hooks;
mod selection_bar;
mod settings_news;
mod settings_save;
mod settings_sheet;
mod settings_window;
mod shell_menu;
mod spring;
mod start;
mod start_options;
mod start_watch;
mod status;
mod strip;
mod strip_keys;
mod tab_actions;
mod tab_drag;
mod tab_keys;
mod tab_menu;
mod terminal;
mod tiles;
mod title;
mod title_workspaces;
mod undo;
mod undo_retained;
mod update_hooks;
mod user_commands;
mod user_keymap;
mod viewer;
pub mod viewer_sdk;
mod visits;
mod waiting;
mod watches;
mod window_menu;
mod workspace_keys;
mod workspace_tray;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use command_center::CommandCenterState;
use gpui_kit::{FocusHandle, Subscription};
use navo_core::{Command, PaneId};
use navo_fs::ProviderOps;

use crate::app_menu::Identity;
use crate::browser::{Browser, Waker};
use crate::clip_palette::ClipboardHooks;
use crate::prelude::*;
use crate::settings::Values;

pub use app_menu::AppMenuHooks;
pub use button_bar::*;
pub use clipboard::{ClipboardEffect, ClipboardFault, ClipboardFiles, FileClipboardService};
pub use compare_screen::{CompareFiles, CompareScreen, DiffSlot, LookDefaults, LookPreset};
pub use compare_screen::{ScreenEvent, ScreenParts, SettingKey};
pub use crash::CrashReportService;
pub use drives::{DriveChanges, DriveHooks, DriveIcon, DriveInfo, DriveSignal};
pub use drop_menu::drop_items;
pub use drop_platform::{DropPlatform, invalid_drop_path};
pub use editor::EditorHooks;
pub use fkeys::{
    DELETE_WARNING, FKey, Labels, delete_warning_in, key_labels, key_labels_in, keys_in_layer,
    layer_keys, layer_keys_in, settings_labels_in,
};
pub(crate) use hand_off::raw_handle;
pub use hand_off::{
    ClipboardSummon, OpenHooks, OpenInbox, OpenRequest, OpenSender, PasteTarget, RawWindowHandle,
    ResidentHooks, WindowShown, open_requests,
};
pub use input_trace::InputTrace;
#[cfg(any(test, feature = "test-support"))]
pub(crate) use keys::bind_app_keys;
pub use keys::bind_keys;
#[cfg(test)]
pub(crate) use keys::rebind_app_keys;
pub(crate) use keys::{bind_app_keys_with, rebind_app_keys_with};
pub use layout_switcher::{
    LayoutSwitcher, LayoutSwitcherAction, builtin_layout_presets, layout_presets,
};
pub use placement::DisplayScale;
pub use preset_edit::{
    EditLayout, LayoutEdit, MAX_LAYOUT_PRESETS, layout_ask_props, no_layout_edits,
    save_layout_props,
};
pub use preview::folder_summary;
pub use search_hooks::{
    CommandUse, FindHooks, Frecent, Frecents, RecentCommands, SavedSearch, SearchHooks,
    ServiceHooks, ServiceOutcome, ServiceStatus, WindowOrder,
};
pub use settings_news::{SettingsInbox, SettingsNews, SettingsSender};
pub use settings_save::{SaveReport, SaveSettings};
use settings_sheet::SettingsPanel as Panel;
pub use settings_sheet::{FindLine, KeyLine, SettingsHooks};
pub use shell_menu::{
    BackgroundLook, MenuTarget, OpenWithApp, OpenWithProvider, Reply, ScreenSpot, ShellHealth,
    ShellMenuProvider, ShellMenuSession, merged_background_menu, merged_file_menu,
};
#[cfg(feature = "tester")]
pub use shell_menu::{record_shell_call, record_shell_open_call};
pub use sidewise_ui::window_view::ScreenOwner;
/// A compare screen a host outside this window can own.
///
/// ```
/// use std::sync::Arc;
///
/// use navo_ui::browser::Waker;
/// use navo_ui::compare_diff::CompareOptions;
/// use navo_ui::window_view::{CompareScreen, DiffSlot, FileHooks};
///
/// let wake: Waker = Arc::new(|| {});
/// let screen = CompareScreen::new(
///     DiffSlot::new(None, wake),
///     CompareOptions::default(),
///     FileHooks::none(),
/// );
/// assert!(!screen.is_file_open());
/// ```
pub use sidewise_ui::window_view::compare_screen;
pub use start::{RunHooks, run};
pub use start_options::{BackgroundSaveSession, SaveSession, StartOptions};
pub use start_watch::{StartReport, StartWatch};
pub use terminal::TerminalHooks;
pub use update_hooks::{
    RollbackCompatibilityView, RollbackTargetView, UpdateFailure, UpdateHooks, UpdateView,
};
pub use user_commands::{
    UserCommandHooks, UserCommandInfo, UserCommandNews, UserCommandSender, UserInvocation,
};
pub use user_keymap::{KeymapHooks, KeymapNews, KeymapSender};
pub use viewer::{
    ArchiveSource, ArchiveView, Attach, BodyAct, BodyKeys, EDIT_LIMIT, FileHooks, FileStamp,
    FileText, FontFace, FontView, Head, HexFileStamp, HexSave, HexSaveError, HexSaved, Host,
    IndexRun, Key, Kind, Kinds, Load, Loaded, MemoryLink, Paged, PagedKind, PagedView, Reopen,
    Save, SaveError, Saved, SharedSource, Slot, Sniff, ViewerBody, ViewerKind,
};
pub use viewer::{
    DiagnosticsSink, LspDiagnostic, LspHover, LspLocation, LspOpen, LspPosition, LspRange,
    LspSession, LspSeverity, OpenLsp, no_lsp,
};
pub use viewer::{ExifEntry, IMAGE_LIMIT, ImageView, MenuEntry, Picture, ReadBytes, decode_image};
pub use viewer::{OpenPdf, PdfLook, PdfPages, PdfStart, PdfView};
pub use viewer::{bind_keys as bind_viewer_keys, encoding_picker, view_menu, viewer_menu};
pub use window_menu::window_view_menu;
pub use workspace_tray::{OnTrayAction, TrayAction, TrayCard, TrayTile, WorkspaceTray};

pub struct NavoWindow {
    browser: Browser,
    focus: HashMap<PaneId, FocusHandle>,
    tiles: tiles::TilesState,
    pane_swap: pane_swap::PaneSwap,
    tab_drag: tab_drag::TabDrag,
    on_save: SaveSession,
    window_shown: Option<WindowShown>,
    resident: Option<Rc<dyn ResidentHooks>>,
    autosave: closing::Autosave,
    prompt: Option<prompt::Prompt>,
    dialog_input: dialog_input::DialogInput,
    first_keys: first_keys::FirstKeys,
    editor: EditorHooks,
    terminal: TerminalHooks,
    terminal_host: terminal::TerminalHost,
    files: FileHooks,
    kinds: viewer::Kinds,
    viewer: Option<viewer::Viewer>,
    /// Whether the F3 editor soft-wraps in edit mode: one choice per window for the session.
    editor_wraps: bool,
    next_prompt: u64,
    provider: Arc<dyn ProviderOps>,
    drives: drives::Drives,
    drive_menu: Option<drive_menu::MenuState>,
    drag: drop_platform::DragDrop,
    menu_focus: FocusHandle,
    path_edit: Option<path_edit::PathEdit>,
    waiting: waiting::Waiting,
    rest: rest::Rest,
    hints: hints::Hints,
    app_menu: Option<app_menu::OpenMenu>,
    app_menu_focus: FocusHandle,
    values: Values,
    window_menu: window_menu::WindowMenu,
    tab_menu: tab_menu::TabMenu,
    identity: Identity,
    saver: settings_save::Saver,
    settings: settings_sheet::SettingsPanel,
    recent: recent_sheet::RecentPanel,
    shell_menus: Option<Rc<dyn ShellMenuProvider>>,
    menu_run: Option<shell_menu::MenuRun>,
    menu_runs: u64,
    preview: preview::Preview,
    job_ui: jobs::JobUi,
    keymap: user_keymap::KeymapState,
    user_commands: user_commands::UserCommandState,
    pub(super) button_bar: button_bar::ButtonBarState,
    clipboard: clipboard::ClipboardState,
    clip: clipboard_palette::ClipboardPanel,
    lane: lane::Lane,
    paste_lane: lane::Lane,
    crash: crash::CrashState,
    find: find_window::FindHost,
    command_center: command_center::CommandCenterState,
    multi_rename: multi_rename::MultiRenameState,
    start: Option<start_watch::Watching>,
    chrome: chrome_state::Chromes,
    compare: compare_view::CompareView,
    cached: cached_views::CachedViews,
    git_badges: git_badges::GitBadgeStore,
    git_menu: git_menu::GitMenuState,
    totals: RefCell<status::TotalsCache>,
    workspace_keys: workspace_keys::WorkspaceKeys,
    _watches: [Subscription; 7],
}

impl NavoWindow {
    /// Builds the window and its screen entities from startup hooks and saved settings.
    fn new(options: StartOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let browser = Self::browser(&options, cx);
        let totals = options.search.folder_totals.clone();
        let (values, saver, settings) = Panel::split(options.settings, &options.search, cx);
        let compare =
            compare_view::CompareView::new((&options.open, &options.files, &values), window, cx);
        let terminal_host = terminal::TerminalHost::new(&values, cx);
        let view = Self {
            browser,
            focus: HashMap::new(),
            tiles: tiles::TilesState::default(),
            pane_swap: pane_swap::PaneSwap::default(),
            tab_drag: tab_drag::TabDrag::default(),
            on_save: options.on_save,
            window_shown: None,
            resident: None,
            autosave: closing::Autosave::observe(cx),
            prompt: None,
            dialog_input: dialog_input::DialogInput::default(),
            first_keys: first_keys::FirstKeys::new(window),
            editor: options.editor,
            terminal: options.terminal,
            terminal_host,
            files: options.files,
            kinds: options.kinds,
            viewer: None,
            editor_wraps: true,
            next_prompt: 0,
            find: find_window::FindHost::new(&options.search.find, options.state.find_memory(), cx),
            command_center: CommandCenterState::new(options.search, &options.provider),
            provider: options.provider,
            drives: drives::Drives::new(options.drives),
            drive_menu: None,
            drag: drop_platform::DragDrop::new(options.drop_platform),
            menu_focus: cx.focus_handle(),
            path_edit: None,
            waiting: waiting::Waiting::default(),
            rest: rest::Rest::observe(cx),
            hints: hints::Hints::new(window, cx),
            app_menu: None,
            app_menu_focus: cx.focus_handle(),
            values,
            window_menu: window_menu::WindowMenu::default(),
            tab_menu: tab_menu::TabMenu::default(),
            identity: options.app_menu.identity,
            saver,
            settings,
            recent: recent_sheet::RecentPanel::new(cx),
            shell_menus: options.shell_menu,
            menu_run: None,
            menu_runs: 0,
            preview: preview::Preview::new(Self::waker(cx), totals, cx),
            job_ui: jobs::JobUi::new(window, cx),
            keymap: user_keymap::KeymapState::default(),
            user_commands: user_commands::UserCommandState::default(),
            button_bar: button_bar::ButtonBarState::new(cx),
            clipboard: clipboard::ClipboardState::new(options.file_clipboard),
            clip: clipboard_palette::ClipboardPanel::new(options.clipboard),
            lane: lane::Lane::new(window, cx, |view| &mut view.lane),
            paste_lane: lane::Lane::new(window, cx, |view| &mut view.paste_lane),
            crash: crash::CrashState::new(options.crash_report, cx),
            multi_rename: multi_rename::MultiRenameState::default(),
            start: options.start_watch.map(start_watch::Watching::built),
            chrome: chrome_state::Chromes::default(),
            compare,
            cached: cached_views::CachedViews::new(cx),
            git_badges: git_badges::GitBadgeStore::new(options.git, cx),
            git_menu: git_menu::GitMenuState::new(cx),
            totals: RefCell::default(),
            workspace_keys: workspace_keys::WorkspaceKeys::new(window, cx),
            _watches: Self::watches(window, cx),
        };
        let after = (options.keymap, options.open, options.view, options.rename);
        view.after_open(after, window, cx)
    }

    #[cfg(not(any(test, feature = "test-support")))]
    fn waker(cx: &mut Context<Self>) -> Waker {
        use futures::StreamExt;
        let (sender, mut receiver) = futures::channel::mpsc::unbounded::<()>();
        cx.spawn(
            async move |this, cx| {
                while receiver.next().await.is_some() && this.update(cx, Self::wake).is_ok() {}
            },
        )
        .detach();
        Arc::new(move || {
            let _ = sender.unbounded_send(());
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    fn waker(_: &mut Context<Self>) -> Waker {
        Arc::new(|| {})
    }

    fn handle(&mut self, pane: PaneId, cx: &mut Context<Self>) -> FocusHandle {
        self.focus
            .entry(pane)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    fn focus_core_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.ensure_core_pane_focused(window, cx);
    }

    fn ensure_core_pane_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let pane = self.browser.state().focused_pane();
        let handle = self.handle(pane, cx);
        if handle.is_focused(window) {
            return false;
        }
        window.focus(&handle, cx);
        true
    }

    fn is_pane_local_command(command: &Command) -> bool {
        matches!(
            command,
            Command::PaneCursorMove { .. }
                | Command::PaneScroll { .. }
                | Command::SelectionExtend { .. }
                | Command::SelectionToggle
                | Command::SelectionToggleDown
        )
    }

    fn can_refresh_pane_only(&self, cx: &App) -> bool {
        self.browser.compare_mode().is_none()
            && self.drag.session.is_none()
            && self.path_edit.is_none()
            && self.viewer.is_none()
            && self.compare.screen.read(cx).compare.screen.is_none()
    }

    fn apply_in_pane(
        &mut self,
        pane: PaneId,
        command: &Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !Self::is_pane_local_command(command) || !self.can_refresh_pane_only(cx) {
            return self.apply(command, window, cx);
        }
        let result = self.browser.command(command);
        if !matches!(command, Command::PaneScroll { .. }) {
            self.forget_command_notices();
        }
        let ok = result.is_ok();
        self.show_command_result(command, result);
        let focus_changed = self.ensure_core_pane_focused(window, cx);
        if ok && !focus_changed && self.cached.refresh_pane(pane, cx) {
            self.follow_cursor_now(window, cx);
            self.watch_rest(cx);
            return;
        }
        cx.notify();
    }

    /// Reconciles passive list scroll clamping without moving keyboard focus out of open overlays.
    pub(super) fn sync_pane_scroll(
        &mut self,
        pane: PaneId,
        to: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = Command::PaneScroll { to };
        let result = self.browser.command(&command);
        let ok = result.is_ok();
        self.show_command_result(&command, result);
        if ok && self.can_refresh_pane_only(cx) && self.cached.refresh_pane(pane, cx) {
            self.follow_cursor_now(window, cx);
            self.watch_rest(cx);
            return;
        }
        cx.notify();
    }

    fn apply(&mut self, command: &Command, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(command, Command::PaneCloseTab { .. }) && self.has_only_tab() {
            return self.replace_only_tab(window, cx);
        }
        let result = self.browser.command(command);
        self.drag_list_changed(cx);
        if !matches!(command, Command::PaneScroll { .. }) {
            self.forget_command_notices();
        }
        self.show_command_result(command, result);
        self.focus_core_pane(window, cx);
        cx.notify();
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

#[cfg(test)]
pub(crate) mod tests;
