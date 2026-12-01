//! The F3 status line under the editor: what it shows, what each item does, and that items stay put.
//! Drives the real window with clicks and keys against fake file hooks.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, InputEvent as _, Modifiers,
    MouseButton, MouseDownEvent, MouseUpEvent, Pixels, TestAppContext,
};
use navo_core::encoding::TextEncoding;

use super::save::{Disk, Shared, disk_hooks};
use super::structured::open_named;
use super::{Setup, editor_of, redraw, text_of, text_window, window_with};
use crate::window_view::NavoWindow;
use crate::window_view::tests::{fake, press, settle, type_in};
use crate::window_view::viewer::{FileHooks, FileStamp, FileText, Head, Kinds};

/// The items whose place must not change when their values do.
const STEADY: [&str; 5] = [
    "status-state",
    "status-position",
    "status-eol",
    "viewer-encoding",
    "viewer-language",
];

/// Opens `a.txt` of `disk` in the F3 editor, read-only.
fn open_disk(cx: &mut TestAppContext, text: &str) -> (AnyWindowHandle, Entity<NavoWindow>, Shared) {
    let disk = Shared::new(Mutex::new(Disk {
        text: text.to_owned(),
        stamp: 1,
        ..Disk::default()
    }));
    let (window, view) = window_with(cx, fake(), disk_hooks(&disk), Kinds::builtin());
    press(cx, window, &view, "down");
    press(cx, window, &view, "f3");
    redraw(cx, window);
    (window, view, disk)
}

fn click(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<NavoWindow>,
    id: impl Into<ElementId>,
) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .expect("window");
    settle(cx, view);
    redraw(cx, window);
}

fn bounds_of(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    id: impl Into<ElementId>,
) -> Bounds<Pixels> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).bounds()
    })
    .expect("window")
}

