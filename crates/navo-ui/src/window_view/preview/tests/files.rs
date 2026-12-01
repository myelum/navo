use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

use gpui_kit::AppContext as _;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use image::{ImageFormat, Rgba, RgbaImage};
use navo_core::Location;
use navo_core::marks::{Bookmarks, MarkSet};
use navo_core::paging::{ByteSource, LineIndex, Needle};
use navo_fs::FakeFs;
use navo_fs::archive::{ArchiveEntry, ArchiveFormat, ArchiveKind, ArchiveListing};

use super::{Rig, open_on};
use navo_core::encoding::TextEncoding;

use crate::window_view::preview::Shown;
use crate::window_view::preview::file::read_only;
use crate::window_view::{FileHooks, FileStamp, FileText, Head, Paged, Save};

const INTER: &[u8] = include_bytes!("../../../../../sidewise-kit/fonts/Inter-Regular.ttf");
const ZIP_HEAD: &[u8] = b"PK\x03\x04\x14\x00\x00\x00\x08\x00";

struct Bytes(Vec<u8>);

impl ByteSource for Bytes {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, String> {
        self.0.as_slice().read_at(offset, buf)
    }
}

fn png() -> Vec<u8> {
    let picture = RgbaImage::from_pixel(6, 4, Rgba([40, 90, 160, 255]));
    let mut out = Cursor::new(Vec::new());
    picture.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn samples() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("blob.bin", (0..=255u8).collect()),
        ("bundle.zip", ZIP_HEAD.to_vec()),
        (
            "config.yaml",
            b"name: shop\nitems:\n  - first\n  - second\n".to_vec(),
        ),
        ("face.ttf", INTER.to_vec()),
        ("feed.xml", b"<feed><item>first</item></feed>".to_vec()),
        ("notes.txt", b"fn main() {}\nlet second = 2;\n".to_vec()),
        ("photo.png", png()),
        ("readme.md", b"# Navo\n\nA file manager.\n".to_vec()),
        (
            "sales.csv",
            b"date,units\n2026-07-01,3\n2026-07-02,5\n".to_vec(),
        ),
        ("shop.json", br#"{"store": {"name": "shop"}}"#.to_vec()),
    ]
}

fn name_of(location: &Location) -> String {
    location
        .name()
        .map(|name| name.to_text())
        .unwrap_or_default()
}

fn paged(bytes: Vec<u8>) -> Paged {
    let (source, again, lines) = (bytes.clone(), bytes.clone(), bytes);
    Paged {
        source: Arc::new(Bytes(source)),
        reopen: Arc::new(move || Ok(Box::new(Bytes(again.clone())) as Box<dyn ByteSource + Send>)),
        index: Arc::new(move |_, _| {
            let mut index = LineIndex::new();
            index.feed(&lines);
            index.finish();
            Ok(Some(index))
        }),
        summary: None,
        problem: None,
        editable: false,
        stamp: None,
    }
}

fn listing() -> ArchiveListing {
    ArchiveListing {
        format: ArchiveFormat::Zip,
        entries: vec![ArchiveEntry {
            name: "docs/readme.txt".to_owned(),
            size: 24,
            packed: Some(12),
            modified: None,
            kind: ArchiveKind::File,
            is_encrypted: false,
            header_offset: None,
        }],
        truncated: false,
    }
}

fn disk_hooks(files: &Arc<HashMap<String, Vec<u8>>>) -> FileHooks {
    let bytes_of = {
        let files = files.clone();
        move |location: &Location| files.get(&name_of(location)).cloned().unwrap_or_default()
    };
    let (head, read, whole, pages, part) = (
        bytes_of.clone(),
        bytes_of.clone(),
        bytes_of.clone(),
        bytes_of.clone(),
        bytes_of,
    );
    FileHooks {
        head: Arc::new(move |location| {
            let bytes = head(location);
            Ok(Head {
                len: bytes.len() as u64,
                bytes: bytes.into_iter().take(8 * 1024).collect(),
            })
        }),
        read: Arc::new(move |location| {
            Ok(FileText::plain(String::from_utf8_lossy(&read(location))))
        }),
        bytes: Arc::new(move |location, _| Ok(whole(location))),
        paged: Arc::new(move |location| Ok(paged(pages(location)))),
        range: Arc::new(move |location, offset, len| {
            let bytes = part(location);
            let start = usize::try_from(offset)
                .unwrap_or(usize::MAX)
                .min(bytes.len());
            Ok(bytes[start..(start + len).min(bytes.len())].to_vec())
        }),
        archive: Arc::new(|_, _| Ok(listing())),
        ..FileHooks::none()
    }
}

