//! Memory-release checks for extracted automotive viewer kinds.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{AnyWeakView, AnyWindowHandle, Entity, TestAppContext};
use navo_fs::FakeFs;
use navo_ui::test_support::{
    cursor_to, gpu_images_held, press, redraw, settle, viewer_body_weak, viewer_documents_held,
    viewer_kind_id, window_with,
};
use navo_ui::window_view::NavoWindow;

use super::helpers::{Disk, all_kinds};

type Rig = (AnyWindowHandle, Entity<NavoWindow>, Disk);

fn rig(cx: &mut TestAppContext, files: &[(&str, Vec<u8>)]) -> Rig {
    let fs = FakeFs::new();
    fs.add_folder("dest");
    for (name, bytes) in files {
        fs.add_file(&format!("home/{name}"), bytes.len() as u64);
    }
    let disk = Disk::new(files);
    let (window, view) = window_with(cx, Arc::new(fs), disk.hooks(), all_kinds());
    (window, view, disk)
}

fn rest(cx: &mut TestAppContext, (window, view, _): &Rig) {
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx, view);
        redraw(cx, *window);
    }
}

fn open(cx: &mut TestAppContext, rig: &Rig, name: &str) -> AnyWeakView {
    cursor_to(cx, (rig.0, &rig.1), name);
    press(cx, rig.0, &rig.1, "f3");
    rest(cx, rig);
    viewer_body_weak(cx, &rig.1).unwrap_or_else(|| panic!("{name}: no body"))
}

fn close(cx: &mut TestAppContext, rig: &Rig) {
    press(cx, rig.0, &rig.1, "escape");
    rest(cx, rig);
    assert!(viewer_body_weak(cx, &rig.1).is_none());
}

#[gpui_kit::test]
fn automotive_kinds_closed_in_the_viewer_hold_no_view_file_or_gpu_image(cx: &mut TestAppContext) {
    let elf = navo_automotive::elf_sample::demo().expect("the demo builds");
    let files = vec![
        ("app.elf", elf),
        ("app.map", crate::map::tests::SAMPLE.as_bytes().to_vec()),
    ];
    let rig = rig(cx, &files);
    let mut shown_kinds = Vec::new();
    for (name, _) in &files {
        let weak = open(cx, &rig, name);
        assert_eq!(viewer_documents_held(cx), 1, "{name}");
        shown_kinds.push(viewer_kind_id(cx, &rig.1).unwrap_or_default());
        close(cx, &rig);
        assert_eq!(viewer_documents_held(cx), 0, "{name}");
        cx.run_until_parked();
        assert!(weak.upgrade().is_none(), "{name}: the view is still alive");
        assert_eq!(rig.2.open_handles(), 0, "{name}: a file is still open");
        assert_eq!(gpu_images_held(cx), 0, "{name}: a GPU image is held");
    }
    assert_eq!(shown_kinds, ["elf", "linker-map"]);
}
