//! Viewer-inspection and settings helpers exported under `test-support` for module crates.

use gpui_kit::{AnyWeakView, AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use navo_core::shell_menu::MenuItem;

use super::{press, rebind_all, settle};
use crate::commands::CommandEntry;
use crate::primitives::{GPU_IMAGES, read_tally};
use crate::settings::Values;
use crate::window_view::NavoWindow;
use crate::window_view::viewer::{VIEWER_DOCUMENTS, is_editor};

/// Applies new [`Values`] to `view` as if saved in Settings and settles pending updates.
pub fn set_values(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<NavoWindow>,
    values: Values,
) {
    let updated = cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.set_values(values, window, cx));
    });
    assert!(updated.is_ok(), "window: {updated:?}");
    settle(cx, view);
}

/// Returns a weak handle to the active viewer body's GPUI view, if a viewer is open.
#[must_use]
pub fn viewer_body_weak(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> Option<AnyWeakView> {
    view.read_with(cx, |view, _| {
        let body = view.viewer.as_ref()?.body_ref()?;
        Some(body.view().downgrade())
    })
}

/// Downcasts the active viewer body to `B` and runs `f` against it.
pub fn viewer_body_as<B: 'static, R>(
    cx: &mut TestAppContext,
    view: &Entity<NavoWindow>,
    f: impl FnOnce(&B) -> R,
) -> Option<R> {
    view.read_with(cx, |view, _| {
        let body = view.viewer.as_ref()?.body_ref()?;
        let typed = body.as_any().downcast_ref::<B>()?;
        Some(f(typed))
    })
}

/// Returns the registered kind id of the currently open viewer, if any.
#[must_use]
pub fn viewer_kind_id(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> Option<&'static str> {
    view.read_with(cx, |view, _| view.viewer.as_ref()?.kind_id())
}

/// Reports whether the active viewer body is the built-in text editor.
#[must_use]
pub fn viewer_has_editor(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> bool {
    view.read_with(cx, |view, _| {
        view.viewer
            .as_ref()
            .and_then(|viewer| viewer.body_ref())
            .is_some_and(is_editor)
    })
}

/// Returns the current number of live viewer documents tracked in the footprint tally.
#[must_use]
pub fn viewer_documents_held(cx: &mut TestAppContext) -> u64 {
    cx.read(|cx| read_tally(&VIEWER_DOCUMENTS, cx).items)
}

/// Returns the current number of uploaded non-chrome GPU images tracked in the footprint tally.
#[must_use]
pub fn gpu_images_held(cx: &mut TestAppContext) -> u64 {
    cx.read(|cx| {
        let tile = crate::chrome_texture::stats(cx);
        assert!(
            tile.live_tiles <= 1,
            "chrome texture cache exceeded 1 live tile: {}",
            tile.live_tiles
        );
        read_tally(&GPU_IMAGES, cx)
            .items
            .saturating_sub(tile.live_tiles as u64)
    })
}

/// Returns the items of the currently open viewer menu (such as the Alt+V View menu), if open.
#[must_use]
pub fn viewer_menu_items(
    cx: &mut TestAppContext,
    view: &Entity<NavoWindow>,
) -> Option<Vec<MenuItem>> {
    view.read_with(cx, |view, cx| {
        let menu = view.viewer_menu_view()?;
        Some(menu.read(cx).menu().items.clone())
    })
}

/// Returns the command-palette entries currently offered by `view` (including active viewer toggles).
#[must_use]
pub fn palette_entries(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> Vec<CommandEntry> {
    view.read_with(cx, |view, _| view.palette_entries())
}

fn cursor_name(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> Option<String> {
    view.read_with(cx, |view, _| {
        let tab = view.browser.state().active_tab();
        tab.listing()?
            .get(tab.view().cursor)
            .map(|entry| entry.name.clone())
    })
}

/// Moves the active pane cursor onto the entry named `name`.
pub fn cursor_to(
    cx: &mut TestAppContext,
    (window, view): (AnyWindowHandle, &Entity<NavoWindow>),
    name: &str,
) {
    press(cx, window, view, "home");
    let mut found = false;
    for _ in 0..64 {
        if cursor_name(cx, view).as_deref() == Some(name) {
            found = true;
            break;
        }
        press(cx, window, view, "down");
    }
    assert!(found, "{name} is not in the list");
}

/// Applies a single-command keymap overlay on top of the built-in keymap.
pub fn rebind(cx: &mut TestAppContext, command: &str, keys: &str) {
    rebind_all(cx, &[(command, keys)]);
}
