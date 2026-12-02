//! View-menu parts and drawer integration tests for `P3d` (`memory`) and `P3e` (`trace`).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use navo_fs::FakeFs;
use navo_ui::settings::{Change, Field, Value, Values};
use navo_ui::test_support::{
    Log, Setup, hooks, open_options, options_with, press, redraw, settle, viewer_open, visible,
};
use navo_ui::window_view::{Kinds, NavoWindow, SaveReport, SettingsHooks, StartOptions};

use crate::register;

const MEMORY: &[u8] = b":020000040800F2
:10000000000102030405060708090A0B0C0D0E0F78
:10001000101112131415161718191A1B1C1D1E1F68
:10010000202122232425262728292A2B2C2D2E2F77
:0400000508000131BD
:00000001FF
";

struct Rig {
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
    saved: Arc<Mutex<Vec<Change>>>,
}

fn two_files(first: &str, second: &str, len: u64) -> Arc<FakeFs> {
    let fs = FakeFs::new();
    fs.add_folder("home/docs");
    fs.add_file(&format!("home/{first}"), len);
    fs.add_file(&format!("home/{second}"), len);
    fs.add_folder("dest");
    Arc::new(fs)
}

fn rig(cx: &mut TestAppContext, names: (&str, &str), bytes: &[u8]) -> Rig {
    let fs = two_files(names.0, names.1, bytes.len() as u64);
    let files = hooks(Setup::new(bytes.to_vec()), &Log::default());
    let saved: Arc<Mutex<Vec<Change>>> = Arc::default();
    let stored = Arc::new(Mutex::new(Values::default()));
    let log = saved.clone();
    let (settings, _news) = SettingsHooks {
        values: Values::default(),
        save: Arc::new(move |changes| {
            log.lock().expect("saved").extend_from_slice(changes);
            let mut stored = stored.lock().expect("stored");
            *stored = changes
                .iter()
                .fold(stored.clone(), |all, one| all.with(one));
            SaveReport::saved(stored.clone())
        }),
        ..SettingsHooks::none()
    }
    .channel();
    let options = StartOptions {
        settings,
        ..options_with(fs, files, register(Kinds::builtin(), true))
    };
    let (window, view) = open_options(cx, options);
    let rig = Rig {
        window,
        view,
        saved,
    };
    rig.press(cx, "down");
    rig.press(cx, "f3");
    rig.settle(cx);
    rig
}

impl Rig {
    fn press(&self, cx: &mut TestAppContext, key: &str) {
        press(cx, self.window, &self.view, key);
    }

    fn settle(&self, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx, &self.view);
        redraw(cx, self.window);
        settle(cx, &self.view);
        redraw(cx, self.window);
    }

    fn menu_labels(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            if window.try_find("context-menu").is_none() {
                return Vec::new();
            }
            let mut root = window.within("context-menu");
            let level = root.within(("menu-level", 0usize));
            (0usize..)
                .map_while(|index| level.try_find(("menu-row", index)))
                .map(|row| row.label().unwrap_or("-").to_owned())
                .collect()
        })
        .expect("window")
    }

    fn saved(&self) -> Vec<Change> {
        self.saved.lock().expect("saved").clone()
    }
}

fn press_key(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press(key, cx);
    })
    .expect("window");
    cx.run_until_parked();
    redraw(cx, window);
}

fn run_item(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) {
    cx.update_window(window, |_, window, cx| window.input(text, cx))
        .expect("window");
    cx.run_until_parked();
    press_key(cx, window, "enter");
}

#[gpui_kit::test]
fn the_automotive_view_menu_shows_its_preset_and_a_toggle_makes_it_custom(cx: &mut TestAppContext) {
    let rig = rig(cx, ("a.hex", "b.hex"), MEMORY);
    rig.press(cx, "alt-v");
    assert_eq!(
        rig.menu_labels(cx),
        [
            "Simple",
            "Rich",
            "Custom",
            "-",
            "Open the inspector",
            "Memory strip",
            "Charts",
            "Row bars",
            "-",
            "Keep as default",
            "Reset to defaults",
        ]
    );
    run_item(cx, rig.window, "Rich");
    press_key(cx, rig.window, "escape");
    run_item(cx, rig.window, "Charts");
    assert_eq!(rig.saved(), []);
    press_key(cx, rig.window, "escape");
    run_item(cx, rig.window, "Keep as default");
    rig.settle(cx);
    assert_eq!(
        rig.saved(),
        [
            Change {
                field: Field::AutomotiveInspector,
                value: Value::Flag(true),
            },
            Change {
                field: Field::AutomotiveMemoryStrip,
                value: Value::Flag(true),
            },
            Change {
                field: Field::AutomotiveUsageBars,
                value: Value::Flag(true),
            },
            Change {
                field: Field::AutomotiveWhoUses,
                value: Value::Flag(true),
            },
            Change {
                field: Field::AutomotiveRowBars,
                value: Value::Flag(true),
            },
            Change {
                field: Field::AutomotivePreset,
                value: Value::Pick(2),
            },
        ]
    );
}

