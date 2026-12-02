use std::sync::Arc;

use navo_ui::commands::{Keymap, set_active};
use navo_ui::prelude::*;
use navo_ui::settings::{SettingsBody, Values};
use navo_ui::shortcuts::{Recorded, ShortcutsPage};
use navo_ui::tokens::Theme;

const USER: &str = "[[bind]]\ncommand = \"app_menu.focus_left\"\nkeys = [\"h\"]\n";
const PROBLEM: &str = "keymap.toml, line 7: unknown command `files.teleport`";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shows {
    Normal,
    Recording,
    Conflict,
    Invalid,
}

pub fn use_user_keymap(cx: &mut App) {
    if let Ok(overlaid) = Keymap::builtin().overlay(USER) {
        set_active(cx, overlaid.keymap);
    }
}

pub fn page(shows: Shows, window: &mut Window, cx: &mut App) -> Entity<ShortcutsPage> {
    let save = Arc::new(|_: &[_]| Err("The gallery does not save.".to_owned()));
    cx.new(|cx| {
        let mut page = ShortcutsPage::new(save, window, cx);
        match shows {
            Shows::Normal => page.select("app_menu.focus_left", cx),
            Shows::Recording => {
                page.select("files.sort_by_size", cx);
                page.start_recording(cx);
            }
            Shows::Conflict => {
                page.select("files.sort_by_size", cx);
                page.start_recording(cx);
                page.take(Recorded::Key("ctrl-f5".to_owned()), cx);
            }
            Shows::Invalid => page.set_problem(Some(PROBLEM.into()), cx),
        }
        page
    })
}

/// Builds a Settings window sample showing the Shortcuts `page`.
pub fn window(t: &Theme, width: Option<f32>, page: &Entity<ShortcutsPage>) -> AnyElement {
    let body =
        SettingsBody::new(Values::default(), 0).shortcuts(Some(page.clone().into_any_element()));
    let body = match width {
        Some(width) => body.viewport_width(px(width)),
        None => body,
    };
    crate::settings_sample::frame(t, body)
}
