//! CM7 contract tests: native `Compress to ZIP…` action with target-matrix gating, suggested
//! archive naming, invalid-name / existing-file refusal, read-only `ArchiveFs` round-trip
//! verification, pane refresh, and stamp-verified journaled undo.

use std::io::Read as _;
use std::path::Path;
use std::sync::{Arc, Mutex};

use gpui_kit::TestAppContext;
use navo_core::shell_menu::MenuItem;
use navo_core::{
    AppState, Command, FsError, FsErrorKind, Location, OperationPlan, ProviderId, ProviderPath,
};
use navo_fs::archive::{ArchiveFs, archive_root, location as archive_location};
use navo_fs::{
    CancelToken, Capabilities, FakeFs, FsEntry, HeldFile, JobContext, JobLog, JobOutcome,
    Journaled, ListSink, LocalFs, PlacedFile, Provider, ProviderOps, StepOutcome, roll_back,
};

use super::super::{fake, options_for, settle, type_in};
use super::{Rig, rig_from};
use crate::browser::{JobStatus, OpLog, Operations};
use crate::window_view::shell_menu::targets::{ItemCapContext, ItemSnapshot, item_caps};

fn find_item(items: &[MenuItem], text: &str) -> Option<MenuItem> {
    items.iter().find_map(|item| {
        if item.text == text {
            return Some(item.clone());
        }
        item.children()
            .and_then(|children| find_item(children, text))
    })
}

fn item_of(rig: &Rig, cx: &mut TestAppContext, text: &str) -> Option<MenuItem> {
    rig.view.update(cx, |view, cx| {
        let menu = view.shell_menu_view()?.read(cx).menu().clone();
        find_item(&menu.items, text)
    })
}

fn local(path: &Path) -> Location {
    Location::local(ProviderPath::from_text(path.to_str().expect("utf-8"))).expect("local")
}

#[derive(Default, Clone)]
struct RecordedLog {
    plans: Arc<Mutex<Vec<OperationPlan>>>,
    done: Arc<Mutex<Vec<u32>>>,
    placed: Arc<Mutex<Vec<PlacedFile>>>,
}

struct RecordingOpLog {
    record: RecordedLog,
}

impl JobLog for RecordingOpLog {
    fn step(&mut self, seq: u32, outcome: StepOutcome) -> Result<(), FsError> {
        if outcome == StepOutcome::Done {
            self.record.done.lock().unwrap().push(seq);
        }
        Ok(())
    }

    fn undone(&mut self, _: u32, _: StepOutcome) -> Result<(), FsError> {
        Ok(())
    }

    fn journal_held(&mut self, _: &HeldFile) -> Result<bool, FsError> {
        Ok(false)
    }

    fn journal_placed(&mut self, file: &PlacedFile) -> Result<(), FsError> {
        self.record.placed.lock().unwrap().push(file.clone());
        Ok(())
    }
}

impl OpLog for RecordingOpLog {
    fn finish(&mut self, _: &JobOutcome, _: &dyn ProviderOps) -> Result<(), String> {
        Ok(())
    }
}

struct UndoCapture(Vec<(u32, StepOutcome)>);

impl JobLog for UndoCapture {
    fn step(&mut self, _: u32, _: StepOutcome) -> Result<(), FsError> {
        Ok(())
    }

    fn undone(&mut self, seq: u32, outcome: StepOutcome) -> Result<(), FsError> {
        self.0.push((seq, outcome));
        Ok(())
    }

    fn journal_held(&mut self, _: &HeldFile) -> Result<bool, FsError> {
        Ok(false)
    }
}

fn local_rig(cx: &mut TestAppContext, dir: &Path, recorded: Option<RecordedLog>) -> Rig {
    let mut options = options_for(fake(), AppState::new(local(dir)));
    options.provider = Arc::new(LocalFs::new());
    if let Some(record) = recorded {
        options.operations = Operations {
            log: Arc::new(move |plan| {
                record.plans.lock().unwrap().push(plan.clone());
                Ok(Box::new(RecordingOpLog {
                    record: record.clone(),
                }))
            }),
            ..Operations::unlogged()
        };
    }
    rig_from(cx, true, (fake(), options))
}

struct SftpStub(Arc<FakeFs>);

impl Provider for SftpStub {
    fn id(&self) -> ProviderId {
        navo_fs::remote::provider_id()
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            write: true,
            watch: false,
            recycle: false,
            rename: true,
        }
    }

    fn list(
        &self,
        folder: &Location,
        sink: &mut dyn ListSink,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        let mapped = self
            .0
            .location(folder.path().to_text().trim_start_matches('/'));
        self.0.list(&mapped, sink, cancel)
    }

    fn metadata(&self, location: &Location) -> Result<FsEntry, FsError> {
        let mapped = self
            .0
            .location(location.path().to_text().trim_start_matches('/'));
        self.0.metadata(&mapped)
    }
}