#[gpui_kit::test]
fn the_inspector_part_opens_the_inspector_on_pick_in_this_viewer(cx: &mut TestAppContext) {
    let rig = rig(cx, ("a.hex", "b.hex"), MEMORY);
    rig.press(cx, "alt-v");
    run_item(cx, rig.window, "Open the inspector");
    press_key(cx, rig.window, "escape");
    press_key(cx, rig.window, "escape");
    rig.press(cx, "ctrl-b");
    rig.press(cx, "enter");
    rig.settle(cx);
    assert!(visible(cx, rig.window, "memory-inspector"));
}

#[gpui_kit::test]
fn ctrl_b_and_ctrl_i_open_the_memory_drawers_and_escape_closes_the_top_one(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx, ("a.hex", "b.hex"), MEMORY);
    rig.press(cx, "ctrl-b");
    rig.settle(cx);
    assert!(visible(cx, rig.window, "memory-navigator"));
    rig.press(cx, "ctrl-i");
    rig.settle(cx);
    assert!(visible(cx, rig.window, "memory-inspector"));
    rig.press(cx, "escape");
    rig.settle(cx);
    assert!(!visible(cx, rig.window, "memory-inspector"));
    assert!(visible(cx, rig.window, "memory-navigator"));
    rig.press(cx, "escape");
    rig.settle(cx);
    assert!(!visible(cx, rig.window, "memory-navigator"));
    assert!(viewer_open(cx, &rig.view));
    rig.press(cx, "escape");
    assert!(!viewer_open(cx, &rig.view));
}

#[gpui_kit::test]
fn rich_then_custom_in_the_menu_keeps_every_automotive_part_shown(cx: &mut TestAppContext) {
    let rig = rig(cx, ("a.hex", "b.hex"), MEMORY);
    rig.press(cx, "alt-v");
    run_item(cx, rig.window, "Rich");
    press_key(cx, rig.window, "escape");
    run_item(cx, rig.window, "Custom");
    press_key(cx, rig.window, "escape");
    run_item(cx, rig.window, "Keep as default");
    rig.settle(cx);
    assert_eq!(
        rig.saved(),
        [
            Change {
                field: Field::AutomotiveInspector,
                value: Value::Flag(true),
            },
            Change {
                field: Field::AutomotiveMemoryStrip,
                value: Value::Flag(true),
            },
            Change {
                field: Field::AutomotiveCharts,
                value: Value::Flag(true),
            },
            Change {
                field: Field::AutomotiveUsageBars,
                value: Value::Flag(true),
            },
            Change {
                field: Field::AutomotiveWhoUses,
                value: Value::Flag(true),
            },
            Change {
                field: Field::AutomotiveRowBars,
                value: Value::Flag(true),
            },
            Change {
                field: Field::AutomotivePreset,
                value: Value::Pick(2),
            },
        ]
    );
}

fn trace_rig(cx: &mut TestAppContext) -> Rig {
    let rig = rig(cx, ("a.asc", "b.asc"), super::can_trace::LOG.as_bytes());
    rig.settle(cx);
    rig.settle(cx);
    rig
}

fn click(rig: &Rig, cx: &mut TestAppContext, id: (&'static str, usize)) {
    cx.update_window(rig.window, |_, window, cx| window.click(id, cx))
        .expect("window");
    rig.settle(cx);
}

fn choose_rich(rig: &Rig, cx: &mut TestAppContext) {
    rig.press(cx, "alt-v");
    run_item(cx, rig.window, "Rich");
    press_key(cx, rig.window, "escape");
    press_key(cx, rig.window, "escape");
    rig.settle(cx);
    assert!(rig.menu_labels(cx).is_empty());
    assert!(viewer_open(cx, &rig.view));
}

fn bottom_keys(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    (0usize..16)
        .filter_map(|index| {
            cx.update_window(window, |_, window, _| {
                window
                    .try_find(("fkey", index))
                    .and_then(|found| found.label().map(str::to_owned))
            })
            .ok()
            .flatten()
        })
        .collect()
}

#[gpui_kit::test]
fn alt_v_opens_the_view_menu_in_the_can_trace_view(cx: &mut TestAppContext) {
    let rig = trace_rig(cx);
    rig.press(cx, "alt-v");
    assert_eq!(
        rig.menu_labels(cx),
        [
            "Simple",
            "Rich",
            "Custom",
            "-",
            "Open the inspector",
            "-",
            "Keep as default",
            "Reset to defaults",
        ]
    );
    run_item(cx, rig.window, "Open the inspector");
    press_key(cx, rig.window, "escape");
    run_item(cx, rig.window, "Keep as default");
    rig.settle(cx);
    assert_eq!(
        rig.saved(),
        [
            Change {
                field: Field::AutomotivePreset,
                value: Value::Pick(2),
            },
            Change {
                field: Field::AutomotiveInspector,
                value: Value::Flag(true),
            },
        ]
    );
}

#[gpui_kit::test]
fn the_inspector_opens_by_itself_in_rich_when_a_trace_frame_is_picked(cx: &mut TestAppContext) {
    let rig = trace_rig(cx);
    click(&rig, cx, ("trace-row", 1));
    assert!(!visible(cx, rig.window, "trace-inspector"));
    choose_rich(&rig, cx);
    click(&rig, cx, ("trace-row", 2));
    assert!(visible(cx, rig.window, "trace-inspector"));
}

#[gpui_kit::test]
fn the_trace_bar_lists_the_view_key(cx: &mut TestAppContext) {
    let trace = trace_rig(cx);
    assert!(bottom_keys(cx, trace.window).contains(&"Alt+V View".to_owned()));
}
