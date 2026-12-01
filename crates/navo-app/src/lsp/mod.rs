//! Opt-in stdio JSON-RPC LSP bridge for the F3 editor (E15a).
//! Strictly off by default: spawns zero language servers unless `[editor.lsp.<ext>]` has
//! `enabled = true` with a validated non-shell, non-repo-local executable path.

pub mod client;
pub mod framing;
mod process;
pub mod protocol;

#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

use navo_store::Editor as EditorSettings;
use navo_ui::window_view::{LspOpen, LspSession, OpenLsp};

use client::{LspClient, LspDocumentInit, LspError, LspTimeouts};

/// Live opt-in LSP configuration shared between Settings reloads and F3 editor opens.
#[derive(Clone, Default)]
pub struct LiveLsp {
    editor: Arc<RwLock<EditorSettings>>,
}

impl LiveLsp {
    /// Replaces the live `[editor.lsp.*]` configuration from persisted settings.
    pub fn apply(&self, settings: &EditorSettings) {
        let mut guard = self.editor.write().unwrap_or_else(PoisonError::into_inner);
        guard.clone_from(settings);
    }

    /// Builds an [`OpenLsp`] hook for `FileHooks::lsp` that starts a configured server only
    /// when the opened file's extension has an explicit `enabled = true` entry.
    #[must_use]
    pub fn open_hook(&self) -> OpenLsp {
        self.open_hook_with_timeouts(LspTimeouts::default())
    }

    /// [`Self::open_hook`] with explicit timeouts (used in tests for fast timeout assertions).
    #[must_use]
    pub fn open_hook_with_timeouts(&self, timeouts: LspTimeouts) -> OpenLsp {
        let editor = Arc::clone(&self.editor);
        Arc::new(move |open: LspOpen| {
            let ext = file_extension(open.location.as_str());
            let (config, trusted_folders) = {
                let guard = editor.read().unwrap_or_else(PoisonError::into_inner);
                let config = ext.and_then(|ext| guard.lsp_for_extension(ext).cloned());
                (config, guard.trusted_folders.clone())
            };
            let Some(config) = config else {
                return Ok(None);
            };
            if !open.location.is_local() {
                return Ok(None);
            }
            let file_path = navo_fs::os_path(&open.location).map_err(|error| error.message())?;
            let exe = crate::editor_tools::guard::checked_exe(
                Path::new(config.command.trim()),
                &file_path,
            )
            .map_err(|error| LspError::Guard(error).to_string())?;
            let trusted =
                crate::editor_tools::guard::is_trusted_folder(&file_path, &trusted_folders)
                    .map_err(|error| LspError::Guard(error).to_string())?;
            if !trusted {
                return Ok(None);
            }
            let root = crate::editor_tools::guard::repo_root(&file_path)
                .map_err(|error| LspError::Guard(error).to_string())?;
            let language_id = ext
                .map(|ext| protocol::language_id_for(ext, config.language_id.as_deref()))
                .unwrap_or(open.language_id);
            let init = LspDocumentInit {
                root_uri: protocol::path_to_file_uri(&root),
                doc_uri: protocol::path_to_file_uri(&file_path),
                language_id,
                text: open.text,
                on_diagnostics: open.on_diagnostics,
            };
            let client = LspClient::spawn(&exe, &config.args, &root, init, timeouts)
                .map_err(|error| error.to_string())?;
            Ok(Some(Arc::new(client) as Arc<dyn LspSession>))
        })
    }
}

/// Extracts the lower-cased extension from a location string, if any.
fn file_extension(path: &str) -> Option<&str> {
    let name = path.rsplit(['/', '\\']).next()?;
    let (_, ext) = name.rsplit_once('.')?;
    (!ext.is_empty()).then_some(ext)
}
