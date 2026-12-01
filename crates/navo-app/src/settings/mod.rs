use navo_cache::DiskListings;
use navo_diag::{DiskKind, DiskState};
use std::fs;
#[cfg(feature = "tester")]
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use navo_core::Location;
use navo_core::list_text::join_list;
use navo_fs::Watch;
use navo_store::{
    Saved, SettingValue, Settings, SettingsError, SettingsStore, settings_key_line,
    settings_section_line,
};
use navo_ui::settings::{Change, Control, FieldSpec, Value, Values};
use navo_ui::window_view::{FindLine, KeyLine, SaveReport, SettingsHooks, SettingsNews};

use crate::watch_file::watch_file;
use ledger::LedgerFile;

mod guide_hint;
mod layout_edit;
mod ledger;
mod paused;
mod reload;
mod skipped;
mod start;

pub(crate) use guide_hint::{take as take_marker, wire as wire_guide_hint};
pub(crate) use navo_ui::settings::stored_value;
pub use reload::{Follow, Reloader};
pub use start::{Loaded, start_from};
#[cfg(test)]
use start::{follow_defaults, spawn, start, start_sharing, start_waiting};

const FILE: &str = "navo.toml";

type Shared = Arc<Mutex<SettingsStore>>;

#[cfg(test)]
#[must_use]
pub fn hooks(loaded: Option<Loaded>) -> SettingsHooks {
    parts(loaded).0
}

pub fn live(loaded: Option<Loaded>, follow: &Follow) -> (SettingsHooks, Option<Watch>) {
    let (carrier, sender) = SettingsHooks::none().channel();
    if let Some(loaded) = &loaded {
        follow.apply(loaded.store.current());
    }
    let (hooks, watching) = watching(loaded, Some(follow.clone()), move |news| {
        let _ = sender.send(news);
    });
    let hooks = SettingsHooks {
        news: carrier.news,
        ..hooks
    };
    (hooks, watching)
}

#[cfg(test)]
pub fn watched(
    loaded: Option<Loaded>,
    on_news: impl FnMut(SettingsNews) + Send + 'static,
) -> (SettingsHooks, Option<Watch>) {
    watching(loaded, None, on_news)
}

fn watching(
    mut loaded: Option<Loaded>,
    follow: Option<Follow>,
    on_news: impl FnMut(SettingsNews) + Send + 'static,
) -> (SettingsHooks, Option<Watch>) {
    let late = loaded.as_mut().and_then(|loaded| loaded.late.take());
    let changes = loaded
        .as_mut()
        .map(|loaded| std::mem::take(&mut loaded.default_changes))
        .unwrap_or_default();
    let guarded = paused::guarded(loaded.as_ref());
    let skipped = loaded.as_ref().and_then(start_skipped);
    let (hooks, shared) = parts(loaded);
    let Some((path, store)) = shared else {
        return (hooks, None);
    };
    let problem = hooks.load_error.as_ref().map(ToString::to_string);
    let problem = problem.filter(|_| skipped.is_none());
    let reloader = Reloader::new(store, problem)
        .following(follow)
        .guarding(guarded)
        .skipping(skipped);
    let reloader = reload::Delivery::new(reloader, on_news);
    let watched = reloader.clone();
    let watching = watch_file(&path, move || {
        reload::deliver(&watched);
    });
    reload::deliver(&reloader);
    reload::announce(&reloader, &changes);
    reload::receive_late(late, reloader);
    if watching.is_none() {
        tracing::warn!(
            "the settings folder is not watched; navo.toml changes apply at the next start"
        );
    }
    (hooks, watching)
}