impl ProviderOps for SftpStub {
    fn create_folder(&self, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::NotSupportedYet))
    }
    fn create_file(&self, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::NotSupportedYet))
    }
    fn copy_file(
        &self,
        _: &Location,
        _: &Location,
        _: &mut dyn FnMut(u64),
        _: &CancelToken,
    ) -> Result<u64, FsError> {
        Err(FsError::new(FsErrorKind::NotSupportedYet))
    }
    fn rename(&self, _: &Location, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::NotSupportedYet))
    }
    fn replace(&self, _: &Location, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::NotSupportedYet))
    }
    fn remove_file(&self, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::NotSupportedYet))
    }
    fn remove_link(&self, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::NotSupportedYet))
    }
    fn remove_empty_folder(&self, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::NotSupportedYet))
    }
    fn recycle(&self, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::NotSupportedYet))
    }
    fn make_link(&self, _: &Location, _: &Location) -> Result<(), FsError> {
        Err(FsError::new(FsErrorKind::NotSupportedYet))
    }
}

fn open_compress_prompt(rig: &Rig, cx: &mut TestAppContext) {
    rig.press(cx, "menu");
    rig.type_text(cx, "compress");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
}

fn roll_back_recorded(recorded: &RecordedLog) -> (JobOutcome, Vec<(u32, StepOutcome)>) {
    let plan = recorded
        .plans
        .lock()
        .unwrap()
        .first()
        .cloned()
        .expect("recorded compress plan");
    let done = recorded.done.lock().unwrap().clone();
    let placed = recorded.placed.lock().unwrap().clone();
    let mut undo_log = UndoCapture(Vec::new());
    let mut ctx = JobContext {
        ops: &LocalFs::new(),
        log: &mut undo_log,
        cancel: &CancelToken::new(),
        progress: &mut |_| {},
    };
    let outcome = roll_back(
        &Journaled {
            plan: &plan,
            done: &done,
            held: &[],
            placed: &placed,
            held_unreadable: false,
            unsure: None,
            unmarked_removals: None,
        },
        &mut ctx,
    );
    (outcome, undo_log.0)
}

#[gpui_kit::test]
fn compress_target_matrix_enables_local_single_and_multi(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("dir");
    let work = dir.path().join("work");
    std::fs::create_dir_all(work.join("docs")).expect("docs");
    std::fs::write(work.join("notes.txt"), b"hello").expect("notes");

    let rig = local_rig(cx, &work, None);

    // 1. Single local folder (`docs`): Compress enabled, zero shell calls.
    rig.press(cx, "menu");
    assert!(
        item_of(&rig, cx, "Compress to ZIP…")
            .expect("single folder row")
            .enabled
    );
    assert!(rig.shell.opened.borrow().is_empty());
    rig.press(cx, "escape");

    // 2. Single local file (`notes.txt`): Compress enabled.
    rig.press(cx, "down");
    rig.press(cx, "menu");
    assert!(
        item_of(&rig, cx, "Compress to ZIP…")
            .expect("single file row")
            .enabled
    );
    rig.press(cx, "escape");

    // 3. Multi-selection (folder + file): Compress enabled.
    rig.press(cx, "up");
    rig.press(cx, "insert");
    rig.press(cx, "insert");
    rig.press(cx, "menu");
    assert!(
        item_of(&rig, cx, "Compress to ZIP…")
            .expect("multi local row")
            .enabled
    );
    rig.press(cx, "escape");
}

