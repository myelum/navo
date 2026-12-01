use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Role, TestAppContext};
use navo_core::Location;

use super::{fake, open_options, options_for, press, settle, two_panes};
use crate::command_center::{
    Cancel, Group, Hit, HitSink, Notes, Request, ResultSource, Scope, Scopes, Target,
};
use crate::window_view::command_center::Update;
use crate::window_view::{Frecent, NavoWindow};

mod args;
mod coalesce;
mod content;
mod late;
mod modes;
mod open;
mod press_cost;
mod user;
mod viewer;

struct Fixed(Vec<Hit>);

impl ResultSource for Fixed {
    fn id(&self) -> &'static str {
        "fixed"
    }

    fn group(&self) -> Group {
        Group::Folders
    }

    fn scopes(&self) -> Scopes {
        Scopes::ALL
    }

    fn search(&self, request: &Request, sink: &HitSink, _: &Cancel) {
        for hit in &self.0 {
            sink.push(request.generation, hit.clone());
        }
    }
}

fn hit(title: &str, group: Group, target: Target) -> Hit {
    Hit {
        source: "fixed",
        group,
        title: title.to_owned().into(),
        detail: "".into(),
        score: 1_000,
        indices: Vec::new(),
        target,
        shortcut: None,
    }
}

struct Rig {
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
}

fn rig_with(cx: &mut TestAppContext, hits: Vec<Hit>) -> Rig {
    let fs = fake();
    let state = two_panes(&fs);
    let (window, view) = open_options(cx, options_for(fs, state));
    if !hits.is_empty() {
        view.update(cx, |view, _| {
            view.command_center.sources.push(Arc::new(Fixed(hits)));
        });
    }
    Rig { window, view }
}

fn rig(cx: &mut TestAppContext) -> Rig {
    rig_with(cx, Vec::new())
}

fn location(path: &str) -> Location {
    fake().location(path)
}

impl Rig {
    fn press(&self, cx: &mut TestAppContext, key: &str) {
        press(cx, self.window, &self.view, key);
    }

    fn type_query(&self, cx: &mut TestAppContext, text: &str) {
        cx.update_window(self.window, |_, window, cx| window.input(text, cx))
            .expect("window");
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(100));
        settle(cx, &self.view);
    }

    fn is_open(&self, cx: &mut TestAppContext) -> bool {
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        self.read(cx, |window| window.try_find("command-center").is_some())
    }

    fn read<R>(&self, cx: &mut TestAppContext, read: impl FnOnce(&mut gpui_kit::Window) -> R) -> R {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            read(window)
        })
        .expect("window")
    }

    fn rows(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.read(cx, |window| {
            let center = window.within("command-center");
            (0usize..)
                .map_while(|index| center.try_find(("command-center-row", index)))
                .map(|row| match (row.role(), row.label()) {
                    (Some(Role::Heading), Some(label)) => format!("# {label}"),
                    (_, label) => label.unwrap_or("-").to_owned(),
                })
                .collect()
        })
    }

    fn label(&self, cx: &mut TestAppContext, id: &'static str) -> Option<String> {
        self.read(cx, |window| {
            window
                .try_find(id)
                .and_then(|found| found.label().map(str::to_owned))
        })
    }

    fn selection(&self, cx: &mut TestAppContext) -> Option<usize> {
        self.view
            .read_with(cx, |view, _| view.command_center_selection())
    }

    fn pane_has_focus(&self, cx: &mut TestAppContext) -> bool {
        let view = self.view.clone();
        cx.update_window(self.window, |_, window, cx| {
            view.update(cx, |view, cx| {
                let pane = view.browser.state().focused_pane();
                view.handle(pane, cx).is_focused(window)
            })
        })
        .expect("window")
    }

    fn here(&self, cx: &mut TestAppContext) -> String {
        self.view.read_with(cx, |view, _| {
            view.browser
                .state()
                .active_tab()
                .location()
                .as_str()
                .to_owned()
        })
    }

    fn tab_count(&self, cx: &mut TestAppContext) -> usize {
        self.view.read_with(cx, |view, _| {
            let state = view.browser.state();
            state
                .pane(state.focused_pane())
                .map_or(0, |pane| pane.tabs().len())
        })
    }
}

