use navo_core::Location;
use navo_fs::{FakeFs, ProviderOps};
use navo_store::StoreDirs;

use crate::jobs;

fn operations(
    dirs: Option<&StoreDirs>,
    home: &Location,
    ops: &dyn ProviderOps,
) -> (
    navo_ui::browser::Operations,
    Option<crate::crash::store::StoreStart>,
    Option<jobs::SharedJournal>,
) {
    operations_mode(dirs, home, ops, false)
}

fn operations_mode(
    dirs: Option<&StoreDirs>,
    home: &Location,
    ops: &dyn ProviderOps,
    experimental: bool,
) -> (
    navo_ui::browser::Operations,
    Option<crate::crash::store::StoreStart>,
    Option<jobs::SharedJournal>,
) {
    let mut start = crate::crash::store::check_with(
        dirs.map(|dirs| dirs.data.as_path()),
        false,
        ops,
        experimental,
    );
    let (operations, journal) = super::operations(
        (dirs, start.journal.clone()),
        home,
        experimental,
        &(std::sync::Arc::new(navo_fs::LocalFs::new()) as std::sync::Arc<dyn navo_fs::ProviderOps>),
    );
    start.share();
    let journal = journal.as_ref().map(jobs::SessionHolds::journal);
    (operations, dirs.map(|_| start), journal)
}

fn store(dir: &tempfile::TempDir) -> StoreDirs {
    StoreDirs {
        config: dir.path().join("config"),
        data: dir.path().join("data"),
    }
}

fn home() -> Location {
    Location::new("/home/admin").unwrap()
}

fn one_running_job(dirs: &StoreDirs) {
    dirs.ensure().unwrap();
    let journal = jobs::open(&dirs.journal_file()).unwrap();
    journal
        .lock()
        .unwrap()
        .create_job("copy", b"not a plan", 0, 0)
        .unwrap();
}

fn running_jobs(dirs: &StoreDirs) -> usize {
    let journal = jobs::open(&dirs.journal_file()).unwrap();
    let guard = journal.lock().unwrap();
    guard.unfinished().unwrap().len()
}

#[test]
fn without_store_folders_only_home_is_protected() {
    let (ops, lock, _) = operations(None, &home(), &FakeFs::new());
    assert_eq!(ops.protected, [home()]);
    assert!(lock.is_none());
}

#[test]
fn unavailable_journal_and_profile_notices_offer_safe_mode() {
    let dir = tempfile::tempdir().unwrap();
    let dirs = store(&dir);
    dirs.ensure().unwrap();
    std::fs::create_dir(dirs.journal_file()).unwrap();
    for profile in [None, Some(&dirs)] {
        let (operations, journal) = super::operations(
            (profile, None),
            &home(),
            true,
            &(std::sync::Arc::new(navo_fs::LocalFs::new())
                as std::sync::Arc<dyn navo_fs::ProviderOps>),
        );
        assert!(journal.is_none());
        let plan = navo_core::OperationPlan {
            kind: navo_core::OpKind::Copy,
            steps: Vec::new(),
            totals: navo_core::Totals {
                files: 0,
                folders: 0,
                bytes: 0,
            },
            risks: Vec::new(),
            conflicts: Vec::new(),
        };
        let Err(message) = (operations.log)(&plan) else {
            panic!("file changes must remain blocked");
        };
        assert!(
            message
                .message()
                .ends_with(&navo_l10n::tr("retention-safe-mode-help"))
        );
    }
}

#[test]
fn store_folders_are_protected_and_get_a_journal() {
    let dir = tempfile::tempdir().unwrap();
    let dirs = store(&dir);
    let (ops, lock, _) = operations(Some(&dirs), &home(), &FakeFs::new());
    assert_eq!(ops.protected.len(), 3);
    assert!(dirs.journal_file().exists());
    assert!(lock.is_some());
}