#[gpui_kit::test]
fn compress_target_matrix_disables_sftp_and_mixed_providers(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("dir");
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).expect("work");
    std::fs::write(work.join("notes.txt"), b"hello").expect("notes");

    let sftp_inner = fake();
    let sftp_loc = Location::with_provider(
        navo_fs::remote::provider_id(),
        ProviderPath::from_text("/home"),
    )
    .expect("sftp");
    let mut sftp_opts = options_for(sftp_inner.clone(), AppState::new(sftp_loc));
    sftp_opts.provider = Arc::new(SftpStub(sftp_inner.clone()));
    let sftp_rig = rig_from(cx, true, (sftp_inner, sftp_opts));
    sftp_rig.press(cx, "menu");
    assert!(
        !item_of(&sftp_rig, cx, "Compress to ZIP…")
            .expect("sftp row")
            .enabled,
        "Compress must be disabled on SFTP"
    );

    let local_provider = LocalFs::new();
    let pane_folder = local(&work);
    let ctx = ItemCapContext {
        provider: &local_provider,
        pane_folder: &pane_folder,
        other_folder: None,
        has_files_to_paste: false,
        can_compare: false,
        has_shell: true,
    };
    let sftp_item = Location::with_provider(
        navo_fs::remote::provider_id(),
        ProviderPath::from_text("/remote/a.txt"),
    )
    .expect("sftp item");
    let mixed_sftp = ItemSnapshot {
        rows: vec![0, 1],
        items: vec![local(&work.join("notes.txt")), sftp_item],
        single_folder: false,
        any_folder: false,
        single_stamp: None,
    };
    assert!(!item_caps(&mixed_sftp, false, &ctx).can_compress);

    let archive_item = archive_location(&work.join("a.zip"), "inside.txt").expect("archive item");
    let mixed_archive = ItemSnapshot {
        rows: vec![0, 1],
        items: vec![local(&work.join("notes.txt")), archive_item],
        single_folder: false,
        any_folder: false,
        single_stamp: None,
    };
    assert!(!item_caps(&mixed_archive, false, &ctx).can_compress);
}

#[gpui_kit::test]
fn compress_prompt_rejects_invalid_and_existing_names(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("dir");
    let work = dir.path().join("project_files");
    std::fs::create_dir_all(&work).expect("work");
    std::fs::write(work.join("report.txt"), b"report body").expect("report");
    std::fs::write(work.join("existing.zip"), b"keep-existing-zip").expect("existing");

    let rig = local_rig(cx, &work, None);
    rig.press(cx, "down"); // report.txt
    open_compress_prompt(&rig, cx);
    assert!(rig.view.read_with(cx, |view, _| view.prompt.is_some()));

    for bad in ["../escape.zip", "sub/evil.zip", "CON.zip", ".zip"] {
        rig.press(cx, "ctrl-a");
        type_in(cx, rig.window, &rig.view, bad);
        rig.press(cx, "enter");
        settle(cx, &rig.view);
        let (is_open, has_error) = rig.view.read_with(cx, |view, _| {
            (
                view.prompt.is_some(),
                view.prompt
                    .as_ref()
                    .and_then(|p| p.error.as_ref())
                    .is_some(),
            )
        });
        assert!(is_open, "invalid name {bad:?} must keep prompt open");
        assert!(has_error, "invalid name {bad:?} must show validation error");
    }

    rig.press(cx, "ctrl-a");
    type_in(cx, rig.window, &rig.view, "existing.zip");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(rig.view.read_with(cx, |view, _| {
        view.browser
            .jobs()
            .iter()
            .any(|job| matches!(job.status, JobStatus::Failed(_)))
    }));
    assert_eq!(
        std::fs::read(work.join("existing.zip")).expect("preserved"),
        b"keep-existing-zip"
    );
}

#[gpui_kit::test]
fn compress_prompt_submits_job_refreshes_pane_and_undoes_safely(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("dir");
    let work = dir.path().join("project_files");
    std::fs::create_dir_all(work.join("sub")).expect("sub");
    std::fs::write(work.join("report.txt"), b"report body").expect("report");

    let recorded = RecordedLog::default();
    let rig = local_rig(cx, &work, Some(recorded.clone()));
    rig.press(cx, "down"); // report.txt
    open_compress_prompt(&rig, cx);
    rig.press(cx, "ctrl-a");
    type_in(cx, rig.window, &rig.view, "custom_report");
    rig.press(cx, "enter");
    settle(cx, &rig.view);

    let zip_path = work.join("custom_report.zip");
    assert!(zip_path.is_file(), "custom_report.zip must be created");
    let archives = ArchiveFs::new();
    let root = archive_root(&local(&zip_path)).expect("archive root");
    let scan = archives
        .scan_extract(&root, None, &CancelToken::new())
        .expect("ArchiveFs read-back");
    assert_eq!(scan.items.len(), 1);
    let mut read_back = Vec::new();
    archives
        .read(&archive_location(&zip_path, "report.txt").expect("entry"))
        .expect("open report.txt")
        .read_to_end(&mut read_back)
        .expect("read");
    assert_eq!(read_back, b"report body");

    let listed = rig.view.read_with(cx, |view, _| {
        view.browser
            .state()
            .active_tab()
            .listing()
            .is_some_and(|listing| {
                listing
                    .entries()
                    .iter()
                    .any(|e| e.name == "custom_report.zip")
            })
    });
    assert!(listed, "pane listing must refresh to show new ZIP");

    let (outcome, undone) = roll_back_recorded(&recorded);
    assert_eq!(outcome, JobOutcome::Done);
    assert_eq!(undone, [(0, StepOutcome::Done)]);
    assert!(!zip_path.exists());
    assert!(work.join("report.txt").is_file());
}

