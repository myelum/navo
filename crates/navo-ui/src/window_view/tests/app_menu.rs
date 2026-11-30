use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, px};

use super::{NavoWindow, StartOptions, fake, settle, two_panes};
use crate::app_menu::{Identity, Install, QuickSettings};
use crate::settings::{Change, Field, Value, Values};
use crate::tokens::{self, Density, Mode, ThemeChoice};
use crate::window_view::{
    AppMenuHooks, SaveReport, SearchHooks, SettingsHooks, SettingsSender, UpdateHooks,
};

pub(super) fn values_of(settings: QuickSettings) -> Values {
    Values::default()
        .with(&Change::theme(settings.theme))
        .with(&Change::density(settings.density))
        .with(&Change::show_hidden(settings.show_hidden))
}

#[derive(Default)]
pub(super) struct FakeStore {
    pub stored: Mutex<Values>,
    pub changes: Mutex<Vec<Change>>,
    pub results: Mutex<Vec<QuickSettings>>,
    pub failure: Mutex<Option<String>>,
    pub failing_field: Mutex<Option<Field>>,
    pub present: Mutex<Vec<Field>>,
    pub generation: Mutex<u64>,
}

impl FakeStore {
    fn save(&self, changes: &[Change]) -> SaveReport {
        self.changes
            .lock()
            .expect("changes")
            .extend_from_slice(changes);
        let message = self.failure.lock().expect("failure").clone();
        let only = *self.failing_field.lock().expect("failing");
        let fails = |change: &Change| message.is_some() && only.is_none_or(|f| f == change.field);
        let mut stored = self.stored.lock().expect("stored");
        let mut failed = Vec::new();
        let mut was_absent = Vec::new();
        let mut present = self.present.lock().expect("present");
        for change in changes {
            if fails(change) {
                failed.push(change.field);
                continue;
            }
            *stored = stored.with(change);
            if !present.contains(&change.field) {
                was_absent.push(change.field);
            }
            present.retain(|field| *field != change.field);
            if change.value != Value::Unset {
                present.push(change.field);
            }
        }
        if failed.len() < changes.len() {
            self.results.lock().expect("results").push(stored.quick());
        }
        let mut generation = self.generation.lock().expect("generation");
        *generation += 1;
        SaveReport {
            values: stored.clone(),
            error: (!failed.is_empty()).then(|| message.unwrap_or_default()),
            failed,
            was_absent,
            generation: *generation,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Navo,
    Settings,
}

pub(super) struct Rig {
    pub window: AnyWindowHandle,
    pub view: Entity<NavoWindow>,
    pub store: Arc<FakeStore>,
    pub news: SettingsSender,
    sessions: Rc<Cell<usize>>,
}

pub(super) fn rig(cx: &mut TestAppContext, theme: ThemeChoice) -> Rig {
    let settings = QuickSettings {
        theme,
        density: Density::Normal,
        show_hidden: true,
    };
    rig_with(cx, settings)
}

fn marked_file(name: &str, attributes: navo_fs::Attributes) -> navo_fs::FsEntry {
    navo_fs::FsEntry {
        name: navo_core::ProviderPath::from_text(name),
        kind: navo_fs::EntryKind::File,
        size: 1,
        modified_ms: None,
        attributes,
    }
}

pub(super) fn rig_with(cx: &mut TestAppContext, settings: QuickSettings) -> Rig {
    rig_full(cx, settings, None)
}

pub(super) fn rig_full(
    cx: &mut TestAppContext,
    settings: QuickSettings,
    load_error: Option<&str>,
) -> Rig {
    rig_on(cx, values_of(settings), load_error)
}

fn rig_fs() -> Arc<navo_fs::FakeFs> {
    let fs = fake();
    let hidden = navo_fs::Attributes {
        hidden: true,
        ..navo_fs::Attributes::default()
    };
    let system = navo_fs::Attributes {
        system: true,
        ..navo_fs::Attributes::default()
    };
    fs.add_entry("home", marked_file("b-secret.txt", hidden));
    fs.add_entry("home", marked_file("c-boot.ini", system));
    fs
}

pub(super) fn rig_on(cx: &mut TestAppContext, values: Values, load_error: Option<&str>) -> Rig {
    rig_search(cx, values, load_error, SearchHooks::none())
}

pub(super) fn rig_search(
    cx: &mut TestAppContext,
    values: Values,
    load_error: Option<&str>,
    search: SearchHooks,
) -> Rig {
    rig_built(
        cx,
        (values, load_error),
        (search, None),
        (UpdateHooks::none(), px(1000.)),
    )
}

pub(super) fn rig_git(
    cx: &mut TestAppContext,
    values: Values,
    git: Arc<dyn crate::git::GitHooks>,
) -> Rig {
    rig_built(
        cx,
        (values, None),
        (SearchHooks::none(), Some(git)),
        (UpdateHooks::none(), px(1000.)),
    )
}

pub(super) fn rig_updates(cx: &mut TestAppContext, updates: UpdateHooks) -> Rig {
    let values = values_of(QuickSettings {
        theme: ThemeChoice::System,
        density: Density::Normal,
        show_hidden: true,
    });
    rig_built(
        cx,
        (values, None),
        (SearchHooks::none(), None),
        (updates, px(1000.)),
    )
}

pub(super) fn rig_git_sized(
    cx: &mut TestAppContext,
    values: Values,
    git: Arc<dyn crate::git::GitHooks>,
    width: gpui_kit::Pixels,
) -> Rig {
    rig_built(
        cx,
        (values, None),
        (SearchHooks::none(), Some(git)),
        (UpdateHooks::none(), width),
    )
}

pub(super) fn rig_sized(
    cx: &mut TestAppContext,
    values: Values,
    updates: UpdateHooks,
    width: gpui_kit::Pixels,
) -> Rig {
    rig_built(
        cx,
        (values, None),
        (SearchHooks::none(), None),
        (updates, width),
    )
}

fn rig_built(
    cx: &mut TestAppContext,
    (values, load_error): (Values, Option<&str>),
    (search, git): (SearchHooks, Option<Arc<dyn crate::git::GitHooks>>),
    (updates, width): (UpdateHooks, gpui_kit::Pixels),
) -> Rig {
    let fs = rig_fs();
    let state = two_panes(&fs);
    let store = Arc::new(FakeStore {
        stored: Mutex::new(values.clone()),
        ..FakeStore::default()
    });
    let sessions: Rc<Cell<usize>> = Rc::default();
    let (fake_store, count) = (store.clone(), sessions.clone());
    let (settings, news) = SettingsHooks {
        values,
        load_error: load_error.map(Into::into),
        save: Arc::new(move |changes| fake_store.save(changes)),
        updates,
        ..SettingsHooks::none()
    }
    .channel();
    let options = StartOptions {
        on_save: Rc::new(move |_| count.set(count.get() + 1)),
        app_menu: AppMenuHooks {
            identity: Identity {
                version: "0.0.1".into(),
                install: Install::Installed,
                folder: r"C:\Navo".into(),
            },
        },
        settings,
        search,
        git,
        ..super::options_for(fs, state)
    };
    let (window, view) = super::open_options_sized(cx, options, width);
    Rig {
        window,
        view,
        store,
        news,
        sessions,
    }
}

impl Rig {
    pub fn saved(&self) -> Vec<QuickSettings> {
        self.store.results.lock().expect("results").clone()
    }

    pub fn is_open(&self, cx: &mut TestAppContext) -> bool {
        self.view.read_with(cx, |view, _| view.app_menu.is_some())
    }

    pub fn settings_window(&self, cx: &TestAppContext) -> Option<AnyWindowHandle> {
        self.view
            .read_with(cx, |view, _| view.settings.host.window_handle())
    }

    fn target_window(&self, cx: &TestAppContext, target: Target) -> AnyWindowHandle {
        match target {
            Target::Navo => self.window,
            Target::Settings => self.settings_window(cx).expect("settings window is open"),
        }
    }

    pub fn press(&self, cx: &mut TestAppContext, key: &str) {
        self.press_in(cx, Target::Navo, key);
    }

    pub fn press_in(&self, cx: &mut TestAppContext, target: Target, key: &str) {
        let window = self.target_window(cx, target);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        })
        .expect("window");
        settle(cx, &self.view);
        let _ = cx.update_window(window, |_, window, cx| window.render_frame(cx));
        if window != self.window {
            let _ = cx.update_window(self.window, |_, window, cx| window.render_frame(cx));
        }
        cx.run_until_parked();
    }