#[gpui_kit::test]
fn ctrl_k_opens_and_closes_and_focus_returns_to_the_pane(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "ctrl-k");
    assert!(rig.is_open(cx));
    assert!(!rig.pane_has_focus(cx));
    rig.press(cx, "ctrl-k");
    assert!(!rig.is_open(cx));
    assert!(rig.pane_has_focus(cx));
}

#[gpui_kit::test]
fn an_empty_box_shows_only_the_prefix_hint(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "ctrl-k");
    assert_eq!(rig.rows(cx).len(), 1);
}

#[gpui_kit::test]
fn an_empty_box_lists_the_most_frecent_folders_under_recent(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let (dest, file) = (location("dest"), location("home/a.txt"));
    rig.view.update(cx, |view, _| {
        view.command_center.hooks.frecent = Arc::new(move |_| {
            vec![
                Frecent {
                    location: dest.as_str().to_owned(),
                    is_folder: true,
                    weight: 9.0,
                },
                Frecent {
                    location: file.as_str().to_owned(),
                    is_folder: false,
                    weight: 8.0,
                },
            ]
        });
    });
    rig.press(cx, "ctrl-k");
    settle(cx, &rig.view);
    let rows = rig.rows(cx);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(rows[0], "# Recent");
    assert!(rows[1].contains("dest"), "{rows:?}");
}

#[gpui_kit::test]
fn an_empty_box_lists_the_last_commands_before_the_folders(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let dest = location("dest");
    rig.view.update(cx, |view, _| {
        let hooks = &mut view.command_center.hooks;
        hooks.recent_commands = Arc::new(|_| {
            vec![
                "file_list::SwitchPane".to_owned(),
                "gone::Missing".to_owned(),
            ]
        });
        hooks.frecent = Arc::new(move |_| {
            vec![Frecent {
                location: dest.as_str().to_owned(),
                is_folder: true,
                weight: 9.0,
            }]
        });
    });
    rig.press(cx, "ctrl-k");
    settle(cx, &rig.view);
    let rows = rig.rows(cx);
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(rows[0], "# Recent");
    assert!(rows[1].contains("witch"), "{rows:?}");
    assert!(rows[2].contains("dest"), "{rows:?}");
}

#[gpui_kit::test]
fn typing_finds_commands_of_the_focused_file_list(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, "switch pane");
    let rows = rig.rows(cx);
    assert_eq!(rows.first().map(String::as_str), Some("# Top hit"));
    assert!(
        rows.iter().any(|row| row.starts_with("Switch pane")),
        "{rows:?}"
    );
}

#[gpui_kit::test]
fn typing_a_file_name_finds_it_in_the_folder_tree_of_the_active_pane(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, "report");
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !rig.rows(cx).iter().any(|row| row.starts_with("report.txt")) {
        assert!(std::time::Instant::now() < deadline, "{:?}", rig.rows(cx));
        cx.executor().advance_clock(Duration::from_millis(100));
        settle(cx, &rig.view);
    }
}

#[gpui_kit::test]
fn arrows_and_ctrl_down_up_move_the_selection(cx: &mut TestAppContext) {
    let folder = Target::Open {
        location: location("dest"),
        folder: true,
    };
    let rig = rig_with(cx, vec![hit("refuge", Group::Folders, folder)]);
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, "ref");
    let first = rig.selection(cx).expect("a row is selected");
    rig.press(cx, "down");
    let second = rig.selection(cx).expect("a row is selected");
    assert!(second > first);
    rig.press(cx, "up");
    assert_eq!(rig.selection(cx), Some(first));
    rig.press(cx, "ctrl-down");
    assert!(rig.selection(cx) > Some(first));
    rig.press(cx, "ctrl-up");
    assert_eq!(rig.selection(cx), Some(first));
}

#[gpui_kit::test]
fn enter_runs_the_action_on_the_pane_that_had_focus(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let before = rig
        .view
        .read_with(cx, |view, _| view.browser.state().focused_pane());
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, "switch pane");
    rig.press(cx, "enter");
    assert!(!rig.is_open(cx));
    let after = rig
        .view
        .read_with(cx, |view, _| view.browser.state().focused_pane());
    assert_ne!(before, after);
}

