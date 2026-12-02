//! View-menu (Alt+V) and Rich-inspector integration checks for automotive viewers.

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext as _, TestAppContext};
use navo_ui::test_support::{viewer_open, visible};

use super::helpers::{ViewRig, bottom_keys, press_key, run_item};

fn table_rows(preset: usize, inspector: bool) -> Vec<(String, bool)> {
    let presets = ["Simple", "Rich", "Custom"]
        .iter()
        .enumerate()
        .map(|(at, label)| ((*label).to_owned(), at == preset));
    presets
        .chain([
            (String::new(), false),
            ("Open the inspector".to_owned(), inspector),
            (String::new(), false),
            ("Keep as default".to_owned(), false),
            ("Reset to defaults".to_owned(), false),
        ])
        .collect()
}

fn layout_rows(preset: usize, on: bool) -> Vec<(String, bool)> {
    let mut rows = table_rows(preset, on);
    let parts = [
        "Memory strip",
        "Used and free bars",
        "Who uses the flash",
        "Row bars",
    ];
    rows.splice(5..5, parts.map(|part| (part.to_owned(), on)));
    rows
}

fn elf_rig(cx: &mut TestAppContext) -> ViewRig {
    let bytes = navo_automotive::elf_sample::demo().expect("the demo builds");
    ViewRig::open(cx, ("a.elf", "b.elf"), &bytes)
}

fn click(rig: &ViewRig, cx: &mut TestAppContext, id: (&'static str, usize)) {
    cx.update_window(rig.window, |_, window, cx| window.click(id, cx))
        .expect("window");
    rig.settle(cx);
}

fn choose_rich(rig: &ViewRig, cx: &mut TestAppContext) {
    rig.press(cx, "alt-v");
    run_item(cx, rig.window, "Rich");
    press_key(cx, rig.window, "escape");
    press_key(cx, rig.window, "escape");
    rig.settle(cx);
    assert!(rig.menu_items(cx).is_none());
    assert!(viewer_open(cx, &rig.view));
}

#[gpui_kit::test]
fn alt_v_opens_the_view_menu_in_the_elf_view(cx: &mut TestAppContext) {
    let rig = elf_rig(cx);
    rig.press(cx, "alt-v");
    assert_eq!(rig.rows(cx), layout_rows(0, false));
    run_item(cx, rig.window, "Rich");
    assert_eq!(rig.rows(cx), layout_rows(1, true));
}

#[gpui_kit::test]
fn the_inspector_opens_by_itself_in_rich_when_an_elf_symbol_is_picked(cx: &mut TestAppContext) {
    let rig = elf_rig(cx);
    click(&rig, cx, ("elf-row", 1));
    assert!(!visible(cx, rig.window, "elf-inspector"));
    choose_rich(&rig, cx);
    rig.press(cx, "ctrl-home");
    rig.settle(cx);
    click(&rig, cx, ("elf-row", 2));
    assert!(visible(cx, rig.window, "elf-inspector"));
}

#[gpui_kit::test]
fn the_elf_bar_lists_the_view_key(cx: &mut TestAppContext) {
    let elf = elf_rig(cx);
    assert!(bottom_keys(cx, elf.window).contains(&"Alt+V View".to_owned()));
}
