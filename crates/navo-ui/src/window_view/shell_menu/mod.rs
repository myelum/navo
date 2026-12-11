//! Native GPUI context menu lifecycle, target-snapshot binding and shell-session coordination.

mod actions;
mod background;
mod compress;
mod direct;
mod extract;
mod merge;
mod open_with;
mod prefetch;
mod provider;
mod run;
mod show;
pub(super) mod targets;
mod tester;
mod windows_child;

use std::time::Duration;

use gpui_kit::Point;
use navo_core::shell_menu::{ItemId, MenuItem, ShellMenu};
use navo_core::{Location, PaneId};

pub use background::{BackgroundLook, merged_background_menu};
pub use merge::merged_file_menu;
pub use provider::{
    MenuTarget, OpenWithApp, OpenWithProvider, Reply, ScreenSpot, ShellHealth, ShellMenuProvider,
    ShellMenuSession,
};
#[cfg(feature = "tester")]
pub use tester::{record_shell_call, record_shell_open_call};

use super::NavoWindow;
use crate::context_menu::{ContextMenu, ContextMenuEvent};
use crate::file_list::FileListAction;
use crate::prelude::*;
pub(super) use actions::put_paths_on_clipboard;
pub(super) use compress::CompressTarget;
pub(super) use direct::ShortcutTarget;
pub(super) use extract::ExtractTarget;
pub(super) use run::MenuRun;
use run::{MenuOpen, PendingView, Session, ShellCall, Step};
use targets::{ItemCapContext, ItemSnapshot, MenuCaps, MenuSnapshot};

const POLL_EVERY: Duration = Duration::from_millis(16);
const NO_SHELL: &str = "the Windows menu is not available";
const UNNAMED: &str = "Windows menu";

