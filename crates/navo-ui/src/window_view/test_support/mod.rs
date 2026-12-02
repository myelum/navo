//! Headless GPUI test helpers exported under the `test-support` feature so sibling UI crates
//! (such as `navo-ui-automotive`) can drive real `NavoWindow` and widget tests without duplicating
//! harnesses.

mod viewer;

pub use viewer::{
    cursor_to, gpu_images_held, palette_entries, rebind, set_values, viewer_body_as,
    viewer_body_weak, viewer_documents_held, viewer_has_editor, viewer_kind_id, viewer_menu_items,
};

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, Render, TestAppContext, Window, px};
use navo_core::paging::{ByteSource, LineIndex};
use navo_core::{AppState, Command, Direction, apply};
use navo_fs::FakeFs;

pub use sidewise_kit::test_pointer as pointer;

use super::viewer::{EDIT_LIMIT, FileHooks, FileStamp, FileText, Head, IndexRun, Kinds, Paged};
use super::{
    AppMenuHooks, DriveHooks, EditorHooks, KeymapHooks, NavoWindow, OpenHooks, SearchHooks,
    SettingsHooks, StartOptions, TerminalHooks,
};
use crate::browser::Operations;
use crate::tokens::Mode;

/// Binds every core application keybinding into `cx`.
pub fn bind_app_keys(cx: &mut App) {
    super::bind_app_keys(cx);
}

/// Opens a headless 800 × 600 test window with core file-list and dialog keys bound.
pub fn open_window<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> V,
) -> (AnyWindowHandle, Entity<V>) {
    sidewise_kit::test_window::open(cx, |window, cx| {
        crate::file_list::bind_keys(cx);
        crate::commands::kit_keys::bind_confirm_dialog(cx);
        crate::commands::kit_keys::bind_context_menu(cx);
        build(window, cx)
    })
}

/// Fixture describing a single in-memory file served by [`hooks`].
pub struct Setup {
    pub bytes: Vec<u8>,
    pub len: Option<u64>,
    pub changed: bool,
    pub index_fails: bool,
}

impl Setup {
    /// Creates a fixture whose reported length equals `bytes.len()`.
    #[must_use]
    pub fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            len: None,
            changed: false,
            index_fails: false,
        }
    }

    /// Creates a fixture whose reported length exceeds [`EDIT_LIMIT`].
    #[must_use]
    pub fn huge(bytes: Vec<u8>) -> Self {
        Self {
            len: Some(EDIT_LIMIT + 1),
            ..Self::new(bytes)
        }
    }
}

/// Call log populated by [`hooks`] during headless viewer tests.
#[derive(Clone, Default)]
pub struct Log {
    pub heads: Arc<Mutex<Vec<String>>>,
    pub written: Arc<Mutex<Vec<String>>>,
    pub reads: Arc<AtomicUsize>,
    pub reopened: Arc<AtomicUsize>,
}

impl Log {
    /// Names of files passed to the `head` hook in call order.
    #[must_use]
    pub fn heads(&self) -> Vec<String> {
        self.heads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Texts saved through the `write` hook in call order.
    #[must_use]
    pub fn written(&self) -> Vec<String> {
        self.written
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Number of `ByteSource::read_at` calls on the primary source.
    #[must_use]
    pub fn reads(&self) -> usize {
        self.reads.load(Ordering::Relaxed)
    }

    /// Number of `ByteSource::read_at` calls on reopened sources.
    #[must_use]
    pub fn reopened_reads(&self) -> usize {
        self.reopened.load(Ordering::Relaxed)
    }
}

struct MemorySource {
    bytes: Arc<Vec<u8>>,
    changed: AtomicBool,
    reads: Arc<AtomicUsize>,
}

impl ByteSource for MemorySource {
    fn len(&self) -> u64 {
        self.bytes.as_slice().len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, String> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.bytes.as_slice().read_at(offset, buf)
    }

    fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::Relaxed)
    }
}

fn index_run(bytes: Arc<Vec<u8>>, fails: bool) -> IndexRun {
    Arc::new(move |cancel, progress| {
        if fails {
            return Err("Cannot read it: gone".to_owned());
        }
        let mut index = LineIndex::new();
        for chunk in bytes.chunks(64 * 1024) {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            index.feed(chunk);
            progress(&index);
        }
        index.finish();
        Ok(Some(index))
    })
}