fn parts(loaded: Option<Loaded>) -> (SettingsHooks, Option<(PathBuf, Shared)>) {
    let path = loaded.as_ref().map(|loaded| loaded.path.clone());
    let guarded = paused::guarded(loaded.as_ref());
    let ledger = Mutex::new(LedgerFile::new(
        loaded.as_ref().and_then(|loaded| loaded.ledger.clone()),
    ));
    let load_error = loaded
        .as_ref()
        .and_then(|loaded| loaded.report.error.as_ref())
        .map(|error| paused::describe(error, guarded.as_deref()))
        .or_else(|| loaded.as_ref().and_then(start_skipped));
    if let Some(message) = &load_error {
        report(message);
    }
    let values = loaded
        .as_ref()
        .map_or_else(Values::default, |loaded| values_of(&loaded.store));
    let store = loaded.map(|loaded| Arc::new(Mutex::new(loaded.store)));
    let shared = path.clone().zip(store.clone());
    let edit_layout = layout_edit::hook(store.clone());
    let session = Arc::new(Mutex::new(values.clone()));
    let hooks = SettingsHooks {
        values,
        load_error: load_error.map(Into::into),
        save: Arc::new(move |changes| {
            let saved = match &store {
                Some(store) => save(store, &ledger, changes),
                None => SaveReport::saved(remember(&session, changes)),
            };
            if let Some(message) = &saved.error {
                report(message);
            }
            saved
        }),
        file: path.as_deref().and_then(location_of),
        line_of: line_finder(path),
        news: None,
        edit_layout,
        ..SettingsHooks::none()
    };
    (hooks, shared)
}

fn save(
    store: &Mutex<SettingsStore>,
    ledger: &Mutex<LedgerFile>,
    changes: &[Change],
) -> SaveReport {
    let mut store = store.lock().unwrap_or_else(PoisonError::into_inner);
    let mut ledger = ledger.lock().unwrap_or_else(PoisonError::into_inner);
    let mut report = SaveReport::saved(Values::default());
    for change in changes {
        match save_one(&mut store, &mut ledger, change) {
            Ok(saved) => {
                if !saved.was_present {
                    report.was_absent.push(change.field);
                }
                let problem = saved.durability_error.or(saved.ledger_error);
                if let Some(error) = problem {
                    report.error = Some(describe(&error));
                }
            }
            Err(problem) => {
                report.failed.push(change.field);
                report.error = Some(describe(&problem));
            }
        }
    }
    report.values = values_of(&store);
    report.generation = store.generation();
    report
}

fn save_one(
    store: &mut SettingsStore,
    ledger: &mut LedgerFile,
    change: &Change,
) -> Result<Saved, SettingsError> {
    if change.value != Value::Reset {
        return store.save_preserving_edits(change.key(), stored_value(change));
    }
    let defaults = Settings::default();
    match ledger.open() {
        Ok(db) => store.reset(change.key(), db, &defaults),
        Err(error) => {
            let mut saved = store.reset(change.key(), None, &defaults)?;
            saved.ledger_error = Some(error);
            Ok(saved)
        }
    }
}

fn remember(session: &Mutex<Values>, changes: &[Change]) -> Values {
    let mut values = session.lock().unwrap_or_else(PoisonError::into_inner);
    *values = changes
        .iter()
        .fold(values.clone(), |all, one| all.with(one));
    values.clone()
}

fn start_skipped(loaded: &Loaded) -> Option<String> {
    skipped::message(&loaded.report.unknown_keys)
}

fn location_of(path: &Path) -> Option<Location> {
    Location::new(path.to_str()?).ok()
}

fn line_finder(path: Option<PathBuf>) -> FindLine {
    Arc::new(move |key| {
        let text = fs::read_to_string(path.as_ref()?).ok()?;
        let found = settings_key_line(&text, key);
        let line = found.unwrap_or_else(|| settings_section_line(&text, key));
        Some(KeyLine {
            line: u64::try_from(line).ok()?,
            is_missing: found.is_none(),
        })
    })
}

fn describe(error: &SettingsError) -> String {
    format!("{FILE}: {error}")
}

#[allow(
    clippy::print_stderr,
    reason = "settings errors go to the diagnostics stream until the GUI log exists"
)]
fn report(message: &str) {
    eprintln!("settings: {message}");
}

pub fn values_of(store: &SettingsStore) -> Values {
    let defaults = Values::default();
    let settings = store.current();
    let built_in = Settings::default();
    Values::from_fn(|spec| {
        value_of(spec, settings.value_at(spec.key))
            .unwrap_or_else(|| defaults.get(spec.field).clone())
    })
    .marked(|spec| store.is_users(spec.key, &built_in))
    .with_layout_presets(
        settings
            .layout
            .presets
            .iter()
            .map(|preset| (preset.name.as_str(), preset.tiles.as_str())),
    )
}