#[gpui_kit::test]
fn alt_enter_opens_a_folder_in_a_new_tab(cx: &mut TestAppContext) {
    let folder = Target::Open {
        location: location("dest"),
        folder: true,
    };
    let rig = rig_with(cx, vec![hit("destination", Group::Folders, folder)]);
    let tabs = rig.tab_count(cx);
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, "/dest");
    rig.press(cx, "alt-enter");
    assert!(!rig.is_open(cx));
    assert_eq!(rig.tab_count(cx), tabs + 1);
    assert_eq!(rig.here(cx), location("dest").as_str());
}

#[gpui_kit::test]
fn enter_on_a_folder_navigates_the_active_pane(cx: &mut TestAppContext) {
    let folder = Target::Open {
        location: location("dest"),
        folder: true,
    };
    let rig = rig_with(cx, vec![hit("destination", Group::Folders, folder)]);
    let tabs = rig.tab_count(cx);
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, "/dest");
    rig.press(cx, "enter");
    assert_eq!(rig.tab_count(cx), tabs);
    assert_eq!(rig.here(cx), location("dest").as_str());
}

#[gpui_kit::test]
fn escape_clears_the_query_then_closes(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, "switch");
    rig.press(cx, "escape");
    assert!(rig.is_open(cx));
    assert_eq!(rig.rows(cx).len(), 1);
    rig.press(cx, "escape");
    assert!(!rig.is_open(cx));
    assert!(rig.pane_has_focus(cx));
}

#[gpui_kit::test]
fn results_of_an_older_generation_are_dropped(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, "switch pane");
    let shown = rig.rows(cx);
    let generation = rig
        .view
        .read_with(cx, |view, _| view.command_center_generation())
        .expect("the box is open");
    let stale = hit(
        "Stale",
        Group::Commands,
        Target::Action("file_list::Refresh"),
    );
    cx.update_window(rig.window, |_, window, cx| {
        rig.view.update(cx, |view, cx| {
            let update = Update {
                generation: generation - 1,
                scope: Scope::Mixed,
                hits: vec![stale],
                notes: Notes::default(),
                settled: true,
            };
            view.receive_hits(update, window, cx);
        });
    })
    .expect("window");
    assert_eq!(rig.rows(cx), shown);
}

fn recording(cx: &mut TestAppContext, rig: &Rig) -> Arc<Mutex<Vec<String>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    rig.view.update(cx, |view, _| {
        view.command_center.hooks.record_command = Arc::new(move |name| {
            sink.lock().unwrap().push(name.to_owned());
        });
    });
    seen
}

#[gpui_kit::test]
fn running_a_command_from_the_box_records_its_use(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let seen = recording(cx, &rig);
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, "switch pane");
    rig.press(cx, "enter");
    cx.run_until_parked();
    assert_eq!(
        *seen.lock().unwrap(),
        vec!["file_list::SwitchPane".to_owned()]
    );
}

#[gpui_kit::test]
fn closing_without_running_and_running_a_folder_record_nothing(cx: &mut TestAppContext) {
    let rig = rig_with(
        cx,
        vec![hit("dest", Group::Folders, Target::GoTo(location("dest")))],
    );
    let seen = recording(cx, &rig);
    rig.press(cx, "ctrl-k");
    rig.press(cx, "escape");
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, "dest");
    rig.press(cx, "enter");
    cx.run_until_parked();
    assert!(seen.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn copy_full_path_from_the_box_copies_the_cursor_item_of_the_focused_pane(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "down");
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, "copy full path");
    rig.press(cx, "enter");
    cx.run_until_parked();
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(location("home/a.txt").as_str().to_owned()));
}

fn pressed_mode(rig: &Rig, cx: &mut TestAppContext) -> Vec<usize> {
    rig.read(cx, |window| {
        (0usize..4)
            .filter(|index| window.find(("command-center-mode", *index)).checked() == Some(true))
            .collect()
    })
}

#[gpui_kit::test]
fn tab_cycles_modes_and_shift_tab_reverses(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "ctrl-k");
    assert_eq!(pressed_mode(&rig, cx), [0]);
    for expected in [1, 2, 3, 0] {
        rig.press(cx, "tab");
        assert_eq!(pressed_mode(&rig, cx), [expected]);
    }
    for expected in [3, 2, 1, 0] {
        rig.press(cx, "shift-tab");
        assert_eq!(pressed_mode(&rig, cx), [expected]);
    }
}