fn paged_of(bytes: &Arc<Vec<u8>>, setup: &Setup, log: &Log) -> Paged {
    let (reopened, reopened_reads) = (bytes.clone(), log.reopened.clone());
    Paged {
        source: Arc::new(MemorySource {
            bytes: bytes.clone(),
            changed: AtomicBool::new(setup.changed),
            reads: log.reads.clone(),
        }),
        reopen: Arc::new(move || {
            Ok(Box::new(MemorySource {
                bytes: reopened.clone(),
                changed: AtomicBool::new(false),
                reads: reopened_reads.clone(),
            }) as Box<dyn ByteSource + Send>)
        }),
        index: index_run(bytes.clone(), setup.index_fails),
        summary: None,
        problem: None,
        editable: false,
        stamp: Some(FileStamp {
            len: bytes.len() as u64,
            modified_ms: 1,
        }),
    }
}

/// Builds in-memory [`FileHooks`] backed by `setup` and recording activity into `log`.
#[must_use]
pub fn hooks(setup: Setup, log: &Log) -> FileHooks {
    let bytes = Arc::new(setup.bytes.clone());
    let whole = bytes.clone();
    let part = bytes.clone();
    let text = String::from_utf8_lossy(&setup.bytes).into_owned();
    let head = Head {
        bytes: setup.bytes.iter().take(8 * 1024).copied().collect(),
        len: setup.len.unwrap_or(setup.bytes.len() as u64),
    };
    let (heads, written, counters) = (log.heads.clone(), log.written.clone(), log.clone());
    FileHooks {
        read: Arc::new(move |_| {
            Ok(FileText {
                stamp: Some(FileStamp {
                    len: text.len() as u64,
                    modified_ms: 1,
                }),
                ..FileText::plain(text.clone())
            })
        }),
        write: Arc::new(move |_, save| {
            written
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(save.text.to_owned());
            Ok(None.into())
        }),
        head: Arc::new(move |location| {
            let name = location
                .name()
                .map(|name| name.to_text())
                .unwrap_or_default();
            heads
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(name);
            Ok(head.clone())
        }),
        paged: Arc::new(move |_| Ok(paged_of(&bytes, &setup, &counters))),
        bytes: Arc::new(move |_, _| Ok(whole.as_ref().clone())),
        range: Arc::new(move |_, offset, len| {
            let start = usize::try_from(offset)
                .unwrap_or(usize::MAX)
                .min(part.len());
            let end = start.saturating_add(len).min(part.len());
            Ok(part.get(start..end).unwrap_or_default().to_vec())
        }),
        ..FileHooks::none()
    }
}

/// Builds a fake filesystem with `home/docs`, `home/<name>` of length `len`, and `dest`.
#[must_use]
pub fn fake_with(name: &str, len: u64) -> Arc<FakeFs> {
    let fs = FakeFs::new();
    fs.add_folder("home/docs");
    fs.add_file(&format!("home/{name}"), len);
    fs.add_folder("dest");
    Arc::new(fs)
}

fn home_beside_dest(fs: &FakeFs) -> AppState {
    let mut state = AppState::new(fs.location("home"));
    let _ = apply(
        &mut state,
        &Command::LayoutSplit {
            direction: Direction::Right,
        },
    );
    let location = fs.location("dest");
    let _ = apply(&mut state, &Command::PaneNavigate { location });
    let dest = state.focused_pane();
    for direction in Direction::ALL {
        if state.focused_pane() != dest {
            break;
        }
        let _ = apply(&mut state, &Command::LayoutFocus { direction });
    }
    state
}

/// Builds default [`StartOptions`] pointing at `fs` with the given `files` hooks and `kinds`.
#[must_use]
pub fn options_with(fs: Arc<FakeFs>, files: FileHooks, kinds: Kinds) -> StartOptions {
    StartOptions {
        state: home_beside_dest(&fs),
        provider: fs,
        on_save: Rc::new(|_| {}),
        mode: Mode::Light,
        operations: Operations::unlogged(),
        launcher: Arc::new(|_| {}),
        editor: EditorHooks::none(),
        terminal: TerminalHooks::none(),
        files,
        kinds,
        drives: DriveHooks::none(),
        app_menu: AppMenuHooks::none(),
        settings: SettingsHooks::none(),
        keymap: KeymapHooks::none(),
        view: None,
        listing_cache: navo_cache::ListingCache::default(),
        cache_keys: navo_cache::CacheKeys::default(),
        shell_menu: None,
        file_clipboard: None,
        drop_platform: None,
        start_watch: None,
        open: OpenHooks::none(),
        crash_report: None,
        search: SearchHooks::none(),
        rename: None,
        retained: Arc::new(crate::browser::NoRetained),
        git: None,
        clipboard: None,
    }
}

