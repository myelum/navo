//! CM6 contract tests: native `Extract…` action on supported local archives with target-matrix
//! gating, destination prompt + conflict/skip preview before writes, safe streamed extraction
//! refusing traversal/symlinks/encrypted/changed archives, and clean journal rollback undo.

use std::io::{Cursor, Write as _};
use std::path::Path;
use std::sync::{Arc, Mutex};

use gpui_kit::TestAppContext;
use navo_core::shell_menu::MenuItem;
use navo_core::{
    AppState, Command, ConflictPolicy, FsError, FsErrorKind, Location, OperationPlan, ProviderId,
    ProviderPath,
};
use navo_fs::{
    CancelToken, Capabilities, FakeFs, FsEntry, HeldFile, JobContext, JobLog, JobOutcome,
    Journaled, ListSink, LocalFs, PlacedFile, Provider, ProviderOps, StepOutcome, roll_back,
};
use zip::write::SimpleFileOptions;

use super::super::{fake, options_for, settle, type_in};
use super::{Rig, rig_from};
use crate::browser::{JobStatus, OpLog, Operations};
use crate::window_view::operate::confirm_props;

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

fn write_zip(path: &Path, files: &[(&str, &[u8])]) {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    for (name, bytes) in files {
        writer.start_file(*name, options).expect("file");
        writer.write_all(bytes).expect("write");
    }
    std::fs::write(path, writer.finish().expect("finish").into_inner()).expect("zip");
}

fn tar_block(name: &[u8], kind: u8, linkname: &[u8], body: &[u8]) -> Vec<u8> {
    let mut header = vec![0_u8; 512];
    header[..name.len()].copy_from_slice(name);
    header[100..107].copy_from_slice(b"0000644");
    header[108..115].copy_from_slice(b"0000000");
    header[116..123].copy_from_slice(b"0000000");
    let size = format!("{:011o}", body.len());
    header[124..135].copy_from_slice(size.as_bytes());
    header[136..147].copy_from_slice(b"00000000000");
    header[148..156].fill(b' ');
    header[156] = kind;
    header[157..157 + linkname.len()].copy_from_slice(linkname);
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    let sum: u32 = header.iter().map(|b| u32::from(*b)).sum();
    let checksum = format!("{sum:06o}\0 ");
    header[148..156].copy_from_slice(checksum.as_bytes());
    let mut out = header;
    if !body.is_empty() {
        out.extend_from_slice(body);
        let pad = (512 - (body.len() % 512)) % 512;
        out.resize(out.len() + pad, 0);
    }
    out
}

fn write_tar_with_link_and_traversal(path: &Path) {
    let mut tar_bytes = Vec::new();
    tar_bytes.extend_from_slice(&tar_block(b"fine.txt", b'0', b"", b"safe"));
    tar_bytes.extend_from_slice(&tar_block(b"escape_link", b'2', b"../outside.txt", b""));
    tar_bytes.extend_from_slice(&tar_block(b"../evil.txt", b'0', b"", b"evil"));
    tar_bytes.extend_from_slice(&[0_u8; 1024]);
    std::fs::write(path, tar_bytes).expect("write tar");
}