fn open_samples(cx: &mut TestAppContext) -> Rig {
    open_samples_on(cx, FakeFs::new()).0
}

fn open_samples_on(cx: &mut TestAppContext, fs: FakeFs) -> (Rig, Arc<FakeFs>) {
    let mut stored = HashMap::new();
    for (name, bytes) in samples() {
        fs.add_file(&format!("home/{name}"), bytes.len() as u64);
        stored.insert(name.to_owned(), bytes);
    }
    let fs = Arc::new(fs);
    let rig = open_on(cx, &fs, fs.clone(), disk_hooks(&Arc::new(stored)));
    (rig, fs)
}

fn kind_of(view: &crate::window_view::NavoWindow) -> Option<(&'static str, bool)> {
    match view.preview.shown()? {
        Shown::File(file) => Some((file.kind.as_ref()?.id(), file.body.is_some())),
        _ => None,
    }
}

fn shown_kind(cx: &mut TestAppContext, rig: &Rig) -> Option<(&'static str, bool)> {
    rig.read(cx, kind_of)
}

#[gpui_kit::test]
fn every_file_kind_shows_its_body_read_only_in_the_sheet(cx: &mut TestAppContext) {
    let rig = open_samples(cx);
    rig.open(cx);
    let expected = [
        "hex", "archive", "tree", "font", "tree", "text", "image", "markdown", "table", "tree",
    ];
    for (index, kind) in expected.iter().enumerate() {
        if index > 0 {
            rig.key(cx, "down");
            rig.rest(cx);
        }
        let name = samples()[index].0;
        rig.wait_until(cx, |view| kind_of(view) == Some((*kind, true)));
        assert_eq!(rig.shown_name(cx).as_deref(), Some(name));
        assert_eq!(shown_kind(cx, &rig), Some((*kind, true)), "{name}");
        assert!(rig.shows(cx, "preview-body"), "{name} body");
        assert!(rig.list_has_focus(cx), "{name} focus");
    }
}

#[gpui_kit::test]
fn a_file_header_shows_the_name_the_size_and_the_kind_chip(cx: &mut TestAppContext) {
    let rig = open_samples(cx);
    rig.open(cx);
    for _ in 0..8 {
        rig.key(cx, "down");
    }
    rig.rest(cx);
    rig.wait_until(cx, |view| kind_of(view) == Some(("table", true)));
    assert_eq!(rig.label(cx, "preview-name").as_deref(), Some("sales.csv"));
    assert_eq!(rig.label(cx, "preview-kind").as_deref(), Some("Table"));
    let size = crate::format::size(samples()[8].1.len() as u64);
    let meta = rig.label(cx, "preview-meta").unwrap_or_default();
    assert!(meta.starts_with(&size), "{meta}");
}

#[test]
fn the_preview_hooks_refuse_to_write() {
    let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = writes.clone();
    let (saved, remembered) = (writes.clone(), writes.clone());
    let hooks = FileHooks {
        write: Arc::new(move |_, _| {
            counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(None.into())
        }),
        save_memory: Arc::new(move |_, _, _, _| {
            saved.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }),
        remember: Arc::new(move |_| {
            remembered.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }),
        ..FileHooks::none()
    };
    let save = Save {
        text: "changed",
        crlf: false,
        expected: None,
        encoding: TextEncoding::default(),
        ends: None,
    };
    let location = Location::new("/tmp/notes.txt").unwrap();
    let guarded = read_only(&hooks);
    assert!((guarded.write)(&location, &save).is_err());
    let stamp = FileStamp {
        len: 0,
        modified_ms: 0,
    };
    (guarded.save_memory)(&location, stamp, &MarkSet::default(), &Bookmarks::default());
    (guarded.remember)(&Needle::Bytes(vec![1]));
    assert_eq!(writes.load(std::sync::atomic::Ordering::Relaxed), 0);
}

