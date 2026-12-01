//! Wires `navo_store::DraftStore` into the viewer's `FileHooks` so F3 editor edits autosave
//! crash-safely through `native_replace_user_durable` under `<data>/drafts/` (E7b).

use std::sync::Arc;

use navo_store::{DraftFileStamp, DraftStore, StoreDirs};
use navo_ui::window_view::{FileHooks, FileStamp};

fn to_draft_stamp(stamp: FileStamp) -> DraftFileStamp {
    DraftFileStamp {
        size: stamp.len,
        modified_unix_secs: stamp.modified_ms.div_euclid(1_000),
        modified_subsec_nanos: u32::try_from(stamp.modified_ms.rem_euclid(1_000))
            .unwrap_or(0)
            .saturating_mul(1_000_000),
    }
}

/// Attaches durable editor draft load/save/delete callbacks rooted at `dirs.drafts_dir()`.
pub(super) fn attach(hooks: FileHooks, dirs: &StoreDirs) -> FileHooks {
    let store = Arc::new(DraftStore::from_dirs(dirs));
    let load_store = store.clone();
    let save_store = store.clone();
    let delete_store = store;
    FileHooks {
        load_draft: Arc::new(move |location| {
            let Ok(path) = super::path_of(location) else {
                return Ok(None);
            };
            match load_store.load(&path) {
                Ok(record) => Ok(record),
                Err(error) => {
                    tracing::warn!(%error, "ignoring unreadable editor draft");
                    Ok(None)
                }
            }
        }),
        save_draft: Arc::new(move |location, content, stamp| {
            let path = super::path_of(location)?;
            save_store
                .save(&path, content, stamp.map(to_draft_stamp))
                .map_err(|error| error.to_string())
        }),
        delete_draft: Arc::new(move |location| {
            if let Ok(path) = super::path_of(location)
                && let Err(error) = delete_store.remove(&path)
            {
                tracing::warn!(%error, "failed to remove editor draft");
            }
        }),
        ..hooks
    }
}

#[cfg(test)]
mod tests {
    use navo_core::Location;
    use navo_store::{DraftSaveOutcome, StoreDirs};
    use navo_ui::window_view::{FileHooks, FileStamp};

    use super::attach;

    #[test]
    fn attach_round_trips_and_deletes_durable_drafts_in_profile_dir() {
        let root = tempfile::TempDir::new().expect("tempdir");
        let dirs = StoreDirs::in_profile(root.path());
        let hooks = attach(FileHooks::none(), &dirs);
        let target_file = root.path().join("notes.txt");
        let location = Location::new(target_file.to_str().expect("utf8")).expect("location");
        let stamp = FileStamp {
            len: 5,
            modified_ms: 1_700_000_000_250,
        };

        assert!((hooks.load_draft)(&location).expect("load empty").is_none());

        let outcome = (hooks.save_draft)(&location, b"draft text\n", Some(stamp)).expect("save");
        assert!(matches!(outcome, DraftSaveOutcome::Saved { .. }));

        let loaded = (hooks.load_draft)(&location)
            .expect("load saved")
            .expect("draft present");
        assert_eq!(loaded.content, b"draft text\n");
        let loaded_stamp = loaded.file_stamp.expect("stamp");
        assert_eq!(loaded_stamp.size, 5);
        assert_eq!(loaded_stamp.modified_unix_secs, 1_700_000_000);
        assert_eq!(loaded_stamp.modified_subsec_nanos, 250_000_000);

        (hooks.delete_draft)(&location);
        assert!(
            (hooks.load_draft)(&location)
                .expect("load deleted")
                .is_none()
        );
    }
}