#[gpui_kit::test]
fn compress_multi_selection_suggests_parent_folder_name_and_stale_snapshot_dismisses(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().expect("dir");
    let work = dir.path().join("release_pack");
    std::fs::create_dir_all(work.join("bin")).expect("bin");
    std::fs::write(work.join("bin/app.txt"), b"app").expect("app");
    std::fs::write(work.join("readme.txt"), b"readme").expect("readme");

    let rig = local_rig(cx, &work, None);

    // Stale snapshot (selection changes before invoking Compress) dismisses without opening prompt.
    rig.press(cx, "menu");
    rig.view.update(cx, |view, _| {
        let _ = view.browser.command(&Command::PaneCursorMove {
            to: navo_core::CursorMove::Down,
        });
    });
    rig.type_text(cx, "compress");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(rig.view.read_with(cx, |view, _| view.prompt.is_none()));

    // Mark both `bin` and `readme.txt` -> accept default suggested name (`release_pack.zip`).
    rig.press(cx, "up");
    rig.press(cx, "insert");
    rig.press(cx, "insert");
    open_compress_prompt(&rig, cx);
    rig.press(cx, "enter");
    settle(cx, &rig.view);

    let default_zip = work.join("release_pack.zip");
    assert!(
        default_zip.is_file(),
        "multi-selection default name must be <parent-folder>.zip"
    );
    let archives = ArchiveFs::new();
    let mut app_bytes = Vec::new();
    archives
        .read(&archive_location(&default_zip, "bin/app.txt").expect("app"))
        .expect("open app.txt")
        .read_to_end(&mut app_bytes)
        .expect("read");
    assert_eq!(app_bytes, b"app");

    let mut readme_bytes = Vec::new();
    archives
        .read(&archive_location(&default_zip, "readme.txt").expect("readme"))
        .expect("open readme.txt")
        .read_to_end(&mut readme_bytes)
        .expect("read");
    assert_eq!(readme_bytes, b"readme");
}

#[derive(Default, Clone)]
pub(super) struct CopyUndoStore {
    jobs: Arc<Mutex<Vec<CopyUndoRecord>>>,
}

struct CopyUndoRecord {
    plan: OperationPlan,
    done: Vec<u32>,
    stamps: std::collections::HashMap<u32, navo_fs::FileStamp>,
    undone: bool,
}

impl CopyUndoStore {
    pub(super) fn operations(&self) -> Operations {
        let store = self.clone();
        Operations {
            log: Arc::new(move |plan: &OperationPlan| {
                let mut jobs = store.jobs.lock().expect("lock");
                jobs.push(CopyUndoRecord {
                    plan: plan.clone(),
                    done: Vec::new(),
                    stamps: std::collections::HashMap::new(),
                    undone: false,
                });
                let index = jobs.len() - 1;
                Ok(Box::new(CopyUndoLog {
                    store: store.clone(),
                    index,
                    undoing: false,
                    placed: Vec::new(),
                }))
            }),
            ..Operations::unlogged()
        }
    }

    pub(super) fn hooks(&self) -> crate::browser::RenameHooks {
        let (last, undo, retire) = (self.clone(), self.clone(), self.clone());
        crate::browser::RenameHooks {
            log: None,
            last: Arc::new(move || {
                let jobs = last.jobs.lock().expect("lock");
                let Some((index, rec)) = jobs
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, rec)| !rec.undone && !rec.done.is_empty())
                else {
                    return Ok(None);
                };
                Ok(Some(crate::browser::UndoOffer {
                    job: u64::try_from(index + 1).expect("job"),
                    plan: rec.plan.clone(),
                    done: rec.done.clone(),
                    created_at: i64::try_from(index + 1).expect("created"),
                    restore_pending: false,
                    kind: crate::browser::UndoKind::Rename,
                }))
            }),
            undo_log: Arc::new(move |offer| {
                let index = usize::try_from(offer.job).expect("job") - 1;
                Ok(Box::new(CopyUndoLog {
                    store: undo.clone(),
                    index,
                    undoing: true,
                    placed: Vec::new(),
                }))
            }),
            retire: Arc::new(move |offer| {
                let index = usize::try_from(offer.job).expect("job") - 1;
                retire.jobs.lock().expect("lock")[index].undone = true;
                Ok(())
            }),
            presets: Arc::new(|| Ok(crate::browser::RenamePresetList::default())),
            save: Arc::new(|_, _| Ok(())),
            delete: Arc::new(|_| Ok(())),
        }
    }
}

