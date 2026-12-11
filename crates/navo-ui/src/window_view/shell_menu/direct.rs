//! Direct `Properties` dispatch (no COM enumeration) and snapshot-bound `Create shortcut` (`.lnk`).

use std::sync::Arc;

use navo_core::shell_menu::{Group, ItemId, MenuItem, NavoAction};
use navo_core::{FsError, Location, NameError, PaneId, ProviderPath, TabId, check_name};
use navo_l10n::{t, tr};

use super::NavoWindow;
use super::targets::{MenuCaps, MenuSnapshot};
use crate::prelude::*;
use crate::status_bar::StatusNotice;
use crate::window_view::prompt::PromptKind;

pub(super) const ACTION_CREATE_SHORTCUT: &str = "shell_menu::CreateShortcut";

/// Captured target snapshot bound to a `Create shortcut` prompt so creation never acts on drift.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::window_view) struct ShortcutTarget {
    pub pane: PaneId,
    pub tab: TabId,
    pub folder: Location,
    pub source: Location,
    pub default_name: String,
}

struct ShortcutOutcome {
    prompt: u64,
    pane: PaneId,
    folder: Location,
    destination: Location,
    result: Result<(), FsError>,
}

/// Builds the localized `Create shortcut` native menu item.
pub(super) fn create_shortcut_item(enabled: bool) -> MenuItem {
    MenuItem {
        access_key: Some('S'),
        enabled,
        ..MenuItem::new(
            ItemId::Action(ACTION_CREATE_SHORTCUT),
            &tr("shell-menu-create-shortcut"),
            Group::Navo,
        )
    }
}

/// Builds the localized direct `Properties` native menu item.
pub(super) fn properties_item(enabled: bool) -> MenuItem {
    MenuItem {
        access_key: Some('I'),
        enabled,
        ..MenuItem::new(
            ItemId::Navo(NavoAction::Properties),
            &tr("shell-menu-properties"),
            Group::Navo,
        )
    }
}

/// Default `.lnk` filename offered in the Create shortcut prompt for `source`.
pub(super) fn default_shortcut_name(source: &Location) -> String {
    let text = source.path().to_text();
    let trimmed = text.trim_end_matches(['/', '\\']);
    let name = trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|segment| !segment.is_empty())
        .unwrap_or("Shortcut");
    format!("{name} - Shortcut.lnk")
}

/// Validates a user-entered shortcut name and ensures a `.lnk` extension.
pub(super) fn normalize_shortcut_name(raw: &str) -> Result<String, NameError> {
    if raw.trim().eq_ignore_ascii_case(".lnk") {
        return Err(NameError::Empty);
    }
    check_name(raw)?;
    let full = if raw.to_ascii_lowercase().ends_with(".lnk") {
        raw.to_owned()
    } else {
        format!("{raw}.lnk")
    };
    check_name(&full)?;
    Ok(full)
}

fn properties_target(snapshot: &MenuSnapshot, caps: MenuCaps) -> Option<Location> {
    match (caps, &snapshot.items) {
        (MenuCaps::Item(ic), Some(items)) if ic.can_properties => match items.items.as_slice() {
            [single] => Some(single.clone()),
            _ => None,
        },
        (MenuCaps::Background(bc), None) if bc.can_properties => Some(snapshot.folder.clone()),
        _ => None,
    }
}

impl NavoWindow {
    /// Dispatches OS Properties directly via `ShellMenuProvider::open_properties` (zero COM enum).
    pub(super) fn invoke_properties(&mut self, snapshot: &MenuSnapshot, caps: MenuCaps) {
        let Some(target) = properties_target(snapshot, caps) else {
            return;
        };
        let Some(run) = &mut self.menu_run else {
            return;
        };
        let pane = run.pane;
        if let Some(error) = run.start_properties(&target) {
            self.report_pane_error(pane, error.into());
        }
    }

    /// Prompts for the new `.lnk` destination name bound to the captured single-item snapshot.
    pub(super) fn ask_create_shortcut(&mut self, snapshot: &MenuSnapshot, caps: MenuCaps) {
        let MenuCaps::Item(ic) = caps else { return };
        if !ic.can_create_shortcut {
            return;
        }
        let Some(items) = &snapshot.items else { return };
        let [source] = items.items.as_slice() else {
            return;
        };
        let default_name = default_shortcut_name(source);
        self.open_prompt(PromptKind::CreateShortcut(ShortcutTarget {
            pane: snapshot.pane,
            tab: snapshot.tab,
            folder: snapshot.folder.clone(),
            source: source.clone(),
            default_name,
        }));
    }

    /// Validates and creates the `.lnk` shortcut off-thread via atomic `ProviderOps::make_link`.
    pub(in crate::window_view) fn submit_create_shortcut(
        &mut self,
        value: &str,
        target: ShortcutTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(prompt) = self.prompt.as_mut().filter(|prompt| !prompt.is_pending) else {
            return;
        };
        let name = match normalize_shortcut_name(value) {
            Ok(name) => name,
            Err(problem) => {
                prompt.error = Some(problem.to_string().into());
                cx.notify();
                return;
            }
        };
        let destination = match target.folder.join(&ProviderPath::from_text(&name)) {
            Ok(location) => location,
            Err(error) => {
                prompt.error = Some(error.to_string().into());
                cx.notify();
                return;
            }
        };
        prompt.is_pending = true;
        prompt.error = None;
        let prompt_id = prompt.id;
        let provider = Arc::clone(&self.provider);
        let ShortcutTarget {
            pane,
            folder,
            source,
            ..
        } = target;
        self.run_off_thread(
            Box::new(move || {
                let result = provider.make_link(&source, &destination);
                let outcome = ShortcutOutcome {
                    prompt: prompt_id,
                    pane,
                    folder,
                    destination,
                    result,
                };
                Box::new(move |view, window, cx| view.shortcut_created(outcome, window, cx))
            }),
            window,
            cx,
        );
    }

    fn shortcut_created(
        &mut self,
        outcome: ShortcutOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_open = self.prompt.as_ref().is_some_and(|p| p.id == outcome.prompt);
        match outcome.result {
            Ok(()) => {
                if is_open {
                    self.close_prompt(window, cx);
                }
                self.browser
                    .refresh_unwatched(std::slice::from_ref(&outcome.folder));
                let path = outcome.destination.as_str().to_owned();
                self.show_notice(StatusNotice {
                    text: t!("shell-menu-shortcut-created", path = path).into(),
                    is_error: false,
                });
            }
            Err(error) => {
                let message = if navo_fs::already_exists(&error) {
                    tr("shell-menu-shortcut-exists")
                } else {
                    error.message()
                };
                if let Some(prompt) = self.prompt.as_mut().filter(|_| is_open) {
                    prompt.error = Some(message.into());
                    prompt.is_pending = false;
                } else {
                    self.report_pane_error(outcome.pane, message.into());
                }
            }
        }
    }
}
