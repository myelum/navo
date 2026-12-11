#![forbid(unsafe_code)]

mod atomic_write;
mod cache_db;
mod db;
mod dirs;
mod drafts;
mod journal;
mod keymap_file;
mod recovery;
mod retention;
mod session;
mod settings;
mod text_layout;

pub use atomic_write::{
    backup_path, remove_orphan_temps, replace_atomic, replace_entry_atomic, write_atomic,
    write_atomic_streamed,
};
pub use cache_db::{
    COMPARE_VIEWED_BUDGET, CONTENT_HASH_BUDGET, CacheDb, CacheError, CacheOpen, ContentKey,
    GIT_BADGES_BUDGET,
};
pub use db::{
    Collection, CollectionItem, CollectionKind, Db, DbError, DowngradeCheck, FileMemory, Frecent,
    NewCollection, OpenReport, RenamePreset, RenamePresets, Stamp, check_downgrade,
    check_downgrade_current,
};
pub use dirs::StoreDirs;
pub use drafts::{
    DRAFT_DEBOUNCE_DELAY, DRAFT_MAGIC, DRAFT_VERSION, DraftDebounce, DraftError, DraftFileStamp,
    DraftRecord, DraftSaveOutcome, DraftStore, DraftSummary, MAX_DRAFT_BYTES,
};
pub use journal::{
    FinishedJob, JobId, JobJournal, JobState, JournalError, JournalStep, LaterJob, PruneLimits,
    StepEvidence, StepState, UndoKinds, Undoable, UnfinishedJob, VacuumOnce,
};
pub use keymap_file::{KeymapEdit, KeymapFile, KeymapFileError, patch_keymap};
pub use recovery::{
    QuarantineReport, RecoveryError, SalvageOutcome, SalvageReport, SalvagedTable, UnrecoveredJob,
    UnrecoveredRetained, acknowledge_quarantine, quarantine_database, salvage_database,
};
pub use retention::{
    RetainedCompletion, RetentionCatalog, RetentionStoreError, RetentionTransaction,
};
pub use session::{
    SESSION_MAGIC, SESSION_VERSION, SessionFileError, SessionSource, load_session,
    read_session_file, write_session,
};
pub use settings::{
    AltF7Opens, Appearance, Automotive, AutomotiveView, ChromeTexture, ColorTheme, Compare,
    CompareGitEngine, Completion, ContentCheck, CopyMode, CopySettings, DefaultChange, Density,
    DropConfirm, Editor, EditorToolCommand, EditorTools, Files, GitEngine, GitSettings,
    HiddenFiles, ImageView, ImageViewer, LayoutPreset, LayoutSettings, LineHeight, LoadReport,
    LspServerConfig, MAX_BUDGET_MIB, MAX_EDITOR_TOOLS, MAX_TOOL_ARG_LEN, MAX_TOOL_ARGS,
    MAX_TOOL_TIMEOUT_MS, MAX_TRUSTED_FOLDERS, MIN_BUDGET_MIB, MIN_TOOL_TIMEOUT_MS, MarkdownView,
    MarkdownViewer, ModifierHints, Modules, PopUpPosition, PreviewView, PreviewViewer,
    RetentionSettings, RightButton, Saved, Search, SearchIndex, SelectionSettings, SessionBackup,
    SettingValue, Settings, SettingsError, SettingsLedger, SettingsStore, SizeMode, SortKey,
    Terminal, TerminalBell, TerminalCursor, TerminalScheme, TerminalStart, TextView, TextViewer,
    ThemeMode, ToolOutputFormat, Updates, VerifyMode, ViewPreset, WindowSettings, WindowView,
    key_line as settings_key_line, parse as parse_settings,
    parse_retention as parse_retention_settings, remove_layout_preset, replace_layout_preset,
    save_layout_preset, section_line as settings_section_line, to_toml as settings_to_toml,
};

#[cfg(feature = "test-support")]
pub mod test_support;