fn places(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<Bounds<Pixels>> {
    STEADY.iter().map(|id| bounds_of(cx, window, *id)).collect()
}

fn has_menu(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> bool {
    view.read_with(cx, |view, _| {
        view.viewer
            .as_ref()
            .is_some_and(|viewer| viewer.menu.is_some())
    })
}

fn cursor(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> usize {
    let editor = editor_of(cx, view).expect("the text editor is open");
    editor.read_with(cx, |state, _| state.cursor())
}

#[gpui_kit::test]
fn the_line_shows_the_cursor_and_the_file(cx: &mut TestAppContext) {
    let encoding = TextEncoding {
        bom: true,
        ..TextEncoding::default()
    };
    let hooks = FileHooks {
        head: Arc::new(|_| {
            Ok(Head {
                bytes: b"one\r\ntwo\r\n".to_vec(),
                len: 10,
            })
        }),
        read: Arc::new(move |_| {
            Ok(FileText {
                crlf: true,
                encoding,
                stamp: Some(FileStamp {
                    len: 10,
                    modified_ms: 1,
                }),
                ..FileText::plain("one\ntwo\n")
            })
        }),
        ..FileHooks::none()
    };
    let (window, view) = window_with(cx, fake(), hooks, Kinds::builtin());
    press(cx, window, &view, "down");
    press(cx, window, &view, "f3");
    redraw(cx, window);
    assert_eq!(text_of(cx, window, "status-state"), "Read-only");
    assert_eq!(text_of(cx, window, "status-position"), "Ln 1, Col 1");
    assert_eq!(text_of(cx, window, "status-eol"), "CRLF");
    assert_eq!(text_of(cx, window, "viewer-encoding"), encoding.label());
    assert_eq!(
        text_of(cx, window, "viewer-language"),
        "Log",
        "a .txt is coloured as a log; the line names what the picker checks"
    );
    press(cx, window, &view, "down");
    press(cx, window, &view, "right");
    redraw(cx, window);
    assert_eq!(text_of(cx, window, "status-position"), "Ln 2, Col 2");
}

#[gpui_kit::test]
fn the_state_follows_editing_and_saving(cx: &mut TestAppContext) {
    let (window, view, _disk) = open_disk(cx, "hello\n");
    assert_eq!(text_of(cx, window, "status-state"), "Read-only");
    press(cx, window, &view, "ctrl-e");
    redraw(cx, window);
    assert_eq!(text_of(cx, window, "status-state"), "Editing");
    type_in(cx, window, &view, "x");
    redraw(cx, window);
    assert_eq!(text_of(cx, window, "status-state"), "Unsaved");
    press(cx, window, &view, "ctrl-s");
    redraw(cx, window);
    let at = crate::format::clock_in(2, &chrono::Local).expect("a time");
    assert_eq!(text_of(cx, window, "status-state"), format!("Saved {at}"));
    type_in(cx, window, &view, "y");
    redraw(cx, window);
    assert_eq!(text_of(cx, window, "status-state"), "Unsaved");
}

#[gpui_kit::test]
fn clicking_the_state_starts_editing_then_saves(cx: &mut TestAppContext) {
    let (window, view, disk) = open_disk(cx, "hello\n");
    click(cx, window, &view, "status-state");
    assert_eq!(text_of(cx, window, "status-state"), "Editing");
    type_in(cx, window, &view, "x");
    click(cx, window, &view, "status-state");
    assert_eq!(disk.lock().expect("disk").text, "xhello\n");
    assert!(text_of(cx, window, "status-state").starts_with("Saved "));
    type_in(cx, window, &view, "y");
    assert_eq!(
        super::editor_text(cx, &view),
        "xyhello\n",
        "typing goes on in the editor after a click"
    );
}

#[gpui_kit::test]
fn a_double_click_never_overwrites_a_file_changed_on_disk(cx: &mut TestAppContext) {
    let (window, view, disk) = open_disk(cx, "hello\n");
    press(cx, window, &view, "ctrl-e");
    type_in(cx, window, &view, "x");
    {
        let mut disk = disk.lock().expect("disk");
        (disk.text, disk.stamp) = ("theirs\n".to_owned(), 7);
    }
    let at = bounds_of(cx, window, "status-state").center();
    for click_count in [1, 2] {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let down = MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count,
                first_mouse: false,
            };
            window.dispatch_event(down.to_platform_input(), cx);
            let up = MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count,
            };
            window.dispatch_event(up.to_platform_input(), cx);
        })
        .expect("window");
        settle(cx, &view);
        redraw(cx, window);
    }
    assert!(text_of(cx, window, "viewer-message").starts_with("Changed on disk"));
    assert_eq!(text_of(cx, window, "status-state"), "Unsaved");
    let disk = disk.lock().expect("disk");
    assert_eq!((disk.writes, disk.text.as_str()), (0, "theirs\n"));
}

#[gpui_kit::test]
fn each_value_opens_its_picker_or_bar(cx: &mut TestAppContext) {
    let (window, view, _) = text_window(cx, Setup::new(b"one\ntwo\n".to_vec()));
    click(cx, window, &view, "status-position");
    assert!(super::visible(cx, window, "editor-go-to"));
    press(cx, window, &view, "escape");
    click(cx, window, &view, "viewer-encoding");
    assert!(has_menu(cx, &view), "the encoding picker");
    press(cx, window, &view, "escape");
    click(cx, window, &view, "viewer-language");
    assert!(has_menu(cx, &view), "the language picker");
}

#[gpui_kit::test]
fn line_ends_are_greyed_until_editing(cx: &mut TestAppContext) {
    let (window, view, _) = text_window(cx, Setup::new(b"one\ntwo\n".to_vec()));
    click(cx, window, &view, "status-eol");
    assert!(!has_menu(cx, &view), "greyed while read-only");
    press(cx, window, &view, "ctrl-e");
    click(cx, window, &view, "status-eol");
    assert!(has_menu(cx, &view), "the picker with Line endings");
}