fn body_has_focus(cx: &mut TestAppContext, rig: &Rig) -> bool {
    let view = rig.view.clone();
    cx.update_window(rig.window, |_, window, cx| {
        let view = view.read(cx);
        match view.preview.shown() {
            Some(Shown::File(file)) => file
                .body
                .as_ref()
                .is_some_and(|body| body.focus_handle(cx).is_focused(window)),
            _ => false,
        }
    })
    .expect("window")
}

#[gpui_kit::test]
fn browsing_a_file_preview_gives_focus_to_its_body(cx: &mut TestAppContext) {
    let rig = open_samples(cx);
    rig.open(cx);
    rig.key(cx, "down");
    rig.key(cx, "down");
    rig.rest(cx);
    rig.wait_until(cx, |view| kind_of(view) == Some(("tree", true)));
    assert_eq!(shown_kind(cx, &rig), Some(("tree", true)));
    rig.key(cx, "ctrl-shift-q");
    assert!(body_has_focus(cx, &rig));
    assert!(!rig.list_has_focus(cx));
    assert_eq!(
        rig.label(cx, "preview-browsing").as_deref(),
        Some("Browsing")
    );
    rig.key(cx, "down");
    assert!(body_has_focus(cx, &rig));
    rig.rest(cx);
    assert_eq!(rig.shown_name(cx).as_deref(), Some("config.yaml"));
    rig.key(cx, "escape");
    assert!(rig.list_has_focus(cx));
}

#[gpui_kit::test]
fn a_reloaded_file_preview_keeps_focus_in_its_new_body(cx: &mut TestAppContext) {
    let (rig, fs) = open_samples_on(cx, FakeFs::new().with_watch());
    rig.open(cx);
    rig.key(cx, "down");
    rig.key(cx, "down");
    rig.rest(cx);
    assert!(rig.wait_until(cx, |view| matches!(
        view.preview.shown(),
        Some(Shown::File(file)) if file.body.is_some()
    )));
    rig.key(cx, "ctrl-shift-q");
    assert!(body_has_focus(cx, &rig));
    let loads = rig.loads(cx);
    fs.add_file("home/config.yaml", 4_096);
    assert!(rig.rest_until(cx, |view| view.preview.loads() > loads));
    assert!(rig.wait_until(cx, |view| matches!(
        view.preview.shown(),
        Some(Shown::File(file)) if file.body.is_some()
    )));
    assert!(body_has_focus(cx, &rig));
    assert!(!rig.list_has_focus(cx));
}

fn samples_in_docs(cx: &mut TestAppContext) -> Rig {
    let fs = FakeFs::new();
    for (name, bytes) in samples() {
        fs.add_file(&format!("home/docs/{name}"), bytes.len() as u64);
    }
    open_samples_on(cx, fs).0
}

fn shows_body_of(view: &crate::window_view::NavoWindow, name: &str) -> bool {
    matches!(view.preview.shown(), Some(Shown::File(file)) if file.target.name() == name && file.body.is_some())
}

#[gpui_kit::test]
fn backspace_in_a_file_opened_in_the_preview_goes_back_to_its_folder(cx: &mut TestAppContext) {
    let rig = samples_in_docs(cx);
    rig.open(cx);
    assert!(rig.wait_until(cx, |view| {
        view.preview.folder().is_some_and(|f| f.contents.is_read())
    }));
    rig.key(cx, "ctrl-shift-q");
    for _ in 0..5 {
        rig.key(cx, "down");
    }
    rig.key(cx, "enter");
    assert!(rig.wait_until(cx, |view| shows_body_of(view, "notes.txt")));
    assert!(body_has_focus(cx, &rig));
    rig.key(cx, "backspace");
    assert!(rig.wait_until(cx, |view| {
        view.preview
            .folder()
            .is_some_and(|f| f.target.name() == "docs")
    }));
}

/// The preview has no status line, so the shared editor keeps its facts in the preview header.
#[gpui_kit::test]
fn a_text_file_in_the_preview_keeps_its_header_facts(cx: &mut TestAppContext) {
    let rig = samples_in_docs(cx);
    rig.open(cx);
    assert!(rig.wait_until(cx, |view| {
        view.preview.folder().is_some_and(|f| f.contents.is_read())
    }));
    rig.key(cx, "ctrl-shift-q");
    for _ in 0..5 {
        rig.key(cx, "down");
    }
    rig.key(cx, "enter");
    assert!(rig.wait_until(cx, |view| shows_body_of(view, "notes.txt")));
    cx.update_window(rig.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("viewer-encoding").is_some());
        assert!(window.try_find("status-line").is_none());
    })
    .expect("window");
}