/// Opens a headless [`NavoWindow`] with `options`, binds app and kind keys, and settles startup.
pub fn open_options(
    cx: &mut TestAppContext,
    options: StartOptions,
) -> (AnyWindowHandle, Entity<NavoWindow>) {
    let (window, view) =
        sidewise_kit::test_window::open_entity_sized(cx, px(1000.), |window, cx| {
            bind_app_keys(cx);
            options.kinds.bind_keys(cx);
            cx.new(|cx| NavoWindow::new(options, window, cx))
        });
    settle(cx, &view);
    (window, view)
}

/// Opens a headless [`NavoWindow`] backed by `fs`, `files`, and `kinds`.
pub fn window_with(
    cx: &mut TestAppContext,
    fs: Arc<FakeFs>,
    files: FileHooks,
    kinds: Kinds,
) -> (AnyWindowHandle, Entity<NavoWindow>) {
    open_options(cx, options_with(fs, files, kinds))
}

/// Advances background listings and pending async lanes on `view` until idle (up to 5 s).
pub fn settle(cx: &mut TestAppContext, view: &Entity<NavoWindow>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        view.update(cx, |view, cx| view.wake(cx));
        cx.run_until_parked();
        let loading = view.read_with(cx, |view, _| {
            view.browser.loading()
                || view.browser.running()
                || view.lane.is_pending()
                || view.paste_lane.is_pending()
        });
        if !loading || Instant::now() > deadline {
            break;
        }
        std::thread::yield_now();
    }
}

/// Renders a frame and dispatches `key` without settling background work.
pub fn press_only(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
    let updated = cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press(key, cx);
    });
    assert!(updated.is_ok(), "window: {updated:?}");
}

/// Renders a frame, dispatches `key`, settles `view`, and renders the resulting frame.
pub fn press(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<NavoWindow>,
    key: &str,
) {
    press_only(cx, window, key);
    settle(cx, view);
    redraw(cx, window);
}

/// Sends text input `text` into `window` and settles `view`.
pub fn type_in(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<NavoWindow>,
    text: &str,
) {
    let updated = cx.update_window(window, |_, window, cx| window.input(text, cx));
    assert!(updated.is_ok(), "window: {updated:?}");
    settle(cx, view);
}

/// Renders one frame of `window` and drains parked foreground tasks.
pub fn redraw(cx: &mut TestAppContext, window: AnyWindowHandle) {
    let updated = cx.update_window(window, |_, window, cx| window.render_frame(cx));
    assert!(updated.is_ok(), "window: {updated:?}");
    cx.run_until_parked();
}

/// Reads the accessible label of an indexed test element `(prefix, index)`.
pub fn label(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    id: (&'static str, usize),
) -> String {
    let result = cx.update_window(window, |_, window, _| {
        window.find(id).label().unwrap_or_default().to_owned()
    });
    assert!(result.is_ok(), "window: {result:?}");
    result.unwrap_or_default()
}

/// Renders a frame and returns the accessible label of element `id`, or empty if absent.
pub fn text_of(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) -> String {
    let result = cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(id)
            .and_then(|found| found.label().map(str::to_owned))
            .unwrap_or_default()
    });
    assert!(result.is_ok(), "window: {result:?}");
    result.unwrap_or_default()
}

/// Reports whether element `id` currently exists and is visible in `window`.
pub fn visible(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) -> bool {
    let result = cx.update_window(window, |_, window, _| {
        window.try_find(id).is_some_and(|found| found.visible())
    });
    assert!(result.is_ok(), "window: {result:?}");
    result.unwrap_or(false)
}

/// Reports whether a viewer overlay is currently open in `view`.
pub fn viewer_open(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> bool {
    view.read_with(cx, |view, _| view.viewer.is_some())
}

/// Applies a fresh overlay of `(command, keys_toml)` bindings on top of the built-in keymap.
pub fn rebind_all(cx: &mut TestAppContext, binds: &[(&str, &str)]) {
    let text: String = binds
        .iter()
        .map(|(command, keys)| format!("[[bind]]\ncommand = \"{command}\"\nkeys = [{keys}]\n"))
        .collect();
    let overlaid = crate::commands::Keymap::builtin().overlay(&text);
    assert!(overlaid.is_ok(), "keymap overlay failed: {overlaid:?}");
    if let Ok(overlaid) = overlaid {
        cx.update(|cx| crate::commands::set_active(cx, overlaid.keymap));
    }
}