fn write_encrypted_zip(path: &Path) {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file("secret.txt", SimpleFileOptions::default())
        .expect("file");
    writer.write_all(b"classified").expect("write");
    let mut bytes = writer.finish().expect("finish").into_inner();
    for (sig, offset) in [(b"PK\x03\x04", 6usize), (b"PK\x01\x02", 8usize)] {
        let positions: Vec<usize> = bytes
            .windows(4)
            .enumerate()
            .filter(|(_, w)| *w == sig)
            .map(|(at, _)| at + offset)
            .collect();
        for at in positions {
            bytes[at] |= 1;
        }
    }
    std::fs::write(path, bytes).expect("encrypted zip");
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

#[gpui_kit::test]
fn extract_row_target_matrix_only_offers_single_local_supported_archives(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(dir.path().join("folder.zip")).expect("folder named .zip");
    write_zip(&dir.path().join("bundle.zip"), &[("top.txt", b"top")]);
    write_zip(&dir.path().join("other.zip"), &[("b.txt", b"b")]);
    std::fs::write(dir.path().join("notes.txt"), b"notes").expect("notes");
    // Also put a nested zip inside outer.zip to verify virtual nested archives stay omitted.
    let inner_bytes = std::fs::read(dir.path().join("other.zip")).expect("inner");
    write_zip(
        &dir.path().join("outer.zip"),
        &[("inner.zip", &inner_bytes)],
    );

    let rig = local_rig(cx, dir.path(), None);
    // Rows (folders first): folder.zip, bundle.zip, notes.txt, other.zip, outer.zip
    // 1. Folder named `folder.zip`: must NOT offer Extract…
    rig.press(cx, "menu");
    assert!(item_of(&rig, cx, "Extract…").is_none());
    rig.press(cx, "escape");

    // 2. Single local `.zip` file (`bundle.zip`): MUST offer enabled Extract… with zero shell calls
    rig.press(cx, "down");
    rig.press(cx, "menu");
    let extract = item_of(&rig, cx, "Extract…").expect("single local zip must offer Extract…");
    assert!(extract.enabled);
    assert!(rig.shell.opened.borrow().is_empty());
    rig.press(cx, "escape");

    // 3. Regular `.txt` file: must NOT offer Extract…
    rig.press(cx, "down");
    rig.press(cx, "menu");
    assert!(item_of(&rig, cx, "Extract…").is_none());
    rig.press(cx, "escape");

    // 4. Marked mixed selection (`bundle.zip` + `notes.txt`): must NOT offer Extract…
    rig.press(cx, "up");
    rig.press(cx, "insert");
    rig.press(cx, "insert");
    rig.press(cx, "menu");
    assert!(item_of(&rig, cx, "Extract…").is_none());
    rig.press(cx, "escape");

    // 5. Folder background: must NOT offer Extract…
    rig.open_background(cx);
    assert!(item_of(&rig, cx, "Extract…").is_none());
    rig.press(cx, "escape");

    // 6. Nested archive inside an archive: must NOT offer Extract…
    let outer_root =
        navo_fs::archive::archive_root(&local(&dir.path().join("outer.zip"))).expect("outer root");
    rig.view.update(cx, |view, _| {
        view.browser
            .command(&Command::PaneNavigate {
                location: outer_root,
            })
            .expect("nav outer");
    });
    settle(cx, &rig.view);
    rig.press(cx, "menu");
    assert!(item_of(&rig, cx, "Extract…").is_none());
    rig.press(cx, "escape");

    // 7. SFTP archive: must NOT offer Extract…
    let fs = Arc::new(FakeFs::new());
    fs.add_file("remote/bundle.zip", 10);
    let sftp_root = Location::with_provider(
        navo_fs::remote::provider_id(),
        ProviderPath::from_text("/remote"),
    )
    .expect("sftp root");
    let mut sftp_opts = options_for(fake(), AppState::new(sftp_root));
    sftp_opts.provider = Arc::new(SftpStub(fs));
    let sftp_rig = rig_from(cx, true, (fake(), sftp_opts));
    sftp_rig.press(cx, "menu");
    assert!(item_of(&sftp_rig, cx, "Extract…").is_none());
}

fn open_extract_prompt(rig: &Rig, cx: &mut TestAppContext) {
    rig.press(cx, "menu");
    rig.type_text(cx, "extract");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
}

fn submit_dest(rig: &Rig, cx: &mut TestAppContext, dest: &Path) {
    type_in(cx, rig.window, &rig.view, dest.to_str().expect("utf-8"));
    rig.press(cx, "enter");
    settle(cx, &rig.view);
}

fn roll_back_recorded(recorded: &RecordedLog) -> JobOutcome {
    let plan = recorded
        .plans
        .lock()
        .unwrap()
        .first()
        .cloned()
        .expect("recorded extraction plan");
    let done = recorded.done.lock().unwrap().clone();
    let placed = recorded.placed.lock().unwrap().clone();
    let mut undo_log = UndoCapture(Vec::new());
    let mut ctx = JobContext {
        ops: &LocalFs::new(),
        log: &mut undo_log,
        cancel: &CancelToken::new(),
        progress: &mut |_| {},
    };
    roll_back(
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
    )
}

#[gpui_kit::test]
fn menu_extract_prompts_extracts_expected_children_and_undoes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("dir");
    let out = tempfile::tempdir().expect("out");
    let archive_path = dir.path().join("bundle.zip");
    write_zip(
        &archive_path,
        &[("docs/readme.txt", b"inside"), ("top.txt", b"top")],
    );
    let dest = out.path().join("unpacked");
    let recorded = RecordedLog::default();
    let rig = local_rig(cx, dir.path(), Some(recorded.clone()));

    open_extract_prompt(&rig, cx);
    assert!(rig.view.read_with(cx, |view, _| view.prompt.is_some()));
    assert!(!dest.exists());

    // Submit destination -> opens ConfirmDialog (still zero writes).
    submit_dest(&rig, cx, &dest);
    assert!(rig.view.read_with(cx, |view, _| view.prompt.is_none()));
    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_some())
    );
    assert!(!dest.exists());

    // Confirm extraction -> streams files via ArchiveFs + job journal.
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert_eq!(
        std::fs::read(dest.join("docs/readme.txt")).expect("readme"),
        b"inside"
    );
    assert_eq!(std::fs::read(dest.join("top.txt")).expect("top"), b"top");
    assert!(rig.shell.opened.borrow().is_empty());

    // Undo via journal rollback removes extracted files and newly created folders cleanly.
    assert_eq!(roll_back_recorded(&recorded), JobOutcome::Done);
    assert!(!dest.join("top.txt").exists());
    assert!(!dest.join("docs/readme.txt").exists());
    assert!(!dest.exists());
    assert!(archive_path.exists());
}

