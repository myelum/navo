//! Ctrl+K offers a viewer's view toggles only while a kind that owns them is open.

use std::any::Any;
use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyView, AnyWindowHandle, AppContext as _, Entity, FocusHandle, Role, TestAppContext,
};

use super::structured::{fake_with, open_named};
use super::{Log, Setup, hooks, press_only, redraw, window_with};
use crate::commands::CommandSpec;
use crate::prelude::*;
use crate::window_view::NavoWindow;
use crate::window_view::tests::{press, settle};
use crate::window_view::viewer::{
    Attach, BodyKeys, CONTEXT, Kinds, Load, Loaded, Slot, Sniff, ViewerBody, ViewerKind,
};

const TOGGLES: [&str; 6] = [
    "view.opens_inspector",
    "view.memory_strip",
    "view.charts",
    "view.row_bars",
    "view.usage_bars",
    "view.who_uses",
];

const SYNTHETIC_TOGGLES: [CommandSpec; 2] = [
    CommandSpec {
        name: "view.opens_inspector",
        label: "cmd-view-opens-inspector",
        context: CONTEXT,
        action: Some("viewer::ToggleOpensInspector"),
    },
    CommandSpec {
        name: "view.memory_strip",
        label: "cmd-view-memory-strip",
        context: CONTEXT,
        action: Some("viewer::ToggleMemoryStrip"),
    },
];

struct SyntheticView {
    focus: FocusHandle,
}

impl Render for SyntheticView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().track_focus(&self.focus)
    }
}

struct SyntheticBody(Entity<SyntheticView>);

impl ViewerBody for SyntheticBody {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus.clone()
    }

    fn keys(&self, _: &App) -> BodyKeys {
        BodyKeys::Normal(Vec::new())
    }

    fn find_again(&self, _: bool, _: &mut Window, _: &mut App) {}

    fn set_note(&self, _: SharedString, _: &mut App) {}

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct SyntheticKind;

impl ViewerKind for SyntheticKind {
    fn id(&self) -> &'static str {
        "synthetic-toggles"
    }

    fn name(&self) -> &'static str {
        "Synthetic"
    }

    fn slot(&self) -> Slot {
        Slot::Rich
    }

    fn score(&self, sniff: &Sniff<'_>) -> u8 {
        if sniff.name == "synthetic.mock" {
            90
        } else {
            0
        }
    }

    fn load(&self, _: Load<'_>) -> Result<Loaded, String> {
        Ok(Box::new(()))
    }

    fn attach(
        &self,
        _: Attach,
        _: &mut Window,
        cx: &mut App,
    ) -> Result<Box<dyn ViewerBody>, String> {
        let view = cx.new(|cx| SyntheticView {
            focus: cx.focus_handle(),
        });
        Ok(Box::new(SyntheticBody(view)))
    }

    fn commands(&self) -> &'static [CommandSpec] {
        &SYNTHETIC_TOGGLES
    }
}

fn open_with_kinds(
    cx: &mut TestAppContext,
    name: &str,
    setup: Setup,
    kinds: Kinds,
) -> (AnyWindowHandle, Entity<NavoWindow>) {
    let len = setup.len.unwrap_or(setup.bytes.len() as u64);
    let log = Log::default();
    let files = hooks(setup, &log);
    let (window, view) = window_with(cx, fake_with(name, len), files, kinds);
    press(cx, window, &view, "down");
    press_only(cx, window, "f3");
    settle(cx, &view);
    redraw(cx, window);
    (window, view)
}

fn toggles(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> Vec<&'static str> {
    view.read_with(cx, |view, _| {
        view.palette_entries()
            .iter()
            .filter(|entry| entry.in_palette)
            .map(|entry| entry.spec.name)
            .filter(|name| TOGGLES.contains(name))
            .collect()
    })
}

fn rows(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let center = window.within("command-center");
        (0usize..)
            .map_while(|index| center.try_find(("command-center-row", index)))
            .filter(|row| row.role() != Some(Role::Heading))
            .filter_map(|row| row.label().map(str::to_owned))
            .collect()
    })
    .expect("window")
}

fn ask_for_memory_strip(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<NavoWindow>,
) -> Vec<String> {
    press(cx, window, view, "ctrl-k");
    cx.update_window(window, |_, window, cx| window.input(">memory strip", cx))
        .expect("window");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(100));
    settle(cx, view);
    rows(cx, window)
}

#[gpui_kit::test]
fn a_plain_text_file_offers_no_view_toggles(cx: &mut TestAppContext) {
    let (_, view, _) = open_named(cx, "notes.txt", Setup::new(b"hello\n".to_vec()));
    assert_eq!(toggles(cx, &view), Vec::<&str>::new());
}

#[gpui_kit::test]
fn ctrl_k_in_a_plain_text_viewer_lists_no_memory_strip_toggle(cx: &mut TestAppContext) {
    let (window, view, _) = open_named(cx, "notes.txt", Setup::new(b"hello\n".to_vec()));
    assert_eq!(
        ask_for_memory_strip(cx, window, &view),
        Vec::<String>::new()
    );
}

#[gpui_kit::test]
fn a_synthetic_kind_offers_only_its_own_view_toggles_in_palette_and_ctrl_k(
    cx: &mut TestAppContext,
) {
    let kinds = Kinds::builtin().with(SyntheticKind);
    let (window, view) = open_with_kinds(
        cx,
        "synthetic.mock",
        Setup::new(b"synthetic payload\n".to_vec()),
        kinds,
    );
    assert_eq!(
        toggles(cx, &view),
        ["view.opens_inspector", "view.memory_strip"]
    );
    assert_eq!(
        ask_for_memory_strip(cx, window, &view),
        ["Show or hide the memory strip"]
    );
}
