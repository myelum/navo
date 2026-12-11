//! Snapshot-bound native `Compress to ZIP…` action: prompts for archive name, validates it
//! without touching disk, and hands off to `Browser::compress_to_zip` for off-thread creation.

use navo_core::shell_menu::{Group, ItemId, MenuItem};
use navo_core::{Location, PaneId, ProviderPath, TabId, check_name};
use navo_l10n::tr;

use super::NavoWindow;
use super::targets::{ItemSnapshot, MenuCaps, MenuSnapshot};
use crate::browser::CompressRequest;
use crate::prelude::*;
use crate::window_view::prompt::{PromptKind, stem_end};

pub(super) const ACTION_COMPRESS: &str = "shell_menu::Compress";

const FALLBACK_NAME: &str = "archive.zip";

/// Captured selection bound to a `Compress to ZIP…` prompt so compression never acts on drift.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::window_view) struct CompressTarget {
    pub pane: PaneId,
    pub tab: TabId,
    pub folder: Location,
    pub sources: Vec<Location>,
    pub default_name: String,
}

/// Builds the localized `Compress to ZIP…` native menu item.
pub(super) fn compress_item(enabled: bool) -> MenuItem {
    MenuItem {
        access_key: Some('Z'),
        enabled,
        ..MenuItem::new(
            ItemId::Action(ACTION_COMPRESS),
            &tr("shell-menu-compress"),
            Group::Navo,
        )
    }
}

/// Default `.zip` filename suggested for `snapshot` inside `folder`.
pub(super) fn default_compress_name(snapshot: &ItemSnapshot, folder: &Location) -> String {
    if let [single] = snapshot.items.as_slice() {
        let name = single
            .name()
            .map(|n| n.display().into_owned())
            .unwrap_or_default();
        let stem = if snapshot.single_folder {
            name.as_str()
        } else {
            &name[..stem_end(&name)]
        };
        let candidate = format!("{stem}.zip");
        if !stem.is_empty() && normalize_compress_name(&candidate).is_ok() {
            return candidate;
        }
        return FALLBACK_NAME.to_owned();
    }
    if let Some(parent_name) = folder.name().map(|n| n.display().into_owned()) {
        let candidate = format!("{parent_name}.zip");
        if !parent_name.is_empty() && normalize_compress_name(&candidate).is_ok() {
            return candidate;
        }
    }
    FALLBACK_NAME.to_owned()
}

/// Validates a user-entered ZIP filename (no path separators, traversal, or reserved names) and
/// appends `.zip` if omitted.
pub(super) fn normalize_compress_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(".zip") {
        return Err(tr("shell-menu-compress-invalid-name"));
    }
    if trimmed.contains(['/', '\\']) || navo_fs::archive::unsafe_name(trimmed).is_some() {
        return Err(tr("shell-menu-compress-invalid-name"));
    }
    check_name(trimmed).map_err(|error| error.to_string())?;
    let full = if trimmed.to_ascii_lowercase().ends_with(".zip") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.zip")
    };
    if navo_fs::archive::unsafe_name(&full).is_some() || navo_core::brand::is_reserved_name(&full) {
        return Err(tr("shell-menu-compress-invalid-name"));
    }
    check_name(&full).map_err(|error| error.to_string())?;
    Ok(full)
}

impl NavoWindow {
    /// Opens the archive-name prompt bound to the captured local selection snapshot.
    pub(super) fn ask_compress(&mut self, snapshot: &MenuSnapshot, caps: MenuCaps) {
        let MenuCaps::Item(ic) = caps else { return };
        if !ic.can_compress {
            return;
        }
        let Some(items) = &snapshot.items else { return };
        if items.items.is_empty() {
            return;
        }
        let default_name = default_compress_name(items, &snapshot.folder);
        self.open_prompt(PromptKind::CompressArchive(CompressTarget {
            pane: snapshot.pane,
            tab: snapshot.tab,
            folder: snapshot.folder.clone(),
            sources: items.items.clone(),
            default_name,
        }));
    }

    /// Validates the archive name and queues an off-thread journaled ZIP compression job.
    pub(in crate::window_view) fn submit_compress_archive(
        &mut self,
        value: &str,
        target: CompressTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(prompt) = self.prompt.as_mut().filter(|prompt| !prompt.is_pending) else {
            return;
        };
        let name = match normalize_compress_name(value) {
            Ok(name) => name,
            Err(problem) => {
                prompt.error = Some(problem.into());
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
        self.close_prompt(window, cx);
        let request = CompressRequest {
            sources: target.sources,
            target: destination,
        };
        if let Err(refused) = self.browser.compress_to_zip(request) {
            self.refuse_paste(refused);
        }
        cx.notify();
    }
}