#[test]
fn the_first_instance_closes_jobs_left_running() {
    let dir = tempfile::tempdir().unwrap();
    let dirs = store(&dir);
    one_running_job(&dirs);
    let _started = operations(Some(&dirs), &home(), &FakeFs::new());
    assert_eq!(running_jobs(&dirs), 0);
}

#[test]
fn a_second_instance_leaves_the_first_ones_jobs_alone() {
    let dir = tempfile::tempdir().unwrap();
    let dirs = store(&dir);
    let first = operations(Some(&dirs), &home(), &FakeFs::new());
    one_running_job(&dirs);
    let second = operations(Some(&dirs), &home(), &FakeFs::new());
    assert_eq!(running_jobs(&dirs), 1);
    drop(second);
    drop(first);
}

#[test]
fn a_later_instance_leaves_a_live_instances_jobs_alone() {
    let dir = tempfile::tempdir().unwrap();
    let dirs = store(&dir);
    let first = operations(Some(&dirs), &home(), &FakeFs::new());
    let second = operations(Some(&dirs), &home(), &FakeFs::new());
    one_running_job(&dirs);
    drop(first);
    let _third = operations(Some(&dirs), &home(), &FakeFs::new());
    assert_eq!(running_jobs(&dirs), 1);
    drop(second);
}

#[test]
fn pane_folders_refuse_missing_folders() {
    let root = tempfile::tempdir().unwrap();
    let missing = root.path().join("missing");
    for side in ["--left", "--right"] {
        let start = crate::cli::Start {
            left: (side == "--left").then(|| missing.clone()),
            right: (side == "--right").then(|| missing.clone()),
            ..Default::default()
        };
        let error = super::pane_folders(&start).unwrap_err();
        assert!(error.contains(side) && error.contains("folder"), "{error}");
    }
}

#[test]
fn pane_folders_refuse_files() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("file.txt");
    std::fs::write(&file, "text").unwrap();
    let start = crate::cli::Start {
        left: Some(file),
        ..Default::default()
    };
    let error = super::pane_folders(&start).unwrap_err();
    assert!(
        error.contains("--left") && error.contains("folder"),
        "{error}"
    );
}

#[cfg(feature = "tester")]
#[test]
fn settings_read_is_marked_after_loading_finishes() {
    let mut completed = None;
    let _settings = super::finish_settings(
        || {
            completed = Some(std::time::Instant::now());
            None
        },
        &crate::settings::Follow {
            remember: crate::search_hooks::Remember::default(),
            git: std::sync::Arc::new(|_| {}),
            auto_updates: std::sync::Arc::new(|_, _| {}),
            terminal: std::sync::Arc::new(|_| {}),
            lsp: std::sync::Arc::new(|_| {}),
        },
    );
    let at = crate::metrics::all()
        .into_iter()
        .find_map(|(name, at)| (name == "settings read").then_some(at))
        .unwrap();
    assert!(
        at >= completed.unwrap(),
        "settings marked before completion"
    );
}

#[test]
fn clean_quitter_removes_the_crash_running_marker() {
    let dir = tempfile::tempdir().unwrap();
    let running = std::sync::Arc::new(crate::crash::Running::start(dir.path()).unwrap());
    let quit = super::quitter(
        (None, None, None),
        crate::profile::Cleanup::default(),
        Some(running),
        crate::jobs::maintenance::MaintenanceTimer::default(),
    );
    quit();
    assert!(!dir.path().join("running").exists());
    assert!(crate::crash::pending(dir.path()).is_none());
}

#[test]
fn a_recorded_failed_integrity_check_preserves_the_original_and_opens_a_fresh_journal() {
    let dir = tempfile::tempdir().unwrap();
    let dirs = store(&dir);
    one_running_job(&dirs);
    let db = dirs.journal_file();
    crate::crash::test_damage::fill_history(&db);
    crate::crash::test_damage::corrupt_last_page(&db);
    let bytes = std::fs::read(&db).unwrap();
    let sentinel = crate::crash::sentinel_path(&db);
    std::fs::write(&sentinel, b"").unwrap();
    let (ops, lock, _) = operations_mode(Some(&dirs), &home(), &FakeFs::new(), true);
    assert_eq!(ops.protected.len(), 3);
    drop((ops, lock));
    assert!(!sentinel.exists());
    assert_eq!(
        std::fs::read(dirs.data.join("navo.db.corrupt-1")).unwrap(),
        bytes
    );
    let (opened, _) = navo_store::Db::open(&db, false).unwrap();
    let journal = navo_store::JobJournal::new(opened).unwrap();
    assert_eq!(journal.unfinished().unwrap().len(), 0);
}

