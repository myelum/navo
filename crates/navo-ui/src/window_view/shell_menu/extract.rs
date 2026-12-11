//! Snapshot-bound native `Extract…` action: prompts for destination folder, validates it without
//! touching disk, and hands off to `Browser::extract_archive` for safe streamed planning.

use navo_core::shell_menu::{Group, ItemId, MenuItem};
use navo_core::{Location, PaneId, ProviderPath, TabId, typed_location};
use navo_fs::FileStamp;
use navo_l10n::tr;

use super::NavoWindow;
use super::targets::{MenuCaps, MenuSnapshot};
use crate::browser::ExtractRequest;
use crate::prelude::*;
use crate::window_view::prompt::PromptKind;

pub(super) const ACTION_EXTRACT: &str = "shell_menu::Extract";

/// Longest-first archive suffixes stripped to build the default destination subfolder name.
const STRIP_ENDINGS: [&str; 10] = [
    ".tar.zstd",
    ".tar.gz",
    ".tar.xz",
    ".tar.zst",
    ".zip",
    ".7z",
    ".tar",
    ".tgz",
    ".txz",
    ".tzst",
];

/// Captured archive identity bound to an `Extract…` prompt so extraction never acts on drift.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::window_view) struct ExtractTarget {
    pub pane: PaneId,
    pub tab: TabId,
    pub archive: Location,
    pub archive_root: Location,
    pub archive_name: String,
    pub stamp: Option<FileStamp>,
    pub default_destination: String,
}

/// Builds the localized `Extract…` native menu item.
pub(super) fn extract_item(enabled: bool) -> MenuItem {
    MenuItem {
        access_key: Some('X'),
        enabled,
        ..MenuItem::new(
            ItemId::Action(ACTION_EXTRACT),
            &tr("shell-menu-extract"),
            Group::Navo,
        )
    }
}

/// Default destination folder `<archive-parent>/<archive-stem>` for `archive`.
pub(super) fn default_extract_destination(archive: &Location) -> String {
    let name = archive_display_name(archive);
    let stem = strip_archive_ending(&name);
    let folder_name = if stem.is_empty() || stem.eq_ignore_ascii_case(&name) {
        format!("{name}_extracted")
    } else {
        stem.to_owned()
    };
    archive
        .parent()
        .and_then(|parent| parent.join(&ProviderPath::from_text(&folder_name)).ok())
        .map_or_else(
            || archive.as_str().to_owned(),
            |dest| dest.as_str().to_owned(),
        )
}

/// Validates and resolves a user-entered destination path against `target.archive`'s parent folder.
pub(super) fn resolve_extract_destination(
    raw: &str,
    target: &ExtractTarget,
) -> Result<Location, String> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() || trimmed.contains("://") {
        return Err(tr("shell-menu-extract-invalid-destination"));
    }
    let Some(base) = target.archive.parent() else {
        return Err(tr("shell-menu-extract-invalid-destination"));
    };
    let destination = typed_location(trimmed, &base, &|name| std::env::var(name).ok())
        .map_err(|_| tr("shell-menu-extract-invalid-destination"))?;
    if !destination.is_local() {
        return Err(tr("shell-menu-extract-invalid-destination"));
    }
    if destination.same_place(&target.archive) {
        return Err(tr("shell-menu-extract-same-as-archive"));
    }
    Ok(destination)
}

fn archive_display_name(archive: &Location) -> String {
    archive
        .name()
        .map(|name| name.display().into_owned())
        .unwrap_or_else(|| archive.as_str().to_owned())
}

fn strip_archive_ending(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for ending in STRIP_ENDINGS {
        if lower.ends_with(ending) && name.len() > ending.len() {
            return &name[..name.len() - ending.len()];
        }
    }
    name
}

impl NavoWindow {
    /// Opens the destination-folder prompt bound to the captured single local archive snapshot.
    pub(super) fn ask_extract(&mut self, snapshot: &MenuSnapshot, caps: MenuCaps) {
        let MenuCaps::Item(ic) = caps else { return };
        if !ic.can_extract {
            return;
        }
        let Some(items) = &snapshot.items else { return };
        let [archive] = items.items.as_slice() else {
            return;
        };
        let Some(archive_root) = navo_fs::archive::archive_root(archive) else {
            return;
        };
        self.open_prompt(PromptKind::ExtractArchive(ExtractTarget {
            pane: snapshot.pane,
            tab: snapshot.tab,
            archive_name: archive_display_name(archive),
            default_destination: default_extract_destination(archive),
            archive: archive.clone(),
            archive_root,
            stamp: items.single_stamp,
        }));
    }

    /// Validates the destination path and queues safe streamed extraction planning (zero writes yet).
    pub(in crate::window_view) fn submit_extract_archive(
        &mut self,
        value: &str,
        target: ExtractTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(prompt) = self.prompt.as_mut().filter(|prompt| !prompt.is_pending) else {
            return;
        };
        let destination = match resolve_extract_destination(value, &target) {
            Ok(destination) => destination,
            Err(problem) => {
                prompt.error = Some(problem.into());
                cx.notify();
                return;
            }
        };
        self.close_prompt(window, cx);
        let request = ExtractRequest {
            archive_root: target.archive_root,
            target: destination,
            expected: target.stamp,
        };
        if let Err(refused) = self.browser.extract_archive(request) {
            self.refuse_paste(refused);
        }
        cx.notify();
    }
}