#[gpui_kit::test]
fn menu_extract_skips_traversal_and_symlinks_with_reasons_and_handles_conflicts(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().expect("dir");
    let out = tempfile::tempdir().expect("out");
    let archive_path = dir.path().join("tricky.tar");
    write_tar_with_link_and_traversal(&archive_path);
    std::fs::write(out.path().join("fine.txt"), b"old").expect("existing conflict");

    let rig = local_rig(cx, dir.path(), None);
    rig.press(cx, "menu");
    rig.type_text(cx, "extract");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    type_in(
        cx,
        rig.window,
        &rig.view,
        out.path().to_str().expect("utf-8"),
    );
    rig.press(cx, "enter");
    settle(cx, &rig.view);

    let (conflicts, refused, summary) = rig.view.read_with(cx, |view, _| {
        let pending = view.browser.pending().expect("pending confirm preview");
        let refused = pending
            .stream
            .as_ref()
            .map(|s| s.refused.clone())
            .unwrap_or_default();
        let summary = confirm_props(pending).summary.to_string();
        (pending.plan.conflicts.len(), refused, summary)
    });
    assert_eq!(conflicts, 1, "existing fine.txt must preview as a conflict");
    assert!(
        refused.iter().any(|r| r.name.contains("evil.txt")),
        "traversal must be listed as skipped with reason: {refused:?}"
    );
    assert!(
        refused.iter().any(|r| r.name.contains("escape_link")),
        "symlink must be listed as skipped with reason: {refused:?}"
    );
    assert!(
        summary.contains("skipped") || summary.contains("refused"),
        "confirm preview must mention skipped unsafe entries: {summary}"
    );

    // Switch conflict policy to OverwriteAll and confirm.
    rig.view.update(cx, |view, _| {
        assert!(view.browser.pick_policy(ConflictPolicy::OverwriteAll));
    });
    settle(cx, &rig.view);
    rig.press(cx, "enter");
    settle(cx, &rig.view);

    assert_eq!(
        std::fs::read(out.path().join("fine.txt")).expect("overwritten"),
        b"safe"
    );
    assert!(
        std::fs::symlink_metadata(out.path().join("escape_link")).is_err(),
        "symlink must not be created"
    );
    assert!(
        !out.path()
            .parent()
            .expect("parent")
            .join("evil.txt")
            .exists(),
        "traversal entry must never escape destination"
    );
    assert!(!out.path().join("evil.txt").exists());
}

