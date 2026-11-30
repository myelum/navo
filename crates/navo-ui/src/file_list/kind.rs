use chrono::Local;
use navo_fs::{EntryKind, FsEntry};

use crate::format;
pub(crate) use sidewise_kit::file_icons::{icon, split_name};

/// Folders and links show a dash until a size is measured.
const NO_SIZE: &str = "—";

pub(super) fn size_text(entry: &FsEntry) -> String {
    match entry.kind {
        EntryKind::Folder if entry.size == 0 => NO_SIZE.to_owned(),
        EntryKind::Link => NO_SIZE.to_owned(),
        EntryKind::Folder | EntryKind::File => format::size(entry.size),
    }
}

/// The row's short date, relative to `now_ms`; `yesterday` is the localised word.
pub(super) fn date_text(entry: &FsEntry, now_ms: i64, yesterday: &str) -> String {
    entry
        .modified_ms
        .and_then(|ms| format::recent_date_in(ms, now_ms, &Local, yesterday))
        .unwrap_or_default()
}

/// The row's spoken label: name, kind or size, date, then the hidden and online-only notes.
pub(super) fn spoken(entry: &FsEntry) -> String {
    let name = entry.name.display();
    let mut words = match entry.kind {
        EntryKind::Folder => format!("{name}, folder"),
        EntryKind::Link => format!("{name}, link"),
        EntryKind::File => format!("{name}, {} bytes", format::bytes(entry.size)),
    };
    if let (EntryKind::File, Some(date)) = (entry.kind, entry.modified_ms.map(format::date)) {
        words.push_str(", ");
        words.push_str(&date);
    }
    if entry.attributes.hidden {
        words.push_str(", hidden");
    }
    if entry.attributes.cloud_placeholder {
        words.push_str(", ");
        words.push_str(&navo_l10n::tr("files-cloud-placeholder"));
    }
    words
}
