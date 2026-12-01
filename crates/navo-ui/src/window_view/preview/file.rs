use std::rc::Rc;
use std::sync::{Arc, Weak};

use gpui_kit::Task;
use navo_fs::{CancelToken, FsEntry, JobSlot, OwnerGuard, Priority, ProviderOps, volume_of};

use super::follow::Target;
use super::{Preview, Shown};
use crate::prelude::*;
use crate::primitives::AppHeld;
use crate::window_view::NavoWindow;
use crate::window_view::viewer::{
    Attach, FileHooks, HexSaveError, Host, Kind, Kinds, Opened, PREVIEW_BODY, Picked, Request,
    SaveError, Sniff, Turn, ViewerBody, hold_memory, sniff_and_load,
};

const READ_ONLY: &str = "The preview is read-only.";

struct Loading {
    _owner: OwnerGuard,
    _task: Task<()>,
    _alive: Arc<()>,
}

pub(in crate::window_view) struct FilePreview {
    pub target: Target,
    pub kind: Option<Kind>,
    pub body: Option<Box<dyn ViewerBody>>,
    pub message: Option<SharedString>,
    loading: Option<Loading>,
    _memory: Option<AppHeld>,
}

impl FilePreview {
    pub(super) fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    pub(super) fn stop(&mut self) -> bool {
        self.loading.take().is_some()
    }
}

pub(super) fn read_only(hooks: &FileHooks) -> FileHooks {
    FileHooks {
        write: Arc::new(|_, _| Err(SaveError::Failed(READ_ONLY.to_owned()))),
        write_hex: Arc::new(|_, _| Err(HexSaveError::Failed(READ_ONLY.to_owned()))),
        save_memory: Arc::new(|_, _, _, _| {}),
        load_draft: Arc::new(|_| Ok(None)),
        save_draft: Arc::new(|_, _, _| {
            Ok(navo_store::DraftSaveOutcome::Saved {
                key: String::new(),
                bytes_written: 0,
            })
        }),
        delete_draft: Arc::new(|_| {}),
        remember: Arc::new(|_| {}),
        lsp: super::super::viewer::no_lsp(),
        ..hooks.clone()
    }
}

/// What the read worker needs to load one quick-view file.
struct ReadJob {
    request: Request,
    kinds: Kinds,
    provider: Arc<dyn ProviderOps>,
    entry: FsEntry,
}

impl ReadJob {
    /// Runs on the read worker: the cloud guard first, then sniff and load.
    /// Fails with the text the preview shows; a cloud placeholder is never read.
    fn run(&self, alive: &Weak<()>, cancel: &CancelToken) -> Result<Opened, String> {
        super::may_read(&self.entry, self.provider.as_ref(), &self.request.location)?;
        let turn = Turn {
            alive,
            cancel: cancel.as_atomic_bool(),
        };
        sniff_and_load(&self.request, &self.kinds, turn)
    }
}

impl Preview {
    fn file_mut(&mut self) -> Option<&mut FilePreview> {
        match &mut self.shown {
            Some(Shown::File(file)) => Some(file),
            _ => None,
        }
    }
}

impl NavoWindow {
    pub(super) fn start_file(
        &self,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FilePreview {
        let job = ReadJob {
            request: Request::new(
                read_only(&self.files),
                target.location.clone(),
                target.name(),
                None,
            ),
            kinds: self.kinds.clone(),
            provider: self.provider.clone(),
            entry: target.entry.clone(),
        };
        let owner = self.preview.reads.owner();
        let slot = JobSlot {
            volume: volume_of(&target.location),
            priority: Priority::Visible,
            owner: owner.id(),
        };
        let (sender, receiver) = futures::channel::oneshot::channel();
        let alive = Arc::new(());
        let weak = Arc::downgrade(&alive);
        self.preview.reads.submit_then(
            slot,
            move |cancel| job.run(&weak, cancel),
            move |opened| {
                let _ = sender.send(opened);
            },
        );
        let task = cx.spawn_in(window, async move |this, cx| {
            let opened = receiver
                .await
                .unwrap_or_else(|_| Err(navo_l10n::tr("preview-load-failed")));
            let _ = this.update_in(cx, |view, window, cx| {
                view.preview_opened(opened, window, cx);
            });
        });
        FilePreview {
            target,
            kind: None,
            body: None,
            message: None,
            _memory: None,
            loading: Some(Loading {
                _owner: owner,
                _task: task,
                _alive: alive,
            }),
        }
    }

    fn preview_host(&self, target: &Target, window: &Window, cx: &mut Context<Self>) -> Host {
        Host {
            title: target.name().into(),
            location: target.location.clone(),
            hooks: read_only(&self.files),
            on_saved: Rc::new(|_| {}),
            open: Self::open_later(cx.weak_entity(), window.window_handle()),
            carried: None,
            is_preview: true,
        }
    }

    fn preview_opened(
        &mut self,
        opened: Result<Opened, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.preview.file_mut().map(|file| file.target.clone()) else {
            return;
        };
        let host = self.preview_host(&target, window, cx);
        let Some(file) = self.preview.file_mut() else {
            return;
        };
        file.loading = None;
        let (Picked { kind, loaded, note }, head) = match opened {
            Ok(opened) => (opened.picked, opened.head),
            Err(message) => {
                file.message = Some(message.into());
                cx.notify();
                return;
            }
        };
        let attach = |loaded| {
            let attach = Attach {
                loaded,
                host,
                edit: false,
            };
            kind.attach(attach, window, cx)
        };
        match loaded.and_then(attach) {
            Ok(body) => {
                if let Some(note) = note {
                    body.set_note(note.into(), cx);
                }
                file.body = Some(body);
                let name = target.name();
                let sniff = Sniff {
                    head: &head.bytes,
                    name: &name,
                    len: head.len,
                };
                file._memory = Some(hold_memory(&PREVIEW_BODY, &kind, &sniff, cx));
            }
            Err(message) => file.message = Some(message.into()),
        }
        file.kind = Some(kind);
        if self.preview.browse.is_focused(window) {
            let target = self.preview.browse_target(cx);
            window.focus(&target, cx);
        }
        cx.notify();
    }
}