#[test]
fn a_corrupt_journal_found_during_recovery_is_put_on_record() {
    let dir = tempfile::tempdir().unwrap();
    let dirs = store(&dir);
    one_running_job(&dirs);
    let db = dirs.journal_file();
    let page = crate::crash::test_damage::root_page(&db, "job");
    crate::crash::test_damage::corrupt_page(&db, page);
    let _started = operations_mode(Some(&dirs), &home(), &FakeFs::new(), true);
    assert!(crate::crash::sentinel_path(&db).exists());
}

#[test]
fn delete_confirmation_retention_requires_the_flag_and_the_current_setting() {
    let root = tempfile::tempdir().unwrap();
    let dirs = store(&root);
    dirs.ensure().unwrap();
    let _start = crate::crash::store::check_with(Some(&dirs.data), false, &FakeFs::new(), false);
    std::fs::write(dirs.settings_file(), "[retention]\nretain-deletes = true\n").unwrap();
    let (normal, _) = super::operations(
        (Some(&dirs), None),
        &home(),
        false,
        &(std::sync::Arc::new(navo_fs::LocalFs::new()) as std::sync::Arc<dyn navo_fs::ProviderOps>),
    );
    assert!(normal.retain_deletes.is_none());
    let (experimental, _) = super::operations(
        (Some(&dirs), None),
        &home(),
        true,
        &(std::sync::Arc::new(navo_fs::LocalFs::new()) as std::sync::Arc<dyn navo_fs::ProviderOps>),
    );
    let active = experimental.retain_deletes.unwrap();
    assert!(active().is_some());
    std::fs::write(
        dirs.settings_file(),
        "[retention]\nretain-deletes = false\n",
    )
    .unwrap();
    assert!(active().is_none());
}

#[test]
fn overwrite_undo_requires_retention_and_kept_overwrites_when_the_dialog_opens() {
    let root = tempfile::tempdir().unwrap();
    let dirs = store(&root);
    dirs.ensure().unwrap();
    let _start = crate::crash::store::check_with(Some(&dirs.data), false, &FakeFs::new(), false);
    let local =
        || std::sync::Arc::new(navo_fs::LocalFs::new()) as std::sync::Arc<dyn navo_fs::ProviderOps>;
    let (off, _) = super::operations((Some(&dirs), None), &home(), false, &local());
    assert!(off.retain_overwrites.is_none());
    let (on, _) = super::operations((Some(&dirs), None), &home(), true, &local());
    let undoes = on.retain_overwrites.unwrap();
    assert!(undoes());
    let settings = dirs.settings_file();
    std::fs::write(&settings, "[retention]\nretain-overwrites = false\n").unwrap();
    assert!(!undoes());
    std::fs::write(&settings, "[retention]\nretain-overwrites = true\n").unwrap();
    assert!(undoes());
    std::fs::write(&settings, "[retention\nbroken").unwrap();
    assert!(!undoes(), "an unreadable setting fails closed");
}