#[gpui_kit::test]
fn the_command_prefix_selects_commands_and_tab_can_leave_it(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, ">switch pane");
    assert_eq!(pressed_mode(&rig, cx), [2]);
    assert!(
        rig.rows(cx)
            .iter()
            .any(|row| row.starts_with("Switch pane"))
    );
    rig.press(cx, "tab");
    assert_eq!(pressed_mode(&rig, cx), [3]);
}

#[gpui_kit::test]
fn collections_shows_no_results_and_does_not_search_or_run(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, "switch pane");
    let pane = rig
        .view
        .read_with(cx, |view, _| view.browser.state().focused_pane());
    rig.press(cx, "shift-tab");
    let generation = rig
        .view
        .read_with(cx, |view, _| view.command_center_generation());
    rig.type_query(cx, "more");
    assert_eq!(
        rig.view
            .read_with(cx, |view, _| view.command_center_generation()),
        generation
    );
    assert!(rig.rows(cx).is_empty());
    assert_eq!(
        rig.label(cx, "command-center-empty").as_deref(),
        Some("No collections yet")
    );
    rig.press(cx, "enter");
    assert!(rig.is_open(cx));
    assert_eq!(
        rig.view
            .read_with(cx, |view, _| view.browser.state().focused_pane()),
        pane
    );
}

#[gpui_kit::test]
fn clicking_a_mode_updates_its_pressed_state_and_keeps_typing_in_the_input(
    cx: &mut TestAppContext,
) {
    let rig = rig(cx);
    rig.press(cx, "ctrl-k");
    rig.read(cx, |_| ());
    cx.update_window(rig.window, |_, window, cx| {
        window.click(("command-center-mode", 2usize), cx);
    })
    .expect("window");
    settle(cx, &rig.view);
    assert_eq!(pressed_mode(&rig, cx), [2]);
    rig.type_query(cx, "switch pane");
    assert!(
        rig.rows(cx)
            .iter()
            .any(|row| row.starts_with("Switch pane"))
    );
    assert!(
        !rig.rows(cx)
            .iter()
            .any(|row| row == "# Folders" || row == "# Files")
    );
}

#[gpui_kit::test]
fn escape_clears_a_content_query_and_invalidates_its_preview(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "ctrl-k");
    rig.press(cx, "tab");
    rig.type_query(cx, "report");
    let generation = rig
        .view
        .read_with(cx, |view, _| view.command_center_generation());
    rig.press(cx, "escape");
    assert_eq!(
        rig.view
            .read_with(cx, |view, _| view.command_center_generation()),
        generation.map(|generation| generation + 1)
    );
    assert_eq!(pressed_mode(&rig, cx), [1]);
    assert!(rig.rows(cx).is_empty());
    assert_eq!(
        rig.view
            .read_with(cx, |view, cx| view.command_center_query(cx))
            .as_deref(),
        Some("")
    );
    rig.press(cx, "escape");
    assert!(!rig.is_open(cx));
}

#[gpui_kit::test]
fn layout_commands_appear_in_ctrl_k_and_save_opens_the_layout_prompt(cx: &mut TestAppContext) {
    let rig = rig(cx);
    for label in [
        "cmd-layout-split-right",
        "cmd-layout-split-below",
        "cmd-layout-close-pane",
        "cmd-layout-save",
    ] {
        rig.press(cx, "ctrl-k");
        let title = navo_l10n::tr(label);
        rig.type_query(cx, &format!(">{title}"));
        assert!(rig.rows(cx).iter().any(|row| row.starts_with(&title)));
        rig.press(cx, "enter");
        assert!(!rig.is_open(cx));
    }
    assert!(
        rig.view
            .read_with(cx, |view, _| view.tiles.presets.is_naming())
    );
}

#[gpui_kit::test]
fn typing_user_guide_lists_the_guide_command(cx: &mut TestAppContext) {
    let rig = rig(cx);
    rig.press(cx, "ctrl-k");
    rig.type_query(cx, "user guide");
    let rows = rig.rows(cx);
    assert!(
        rows.iter().any(|row| row.starts_with("User guide")),
        "{rows:?}"
    );
}
