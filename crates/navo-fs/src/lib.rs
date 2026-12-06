//! Filesystem providers, durable mutations and background file jobs.
#![deny(unsafe_code)]

pub mod archive;
mod code_page;
pub mod dupes;
mod durable_replace;
mod exists;
mod fake;
pub mod find;
pub mod git;
pub mod hash;
mod hex_patch;
pub mod hostile_names;
mod io_queue;
mod job;
mod local;
mod measure;
mod protection;
mod provider;
pub mod remote;
mod scan;
mod slow;
mod snapshot;
pub mod view;
mod watch;

pub use code_page::{ansi_code_page, encoding_for_code_page};
#[cfg(unix)]
pub use durable_replace::remove_staged_sibling_if_same;
pub use durable_replace::{
    create_staged_sibling, native_replace_durable, native_replace_durable_file,
    native_replace_user_durable, native_replace_user_durable_file,
};
pub(crate) use exists::{ALREADY_EXISTS_CODES, already_exists};
pub use fake::{FakeFs, FakeOp, Fault};
pub use hex_patch::{
    HEX_SAVE_CHUNK, HexFileStamp, HexPatchOverlay, HexSaveError, MAX_HEX_UNDO, PatchedByteSource,
    save_patched_file,
};
pub use io_queue::{
    Cancelled, Classifier, IoQueue, Job, JobId, JobKind, JobSlot, Limits, OwnerGuard, OwnerId,
    Pools, Priority, Scheduler, VolumeId, VolumeKind, volume_of,
};
pub use job::{
    CopyMode, FileStamp, HELD_PREFIX, HeldFile, JobContext, JobLog, JobOptions, JobOutcome,
    Journaled, KeptCopy, KeptFile, KeptReason, KeptSource, PlaceIndex, PlacedFile, PreparedMove,
    Progress, RenameOutcome, SaveUndo, SourceContent, SourceIdentity, SourceMetadata, SourceOps,
    Sources, StepOutcome, TEMP_SUFFIX, TempCreated, VerifyCount, VerifyMode, WorkerCounts,
    clean_up, copy_workers, is_rename_temporary, job_workers, recorded_proof, release_held,
    roll_back, run_job, run_job_parallel, run_job_parallel_with_sources, run_job_with,
    run_job_with_sources, run_rename, settle_prepared_move, undo_move, undo_write,
    unmarked_removals,
};
#[cfg(windows)]
pub use local::volume_mount_point;
pub use local::{
    AutoTuning, LocalFs, MutationLocations, make_link, mutation_location, native_identity,
    native_rename_atomic, native_replace, os_path, save_location,
};
pub use measure::{
    FolderProfile, FolderSize, KIND_LIMIT, LARGEST_LIMIT, LIVE_EVERY, LargeFile, LiveHandle,
    LiveRequest, LiveSink, LiveSnapshot, PROGRESS_EVERY, ProfileHandle, ProfileSink, ProfileState,
    RANKING_LIMIT, Ranking, Tally, folder_profile, folder_size, spawn_live, spawn_profile,
};
pub use protection::{ResolvedPlan, check_mutation, check_relocation, check_resolved_mutation};
pub use provider::{
    AclRow, Attributes, CancelToken, Capabilities, CopiedSource, CopyControl, DetailAttributes,
    EntryBatch, EntryKind, FileDetails, FileIdentity, FileIdentityKind, FsEntry, GitPauseGuard,
    LinkKey, ListSink, MoveCopy, MoveProof, OwnedCopy, Provider, ProviderOps, ReadSource,
    RenameSkip, SizeEntry, StreamWrite, UncachedHash, UnixAccess, VerifiedRename,
};
pub use scan::{existing_at, scan};
pub use sidewise_fs::walk;
pub use sidewise_fs::{
    CACHE_PAGES, INDEX_PROGRESS_EVERY, IndexResult, PAGE_SIZE, PagedFile, index_lines,
};
pub use sidewise_fs::{DriveClass, drive_class};
pub use sidewise_fs::{
    NETWORK_WALK_MAX_ENTRIES, NETWORK_WALK_MAX_TIME, NetworkStop, NetworkWalkBudget,
    needs_network_bound,
};
pub use slow::SlowFs;
pub use snapshot::{FolderSnapshot, load_folder, load_folder_reporting};
pub use watch::{WATCH_MAX_DELAY, WATCH_QUIET, Watch, WatchChange, WatchEvent, WatchSink};