fn docs_with(cx: &mut TestAppContext, name: &str, bytes: Vec<u8>) -> Rig {
    let fs = FakeFs::new();
    let mut stored = HashMap::new();
    let extra = (name, bytes);
    for (name, bytes) in samples().into_iter().chain([extra]) {
        fs.add_file(&format!("home/docs/{name}"), bytes.len() as u64);
        stored.insert(name.to_owned(), bytes);
    }
    let fs = Arc::new(fs);
    let rig = open_on(cx, &fs, fs.clone(), disk_hooks(&Arc::new(stored)));
    rig.open(cx);
    assert!(rig.wait_until(cx, |view| {
        view.preview.folder().is_some_and(|f| f.contents.is_read())
    }));
    rig.key(cx, "ctrl-shift-q");
    rig
}

fn open_row(cx: &mut TestAppContext, rig: &Rig, row: usize, name: &str) {
    for _ in 0..row {
        rig.key(cx, "down");
    }
    rig.key(cx, "enter");
    assert!(rig.wait_until(cx, |view| shows_body_of(view, name)));
    assert!(body_has_focus(cx, rig));
}

fn shows_docs(view: &crate::window_view::NavoWindow) -> bool {
    view.preview
        .folder()
        .is_some_and(|f| f.target.name() == "docs")
}

#[gpui_kit::test]
fn backspace_in_an_image_opened_in_the_preview_goes_back_to_its_folder(cx: &mut TestAppContext) {
    let rig = docs_with(cx, "zebra.txt", b"z".to_vec());
    open_row(cx, &rig, 6, "photo.png");
    assert_eq!(shown_kind(cx, &rig), Some(("image", true)));
    rig.key(cx, "backspace");
    assert!(rig.wait_until(cx, shows_docs));
}

#[gpui_kit::test]
fn backspace_in_a_filtered_tree_goes_back_to_its_folder(cx: &mut TestAppContext) {
    let rig = docs_with(cx, "zebra.txt", b"z".to_vec());
    open_row(cx, &rig, 2, "config.yaml");
    rig.key(cx, "n");
    rig.key(cx, "backspace");
    assert!(rig.wait_until(cx, shows_docs));
}

#[gpui_kit::test]
fn space_pages_down_in_a_long_file_opened_in_the_preview(cx: &mut TestAppContext) {
    let rig = docs_with(
        cx,
        "large.bin",
        (0..64 * 1024).map(|at| (at % 251) as u8).collect(),
    );
    open_row(cx, &rig, 5, "large.bin");
    let top = |cx: &mut TestAppContext| {
        rig.view
            .read_with(cx, |view, cx| match view.preview.shown() {
                Some(Shown::File(file)) => file
                    .body
                    .as_ref()
                    .and_then(|body| crate::window_view::viewer::paged_top(body.as_ref(), cx)),
                _ => None,
            })
    };
    assert_eq!(top(cx), Some(0));
    rig.key(cx, "space");
    assert!(top(cx).is_some_and(|top| top > 0), "{:?}", top(cx));
    assert!(rig.read(cx, |view| shows_body_of(view, "large.bin")));
    rig.key(cx, "backspace");
    assert!(rig.wait_until(cx, shows_docs));
    assert!(rig.read(cx, |view| {
        view.preview.folder().is_some_and(|f| f.marks.len() == 0)
    }));
}

fn is_browsing(cx: &mut TestAppContext, rig: &Rig) -> bool {
    let view = rig.view.clone();
    cx.update_window(rig.window, |_, window, cx| {
        view.read(cx).preview.is_browsing(window, cx)
    })
    .expect("window")
}

fn has_body(view: &crate::window_view::NavoWindow) -> bool {
    matches!(view.preview.shown(), Some(Shown::File(file)) if file.body.is_some())
}