impl NavoWindow {
    fn open_shell_menu(
        &mut self,
        (pane, anchor, extended): (PaneId, Point<Pixels>, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::perf::begin(crate::perf::Latency::ContextMenu);
        let open_started = tester::mark();
        let Some(found) = self.menu_targets(pane) else {
            crate::perf::cancel(crate::perf::Latency::ContextMenu);
            return;
        };
        let Some(tab) = self.browser.state().pane(pane).map(|pane| pane.active()) else {
            crate::perf::cancel(crate::perf::Latency::ContextMenu);
            return;
        };
        let id = self.menu_runs + 1;
        let open_kind = if found.items.len() > 1 {
            "selection"
        } else {
            "file"
        };
        tester::open_begin(id, open_kind, extended, open_started);
        let (tab_id, pane_folder) = (tab.id(), tab.location().clone());
        let other_folder = self.other_pane_folder();
        let item_snapshot = ItemSnapshot {
            rows: found.rows,
            items: found.items.clone(),
            single_folder: found.single_folder,
            any_folder: found.any_folder,
            single_stamp: found.single_stamp,
        };
        let cap_ctx = ItemCapContext {
            provider: self.provider.as_ref(),
            pane_folder: &pane_folder,
            other_folder: other_folder.as_ref(),
            has_files_to_paste: self.has_files_to_paste(),
            can_compare: crate::compare_visible::compare_visible() && self.browser.can_compare(),
            has_shell: self.shell_menus.is_some(),
        };
        let caps = targets::item_caps(&item_snapshot, found.any_readonly, &cap_ctx);
        let (open_with, open_with_item) = match self.open_with_seed(&item_snapshot) {
            Some(seed) => {
                let (state, item) = open_with::OpenWithState::from_seed(seed);
                (Some(state), Some(item))
            }
            None => (None, None),
        };
        let target = MenuTarget::Items(found.items);
        if extended && caps.can_shell && self.shell_menus.is_some() {
            tester::child_request(id, "windows_options");
        }
        let session = self.session_for(&target, extended, caps.can_shell);
        let snapshot = MenuSnapshot {
            pane,
            tab: tab_id,
            folder: pane_folder,
            items: Some(item_snapshot),
        };
        let show = self.pending_view((pane, anchor), found.context.into(), caps.can_shell, cx);
        let root_items = actions::file_own(&caps, crate::commands::active(cx), open_with_item);
        let open = MenuOpen {
            id,
            show,
            pane,
            target,
            snapshot,
            caps: MenuCaps::Item(caps),
            extended,
            auto_open_windows: extended && caps.can_shell,
            spot: targets::screen_spot(window, anchor),
            root_items,
            session,
            open_with,
            provider: self.shell_menus.clone().filter(|_| caps.can_shell),
            opened: cx.background_executor().now(),
        };
        self.start_menu_run(open, window, cx);
    }

    fn open_background_menu(
        &mut self,
        (pane, anchor, extended): (PaneId, Point<Pixels>, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::perf::begin(crate::perf::Latency::ContextMenu);
        let open_started = tester::mark();
        let Some(tab) = self.browser.state().pane(pane).map(|pane| pane.active()) else {
            crate::perf::cancel(crate::perf::Latency::ContextMenu);
            return;
        };
        let id = self.menu_runs + 1;
        tester::open_begin(id, "background", extended, open_started);
        let (tab_id, folder) = (tab.id(), tab.location().clone());
        let count = u64::try_from(self.browser.rows(tab_id).len()).unwrap_or(u64::MAX);
        let context = format!(
            "{} · {}",
            super::pane::title_of(tab),
            crate::format::count(count, "item", "items")
        );
        let can_compare = crate::compare_visible::compare_visible() && self.browser.can_compare();
        let caps = targets::background_caps(
            self.provider.as_ref(),
            &folder,
            (
                self.has_files_to_paste(),
                can_compare,
                self.shell_menus.is_some(),
            ),
        );
        let look = BackgroundLook {
            sort: self.browser.sort_key(tab_id),
            can_paste: caps.can_paste,
            has_properties: false,
            can_compare: caps.can_compare,
        };
        let target = MenuTarget::Background(folder.clone());
        if extended && caps.can_shell && self.shell_menus.is_some() {
            tester::child_request(id, "windows_options");
        }
        let session = self.session_for(&target, extended, caps.can_shell);
        let snapshot = MenuSnapshot {
            pane,
            tab: tab_id,
            folder,
            items: None,
        };
        let show = self.pending_view((pane, anchor), context.into(), caps.can_shell, cx);
        let root_items = background::background_own(&look, &caps, crate::commands::active(cx));
        let open = MenuOpen {
            id,
            show,
            pane,
            target,
            snapshot,
            caps: MenuCaps::Background(caps),
            extended,
            auto_open_windows: extended && caps.can_shell,
            spot: targets::screen_spot(window, anchor),
            root_items,
            session,
            open_with: None,
            provider: self.shell_menus.clone().filter(|_| caps.can_shell),
            opened: cx.background_executor().now(),
        };
        self.start_menu_run(open, window, cx);
    }

    fn other_pane_folder(&self) -> Option<Location> {
        let other = self.browser.target_pane()?;
        self.browser
            .state()
            .pane(other)
            .map(|pane| pane.active().location().clone())
    }

    fn session_for(&self, target: &MenuTarget, extended: bool, can_shell: bool) -> Session {
        let Some(provider) = self.shell_menus.as_ref().filter(|_| can_shell) else {
            return Session::Missing(NO_SHELL.to_owned());
        };
        if extended {
            Session::Opening(provider.open(target, true))
        } else {
            Session::Idle
        }
    }

    fn pending_view(
        &mut self,
        (pane, anchor): (PaneId, Point<Pixels>),
        context: SharedString,
        has_classic: bool,
        cx: &mut Context<Self>,
    ) -> PendingView {
        PendingView {
            anchor,
            context,
            restore: self.handle(pane, cx),
            has_classic,
        }
    }

    fn start_menu_run(&mut self, open: MenuOpen, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_runs = open.id;
        self.menu_run = Some(MenuRun::new(open));
        self.poll_shell_menu(self.menu_runs, window, cx);
        self.keep_polling(window, cx);
    }

    pub(in crate::window_view) fn route_menu_action(
        &mut self,
        (pane, action): (PaneId, &FileListAction),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match action {
            FileListAction::ContextMenu { at, extended } => {
                self.open_shell_menu((pane, *at, *extended), window, cx);
            }
            FileListAction::BackgroundMenu { at, extended } => {
                self.open_background_menu((pane, *at, *extended), window, cx);
            }
            FileListAction::MenuPrefetch {
                adds_cursor,
                extended,
            } => self.prefetch_shell_menu(pane, *adds_cursor, *extended),
            FileListAction::MenuCancel => self.drop_prefetch(),
            FileListAction::GitMenu { row, at } => self.open_git_menu((*row, *at), window, cx),
            FileListAction::GitRun { row, action } => {
                self.run_git_command((*row, *action), window, cx);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn shell_menu_view(&self) -> Option<Entity<ContextMenu>> {
        let run = self.menu_run.as_ref()?;
        run.view.as_ref().map(|(view, _)| view.clone())
    }

    /// True while the live pane, active tab, folder and selected targets still match the snapshot
    /// captured when this menu opened.
    fn is_menu_fresh(&self, run: &MenuRun) -> bool {
        if self.browser.state().focused_pane() != run.pane {
            return false;
        }
        let Some(tab) = self.browser.state().pane(run.pane).map(|p| p.active()) else {
            return false;
        };
        if tab.id() != run.snapshot.tab || tab.location() != &run.snapshot.folder {
            return false;
        }
        match &run.snapshot.items {
            Some(captured) => {
                let current = targets::targets(tab, &self.browser.rows(tab.id()));
                current.rows == captured.rows && current.items == captured.items
            }
            None => true,
        }
    }

    fn fresh_snapshot(&mut self) -> Option<(MenuSnapshot, MenuCaps)> {
        let run = self.menu_run.as_ref()?;
        if !self.is_menu_fresh(run) {
            self.close_shell_menu();
            self.menu_run = None;
            return None;
        }
        Some((run.snapshot.clone(), run.caps))
    }

    fn shell_menu_event(
        &mut self,
        id: u64,
        event: &ContextMenuEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.menu_run.as_ref().is_none_or(|run| run.id != id) {
            return;
        }
        match event {
            ContextMenuEvent::OpenSubmenu(path) => {
                if !self.handle_open_with_submenu(path, cx)
                    && !self.handle_windows_submenu(path, cx)
                    && let Some(run) = &mut self.menu_run
                {
                    run.fill(path);
                }
            }
            ContextMenuEvent::Dismissed => self.close_shell_menu(),
            ContextMenuEvent::ShowClassic => self.invoke_classic(),
            ContextMenuEvent::Chosen(ItemId::Action(windows_child::RETRY)) => {
                self.retry_shell_menu(window, cx);
            }
            ContextMenuEvent::Chosen(ItemId::Navo(action)) => {
                if let Some((snapshot, caps)) = self.fresh_snapshot() {
                    self.close_shell_menu();
                    self.run_navo(*action, (&snapshot, caps), window, cx);
                }
            }
            ContextMenuEvent::Chosen(ItemId::Action(name)) => {
                if let Some((snapshot, caps)) = self.fresh_snapshot() {
                    self.close_shell_menu();
                    self.run_named(name, (&snapshot, caps), window, cx);
                }
            }
            ContextMenuEvent::Chosen(id) => {
                if let Some(app_id) = open_with::extract_app_id(id) {
                    let app_id = app_id.to_owned();
                    self.invoke_open_with(id, &app_id, cx);
                } else {
                    self.invoke_shell_item(id, cx);
                }
            }
        }
        self.keep_polling(window, cx);
        self.drop_finished_run();
        cx.notify();
    }

    fn close_shell_menu(&mut self) {
        crate::perf::cancel(crate::perf::Latency::ContextMenu);
        if let Some(run) = &mut self.menu_run {
            run.view = None;
        }
    }

    fn start_shell_call(&mut self, call: ShellCall) {
        let Some(run) = &mut self.menu_run else {
            return;
        };
        let pane = run.pane;
        if let Some(error) = run.start(call) {
            self.report_pane_error(pane, error.into());
        }
    }

    fn keep_polling(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(run) = self.menu_run.as_mut() else {
            return;
        };
        if !run.is_pending() || run.polling {
            return;
        }
        run.polling = true;
        let id = run.id;
        cx.spawn_in(window, async move |this, cx| {
            let mut more = true;
            while more {
                cx.background_executor().timer(POLL_EVERY).await;
                more = this
                    .update_in(cx, |view, window, cx| view.poll_shell_menu(id, window, cx))
                    .unwrap_or(false);
            }
        })
        .detach();
    }

    fn poll_shell_menu(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(run) = self.menu_run.as_mut().filter(|run| run.id == id) else {
            return false;
        };
        let now = cx.background_executor().now();
        let mut step = run.poll(now);
        let pane = run.pane;
        self.show_when_ready((id, &mut step), window, cx);
        let Some(run) = self.menu_run.as_mut().filter(|run| run.id == id) else {
            return false;
        };
        let view = run.view.as_ref().map(|(view, _)| view.clone());
        let pending = run.is_pending();
        run.polling &= pending;
        let has_errors = !step.errors.is_empty();
        if has_errors {
            crate::perf::cancel(crate::perf::Latency::ContextMenu);
        }
        Self::apply_step(view, &step, cx);
        for error in step.errors {
            self.report_pane_error(pane, error.into());
        }
        self.drop_finished_run();
        if has_errors {
            cx.notify();
        }
        pending
    }

    fn apply_step(view: Option<Entity<ContextMenu>>, step: &Step, cx: &mut Context<Self>) {
        let Some(view) = view.filter(|_| !step.submenus.is_empty()) else {
            return;
        };
        view.update(cx, |menu, cx| {
            for (path, submenu) in &step.submenus {
                menu.set_submenu(path, submenu.clone(), cx);
            }
        });
    }

    fn drop_finished_run(&mut self) {
        if self.menu_run.as_ref().is_some_and(MenuRun::is_done) {
            crate::perf::cancel(crate::perf::Latency::ContextMenu);
            tester::set_active_menu(None);
            self.menu_run = None;
        }
    }
}

fn label_of(menu: &ShellMenu, id: &ItemId) -> Option<String> {
    fn find<'a>(items: &'a [MenuItem], id: &ItemId) -> Option<&'a MenuItem> {
        items.iter().find_map(|item| {
            if item.id == *id && !item.is_submenu() {
                return Some(item);
            }
            item.children().and_then(|children| find(children, id))
        })
    }
    find(&menu.items, id).map(|item| item.text.clone())
}
