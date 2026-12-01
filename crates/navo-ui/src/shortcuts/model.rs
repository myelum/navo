//! Data model, filtering, and grouping for the Keyboard & Shortcuts page.

use navo_l10n::tr;

use crate::commands::{
    CommandSpec, GLOBAL, Keymap, all, is_shown_key, is_within, normal_key, shown,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub spec: CommandSpec,
    pub keys: Vec<String>,
    pub default_keys: Vec<String>,
    pub is_changed: bool,
}

impl Row {
    /// True when the command currently has no bound shortcut keys.
    #[must_use]
    pub fn is_unbound(&self) -> bool {
        self.keys.is_empty()
    }
}

/// Which subset of shortcuts is visible in the Keyboard & Shortcuts list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShortcutFilter {
    #[default]
    All,
    Customised,
    Unbound,
}

impl ShortcutFilter {
    /// True when `row` passes this filter chip.
    #[must_use]
    pub fn matches(self, row: &Row) -> bool {
        match self {
            Self::All => true,
            Self::Customised => row.is_changed,
            Self::Unbound => row.is_unbound(),
        }
    }
}

/// Live counts shown on the All / Customised / Unbound filter chips.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FilterCounts {
    pub all: usize,
    pub customised: usize,
    pub unbound: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Area(&'static str),
    Row(usize),
}

#[must_use]
pub fn rows(keymap: &Keymap) -> Vec<Row> {
    let builtin = Keymap::builtin();
    all()
        .map(|spec| Row {
            spec,
            keys: distinct(
                keymap
                    .keys_of(spec.name)
                    .filter(|key| is_shown_key(spec.name, key)),
            ),
            default_keys: distinct(
                builtin
                    .keys_of(spec.name)
                    .filter(|key| is_shown_key(spec.name, key)),
            ),
            is_changed: keymap.is_changed(spec.name),
        })
        .collect()
}

/// Computes live counts across all rows for the filter chips.
#[must_use]
pub fn filter_counts(rows: &[Row]) -> FilterCounts {
    let mut counts = FilterCounts {
        all: rows.len(),
        customised: 0,
        unbound: 0,
    };
    for row in rows {
        if row.is_changed {
            counts.customised += 1;
        }
        if row.is_unbound() {
            counts.unbound += 1;
        }
    }
    counts
}

fn distinct<'a>(keys: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen: Vec<Option<String>> = Vec::new();
    let mut kept = Vec::new();
    for key in keys {
        let normal = normal_key(key);
        if !seen.contains(&normal) {
            seen.push(normal);
            kept.push(key.to_owned());
        }
    }
    kept
}

pub(super) fn area_of(spec: &CommandSpec) -> &'static str {
    spec.name
        .split_once('.')
        .map_or(spec.name, |(area, _)| area)
}

#[must_use]
pub fn lines(rows: &[Row], query: &str) -> Vec<Line> {
    filtered_lines(rows, query, ShortcutFilter::All)
}

/// Groups matching shortcut rows by area after applying both `filter` and `query`.
#[must_use]
pub fn filtered_lines(rows: &[Row], query: &str, filter: ShortcutFilter) -> Vec<Line> {
    let query = Query::new(query);
    let mut areas: Vec<&'static str> = Vec::new();
    for row in rows {
        let area = area_of(&row.spec);
        if !areas.contains(&area) {
            areas.push(area);
        }
    }
    let mut lines = Vec::new();
    for area in areas {
        let start = lines.len();
        lines.extend(
            rows.iter()
                .enumerate()
                .filter(|(_, row)| {
                    area_of(&row.spec) == area && filter.matches(row) && query.matches(row)
                })
                .map(|(index, _)| Line::Row(index)),
        );
        if lines.len() > start {
            lines.insert(start, Line::Area(area));
        }
    }
    lines
}

/// Returns a human-readable scope label for a keymap context.
#[must_use]
pub(super) fn scope_label(context: &str) -> String {
    let key = match context {
        GLOBAL => Some("command-center-context-app"),
        "NavoPane" | "PaneWaiting" => Some("command-center-context-pane"),
        "FileList" => Some("command-center-context-file-list"),
        "PreviewBrowse" => Some("command-center-context-preview"),
        "PathInput" => Some("command-center-context-path-bar"),
        "DriveMenu" => Some("command-center-context-drive-menu"),
        "PopupMenu" => Some("command-center-context-menu"),
        "ActivityStrip" | "ActivityDrawer" => Some("command-center-context-activity"),
        "ConfirmDialog" | "PromptDialog" => Some("command-center-context-dialog"),
        "ContextMenu" => Some("command-center-context-context-menu"),
        "CrashNotice" => Some("command-center-context-crash-notice"),
        "Shortcuts" => Some("command-center-context-shortcuts"),
        "Compare" | "CompareView" | "CompareStream" => Some("command-center-context-compare"),
        "Terminal" => Some("command-center-context-terminal"),
        _ if is_within(context, "Viewer") => Some("command-center-context-viewer"),
        _ if is_within(context, "MultiRename") => Some("command-center-context-multi-rename"),
        _ if is_within(context, "SettingsSheet") => Some("command-center-context-settings"),
        _ => None,
    };
    key.map_or_else(|| context.to_owned(), tr)
}

struct Query {
    text: String,
    key: Option<String>,
}

impl Query {
    fn new(text: &str) -> Self {
        let text = text.trim().to_lowercase();
        let key = chord(&text).or_else(|| normal_key(&text.replace('+', "-")));
        Self { text, key }
    }

    fn matches(&self, row: &Row) -> bool {
        if self.text.is_empty() {
            return true;
        }
        [tr(row.spec.label).as_str(), row.spec.name]
            .iter()
            .any(|word| word.to_lowercase().contains(&self.text))
            || row.keys.iter().any(|key| self.matches_key(key))
    }

    fn matches_key(&self, key: &str) -> bool {
        if self.key.is_some() && normal_key(key) == self.key {
            return true;
        }
        shown(key).is_some_and(|text| text.to_lowercase() == self.text)
    }
}

const MODIFIERS: [&str; 8] = [
    "ctrl",
    "alt",
    "shift",
    "fn",
    "cmd",
    "super",
    "win",
    "secondary",
];

fn chord(text: &str) -> Option<String> {
    let (modifiers, keys): (Vec<&str>, Vec<&str>) = text
        .split(|c: char| c == '+' || c == '-' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .partition(|part| MODIFIERS.contains(part));
    let [key] = keys.as_slice() else {
        return None;
    };
    let mut parts = modifiers;
    parts.push(key);
    normal_key(&parts.join("-"))
}

#[must_use]
pub fn area_label(area: &str) -> String {
    let spaced = area.replace('_', " ");
    let mut chars = spaced.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}
