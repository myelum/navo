//! Shared headless GPUI test helpers for `navo-ui-automotive`.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use navo_core::Location;
use navo_core::paging::{ByteSource, LineIndex};
use navo_core::shell_menu::MenuItem;
use navo_fs::FakeFs;
use navo_ui::test_support::{
    Log, Setup, fake_with, hooks, open_options, options_with, press, redraw, settle,
    viewer_menu_items, window_with,
};
use navo_ui::window_view::{FileHooks, FileStamp, FileText, Head, Kinds, NavoWindow, Paged};

pub(super) const DEMO_MDF: &str = "\
space linear 1 8
chip pflash 1 8 0x10000 rom
chip dsram 2 8 0x8000 ram
map 1 0x8000 0x10000 1 0
map 1 0x20000000 0x8000 2 0
";

pub(super) fn all_kinds() -> Kinds {
    crate::register(Kinds::builtin(), true)
}

pub(super) fn open_named(
    cx: &mut TestAppContext,
    name: &str,
    setup: Setup,
) -> (AnyWindowHandle, Entity<NavoWindow>, Log) {
    let len = setup.len.unwrap_or(setup.bytes.len() as u64);
    let log = Log::default();
    let files = hooks(setup, &log);
    let (window, view) = window_with(cx, fake_with(name, len), files, all_kinds());
    press(cx, window, &view, "down");
    press(cx, window, &view, "f3");
    redraw(cx, window);
    (window, view, log)
}

pub(super) fn bottom_keys(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    (0usize..16)
        .filter_map(|index| {
            cx.update_window(window, |_, window, _| {
                window
                    .try_find(("fkey", index))
                    .and_then(|found| found.label().map(str::to_owned))
            })
            .ok()
            .flatten()
        })
        .collect()
}

pub(super) fn press_key(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press(key, cx);
    })
    .expect("window");
    cx.run_until_parked();
    redraw(cx, window);
}

pub(super) fn run_item(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) {
    cx.update_window(window, |_, window, cx| window.input(text, cx))
        .expect("window");
    cx.run_until_parked();
    press_key(cx, window, "enter");
}

pub(super) struct ViewRig {
    pub(super) window: AnyWindowHandle,
    pub(super) view: Entity<NavoWindow>,
}

impl ViewRig {
    pub(super) fn open(cx: &mut TestAppContext, names: (&str, &str), bytes: &[u8]) -> Self {
        let len = bytes.len() as u64;
        let fs = FakeFs::new();
        fs.add_folder("home/docs");
        fs.add_file(&format!("home/{}", names.0), len);
        fs.add_file(&format!("home/{}", names.1), len);
        fs.add_folder("dest");
        let files = hooks(Setup::new(bytes.to_vec()), &Log::default());
        let (window, view) = open_options(cx, options_with(Arc::new(fs), files, all_kinds()));
        let rig = Self { window, view };
        rig.press(cx, "down");
        rig.press(cx, "f3");
        rig.settle(cx);
        rig
    }

    pub(super) fn press(&self, cx: &mut TestAppContext, key: &str) {
        press(cx, self.window, &self.view, key);
    }

    pub(super) fn settle(&self, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx, &self.view);
        redraw(cx, self.window);
        settle(cx, &self.view);
        redraw(cx, self.window);
    }

    pub(super) fn menu_items(&self, cx: &mut TestAppContext) -> Option<Vec<MenuItem>> {
        viewer_menu_items(cx, &self.view)
    }

    pub(super) fn rows(&self, cx: &mut TestAppContext) -> Vec<(String, bool)> {
        self.menu_items(cx)
            .unwrap_or_default()
            .into_iter()
            .map(|item| (item.text, item.checked))
            .collect()
    }
}

struct Handle(Arc<AtomicUsize>);

impl Handle {
    fn open(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count.clone())
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct OpenBytes {
    bytes: Vec<u8>,
    _handle: Handle,
}

impl ByteSource for OpenBytes {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, String> {
        self.bytes.as_slice().read_at(offset, buf)
    }
}

fn name_of(location: &Location) -> String {
    location
        .name()
        .map(|name| name.to_text())
        .unwrap_or_default()
}

/// Minimal in-memory file-handle tracker for automotive release checks.
#[derive(Clone)]
pub(super) struct Disk {
    files: Arc<HashMap<String, Vec<u8>>>,
    open: Arc<AtomicUsize>,
}

impl Disk {
    pub(super) fn new(files: &[(&str, Vec<u8>)]) -> Self {
        let map = files
            .iter()
            .map(|(name, bytes)| ((*name).to_owned(), bytes.clone()))
            .collect();
        Self {
            files: Arc::new(map),
            open: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub(super) fn open_handles(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }

    fn paged(&self, location: &Location) -> Result<Paged, String> {
        let data = self
            .files
            .get(&name_of(location))
            .ok_or_else(|| "missing".to_owned())?
            .clone();
        let reopened = data.clone();
        let open = self.open.clone();
        let index_data = data.clone();
        Ok(Paged {
            source: Arc::new(OpenBytes {
                bytes: data,
                _handle: Handle::open(&self.open),
            }),
            reopen: Arc::new(move || {
                Ok(Box::new(OpenBytes {
                    bytes: reopened.clone(),
                    _handle: Handle::open(&open),
                }) as Box<dyn ByteSource + Send>)
            }),
            index: Arc::new(move |_, _| {
                let mut index = LineIndex::new();
                index.feed(&index_data);
                index.finish();
                Ok(Some(index))
            }),
            summary: None,
            problem: None,
            editable: false,
            stamp: None,
        })
    }

    pub(super) fn hooks(&self) -> FileHooks {
        let (head, read, paged, bytes, range) = (
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
        );
        FileHooks {
            head: Arc::new(move |location| {
                let data = head
                    .files
                    .get(&name_of(location))
                    .ok_or_else(|| "missing".to_owned())?;
                Ok(Head {
                    bytes: data.iter().take(8 * 1024).copied().collect(),
                    len: data.len() as u64,
                })
            }),
            read: Arc::new(move |location| {
                let data = read
                    .files
                    .get(&name_of(location))
                    .ok_or_else(|| "missing".to_owned())?;
                let text = String::from_utf8_lossy(data).into_owned();
                Ok(FileText {
                    stamp: Some(FileStamp {
                        len: text.len() as u64,
                        modified_ms: 1,
                    }),
                    ..FileText::plain(text)
                })
            }),
            paged: Arc::new(move |location| paged.paged(location)),
            bytes: Arc::new(move |location, _| {
                bytes
                    .files
                    .get(&name_of(location))
                    .cloned()
                    .ok_or_else(|| "missing".to_owned())
            }),
            range: Arc::new(move |location, offset, len| {
                let data = range
                    .files
                    .get(&name_of(location))
                    .ok_or_else(|| "missing".to_owned())?;
                let start = usize::try_from(offset)
                    .unwrap_or(usize::MAX)
                    .min(data.len());
                Ok(data[start..(start + len).min(data.len())].to_vec())
            }),
            ..FileHooks::none()
        }
    }
}
