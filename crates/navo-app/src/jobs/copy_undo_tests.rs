use std::io::{Cursor, Write as _};
use std::path::PathBuf;
use std::sync::Arc;

use navo_core::{ConflictPolicy, Location, OpKind, OperationPlan, PlanRequest, Step, plan};
use navo_fs::archive::{ArchiveFs, CompressRequest, archive_root, compress_plan, run_compress_job};
use navo_fs::{
    CancelToken, JobContext, JobOutcome, LocalFs, ProviderOps, Sources, existing_at,
    run_job_parallel, run_job_with_sources, scan,
};
use navo_store::{JobId, JobState, StoreDirs};
use navo_ui::browser::{LogFactory, RenameHooks, RenameReport, UndoKind, UndoOffer, run_undo};
use zip::write::SimpleFileOptions;

use super::{SharedJournal, lock, log_factory, open, retaining_factory};

struct Env {
    _root: tempfile::TempDir,
    work: PathBuf,
    dirs: StoreDirs,
    journal: SharedJournal,
    fs: Arc<LocalFs>,
    retained: bool,
}

impl Env {
    fn new(retained: bool) -> Self {
        let root = tempfile::tempdir().expect("tempdir");
        let work = root.path().join("work");
        std::fs::create_dir_all(&work).expect("work");
        let dirs = StoreDirs::in_profile(&root.path().join("profile"));
        dirs.ensure().expect("dirs");
        let journal = open(&dirs.journal_file()).expect("journal");
        Self {
            _root: root,
            work,
            dirs,
            journal,
            fs: Arc::new(LocalFs::new()),
            retained,
        }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.work.join(relative)
    }

