//! Unit tests for `ArchiveFs::scan_extract` and archive extraction rollback undo.

use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::Arc;

use navo_core::{FsError, ItemKind, Location, OpKind, OperationPlan, ProviderPath, Step, Totals};
use zip::write::SimpleFileOptions;

use super::super::{
    ArchiveFs, ArchiveKind, ExtractError, ExtractLimits, ExtractSkipReason, UnsafeReason,
    archive_root, location,
};
use crate::{
    CancelToken, FileStamp, HeldFile, JobContext, JobLog, JobOutcome, Journaled, LocalFs,
    PlacedFile, Sources, StepOutcome, roll_back, run_job_with_sources,
};

fn local(path: &Path) -> Location {
    Location::local(ProviderPath::from_text(path.to_str().unwrap())).unwrap()
}

#[derive(Default)]
struct CaptureLog {
    done: Vec<u32>,
    placed: Vec<PlacedFile>,
    undone: Vec<(u32, StepOutcome)>,
}

impl JobLog for CaptureLog {
    fn step(&mut self, seq: u32, outcome: StepOutcome) -> Result<(), FsError> {
        if outcome == StepOutcome::Done {
            self.done.push(seq);
        }
        Ok(())
    }

    fn undone(&mut self, seq: u32, outcome: StepOutcome) -> Result<(), FsError> {
        self.undone.push((seq, outcome));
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

#[test]
fn scan_extract_builds_tree_with_implicit_folders_and_skips_unsafe_and_zip_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("mix.zip");
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default();
    writer.start_file("docs/nested/a.txt", opts).unwrap();
    writer.write_all(b"hello").unwrap();
    writer.start_file("../evil.txt", opts).unwrap();
    writer.write_all(b"nope").unwrap();
    writer.start_file("CON.txt", opts).unwrap();
    writer.write_all(b"win").unwrap();
    writer.add_symlink("link", "../outside.txt", opts).unwrap();
    std::fs::write(&archive, writer.finish().unwrap().into_inner()).unwrap();

    let fs = ArchiveFs::new();
    let root = archive_root(&local(&archive)).unwrap();
    let scan = fs.scan_extract(&root, None, &CancelToken::new()).unwrap();

    let shapes: Vec<(u32, ItemKind, String)> = scan
        .items
        .iter()
        .map(|item| {
            (
                item.depth,
                item.kind.clone(),
                item.location
                    .name()
                    .map(|n| n.to_text())
                    .unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        shapes,
        vec![
            (0, ItemKind::Folder, "docs".to_owned()),
            (1, ItemKind::Folder, "nested".to_owned()),
            (2, ItemKind::File, "a.txt".to_owned()),
        ]
    );
    assert!(scan.skipped.iter().any(|s| {
        s.name == "../evil.txt" && s.reason == ExtractSkipReason::Unsafe(UnsafeReason::Parent)
    }));
    assert!(scan.skipped.iter().any(|s| {
        s.name == "CON.txt" && s.reason == ExtractSkipReason::Unsafe(UnsafeReason::WindowsName)
    }));
    assert!(scan.skipped.iter().any(|s| {
        s.name == "link" && s.reason == ExtractSkipReason::Special(ArchiveKind::Symlink)
    }));
}

#[test]
fn scan_extract_prunes_implicit_folder_holding_only_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("only_link.zip");
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .add_symlink("ghost/sym", "../outside.txt", SimpleFileOptions::default())
        .unwrap();
    std::fs::write(&archive, writer.finish().unwrap().into_inner()).unwrap();

    let fs = ArchiveFs::new();
    let root = archive_root(&local(&archive)).unwrap();
    let scan = fs.scan_extract(&root, None, &CancelToken::new()).unwrap();
    assert!(
        scan.items.is_empty(),
        "implicit folder with only link must be pruned"
    );
    assert_eq!(scan.skipped.len(), 1);
    assert_eq!(scan.skipped[0].name, "ghost/sym");
}

#[test]
fn scan_extract_enforces_entry_limit_byte_budget_and_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("sized.zip");
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default();
    writer.start_file("a.txt", opts).unwrap();
    writer.write_all(b"123456").unwrap();
    writer.start_file("b.txt", opts).unwrap();
    writer.write_all(b"7890").unwrap();
    std::fs::write(&archive, writer.finish().unwrap().into_inner()).unwrap();

    let fs = ArchiveFs::new();
    let root = archive_root(&local(&archive)).unwrap();

    let truncated = fs.scan_extract_with_limits(
        &root,
        None,
        ExtractLimits {
            max_entries: 1,
            max_bytes: 1024,
        },
        &CancelToken::new(),
    );
    assert_eq!(truncated, Err(ExtractError::Truncated { limit: 1 }));

    let over_budget = fs.scan_extract_with_limits(
        &root,
        None,
        ExtractLimits {
            max_entries: 10,
            max_bytes: 8,
        },
        &CancelToken::new(),
    );
    assert_eq!(over_budget, Err(ExtractError::OverBudget { limit: 8 }));

    let cancel = CancelToken::new();
    cancel.cancel();
    let cancelled = fs.scan_extract(&root, None, &cancel);
    assert_eq!(cancelled, Err(ExtractError::Cancelled));
}

#[test]
fn scan_extract_rejects_encrypted_and_changed_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("normal.zip");
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file("a.txt", SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"hello").unwrap();
    let bytes = writer.finish().unwrap().into_inner();
    std::fs::write(&archive, &bytes).unwrap();