    pub fn click(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) {
        self.click_in(cx, Target::Navo, id);
    }

    pub fn click_in(
        &self,
        cx: &mut TestAppContext,
        target: Target,
        id: impl Into<gpui_kit::ElementId>,
    ) {
        let window = self.target_window(cx, target);
        let id = id.into();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .expect("window");
        settle(cx, &self.view);
        let _ = cx.update_window(window, |_, window, cx| window.render_frame(cx));
        if window != self.window {
            let _ = cx.update_window(self.window, |_, window, cx| window.render_frame(cx));
        }
        cx.run_until_parked();
    }

    pub fn input_in(&self, cx: &mut TestAppContext, target: Target, text: &str) {
        let window = self.target_window(cx, target);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.input(text, cx);
        })
        .expect("window");
        settle(cx, &self.view);
        let _ = cx.update_window(window, |_, window, cx| window.render_frame(cx));
        cx.run_until_parked();
    }

    pub fn pane_has_focus(&self, cx: &mut TestAppContext) -> bool {
        let view = self.view.clone();
        cx.update_window(self.window, |_, window, cx| {
            view.update(cx, |view, cx| {
                let pane = view.browser.state().focused_pane();
                view.handle(pane, cx).is_focused(window)
            })
        })
        .expect("window")
    }

    pub fn pane_names(&self, cx: &mut TestAppContext) -> Vec<Vec<String>> {
        self.view.read_with(cx, |view, _| {
            let state = view.browser.state();
            view.panes()
                .into_iter()
                .filter_map(|pane| state.pane(pane))
                .map(|pane| {
                    let listing = pane.active().listing();
                    listing
                        .map(|l| l.entries().iter().map(|e| e.name.clone()).collect())
                        .unwrap_or_default()
                })
                .collect()
        })
    }

    pub fn mode(&self, cx: &mut TestAppContext) -> Mode {
        cx.read(|cx| tokens::current(cx).mode)
    }

    fn button_expanded(&self, cx: &mut TestAppContext) -> Option<bool> {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.find("title-bar-title").expanded()
        })
        .expect("window")
    }
}