fn value_of(spec: &FieldSpec, stored: Option<SettingValue>) -> Option<Value> {
    match (spec.control, stored) {
        (Control::Choices(options, _), Some(SettingValue::Text(name))) => options
            .iter()
            .position(|option| option.toml == name)
            .map(Value::Pick),
        (Control::Choices(options, _), Some(SettingValue::Tenths(tenths))) => {
            let label = format!("{}.{}", tenths / 10, tenths % 10);
            options
                .iter()
                .position(|option| option.toml == label)
                .map(Value::Pick)
        }
        (Control::Toggle, Some(SettingValue::Bool(flag))) => Some(Value::Flag(flag)),
        (Control::Number, Some(SettingValue::Integer(number))) => Some(Value::Number(number)),
        (Control::Text, Some(SettingValue::List(items))) => {
            Some(Value::Text(join_list(&items).into()))
        }
        (Control::Text | Control::Tool, Some(SettingValue::Text(text))) => {
            Some(Value::Text(text.into()))
        }
        (Control::Text, None) => Some(Value::Text("".into())),
        _ => None,
    }
}

#[cfg(test)]
mod layout_edit_tests;
#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod notice_tests;
#[cfg(test)]
mod paused_tests;
#[cfg(test)]
mod start_tests;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod tests;

pub(crate) fn wire_diagnostics(
    hooks: &mut navo_ui::window_view::SettingsHooks,
    #[cfg_attr(
        not(feature = "tester"),
        expect(unused_variables, reason = "only the tester build reads it")
    )]
    crash: &crate::crash_report::CrashStart,
    dirs: Option<&navo_store::StoreDirs>,
) {
    let data = dirs.map(|dirs| dirs.data.clone());
    hooks.data_folder = data.as_deref().and_then(location_of);
    let scan_data = data.clone();
    hooks.disk_use = Arc::new(move || diagnostic_rows(scan_data.as_deref()));
    #[cfg(feature = "tester")]
    wire_report(hooks, crash, data);
}

#[cfg(feature = "tester")]
fn wire_report(
    hooks: &mut navo_ui::window_view::SettingsHooks,
    crash: &crate::crash_report::CrashStart,
    data: Option<PathBuf>,
) {
    let started = crash.started;
    let diagnostics = crash.diagnostics.clone();
    hooks.save_diagnostic_report = Arc::new(move || {
        let folder =
            crate::crash::desktop_dir().ok_or_else(|| navo_l10n::tr("diagnostics-no-desktop"))?;
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        save_on_desktop(&folder, &stamp, |path| {
            crate::diag::write_on_demand(path, started, &diagnostics, data.as_deref()).map(drop)
        })
        .map_err(|error| error.to_string())
    });
}

fn diagnostic_rows(data: Option<&Path>) -> Vec<navo_ui::settings::DiagnosticRow> {
    let mut stats = data.and_then(|data| DiskListings::stored(&data.join("cache.db")));
    let user_index = data.map(|data| data.join("index"));
    crate::diag::disk_use(data)
        .locations
        .into_iter()
        .map(|location| {
            let id = match location.kind {
                DiskKind::ListingCache => "diagnostics-listings",
                DiskKind::Journal => "diagnostics-journal",
                DiskKind::Session => "diagnostics-session",
                DiskKind::Index => {
                    if user_index.as_deref() == Some(location.path.as_path()) {
                        "diagnostics-index-user"
                    } else {
                        "diagnostics-index-machine"
                    }
                }
                DiskKind::LogsAndCrashes => "diagnostics-logs",
                DiskKind::PerformanceRecordings => "diagnostics-recordings",
            };
            let stats = matches!(location.kind, DiskKind::ListingCache)
                .then(|| stats.take())
                .flatten();
            navo_ui::settings::DiagnosticRow {
                name: navo_l10n::tr(id).into(),
                path: location.path.to_string_lossy().into_owned().into(),
                bytes: location.usage.bytes,
                at_least: location.usage.state == DiskState::AtLeast,
                entries: stats.map(|stats| stats.entries),
                budget: stats.map(|stats| stats.budget),
            }
        })
        .collect()
}

#[cfg(feature = "tester")]
fn save_on_desktop(
    folder: &Path,
    stamp: &str,
    write: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let mut last = io::Error::from(io::ErrorKind::AlreadyExists);
    for attempt in 1..=9 {
        let suffix = if attempt == 1 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        let path = folder.join(format!(
            "{}-diagnostics-{stamp}{suffix}.zip",
            navo_core::brand::SLUG
        ));
        match write(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => last = error,
            Err(error) => return Err(error),
        }
    }
    Err(last)
}