    let fs = ArchiveFs::new();
    let root = archive_root(&local(&archive)).unwrap();
    let wrong_stamp = FileStamp {
        size: bytes.len() as u64 + 1,
        modified_ms: None,
    };
    assert_eq!(
        fs.scan_extract(&root, Some(wrong_stamp), &CancelToken::new()),
        Err(ExtractError::Changed)
    );

    let locked = dir.path().join("locked.zip");
    let mut enc = bytes;
    for (sig, offset) in [(b"PK\x03\x04", 6usize), (b"PK\x01\x02", 8usize)] {
        let spots: Vec<usize> = enc
            .windows(4)
            .enumerate()
            .filter(|(_, w)| *w == sig)
            .map(|(at, _)| at + offset)
            .collect();
        for at in spots {
            enc[at] |= 1;
        }
    }
    std::fs::write(&locked, enc).unwrap();
    let locked_root = archive_root(&local(&locked)).unwrap();
    assert!(matches!(
        fs.scan_extract(&locked_root, None, &CancelToken::new()),
        Err(ExtractError::Encrypted { .. })
    ));
}

#[test]
fn roll_back_of_archive_extract_removes_files_but_keeps_copy_if_archive_deleted() {
    for delete_archive in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("bundle.zip");
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file("top.txt", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"payload").unwrap();
        std::fs::write(&archive, writer.finish().unwrap().into_inner()).unwrap();

        let dest = dir.path().join("unpacked");
        let target_file = dest.join("top.txt");
        let plan = OperationPlan {
            kind: OpKind::Copy,
            steps: vec![
                Step::MakeFolder {
                    target: local(&dest),
                },
                Step::CopyFile {
                    source: location(&archive, "top.txt").unwrap(),
                    target: local(&target_file),
                    size: 7,
                },
            ],
            totals: Totals {
                files: 1,
                folders: 1,
                bytes: 7,
            },
            conflicts: Vec::new(),
            risks: Vec::new(),
        };
        let ops = LocalFs::new();
        let sources = Sources::new().with(Arc::new(ArchiveFs::new()));
        let mut log = CaptureLog::default();
        let outcome = {
            let mut ctx = JobContext {
                ops: &ops,
                log: &mut log,
                cancel: &CancelToken::new(),
                progress: &mut |_| {},
            };
            run_job_with_sources(&plan, &[], &mut ctx, &sources)
        };
        assert_eq!(outcome, JobOutcome::Done);
        assert_eq!(std::fs::read(&target_file).unwrap(), b"payload");

        if delete_archive {
            std::fs::remove_file(&archive).unwrap();
        }

        let mut undo_log = CaptureLog::default();
        let rolled = {
            let mut ctx = JobContext {
                ops: &ops,
                log: &mut undo_log,
                cancel: &CancelToken::new(),
                progress: &mut |_| {},
            };
            roll_back(
                &Journaled {
                    plan: &plan,
                    done: &log.done,
                    held: &[],
                    placed: &log.placed,
                    held_unreadable: false,
                    unsure: None,
                    unmarked_removals: None,
                },
                &mut ctx,
            )
        };
        assert_eq!(rolled, JobOutcome::Done);
        if delete_archive {
            assert!(
                target_file.exists(),
                "rollback must preserve extracted copy if source archive is gone"
            );
        } else {
            assert!(!target_file.exists());
            assert!(!dest.exists());
        }
    }
}