#[gpui_kit::test]
fn the_app_button_opens_the_menu_and_takes_focus(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    assert_eq!(rig.button_expanded(cx), Some(false));
    rig.click(cx, "title-bar-title");
    assert!(rig.is_open(cx));
    assert_eq!(rig.button_expanded(cx), Some(true));
    assert!(!rig.pane_has_focus(cx));
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        let identity = window.find("app-menu-identity");
        assert_eq!(identity.label(), Some(r"Navo 0.0.1, Installed · C:\Navo"));
    })
    .expect("window");
}

#[gpui_kit::test]
fn f10_opens_and_closes_the_menu(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    rig.press(cx, "f10");
    assert!(rig.is_open(cx));
    rig.press(cx, "f10");
    assert!(!rig.is_open(cx));
    assert!(rig.pane_has_focus(cx));
}

#[gpui_kit::test]
fn escape_closes_the_menu_and_gives_focus_back_to_the_pane(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    assert!(rig.pane_has_focus(cx));
    rig.press(cx, "f10");
    assert!(rig.is_open(cx));
    rig.press(cx, "down");
    rig.press(cx, "escape");
    assert!(!rig.is_open(cx));
    assert!(rig.pane_has_focus(cx));
}

#[gpui_kit::test]
fn a_click_outside_closes_the_menu_and_restores_focus(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    rig.click(cx, "title-bar-title");
    rig.click(cx, "app-menu-backdrop");
    assert!(!rig.is_open(cx));
    assert!(rig.pane_has_focus(cx));
}

#[gpui_kit::test]
fn the_theme_tile_applies_and_saves_each_choice(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    assert_eq!(rig.mode(cx), Mode::Light);
    rig.press(cx, "f10");
    rig.press(cx, "enter");
    assert_eq!(rig.mode(cx), Mode::Light);
    rig.press(cx, "enter");
    assert_eq!(rig.mode(cx), Mode::Dark);
    rig.click(cx, ("app-menu-tile", 0usize));
    assert_eq!(rig.mode(cx), Mode::Light);
    let themes: Vec<ThemeChoice> = rig.saved().iter().map(|s| s.theme).collect();
    assert_eq!(
        themes,
        [ThemeChoice::Light, ThemeChoice::Dark, ThemeChoice::System]
    );
    assert!(rig.is_open(cx), "a tile keeps the menu open");
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("app-menu-tile", 0usize)).value(),
            Some("System")
        );
    })
    .expect("window");
}

#[gpui_kit::test]
fn the_saved_theme_applies_at_start(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::Dark);
    assert_eq!(rig.mode(cx), Mode::Dark);
    assert!(rig.saved().is_empty());
}

