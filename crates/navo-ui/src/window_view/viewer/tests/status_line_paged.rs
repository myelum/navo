//! The F3 status line under the large text view and the hex view, and where its pickers open.
//! Drives the real window with clicks and keys against fake and temp-file hooks.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::hex_edit::disk_hex_hooks;
use super::{Setup, mixed, paged_window, redraw, text_of, visible, window_with};
use crate::window_view::NavoWindow;
use crate::window_view::tests::{fake, press, settle};
use crate::window_view::viewer::Kinds;

fn click(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<NavoWindow>,
    id: &'static str,
) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .expect("window");
    settle(cx, view);
    redraw(cx, window);
}

fn lines(count: usize) -> Vec<u8> {
    (1..=count)
        .map(|line| format!("line {line}\n"))
        .collect::<String>()
        .into_bytes()
}

#[gpui_kit::test]
fn a_large_text_file_shows_its_line_and_the_line_count(cx: &mut TestAppContext) {
    let (window, view) = paged_window(cx, Setup::huge(lines(1_500)));
    redraw(cx, window);
    assert_eq!(text_of(cx, window, "status-state"), "Read-only");
    assert_eq!(text_of(cx, window, "status-position"), "Line 1 of 1,500");
    // Auto highlights plain text with the log rules in this view.
    assert_eq!(text_of(cx, window, "viewer-language"), "Log");
    assert!(visible(cx, window, "viewer-encoding"));
    assert!(!visible(cx, window, "paged-index"), "the count shows once");
    for _ in 0..3 {
        press(cx, window, &view, "down");
    }
    redraw(cx, window);
    assert_eq!(text_of(cx, window, "status-position"), "Line 4 of 1,500");
    click(cx, window, &view, "status-position");
    assert!(visible(cx, window, "paged-bar"), "go to line opens");
}

#[gpui_kit::test]
fn a_large_file_without_an_index_shows_no_line_number(cx: &mut TestAppContext) {
    let setup = Setup {
        index_fails: true,
        ..Setup::huge(lines(50))
    };
    let (window, _view) = paged_window(cx, setup);
    redraw(cx, window);
    assert_eq!(text_of(cx, window, "status-state"), "Read-only");
    assert!(!visible(cx, window, "status-position"));
}

#[gpui_kit::test]
fn the_hex_view_shows_the_offset_mode_and_size(cx: &mut TestAppContext) {
    let (window, view) = paged_window(cx, Setup::new(mixed(4096)));
    redraw(cx, window);
    assert_eq!(text_of(cx, window, "status-state"), "Read-only");
    assert_eq!(text_of(cx, window, "status-position"), "Offset 0x0000 (0)");
    assert_eq!(text_of(cx, window, "status-mode"), "Bytes");
    assert_eq!(text_of(cx, window, "status-size"), "4.0 KB");
    press(cx, window, &view, "down");
    redraw(cx, window);
    assert_eq!(text_of(cx, window, "status-position"), "Offset 0x0010 (16)");
    click(cx, window, &view, "status-position");
    assert!(visible(cx, window, "paged-bar"), "go to offset opens");
    press(cx, window, &view, "escape");
    click(cx, window, &view, "status-state");
    assert_eq!(text_of(cx, window, "status-state"), "Editing");
    assert_eq!(text_of(cx, window, "status-mode"), "Overwrite");
    press(cx, window, &view, "f");
    redraw(cx, window);
    assert_eq!(text_of(cx, window, "status-state"), "Unsaved");
}

/// Opens a 512-byte temp file in the hex view and types `FF` over its first byte.
fn edited_hex_file(
    cx: &mut TestAppContext,
) -> (
    AnyWindowHandle,
    Entity<NavoWindow>,
    PathBuf,
    tempfile::TempDir,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("image.bin");
    fs::write(&path, vec![0u8; 512]).expect("write fixture");
    let (window, view) = window_with(cx, fake(), disk_hex_hooks(path.clone()), Kinds::builtin());
    press(cx, window, &view, "down");
    press(cx, window, &view, "f3");
    redraw(cx, window);
    press(cx, window, &view, "ctrl-e");
    press(cx, window, &view, "f");
    press(cx, window, &view, "f");
    redraw(cx, window);
    (window, view, path, dir)
}

#[gpui_kit::test]
fn clicking_unsaved_saves_the_hex_edit_and_says_so_once(cx: &mut TestAppContext) {
    let (window, view, path, _dir) = edited_hex_file(cx);
    click(cx, window, &view, "status-state");
    assert_eq!(fs::read(&path).expect("saved")[0], 0xFF);
    assert!(text_of(cx, window, "status-state").starts_with("Saved "));
    assert!(!visible(cx, window, "paged-status"), "no second Saved");
}

#[gpui_kit::test]
fn clicking_unsaved_never_overwrites_a_hex_file_changed_on_disk(cx: &mut TestAppContext) {
    let (window, view, path, _dir) = edited_hex_file(cx);
    let newer = vec![0x99u8; 512];
    fs::write(&path, &newer).expect("external write");
    fs::File::options()
        .write(true)
        .open(&path)
        .expect("open for mtime")
        .set_modified(SystemTime::now() + Duration::from_secs(120))
        .expect("set mtime");
    for _ in 0..2 {
        click(cx, window, &view, "status-state");
        assert_eq!(fs::read(&path).expect("newer file untouched"), newer);
        assert_eq!(text_of(cx, window, "status-state"), "Unsaved");
        assert!(text_of(cx, window, "paged-status").contains("Changed on disk"));
    }
}

/// How far the open menu reaches below the top of the status line.
fn menu_over_the_line(cx: &mut TestAppContext, window: AnyWindowHandle) -> f32 {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let line = window.find("status-line").bounds().top();
        let menu = window.within("context-menu");
        let bottom = menu.find(("menu-level", 0usize)).bounds().bottom();
        f32::from(bottom - line).max(0.)
    })
    .expect("window")
}

#[gpui_kit::test]
fn the_pickers_open_above_the_line(cx: &mut TestAppContext) {
    let (window, view) = paged_window(cx, Setup::new(lines(50)));
    redraw(cx, window);
    for id in ["viewer-encoding", "viewer-language"] {
        click(cx, window, &view, id);
        assert_eq!(menu_over_the_line(cx, window), 0., "editor {id}");
        press(cx, window, &view, "escape");
        redraw(cx, window);
    }
    press(cx, window, &view, "ctrl-shift-e");
    redraw(cx, window);
    assert_eq!(menu_over_the_line(cx, window), 0., "from the keyboard");
}

#[gpui_kit::test]
fn the_pickers_of_a_large_file_open_above_the_line(cx: &mut TestAppContext) {
    let (window, view) = paged_window(cx, Setup::huge(lines(50)));
    redraw(cx, window);
    for id in ["viewer-encoding", "viewer-language"] {
        click(cx, window, &view, id);
        assert_eq!(menu_over_the_line(cx, window), 0., "large {id}");
        press(cx, window, &view, "escape");
        redraw(cx, window);
    }
}