#[gpui_kit::test]
fn clicking_the_problem_count_goes_to_the_problem(cx: &mut TestAppContext) {
    let (window, view, _) = open_named(cx, "doc.json", Setup::new(br#"{"a":1,}"#.to_vec()));
    press(cx, window, &view, "1");
    press(cx, window, &view, "ctrl-e");
    cx.executor().advance_clock(Duration::from_millis(250));
    settle(cx, &view);
    redraw(cx, window);
    assert_eq!(text_of(cx, window, "lint-count"), "1 error");
    assert_eq!(cursor(cx, &view), 0);
    click(cx, window, &view, "status-problems");
    assert!(cursor(cx, &view) > 0, "the cursor is on the problem");
}

#[gpui_kit::test]
fn items_stay_put_when_their_values_change(cx: &mut TestAppContext) {
    let long = format!("{}\n", "word ".repeat(300)).repeat(3);
    let (window, view, _) = open_disk(cx, &long);
    let before = places(cx, window);
    for key in ["ctrl-e", "ctrl-end", "up", "end"] {
        press(cx, window, &view, key);
    }
    assert_eq!(places(cx, window), before, "editing, cursor far right");
    type_in(cx, window, &view, "x");
    assert_eq!(places(cx, window), before, "unsaved");
    press(cx, window, &view, "ctrl-s");
    assert_eq!(places(cx, window), before, "saved");
}

#[gpui_kit::test]
fn the_facts_show_once_in_the_line_at_the_bottom(cx: &mut TestAppContext) {
    let (window, view, _) = text_window(cx, Setup::new(b"one\n".to_vec()));
    let line = bounds_of(cx, window, "status-line");
    let card = view.read_with(cx, |view, _| {
        view.viewer.as_ref().expect("viewer").bounds.get()
    });
    assert_eq!(line.bottom(), card.bottom());
    for id in ["viewer-encoding", "viewer-language"] {
        let item = bounds_of(cx, window, id);
        assert!(line.contains(&item.center()), "{id} is in the status line");
    }
}

#[gpui_kit::test]
fn a_failed_reread_leaves_no_stale_line(cx: &mut TestAppContext) {
    let disk = Shared::new(Mutex::new(Disk {
        text: "one\n".to_owned(),
        stamp: 1,
        ..Disk::default()
    }));
    let is_gone = Arc::new(AtomicBool::new(false));
    let mut hooks = disk_hooks(&disk);
    let (read, gone) = (hooks.read.clone(), is_gone.clone());
    hooks.read = Arc::new(move |location| {
        if gone.load(Ordering::SeqCst) {
            Err("The file is gone.".to_owned())
        } else {
            read(location)
        }
    });
    let (window, view) = window_with(cx, fake(), hooks, Kinds::builtin());
    press(cx, window, &view, "down");
    press(cx, window, &view, "f3");
    redraw(cx, window);
    assert!(super::visible(cx, window, "status-line"));
    is_gone.store(true, Ordering::SeqCst);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.reload_kind(window, cx));
    })
    .expect("window");
    settle(cx, &view);
    redraw(cx, window);
    assert!(
        !super::visible(cx, window, "status-line"),
        "no facts for a file that failed to load"
    );
}

#[gpui_kit::test]
fn the_line_stays_while_the_file_is_read_again(cx: &mut TestAppContext) {
    let (window, view, _) = text_window(cx, Setup::new(b"one\n".to_vec()));
    let before = places(cx, window);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.reload_kind(window, cx));
        window.render_frame(cx);
        let loading = view.read(cx).viewer.as_ref().expect("viewer");
        assert!(loading.body.is_none(), "the file is being read");
        assert_eq!(window.find("status-position").label(), Some("Ln 1, Col 1"));
    })
    .expect("window");
    settle(cx, &view);
    redraw(cx, window);
    assert_eq!(places(cx, window), before);
}