#[test]
fn semantic_diff_registry_respects_automotive_module_switch() {
    let disabled = super::semantic_diff_registry(false);
    assert!(disabled.is_empty());
    assert_eq!(disabled.len(), 0);
    assert!(
        disabled
            .find(std::path::Path::new("a.map"), std::path::Path::new("b.map"))
            .is_none()
    );
    assert!(
        disabled
            .find(std::path::Path::new("a.elf"), std::path::Path::new("b.elf"))
            .is_none()
    );
    let backend_off = crate::compare::diff::DiffBackend::default().with_semantic_diff(disabled);
    assert!(backend_off.semantic_diff().is_empty());

    let enabled = super::semantic_diff_registry(true);
    assert_eq!(enabled.len(), 1);
    assert_eq!(
        enabled.provider_ids().collect::<Vec<_>>(),
        vec!["firmware-diff"]
    );
    assert_eq!(
        enabled
            .find(std::path::Path::new("a.map"), std::path::Path::new("b.map"))
            .map(|provider| provider.id()),
        Some("firmware-diff")
    );
    assert_eq!(
        enabled
            .find(std::path::Path::new("a.elf"), std::path::Path::new("b.elf"))
            .map(|provider| provider.id()),
        Some("firmware-diff")
    );
    let backend_on = crate::compare::diff::DiffBackend::default().with_semantic_diff(enabled);
    assert_eq!(backend_on.semantic_diff().len(), 1);
}

const AUTOMOTIVE_SAMPLES: [(&str, &[u8], &str, &str); 7] = [
    (
        "app.map",
        b"TASKING VX-toolset for TriCore linker map file\n* Link Result\n* Locate Result\n",
        "linker-map",
        "text",
    ),
    (
        "app.elf",
        b"\x7fELF\x01\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00",
        "elf",
        "hex",
    ),
    (
        "bus.dbc",
        b"BO_ 42 Frame: 8 Sender\n SG_ Speed : 0|8@1+ (1,0) [0|255] \"rpm\" Receiver\n",
        "dbc",
        "text",
    ),
    (
        "ecu.a2l",
        b"ASAP2_VERSION 1 71\n/begin PROJECT Demo \"\"\n/end PROJECT\n",
        "a2l",
        "text",
    ),
    (
        "chips.mdf",
        b"space linear 1 8\nchip pflash0 10 8 0x4000 rom\nmap 1 0x80000000 0x2000 10 0\n",
        "memory-definition",
        "text",
    ),
    (
        "bus.asc",
        b"date Mon Oct 27 10:00:00.000 am 2026\nbase hex  timestamps absolute\n   0.010000 1  123 Rx d 2 01 02\n",
        "can-trace",
        "text",
    ),
    (
        "app.hex",
        b":0400000001020304F2\n:00000001FF\n",
        "memory",
        "text",
    ),
];

#[test]
fn automotive_module_switch_controls_viewer_kinds_and_semantic_diff() {
    use navo_ui::window_view::Sniff;

    let off = super::viewer_kinds(false);
    let on = super::viewer_kinds(true);
    let off_diff = super::semantic_diff_registry(false);
    let on_diff = super::semantic_diff_registry(true);

    assert!(off_diff.is_empty());
    assert_eq!(
        on_diff.provider_ids().collect::<Vec<_>>(),
        vec!["firmware-diff"]
    );

    let automotive_ids: [&str; 7] = AUTOMOTIVE_SAMPLES.map(|(_, _, id, _)| id);
    for (name, head, automotive_id, core_fallback) in AUTOMOTIVE_SAMPLES {
        let sniff = Sniff {
            head,
            name,
            len: head.len() as u64,
        };
        let off_ids: Vec<&str> = off.choose(&sniff).into_iter().map(|k| k.id()).collect();
        assert!(
            off_ids.iter().all(|id| !automotive_ids.contains(id)),
            "{name}: automotive=false must not sniff automotive kinds, got {off_ids:?}"
        );
        assert_eq!(
            off_ids.first().copied(),
            Some(core_fallback),
            "{name}: automotive=false should fall back to {core_fallback}, got {off_ids:?}"
        );

        let on_ids: Vec<&str> = on.choose(&sniff).into_iter().map(|k| k.id()).collect();
        assert_eq!(
            on_ids.first().copied(),
            Some(automotive_id),
            "{name}: automotive=true should prefer {automotive_id}, got {on_ids:?}"
        );
    }
}

mod main_compat;

mod startup;