    fn loc(&self, relative: &str) -> Location {
        crate::startup::path_location(&self.path(relative)).expect("location")
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = self.path(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(path, bytes).expect("write");
    }

    fn write_zip(&self, relative: &str, files: &[(&str, &[u8])]) {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        for (name, bytes) in files {
            writer.start_file(*name, options).expect("entry");
            writer.write_all(bytes).expect("entry bytes");
        }
        self.write(relative, &writer.finish().expect("zip").into_inner());
    }

    fn factory(&self) -> LogFactory {
        if self.retained {
            retaining_factory(
                Arc::clone(&self.journal),
                self.dirs.clone(),
                self.fs.clone(),
            )
        } else {
            log_factory(Arc::clone(&self.journal))
        }
    }

    fn hooks(&self) -> RenameHooks {
        crate::rename_hooks::profile_hooks(
            Some(Arc::clone(&self.journal)),
            None,
            Some(&self.dirs),
            self.retained,
        )
    }

    fn offer(&self) -> Option<UndoOffer> {
        (self.hooks().last)().expect("last offer")
    }

    fn run_compress(&self, sources: &[&str], target: &str) {
        let sources: Vec<Location> = sources.iter().map(|s| self.loc(s)).collect();
        let target = self.loc(target);
        let plan = compress_plan(&sources, &target).expect("compress plan");
        let mut log = (self.factory())(&plan).expect("compress log");
        let request = CompressRequest::new(sources, target);
        let result = run_compress_job(
            &request,
            &mut JobContext {
                ops: self.fs.as_ref(),
                log: log.as_mut(),
                cancel: &CancelToken::new(),
                progress: &mut |_| {},
            },
        );
        assert!(result.is_ok(), "compress should succeed: {result:?}");
        log.finish(&JobOutcome::Done, self.fs.as_ref())
            .expect("finish compress");
    }

    fn run_extract(&self, archive_rel: &str, dest_rel: &str) {
        let archive_path = self.path(archive_rel);
        let archive_loc = crate::startup::path_location(&archive_path).expect("archive loc");
        let root = archive_root(&archive_loc).expect("archive root");
        let archives = Arc::new(ArchiveFs::new());
        let cancel = CancelToken::new();
        let scanned = archives.scan_extract(&root, None, &cancel).expect("scan");
        let dest = self.loc(dest_rel);
        let mut extract_plan = plan(&PlanRequest {
            kind: OpKind::Copy,
            items: scanned.items,
            target: Some(dest.clone()),
            existing: Vec::new(),
            policy: ConflictPolicy::Ask,
            same_volume: false,
            protected: Vec::new(),
        });
        let mut steps = vec![Step::MakeFolder { target: dest }];
        steps.append(&mut extract_plan.steps);
        extract_plan.steps = steps;
        extract_plan.totals.folders = extract_plan.totals.folders.saturating_add(1);

        let mut log = (self.factory())(&extract_plan).expect("extract log");
        let sources = Sources::new().with(archives);
        let outcome = run_job_with_sources(
            &extract_plan,
            &[],
            &mut JobContext {
                ops: self.fs.as_ref(),
                log: log.as_mut(),
                cancel: &cancel,
                progress: &mut |_| {},
            },
            &sources,
        );
        assert_eq!(outcome, JobOutcome::Done);
        log.finish(&outcome, self.fs.as_ref())
            .expect("finish extract");
    }

    fn run_plan(&self, op_plan: &OperationPlan) {
        let mut log = (self.factory())(op_plan).expect("plan log");
        let outcome = run_job_parallel(
            op_plan,
            &[],
            &mut JobContext {
                ops: self.fs.as_ref(),
                log: log.as_mut(),
                cancel: &CancelToken::new(),
                progress: &mut |_| {},
            },
            1,
        );
        assert_eq!(outcome, JobOutcome::Done);
        log.finish(&outcome, self.fs.as_ref()).expect("finish plan");
    }

    fn undo(&self, offer: &UndoOffer) -> (JobOutcome, RenameReport) {
        let mut log = (self.hooks().undo_log)(offer).expect("undo log");
        log.check(navo_ui::browser::LoggedOperation {
            plan: &offer.plan,
            ops: self.fs.as_ref(),
            cancel: &CancelToken::new(),
            progress: &mut |_| {},
            waiting: &mut |_| {},
            retain_deletes: None,
        })
        .expect("check undo log");
        let result = run_undo(
            &offer.plan,
            &offer.done,
            &mut JobContext {
                ops: self.fs.as_ref(),
                log: log.as_mut(),
                cancel: &CancelToken::new(),
                progress: &mut |_| {},
            },
        );
        log.finish(&result.0, self.fs.as_ref())
            .expect("finish undo");
        result
    }

    fn state(&self, job: u64) -> JobState {
        lock(&self.journal)
            .read_job(JobId(i64::try_from(job).expect("job id")))
            .expect("read job")
            .0
    }
}

fn build_transfer(
    fs: &dyn ProviderOps,
    kind: OpKind,
    sources: &[Location],
    target: &Location,
    policy: ConflictPolicy,
) -> OperationPlan {
    let cancel = CancelToken::new();
    let items = scan(fs, sources, &cancel).expect("scan");
    let existing = existing_at(fs, &items, target, &cancel).expect("existing");
    plan(&PlanRequest {
        kind,
        items,
        target: Some(target.clone()),
        existing,
        policy,
        same_volume: true,
        protected: Vec::new(),
    })
}

#[test]
fn compress_to_zip_ctrl_z_removes_zip_and_leaves_source_intact() {
    for retained in [false, true] {
        let env = Env::new(retained);
        env.write("alpha/01_alpha.txt", b"alpha body");
        env.write("alpha/prior.txt", b"prior body");
        std::fs::create_dir_all(env.path("beta")).expect("beta");

        // Perform an earlier Move so we prove Ctrl+Z offers the newer Compress, not the old Move.
        let move_plan = build_transfer(
            env.fs.as_ref(),
            OpKind::Move,
            &[env.loc("alpha/prior.txt")],
            &env.loc("beta"),
            ConflictPolicy::Ask,
        );
        env.run_plan(&move_plan);
        assert_eq!(env.offer().expect("move offer").plan.kind, OpKind::Move);

        env.run_compress(&["alpha/01_alpha.txt"], "alpha/01_alpha.zip");
        assert!(env.path("alpha/01_alpha.zip").is_file());

        let offer = env.offer().expect("compress undo offer");
        assert_eq!(
            offer.plan.kind,
            OpKind::Copy,
            "retained={retained}: Ctrl+Z after Compress must offer the Copy, not the older Move"
        );
        assert_eq!(offer.items(), 1);

        let (outcome, report) = env.undo(&offer);
        assert_eq!((outcome, report.skipped), (JobOutcome::Done, 0));
        assert!(
            !env.path("alpha/01_alpha.zip").exists(),
            "retained={retained}: undo must remove created ZIP"
        );
        assert_eq!(
            std::fs::read(env.path("alpha/01_alpha.txt")).expect("source"),
            b"alpha body"
        );
        assert_eq!(env.state(offer.job), JobState::Undone);

        // Next Ctrl+Z cleanly advances to the earlier Move.
        assert_eq!(env.offer().expect("earlier move").plan.kind, OpKind::Move);
    }
}

#[test]
fn compress_to_zip_ctrl_z_preserves_externally_replaced_zip() {
    for retained in [false, true] {
        let env = Env::new(retained);
        env.write("alpha/01_alpha.txt", b"alpha body");
        env.run_compress(&["alpha/01_alpha.txt"], "alpha/01_alpha.zip");

        let zip_path = env.path("alpha/01_alpha.zip");
        let replacement = b"externally replaced zip payload with distinct length";
        std::fs::write(&zip_path, replacement).expect("external overwrite");

        let offer = env.offer().expect("compress undo offer");
        assert_eq!(offer.plan.kind, OpKind::Copy);

        let (outcome, report) = env.undo(&offer);
        assert_eq!((outcome, report.skipped), (JobOutcome::Done, 1));
        assert_eq!(
            std::fs::read(&zip_path).expect("replaced zip must remain"),
            replacement,
            "retained={retained}: externally replaced ZIP must NEVER be deleted"
        );
        assert!(env.path("alpha/01_alpha.txt").is_file());
        assert_eq!(env.state(offer.job), JobState::Undone);
        assert!(env.offer().is_none());
    }
}

#[test]
fn extract_ctrl_z_removes_extracted_files_and_folders_and_guards_changes() {
    for retained in [false, true] {
        // 1. Clean extract -> Ctrl+Z removes extracted files and folders, leaves archive intact.
        let env = Env::new(retained);
        env.write_zip(
            "05_sample.zip",
            &[("hello.txt", b"hello"), ("sub/world.txt", b"world")],
        );
        env.run_extract("05_sample.zip", "05_sample_extracted");
        assert!(env.path("05_sample_extracted/hello.txt").is_file());
        assert!(env.path("05_sample_extracted/sub/world.txt").is_file());

        let offer = env.offer().expect("extract undo offer");
        assert_eq!(offer.plan.kind, OpKind::Copy);
        assert_eq!(offer.items(), 2);

        let (outcome, report) = env.undo(&offer);
        assert_eq!((outcome, report.skipped), (JobOutcome::Done, 0));
        assert!(
            !env.path("05_sample_extracted").exists(),
            "retained={retained}: undo must remove extracted files and created folder"
        );
        assert!(env.path("05_sample.zip").is_file());
        assert_eq!(env.state(offer.job), JobState::Undone);

        // 2. Modified extracted file stays intact while untouched sibling is removed.
        env.run_extract("05_sample.zip", "05_sample_edited");
        std::fs::write(
            env.path("05_sample_edited/hello.txt"),
            b"user edited content that must not be lost",
        )
        .expect("edit");
        let offer = env.offer().expect("edited extract offer");
        let (outcome, report) = env.undo(&offer);
        assert_eq!((outcome, report.skipped), (JobOutcome::Done, 1));
        assert_eq!(
            std::fs::read(env.path("05_sample_edited/hello.txt")).expect("kept edit"),
            b"user edited content that must not be lost"
        );
        assert!(!env.path("05_sample_edited/sub").exists());

        // 3. Deleted source archive prevents deleting extracted files.
        env.run_extract("05_sample.zip", "05_sample_orphan");
        std::fs::remove_file(env.path("05_sample.zip")).expect("remove archive");
        let offer = env.offer().expect("orphan extract offer");
        let (outcome, report) = env.undo(&offer);
        assert_eq!((outcome, report.skipped), (JobOutcome::Done, 2));
        assert!(env.path("05_sample_orphan/hello.txt").is_file());
        assert!(env.path("05_sample_orphan/sub/world.txt").is_file());
    }
}

#[test]
fn plain_copy_undoes_safely_and_overwriting_copy_keeps_retained_vault_undo() {
    let env = Env::new(true);
    env.write("src/a.txt", b"fresh copy");
    env.write("src/b.txt", b"new version");
    env.write("dst/b.txt", b"old version");

    // 1. Plain non-overwriting copy -> undo removes destination copy and keeps source.
    let copy_plan = build_transfer(
        env.fs.as_ref(),
        OpKind::Copy,
        &[env.loc("src/a.txt")],
        &env.loc("dst"),
        ConflictPolicy::Ask,
    );
    env.run_plan(&copy_plan);
    let offer = env.offer().expect("plain copy offer");
    assert_eq!(offer.plan.kind, OpKind::Copy);
    let (outcome, report) = env.undo(&offer);
    assert_eq!((outcome, report.skipped), (JobOutcome::Done, 0));
    assert!(!env.path("dst/a.txt").exists());
    assert!(env.path("src/a.txt").is_file());

    // 2. Overwriting copy under retention -> keeps UndoKind::Retained (old version in vault).
    let overwrite_plan = build_transfer(
        env.fs.as_ref(),
        OpKind::Copy,
        &[env.loc("src/b.txt")],
        &env.loc("dst"),
        ConflictPolicy::OverwriteAll,
    );
    env.run_plan(&overwrite_plan);
    let offer = env.offer().expect("retained overwrite offer");
    assert!(
        matches!(offer.kind, UndoKind::Retained(ref ids) if ids.len() == 1),
        "overwriting copy under retention must still offer vault restore: {offer:?}"
    );
    assert_eq!(
        std::fs::read(env.path("dst/b.txt")).expect("replaced"),
        b"new version"
    );
}

#[test]
fn crash_mid_copy_undo_recovers_safely_without_deleting_replaced_zip() {
    for retained in [false, true] {
        let env = Env::new(retained);
        env.write("alpha/01_alpha.txt", b"alpha body");
        env.run_compress(&["alpha/01_alpha.txt"], "alpha/01_alpha.zip");

        let offer = env.offer().expect("compress offer");
        let mut log = (env.hooks().undo_log)(&offer).expect("undo log");
        log.check(navo_ui::browser::LoggedOperation {
            plan: &offer.plan,
            ops: env.fs.as_ref(),
            cancel: &CancelToken::new(),
            progress: &mut |_| {},
            waiting: &mut |_| {},
            retain_deletes: None,
        })
        .expect("claim undo");
        // Simulate crash after claiming undo (job is RestorePending) and external overwrite.
        drop(log);
        assert_eq!(env.state(offer.job), JobState::RestorePending);

        let zip_path = env.path("alpha/01_alpha.zip");
        let replacement = b"replaced while app was down with distinct bytes";
        std::fs::write(&zip_path, replacement).expect("replace");

        let report = super::recover_profile(
            &env.journal,
            env.fs.as_ref(),
            (&env.dirs.data, &[]),
            retained,
        )
        .expect("recover");
        assert!(
            report.pending.is_empty(),
            "retained={retained}: pending={}",
            report.pending.len()
        );
        assert_eq!(
            std::fs::read(&zip_path).expect("replaced zip preserved"),
            replacement
        );
        assert!(env.offer().is_none());
    }
}