/// Walks the list to each sample, runs `between` while browsing it, then checks one Esc closes.
fn sweep_escape(
    cx: &mut TestAppContext,
    rig: &Rig,
    between: impl Fn(&mut TestAppContext, &Rig, &str),
) {
    for (index, (name, _)) in samples().into_iter().enumerate() {
        if index > 0 {
            rig.key(cx, "down");
        }
        rig.open(cx);
        rig.rest(cx);
        assert!(rig.wait_until(cx, has_body), "{name} body");
        assert_eq!(rig.shown_name(cx).as_deref(), Some(name));
        rig.key(cx, "ctrl-shift-q");
        assert!(body_has_focus(cx, rig), "{name} body focus");
        between(cx, rig, name);
        assert!(is_browsing(cx, rig), "{name} browsing before Esc");
        rig.key(cx, "escape");
        assert!(!is_browsing(cx, rig), "{name} still browsing after Esc");
        assert!(rig.list_has_focus(cx), "{name} list focus after Esc");
        assert!(
            !rig.read(cx, |view| view.preview.is_open()),
            "{name} closed"
        );
    }
}

#[gpui_kit::test]
fn one_escape_closes_every_file_kind_preview(cx: &mut TestAppContext) {
    let rig = open_samples(cx);
    sweep_escape(cx, &rig, |cx, rig, _| rig.redraw(cx));
}

#[gpui_kit::test]
fn one_escape_closes_every_file_kind_preview_after_a_reload(cx: &mut TestAppContext) {
    let (rig, fs) = open_samples_on(cx, FakeFs::new().with_watch());
    sweep_escape(cx, &rig, |cx, rig, name| {
        let loads = rig.loads(cx);
        fs.add_file(&format!("home/{name}"), 4_096);
        assert!(
            rig.rest_until(cx, |view| view.preview.loads() > loads),
            "{name}"
        );
        assert!(rig.wait_until(cx, has_body), "{name} reloaded body");
        assert!(body_has_focus(cx, rig), "{name} focus after reload");
    });
}

#[gpui_kit::test]
fn one_escape_closes_every_file_kind_preview_after_a_viewer_closes(cx: &mut TestAppContext) {
    let rig = open_samples(cx);
    sweep_escape(cx, &rig, |cx, rig, name| {
        rig.key(cx, "escape");
        rig.key(cx, "f3");
        assert!(
            rig.read(cx, |view| view.viewer_location().is_some()),
            "{name} viewer"
        );
        rig.redraw(cx);
        rig.key(cx, "escape");
        rig.redraw(cx);
        assert!(
            rig.read(cx, |view| view.viewer_location().is_none()),
            "{name} closed"
        );
        rig.key(cx, "ctrl-shift-q");
        rig.settle_motion(cx);
        assert!(rig.wait_until(cx, has_body), "{name} body after viewer");
        assert!(body_has_focus(cx, rig), "{name} focus after viewer");
    });
}

fn rebind_back(cx: &mut TestAppContext, key: &str) {
    let text =
        format!("[[bind]]\ncommand = \"viewer.back\"\nkeys = [\"{key}\"]\ncontext = \"Viewer\"\n");
    let keymap = crate::commands::Keymap::builtin()
        .overlay(&text)
        .expect("keymap")
        .keymap;
    cx.update(|cx| crate::window_view::rebind_app_keys(keymap, cx));
}

fn close_key(cx: &mut TestAppContext, rig: &Rig, is_browsing: bool) -> Option<String> {
    let view = rig.view.clone();
    cx.update(|cx| {
        view.read(cx)
            .close_key(is_browsing, cx)
            .map(|key| key.to_string())
    })
}

#[gpui_kit::test]
fn a_user_key_for_back_closes_the_preview_from_a_file_body(cx: &mut TestAppContext) {
    let rig = open_samples(cx);
    rig.open(cx);
    rig.rest(cx);
    assert!(rig.wait_until(cx, has_body));
    rig.key(cx, "ctrl-shift-q");
    assert!(body_has_focus(cx, &rig));
    assert_eq!(close_key(cx, &rig, true).as_deref(), Some("escape"));
    rebind_back(cx, "ctrl-alt-j");
    assert_eq!(close_key(cx, &rig, true).as_deref(), Some("ctrl-alt-j"));
    assert_eq!(close_key(cx, &rig, false).as_deref(), Some("escape"));
    rig.key(cx, "ctrl-alt-j");
    assert!(!is_browsing(cx, &rig));
    assert!(rig.list_has_focus(cx));
    assert!(!rig.read(cx, |view| view.preview.is_open()));
}
