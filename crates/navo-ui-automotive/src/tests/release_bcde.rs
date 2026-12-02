//! Resource-release checks for the `P3b`–`P3e` automotive viewer kinds.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use gpui_kit::{AppContext as _, TestAppContext};
use navo_core::Location;
use navo_core::paging::{ByteSource, LineIndex};
use navo_ui::primitives::{GPU_IMAGES, read_tally};
use navo_ui::test_support::{fake_with, press, viewer_open, visible, window_with};
use navo_ui::window_view::{
    Attach, FileHooks, FileText, Head, Host, Kinds, Load, Paged, Sniff, ViewerKind,
};

use super::helpers_bcde::rest;
use crate::kinds::description::{A2lKind, DbcKind};
use crate::kinds::mdf::MdfKind;
use crate::kinds::memory::MemoryKind;
use crate::kinds::trace::TraceKind;
use crate::mdf::tests::DEMO as MDF;
use crate::register;

const ASC: &[u8] = b"date Mon Oct 27 10:00:00.000 am 2026\nbase hex  timestamps absolute\n   0.010000 1  123             Rx   d 2 01 02\n";
const INTEL_HEX: &[u8] = b":0400000001020304F2\n:00000001FF\n";
const DBC: &[u8] = b"BO_ 42 Frame: 8 Sender\n SG_ Speed : 0|8@1+ (1,0) [0|255] \"rpm\" Receiver\n";
const A2L: &[u8] = br#"ASAP2_VERSION 1 71
/begin PROJECT Invented ""
/begin MODULE Demo ""
/end MODULE
/end PROJECT
"#;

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

fn tracked_hooks(bytes: Vec<u8>, open: &Arc<AtomicUsize>) -> FileHooks {
    let bytes = Arc::new(bytes);
    let (head, read, whole, paged_bytes, part) = (
        bytes.clone(),
        bytes.clone(),
        bytes.clone(),
        bytes.clone(),
        bytes,
    );
    let open_paged = open.clone();
    FileHooks {
        head: Arc::new(move |_| {
            Ok(Head {
                len: head.len() as u64,
                bytes: head.iter().take(8 * 1024).copied().collect(),
            })
        }),
        read: Arc::new(move |_| Ok(FileText::plain(String::from_utf8_lossy(&read)))),
        bytes: Arc::new(move |_, _| Ok(whole.as_ref().clone())),
        paged: Arc::new(move |_| {
            let source = OpenBytes {
                bytes: paged_bytes.as_ref().clone(),
                _handle: Handle::open(&open_paged),
            };
            let reopen_bytes = paged_bytes.clone();
            let reopen_open = open_paged.clone();
            let lines = paged_bytes.clone();
            Ok(Paged {
                source: Arc::new(source),
                reopen: Arc::new(move || {
                    Ok(Box::new(OpenBytes {
                        bytes: reopen_bytes.as_ref().clone(),
                        _handle: Handle::open(&reopen_open),
                    }) as Box<dyn ByteSource + Send>)
                }),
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
            })
        }),
        range: Arc::new(move |_, offset, len| {
            let start = usize::try_from(offset)
                .unwrap_or(usize::MAX)
                .min(part.len());
            Ok(part[start..(start + len).min(part.len())].to_vec())
        }),
        ..FileHooks::none()
    }
}

fn assert_kind_releases(
    cx: &mut TestAppContext,
    kind: &dyn ViewerKind,
    name: &'static str,
    bytes: &[u8],
    marker_id: &'static str,
) {
    let sniff = Sniff {
        head: bytes,
        name,
        len: bytes.len() as u64,
    };
    let chosen = register(Kinds::builtin(), true).choose(&sniff);
    assert_eq!(chosen.first().map(|k| k.id()), Some(kind.id()), "{name}");

    let open = Arc::new(AtomicUsize::new(0));
    let hooks = tracked_hooks(bytes.to_vec(), &open);
    let location = Location::new(format!("/home/{name}")).expect("location");
    let cancel = AtomicBool::new(false);
    let loaded = kind
        .load(Load::new(&hooks, &location, &sniff, &cancel))
        .expect("kind loads");
    let (window, view) = window_with(
        cx,
        fake_with(name, bytes.len() as u64),
        hooks.clone(),
        register(Kinds::builtin(), true),
    );
    let weak = cx
        .update_window(window, |_, window, cx| {
            let body = kind
                .attach(
                    Attach {
                        loaded,
                        host: Host {
                            title: name.into(),
                            location: location.clone(),
                            hooks: hooks.clone(),
                            on_saved: Rc::new(|_| {}),
                            open: Rc::new(|_, _| {}),
                            carried: None,
                            is_preview: false,
                        },
                        edit: false,
                    },
                    window,
                    cx,
                )
                .expect("kind attaches");
            body.view().downgrade()
        })
        .expect("window");
    cx.run_until_parked();
    assert!(
        weak.upgrade().is_none(),
        "{name}: attached view leaked after drop"
    );

    press(cx, window, &view, "down");
    press(cx, window, &view, "f3");
    rest(cx, window, &view);
    assert!(viewer_open(cx, &view), "{name}: viewer did not open");
    assert!(
        visible(cx, window, marker_id),
        "{name}: missing {marker_id}"
    );
    press(cx, window, &view, "escape");
    rest(cx, window, &view);
    assert!(!viewer_open(cx, &view), "{name}: viewer stayed open");
    assert_eq!(
        open.load(Ordering::SeqCst),
        0,
        "{name}: file handle still open"
    );
    assert_eq!(
        cx.read(|cx| read_tally(&GPU_IMAGES, cx).items),
        0,
        "{name}: GPU image still held"
    );
}

#[gpui_kit::test]
fn bcde_kinds_closed_in_the_viewer_hold_no_view_file_or_gpu_image(cx: &mut TestAppContext) {
    assert_kind_releases(cx, &MemoryKind, "app.hex", INTEL_HEX, "memory-status");
    assert_kind_releases(cx, &TraceKind, "bus.asc", ASC, "trace-status");
    assert_kind_releases(cx, &MdfKind, "chips.mdf", MDF.as_bytes(), "mdf-status");
    assert_kind_releases(cx, &A2lKind, "sample.a2l", A2L, "description-outline");
    assert_kind_releases(cx, &DbcKind, "sample.dbc", DBC, "description-outline");
}