struct CopyUndoLog {
    store: CopyUndoStore,
    index: usize,
    undoing: bool,
    placed: Vec<PlacedFile>,
}

impl JobLog for CopyUndoLog {
    fn rename_stamp(&self, seq: u32) -> Result<Option<navo_fs::FileStamp>, FsError> {
        Ok(self.store.jobs.lock().expect("lock")[self.index]
            .stamps
            .get(&seq)
            .copied())
    }

    fn step(&mut self, seq: u32, outcome: StepOutcome) -> Result<(), FsError> {
        if outcome == StepOutcome::Done {
            self.store.jobs.lock().expect("lock")[self.index]
                .done
                .push(seq);
        }
        Ok(())
    }

    fn undone(&mut self, seq: u32, outcome: StepOutcome) -> Result<(), FsError> {
        if outcome != StepOutcome::Failed {
            self.store.jobs.lock().expect("lock")[self.index]
                .done
                .retain(|&s| s != seq);
        }
        Ok(())
    }

    fn journal_held(&mut self, _: &HeldFile) -> Result<bool, FsError> {
        Ok(false)
    }

    fn journal_placed(&mut self, placed: &PlacedFile) -> Result<(), FsError> {
        self.placed.push(placed.clone());
        Ok(())
    }
}

impl OpLog for CopyUndoLog {
    fn finish(&mut self, outcome: &JobOutcome, _: &dyn ProviderOps) -> Result<(), String> {
        let mut jobs = self.store.jobs.lock().expect("lock");
        let rec = &mut jobs[self.index];
        if self.undoing {
            if *outcome == JobOutcome::Done {
                rec.undone = true;
            }
            return Ok(());
        }
        for (seq, step) in (0_u32..).zip(&rec.plan.steps) {
            if let navo_core::Step::CopyFile { target, .. } = step
                && let Some(file) = self
                    .placed
                    .iter()
                    .rev()
                    .find(|p| p.target.same_place(target))
            {
                rec.stamps.insert(seq, file.stamp);
            }
        }
        Ok(())
    }
}

#[gpui_kit::test]
fn compress_to_zip_ctrl_z_confirm_removes_zip_and_preserves_replaced_zip(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("dir");
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).expect("work");
    std::fs::write(work.join("01_alpha.txt"), b"alpha content").expect("alpha");

    let store = CopyUndoStore::default();
    let mut options = options_for(fake(), AppState::new(local(&work)));
    options.provider = Arc::new(LocalFs::new());
    options.operations = store.operations();
    options.rename = Some(store.hooks());
    let rig = rig_from(cx, true, (fake(), options));

    // 1. Compress 01_alpha.txt -> 01_alpha.zip via menu -> Ctrl+Z + confirm removes ZIP.
    open_compress_prompt(&rig, cx);
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    let zip_path = work.join("01_alpha.zip");
    assert!(zip_path.is_file(), "01_alpha.zip must be created");

    rig.press(cx, "ctrl-z");
    settle(cx, &rig.view);
    rig.frame(cx);
    let title = rig.view.read_with(cx, |view, _| {
        view.browser.pending().map(|pending| {
            crate::window_view::operate::confirm_props(pending)
                .title
                .to_string()
        })
    });
    assert!(
        title.as_deref().is_some_and(|t| t.contains("copy")),
        "Ctrl+Z after Compress must open copy-undo ConfirmDialog, got {title:?}"
    );
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(
        !zip_path.exists(),
        "confirmed Ctrl+Z must remove 01_alpha.zip"
    );
    assert_eq!(
        std::fs::read(work.join("01_alpha.txt")).expect("source intact"),
        b"alpha content"
    );

    // 2. Compress again -> externally overwrite ZIP -> Ctrl+Z + confirm preserves replaced ZIP.
    open_compress_prompt(&rig, cx);
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(zip_path.is_file());
    let replacement = b"externally replaced zip payload with distinct size";
    std::fs::write(&zip_path, replacement).expect("overwrite zip");

    rig.press(cx, "ctrl-z");
    settle(cx, &rig.view);
    rig.frame(cx);
    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_some()),
        "Ctrl+Z should open ConfirmDialog"
    );
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert_eq!(
        std::fs::read(&zip_path).expect("replaced zip must stay intact"),
        replacement
    );
}