#[gpui_kit::test]
fn menu_extract_encrypted_and_changed_archives_never_look_successful(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("dir");
    let out = tempfile::tempdir().expect("out");
    let locked = dir.path().join("locked.zip");
    write_encrypted_zip(&locked);
    let dest = out.path().join("locked_out");

    let rig = local_rig(cx, dir.path(), None);
    rig.press(cx, "menu");
    rig.type_text(cx, "extract");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    type_in(cx, rig.window, &rig.view, dest.to_str().expect("utf-8"));
    rig.press(cx, "enter");
    settle(cx, &rig.view);

    let (pending, statuses) = rig.view.read_with(cx, |view, _| {
        let statuses: Vec<JobStatus> = view
            .browser
            .jobs()
            .iter()
            .map(|job| job.status.clone())
            .collect();
        (view.browser.pending().is_some(), statuses)
    });
    assert!(
        !pending,
        "encrypted archive must not present a bogus confirm"
    );
    assert!(
        statuses
            .iter()
            .any(|status| matches!(status, JobStatus::Failed(msg) if msg.to_ascii_lowercase().contains("encrypt"))),
        "encrypted archive must fail clearly, never succeed: {statuses:?}"
    );
    assert!(!dest.exists(), "encrypted archive must write nothing");

    // Archive changed between menu open and submit -> fails clearly, writes nothing.
    let dir2 = tempfile::tempdir().expect("dir2");
    let mutable_zip = dir2.path().join("mutable.zip");
    write_zip(&mutable_zip, &[("a.txt", b"v1")]);
    let rig2 = local_rig(cx, dir2.path(), None);
    rig2.press(cx, "menu");
    rig2.type_text(cx, "extract");
    rig2.press(cx, "enter");
    settle(cx, &rig2.view);
    // Replace archive on disk with different size after menu captured its stamp.
    write_zip(&mutable_zip, &[("a.txt", b"replaced-with-longer-bytes")]);
    let dest2 = out.path().join("changed_out");
    type_in(cx, rig2.window, &rig2.view, dest2.to_str().expect("utf-8"));
    rig2.press(cx, "enter");
    settle(cx, &rig2.view);
    let statuses2: Vec<JobStatus> = rig2.view.read_with(cx, |view, _| {
        view.browser
            .jobs()
            .iter()
            .map(|job| job.status.clone())
            .collect()
    });
    assert!(
        statuses2
            .iter()
            .any(|status| matches!(status, JobStatus::Failed(_))),
        "changed archive must fail instead of silently extracting replacement: {statuses2:?}"
    );
    assert!(!dest2.exists());
}

#[gpui_kit::test]
fn menu_extract_cancel_stale_and_invalid_destination_write_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("dir");
    let out = tempfile::tempdir().expect("out");
    write_zip(&dir.path().join("a.zip"), &[("ok.txt", b"ok")]);
    std::fs::write(dir.path().join("b.txt"), b"plain").expect("b");
    let blocking_file = out.path().join("blocker.txt");
    std::fs::write(&blocking_file, b"keep").expect("blocker");
    let rig = local_rig(cx, dir.path(), None);

    // 1. Stale snapshot (selection moved before invoking Extract…) dismisses cleanly.
    rig.press(cx, "menu");
    rig.view.update(cx, |view, _| {
        let _ = view.browser.command(&Command::PaneCursorMove {
            to: navo_core::CursorMove::Down,
        });
    });
    rig.type_text(cx, "extract");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(rig.view.read_with(cx, |view, _| view.prompt.is_none()));
    rig.press(cx, "up");

    // 2. Cancel at destination prompt writes nothing.
    let cancel_dest = out.path().join("cancelled_prompt");
    open_extract_prompt(&rig, cx);
    type_in(
        cx,
        rig.window,
        &rig.view,
        cancel_dest.to_str().expect("utf-8"),
    );
    rig.press(cx, "escape");
    settle(cx, &rig.view);
    assert!(rig.view.read_with(cx, |view, _| view.prompt.is_none()));
    assert!(!cancel_dest.exists());

    // 3. Invalid scheme keeps prompt open; cancelling ConfirmDialog writes nothing.
    open_extract_prompt(&rig, cx);
    type_in(cx, rig.window, &rig.view, "archive:///tmp/foo.zip#");
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(rig.view.read_with(cx, |view, _| view.prompt.is_some()));

    let cancel_confirm = out.path().join("cancelled_confirm");
    rig.press(cx, "ctrl-a");
    submit_dest(&rig, cx, &cancel_confirm);
    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_some())
    );
    rig.press(cx, "escape");
    settle(cx, &rig.view);
    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_none())
    );
    assert!(!cancel_confirm.exists());

    // 4. Existing regular file destination fails cleanly and preserves the file.
    open_extract_prompt(&rig, cx);
    submit_dest(&rig, cx, &blocking_file);
    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_none())
    );
    assert!(rig.view.read_with(cx, |view, _| {
        view.browser
            .jobs()
            .iter()
            .any(|job| matches!(job.status, JobStatus::Failed(_)))
    }));
    assert_eq!(std::fs::read(&blocking_file).expect("kept"), b"keep");
}

