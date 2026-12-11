//! `Windows options` lazy pending child submenu: loading, slow, failed, retry, classic fallback,
//! nested path mapping (`path[1..]`), and shell command dispatch.

use gpui_kit::Focusable as _;
use navo_core::shell_menu::{Group, ItemId, ItemKind, MenuItem, NavoAction, Submenu};
use navo_l10n::tr;

use super::NavoWindow;
use super::run::ShellCall;
use crate::prelude::*;

pub(super) const ACTION_WINDOWS_OPTIONS: &str = "shell_menu.windows_options";
pub(super) const RETRY: &str = "shell_menu.retry";
const LOADING_NOTE: &str = "shell_menu.windows.loading";
const SLOW_NOTE: &str = "shell_menu.windows.slow";
const FAILED_NOTE: &str = "shell_menu.windows.failed";
const EMPTY_NOTE: &str = "shell_menu.windows.empty";

/// Builds the lazy `Windows options` submenu row appended at the end of the native root.
pub(super) fn windows_options_item() -> MenuItem {
    MenuItem {
        access_key: Some('W'),
        kind: ItemKind::Submenu(Submenu::Lazy),
        ..MenuItem::new(
            ItemId::Action(ACTION_WINDOWS_OPTIONS),
            &tr("shell-menu-windows-options"),
            Group::Navo,
        )
    }
}

/// Immediate frame-1 loading state shown inside the `Windows options` child.
pub(super) fn loading_submenu() -> Submenu {
    Submenu::Filled(vec![note(LOADING_NOTE, &tr("shell-menu-windows-loading"))])
}

/// Slow warning with explicit Classic menu and Retry actions inside the `Windows options` child.
pub(super) fn slow_submenu() -> Submenu {
    Submenu::Filled(vec![
        note(SLOW_NOTE, &tr("shell-menu-slow")),
        classic_item(),
        retry_item(),
    ])
}

/// Failure state with explicit Classic menu and Retry actions inside the `Windows options` child.
pub(super) fn failed_submenu() -> Submenu {
    Submenu::Filled(vec![
        note(FAILED_NOTE, &tr("shell-menu-windows-failed")),
        classic_item(),
        retry_item(),
    ])
}

/// Owner-drawn / empty shell menu state with explicit Classic menu fallback inside the child.
pub(super) fn empty_submenu() -> Submenu {
    Submenu::Filled(vec![
        note(EMPTY_NOTE, &tr("shell-menu-windows-empty")),
        classic_item(),
    ])
}

/// Returns the root index of `Windows options` in `items`, if present.
pub(super) fn root_index(items: &[MenuItem]) -> Option<usize> {
    items
        .iter()
        .position(|item| item.id == ItemId::Action(ACTION_WINDOWS_OPTIONS))
}

/// Returns the one-element menu path `[windows_root_idx]` when `Windows options` is present.
pub(super) fn path_in(items: &[MenuItem]) -> Option<Vec<usize>> {
    root_index(items).map(|index| vec![index])
}

/// Updates the `Windows options` item's submenu payload inside `items` in place.
pub(super) fn sync_submenu(items: &mut [MenuItem], submenu: &Submenu) {
    if let Some(item) = items
        .iter_mut()
        .find(|item| item.id == ItemId::Action(ACTION_WINDOWS_OPTIONS))
    {
        item.kind = ItemKind::Submenu(submenu.clone());
    }
}

/// Maps a nested menu path `[windows_root_idx, ...rest]` to `rest` on the live `ShellMenuSession`.
/// Never maps root indices or non-Windows submenu paths.
pub(super) fn shell_path(items: &[MenuItem], menu_path: &[usize]) -> Option<Vec<usize>> {
    let windows_idx = root_index(items)?;
    let (&first, rest) = menu_path.split_first()?;
    (first == windows_idx && !rest.is_empty()).then(|| rest.to_vec())
}

fn note(id: &'static str, text: &str) -> MenuItem {
    MenuItem {
        enabled: false,
        ..MenuItem::new(ItemId::Action(id), text, Group::Other)
    }
}

fn classic_item() -> MenuItem {
    MenuItem {
        access_key: Some('L'),
        ..MenuItem::new(
            ItemId::Navo(NavoAction::ClassicMenu),
            &tr("context-menu-classic-menu"),
            Group::Other,
        )
    }
}

fn retry_item() -> MenuItem {
    MenuItem::new(
        ItemId::Action(RETRY),
        &tr("context-menu-retry"),
        Group::Other,
    )
}

impl NavoWindow {
    /// Handles `OpenSubmenu` when it targets `Windows options`: immediately renders the inline
    /// loading state inside the child and kicks off `provider.open` asynchronously.
    pub(super) fn handle_windows_submenu(
        &mut self,
        path: &[usize],
        cx: &mut Context<Self>,
    ) -> bool {
        let now = cx.background_executor().now();
        let Some(run) = &mut self.menu_run else {
            return false;
        };
        let Some(submenu) = run.open_windows_options(path, now) else {
            return false;
        };
        if let Some((view, _)) = &run.view {
            let path = path.to_vec();
            view.update(cx, |menu, cx| {
                menu.set_submenu(&path, submenu, cx);
            });
        }
        true
    }

    /// Retries loading `Windows options` strictly inside its child submenu without touching root.
    pub(in crate::window_view) fn retry_shell_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = cx.background_executor().now();
        let Some(run) = &mut self.menu_run else {
            return;
        };
        let view = run.view.as_ref().map(|(view, _)| view.clone());
        if let (Some((path, submenu)), Some(view)) = (run.retry_windows_options(now), view) {
            view.update(cx, |view, cx| {
                view.set_submenu(&path, submenu, cx);
                view.set_query("", window, cx);
                view.open_submenu(&path, window, cx);
                window.focus(&view.focus_handle(cx), cx);
            });
        }
    }

    /// Explicitly opens the native Win32 Classic menu via second `Shift+F10`, footer button,
    /// or the Classic fallback item inside `Windows options`.
    pub(super) fn invoke_classic(&mut self) {
        let Some((_, caps)) = self.fresh_snapshot() else {
            return;
        };
        self.close_shell_menu();
        if caps.can_shell() {
            self.start_shell_call(ShellCall::Classic);
        }
    }

    /// Invokes a shell verb chosen from inside the `Windows options` subtree against the live
    /// session bound to the fresh snapshot.
    pub(super) fn invoke_shell_item(&mut self, id: &ItemId, cx: &mut Context<Self>) {
        let Some((_, caps)) = self.fresh_snapshot() else {
            return;
        };
        let label = self
            .shell_menu_view()
            .and_then(|view| super::label_of(view.read(cx).menu(), id))
            .unwrap_or_else(|| super::UNNAMED.to_owned());
        self.close_shell_menu();
        if caps.can_shell() {
            let id = id.clone();
            self.start_shell_call(ShellCall::Invoke { id, label });
        }
    }
}
