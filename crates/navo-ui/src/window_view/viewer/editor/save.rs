//! Ctrl+S in the F3 editor: writes the text in the background through the file hooks, in the
//! loaded encoding and line endings or in the conversion chosen in the encoding picker.

use gpui_kit::base::input::Rope;
use navo_core::Location;
use std::sync::Arc;

use navo_core::encoding::{EncodeError, TextEncoding};
use navo_core::line_ends::LineEnds;

use super::{EditorNote, EditorView};
use crate::prelude::*;
use crate::window_view::viewer::search::memory::restamp;
use crate::window_view::viewer::{
    FileHooks, FileStamp, LineEnding, Save, SaveAs, SaveError, Saved,
};

const SAVING: &str = "Saving…";
pub(super) const CHANGED_WARNING: &str =
    "Changed on disk since it was opened. Ctrl+S again overwrites it.";

struct SaveJob {
    location: Location,
    text: String,
    crlf: bool,
    encoding: TextEncoding,
    ends: Option<Arc<LineEnds>>,
    expected: Option<FileStamp>,
}

impl SaveJob {
    fn write(&self, hooks: &FileHooks) -> Result<Saved, SaveError> {
        let save = Save {
            text: &self.text,
            crlf: self.crlf,
            expected: self.expected,
            encoding: self.encoding,
            ends: self.ends.as_deref(),
        };
        (hooks.write)(&self.location, &save)
    }
}

struct SaveSnapshot {
    revision: u64,
    text_rev: u64,
    plan: SaveAs,
    baseline: Rope,
}

impl EditorView {
    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        if !self.editing || self.saving.is_some() {
            return;
        }
        let plan = self.save_as;
        let (crlf, ends) = plan.endings_for(self.crlf, self.ends.clone());
        let baseline = self.editor.read(cx).text().clone();
        let job = SaveJob {
            location: self.host.location.clone(),
            text: baseline.to_string(),
            crlf,
            encoding: plan.encoding_for(self.encoding),
            ends,
            expected: if self.is_overwrite_armed() {
                None
            } else {
                self.stamp
            },
        };
        let hooks = self.host.hooks.clone();
        let snapshot = SaveSnapshot {
            revision: self.revision,
            text_rev: self.diff.text_rev(),
            plan,
            baseline,
        };
        self.set_note(SAVING);
        let (sender, receiver) = futures::channel::oneshot::channel();
        cx.background_spawn(async move {
            let _ = sender.send(job.write(&hooks));
        })
        .detach();
        self.saving = Some(cx.spawn(async move |this, cx| {
            let written = receiver
                .await
                .unwrap_or_else(|_| Err(SaveError::Failed("Could not save.".to_owned())));
            let _ = this.update(cx, |view, cx| view.saved(snapshot, written, cx));
        }));
        cx.notify();
    }

    /// While an overwrite waits for its second Ctrl+S, keeps the warning visible and says so.
    pub(super) fn repeat_overwrite_warning(&mut self, cx: &mut Context<Self>) -> bool {
        let armed = self.is_overwrite_armed();
        if armed {
            cx.notify();
        }
        armed
    }

    /// Applies the result of the save started at `snapshot`.
    fn saved(
        &mut self,
        snapshot: SaveSnapshot,
        written: Result<Saved, SaveError>,
        cx: &mut Context<Self>,
    ) {
        self.saving = None;
        match written {
            Ok(Saved { stamp, ends }) => {
                self.stamp = stamp;
                if snapshot.plan.is_conversion() {
                    self.adopt(snapshot.plan);
                }
                if let Some(ends) = ends {
                    self.ends = Some(Arc::new(ends));
                }
                self.dirty = self.revision != snapshot.revision;
                self.edited = self.dirty;
                // The status line says "Saved"; the header only drops the progress note.
                self.clear_note();
                if !self.dirty {
                    self.delete_draft(cx);
                }
                self.diff_saved(snapshot.baseline, snapshot.text_rev, cx);
                if let Some(stamp) = stamp.filter(|_| self.persists) {
                    restamp(self, stamp, cx);
                }
            }
            Err(SaveError::Changed) => {
                self.note = Some(EditorNote::ConfirmOverwrite);
            }
            Err(SaveError::Failed(error)) => self.set_note(error),
            Err(SaveError::Encode(EncodeError::Unmappable { line, character })) => {
                let character = character.to_string();
                self.set_note(navo_l10n::t!(
                    "viewer-save-unmappable",
                    character = character,
                    line = line
                ));
            }
        }
        (self.host.on_saved)(cx);
        cx.notify();
    }

    /// Makes a written conversion the loaded state, so the next save keeps it. Marks are not
    /// re-saved: their offsets were counted in the old bytes.
    fn adopt(&mut self, plan: SaveAs) {
        self.encoding = plan.encoding_for(self.encoding);
        (self.crlf, self.ends) = plan.endings_for(self.crlf, self.ends.take());
        self.persists = false;
        if self.save_as == plan {
            self.save_as = SaveAs::default();
        }
    }

    /// Sets the conversion the next Ctrl+S writes; it counts as an unsaved change until then.
    /// Going back to the loaded format leaves only the text edits unsaved.
    pub(super) fn set_save_as(&mut self, plan: SaveAs, cx: &mut Context<Self>) {
        let plan = plan.relative_to(self.encoding.encoding);
        if !self.editing || self.save_as == plan {
            return;
        }
        self.save_as = plan;
        self.revision += 1;
        if !plan.is_conversion() {
            self.dirty = self.edited;
            self.clear_note();
            cx.notify();
            return;
        }
        self.dirty = true;
        let endings = match plan.line_ending {
            LineEnding::AsLoaded => "loaded",
            LineEnding::Lf => "lf",
            LineEnding::Crlf => "crlf",
        };
        let name = plan.encoding_for(self.encoding).label();
        self.set_note(navo_l10n::t!(
            "viewer-save-as-pending",
            name = name,
            endings = endings
        ));
        cx.notify();
    }
}