#[gpui_kit::test]
fn menu_extract_only_unsafe_entries_refuses_cleanly(cx: &mut TestAppContext) {
    let out = tempfile::tempdir().expect("out");
    let dir_unsafe = tempfile::tempdir().expect("dir_unsafe");
    let unsafe_zip = dir_unsafe.path().join("only_bad.zip");
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default();
    writer.start_file("../escape.txt", opts).expect("evil");
    writer.write_all(b"x").expect("write");
    writer.add_symlink("sym", "../outside", opts).expect("sym");
    std::fs::write(&unsafe_zip, writer.finish().expect("finish").into_inner()).expect("write");

    let unsafe_rig = local_rig(cx, dir_unsafe.path(), None);
    let unsafe_dest = out.path().join("unsafe_only_out");
    open_extract_prompt(&unsafe_rig, cx);
    submit_dest(&unsafe_rig, cx, &unsafe_dest);
    assert!(
        unsafe_rig
            .view
            .read_with(cx, |view, _| view.browser.pending().is_none())
    );
    assert!(unsafe_rig.view.read_with(cx, |view, _| {
        view.browser
            .jobs()
            .iter()
            .any(|job| matches!(job.status, JobStatus::Failed(_)))
    }));
    assert!(!unsafe_dest.exists());
}

#[gpui_kit::test]
fn menu_extract_unsupported_compression_method_fails_clearly(cx: &mut TestAppContext) {
    let out = tempfile::tempdir().expect("out");
    let dir_method = tempfile::tempdir().expect("dir_method");
    let bad_method_zip = dir_method.path().join("method99.zip");
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file("data.bin", SimpleFileOptions::default())
        .expect("file");
    writer.write_all(b"payload-bytes").expect("write");
    let mut bytes = writer.finish().expect("finish").into_inner();
    for (sig, offset) in [(b"PK\x03\x04", 8usize), (b"PK\x01\x02", 10usize)] {
        let positions: Vec<usize> = bytes
            .windows(4)
            .enumerate()
            .filter(|(_, w)| *w == sig)
            .map(|(at, _)| at + offset)
            .collect();
        for at in positions {
            bytes[at] = 99;
            bytes[at + 1] = 0;
        }
    }
    std::fs::write(&bad_method_zip, bytes).expect("method99 zip");

    let method_rig = local_rig(cx, dir_method.path(), None);
    let method_dest = out.path().join("method_out");
    open_extract_prompt(&method_rig, cx);
    submit_dest(&method_rig, cx, &method_dest);
    method_rig.press(cx, "enter");
    settle(cx, &method_rig.view);
    let statuses: Vec<JobStatus> = method_rig.view.read_with(cx, |view, _| {
        view.browser
            .jobs()
            .iter()
            .map(|job| job.status.clone())
            .collect()
    });
    assert!(
        statuses.iter().any(|status| {
            matches!(status, JobStatus::Failed(msg) if msg.to_ascii_lowercase().contains("method") || msg.to_ascii_lowercase().contains("support"))
        }),
        "unsupported compression method must fail clearly with reason: {statuses:?}"
    );
    assert!(!method_dest.join("data.bin").exists());
}

#[gpui_kit::test]
fn extract_ctrl_z_confirm_removes_extracted_folder_and_leaves_archive_intact(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().expect("dir");
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).expect("work");
    let archive = work.join("05_sample.zip");
    write_zip(
        &archive,
        &[("hello.txt", b"hello"), ("nested/note.txt", b"note")],
    );

    let store = super::compress::CopyUndoStore::default();
    let mut options = options_for(fake(), AppState::new(local(&work)));
    options.provider = Arc::new(LocalFs::new());
    options.operations = store.operations();
    options.rename = Some(store.hooks());
    let rig = rig_from(cx, true, (fake(), options));

    let dest = work.join("05_sample_extracted");
    open_extract_prompt(&rig, cx);
    submit_dest(&rig, cx, &dest);
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(dest.join("hello.txt").is_file());
    assert!(dest.join("nested/note.txt").is_file());

    rig.press(cx, "ctrl-z");
    settle(cx, &rig.view);
    rig.frame(cx);
    assert!(
        rig.view
            .read_with(cx, |view, _| view.browser.pending().is_some()),
        "Ctrl+Z after Extract must open ConfirmDialog"
    );
    rig.press(cx, "enter");
    settle(cx, &rig.view);
    assert!(
        !dest.exists(),
        "confirmed Ctrl+Z after Extract must remove extracted files and folder"
    );
    assert!(archive.is_file(), "source archive must stay intact");
}