#[gpui_kit::test]
fn unavailable_rows_neither_act_nor_close_the_menu(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    rig.press(cx, "f10");
    for key in ["c", "n"] {
        rig.press(cx, key);
        rig.press(cx, "enter");
        assert!(rig.is_open(cx), "{key} closed the menu");
    }
    rig.click(cx, ("app-menu-row", 3usize));
    assert!(rig.is_open(cx));
    assert!(rig.saved().is_empty());
    assert_eq!(rig.sessions.get(), 0);
}

#[gpui_kit::test]
fn quit_saves_the_session(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    rig.press(cx, "f10");
    rig.press(cx, "q");
    rig.press(cx, "enter");
    assert_eq!(rig.sessions.get(), 1);
}

#[gpui_kit::test]
fn alt_space_is_left_to_the_system_menu(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    rig.press(cx, "alt-space");
    assert!(!rig.is_open(cx));
}

#[gpui_kit::test]
fn f10_does_nothing_while_a_prompt_is_open(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    rig.press(cx, "f7");
    assert!(rig.view.read_with(cx, |view, _| view.prompt.is_some()));
    rig.press(cx, "f10");
    assert!(!rig.is_open(cx));
}

#[gpui_kit::test]
fn f10_does_nothing_while_a_confirm_dialog_is_open(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    rig.press(cx, "down");
    rig.press(cx, "f8");
    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_some())
    );
    rig.press(cx, "f10");
    assert!(!rig.is_open(cx));
}

#[test]
fn the_f10_cap_reads_menu_and_f9_reads_path() {
    let keys = crate::window_view::layer_keys(None);
    assert_eq!(keys[8], ("F9", "Path"));
    assert_eq!(keys[9], ("F10", "Menu"));
}

#[gpui_kit::test]
fn the_menu_shows_theme_density_and_hidden_tiles(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    rig.press(cx, "f10");
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        let tiles: Vec<(String, String)> = (0..3usize)
            .map(|index| {
                let tile = window.find(("app-menu-tile", index));
                (
                    tile.label().unwrap_or_default().to_owned(),
                    tile.value().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        let expected = [
            ("Theme", "System"),
            ("Density", "Normal"),
            ("Hidden files", "Shown"),
        ]
        .map(|(label, value)| (label.to_owned(), value.to_owned()));
        assert_eq!(tiles, expected);
    })
    .expect("window");
}

#[gpui_kit::test]
fn the_density_tile_changes_the_rows_and_saves(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    rig.press(cx, "f10");
    rig.click(cx, ("app-menu-tile", 1usize));
    assert_eq!(
        cx.read(|cx| tokens::current(cx).density),
        Density::Comfortable
    );
    rig.click(cx, ("app-menu-tile", 1usize));
    assert_eq!(cx.read(|cx| tokens::current(cx).density), Density::Compact);
    let saved: Vec<Density> = rig.saved().iter().map(|s| s.density).collect();
    assert_eq!(saved, [Density::Comfortable, Density::Compact]);
    assert_eq!(rig.mode(cx), Mode::Light, "density keeps the theme");
}

#[gpui_kit::test]
fn the_hidden_tile_hides_hidden_files_in_both_panes_and_saves(cx: &mut TestAppContext) {
    let rig = rig(cx, ThemeChoice::System);
    assert!(
        rig.pane_names(cx)
            .iter()
            .all(|names| names.contains(&"b-secret.txt".to_owned()))
    );
    rig.press(cx, "f10");
    rig.click(cx, ("app-menu-tile", 2usize));
    let panes = rig.pane_names(cx);
    assert_eq!(panes.len(), 2);
    assert!(
        panes
            .iter()
            .all(|names| !names.contains(&"b-secret.txt".to_owned()))
    );
    assert!(
        panes
            .iter()
            .all(|names| names.contains(&"a.txt".to_owned()))
    );
    let saved = rig.saved().last().map(|s| s.show_hidden);
    assert_eq!(saved, Some(false));
}

#[gpui_kit::test]
fn saved_density_and_hidden_choices_apply_at_start(cx: &mut TestAppContext) {
    let settings = QuickSettings {
        theme: ThemeChoice::System,
        density: Density::Compact,
        show_hidden: false,
    };
    let rig = rig_with(cx, settings);
    assert_eq!(cx.read(|cx| tokens::current(cx).density), Density::Compact);
    assert!(
        rig.pane_names(cx)
            .iter()
            .all(|names| !names.contains(&"b-secret.txt".to_owned()))
    );
}
