//! The empty-folder and filtered-out lines: shown for a finished listing only, never while loading.

use gpui_kit::AppContext as _;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, Role, TestAppContext};

use super::{Harness, open_list, props, sample_rows};
use crate::chrome_texture::{ChromeSurface, reset_stats, stats};
use crate::file_list::{FileListAction, FileListProps, FilterEdit};
use crate::tokens::{self, ChromeTexture, ColorTheme, EffectiveTexture, Mode, ThemeLook};

/// Opens a list with no rows, marks it finished or loading, and renders one more frame.
fn open_empty(
    cx: &mut TestAppContext,
    (is_finished, filter, listed): (bool, Option<&str>, u64),
) -> gpui_kit::AnyWindowHandle {
    let mut empty: FileListProps = props(Vec::new().into());
    empty.filter = filter.map(Into::into);
    let (window, harness) = open_list(cx, empty);
    harness.update(cx, |harness: &mut Harness, cx| {
        harness.is_finished = is_finished;
        harness.listed = listed;
        cx.notify();
    });
    window
}

#[gpui_kit::test]
fn a_finished_empty_listing_renders_the_empty_folder_line(cx: &mut TestAppContext) {
    let window = open_empty(cx, (true, None, 0));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let line = window.within("left").find("list-empty");
        assert_eq!(line.role(), Some(Role::Status));
        assert_eq!(line.label(), Some("This folder is empty"));
    })
    .expect("window");
}

#[gpui_kit::test]
fn a_loading_pane_renders_no_empty_line(cx: &mut TestAppContext) {
    let window = open_empty(cx, (false, None, 0));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.within("left").try_find("list-empty").is_none());
    })
    .expect("window");
}

#[gpui_kit::test]
fn a_filtered_out_listing_renders_the_filter_text(cx: &mut TestAppContext) {
    let window = open_empty(cx, (true, Some("zz"), 3));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let line = window.within("left").find("list-empty");
        assert_eq!(
            line.label(),
            Some("No files match the filter. Esc clears it.")
        );
    })
    .expect("window");
}

#[gpui_kit::test]
fn a_filter_on_an_empty_folder_still_says_the_folder_is_empty(cx: &mut TestAppContext) {
    let window = open_empty(cx, (true, Some("zz"), 0));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let line = window.within("left").find("list-empty");
        assert_eq!(line.label(), Some("This folder is empty"));
    })
    .expect("window");
}

#[gpui_kit::test]
fn an_empty_listing_renders_the_calm_empty_card(cx: &mut TestAppContext) {
    let window = open_empty(cx, (true, None, 0));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let list = window.within("left");
        assert!(list.find("list-empty-card").visible());
        assert!(list.try_find("list-empty-clear-filter").is_none());
    })
    .expect("window");
}

#[gpui_kit::test]
fn a_filtered_empty_card_has_a_clear_filter_button_that_clears(cx: &mut TestAppContext) {
    let mut empty: FileListProps = props(Vec::new().into());
    empty.filter = Some("zz".into());
    let (window, harness) = open_list(cx, empty);
    harness.update(cx, |harness: &mut Harness, cx| {
        harness.is_finished = true;
        harness.listed = 3;
        cx.notify();
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.within("left").find("list-empty-card").visible());
        window.within("left").click("list-empty-clear-filter", cx);
    })
    .expect("window");
    assert!(harness.read_with(cx, |h, _| {
        h.actions
            .contains(&FileListAction::Filter(FilterEdit::Clear))
    }));
}

fn settle_empty(cx: &mut TestAppContext, window: AnyWindowHandle) {
    for _ in 0..4 {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.simulate_next_frame(cx);
        })
        .expect("render and pump frame");
        cx.run_until_parked();
    }
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .expect("settled render");
}

fn repaint_empty(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.render_frame(cx);
    })
    .expect("repaint");
}

fn apply_texture(cx: &mut TestAppContext, strength: ChromeTexture) {
    cx.update(|cx| {
        tokens::apply_look(
            Mode::Dark,
            ThemeLook {
                color_theme: ColorTheme::PelagicTide,
                ..ThemeLook::default()
            },
            cx,
        );
        cx.global_mut::<tokens::Theme>().chrome_texture = EffectiveTexture {
            strength,
            forced_off_reason: None,
        };
    });
}

#[gpui_kit::test]
fn empty_folder_banner_draws_texture_only_for_true_empty_folder(cx: &mut TestAppContext) {
    let (window, harness) = open_list(cx, props(Vec::new().into()));
    apply_texture(cx, ChromeTexture::Rich);
    harness.update(cx, |h: &mut Harness, cx| {
        h.is_finished = true;
        h.listed = 0;
        h.find_results = None;
        cx.notify();
    });
    settle_empty(cx, window);

    // True empty folder draws EmptyFolderBanner texture.
    cx.update(reset_stats);
    repaint_empty(cx, window);
    assert!(
        cx.read(stats).draws_for(ChromeSurface::EmptyFolderBanner) >= 1,
        "true empty folder must draw EmptyFolderBanner texture"
    );
    cx.update_window(window, |_, window, _| {
        assert!(window.within("left").find("list-empty-banner").visible());
    })
    .expect("banner visible");

    // Populated folder stops drawing the banner immediately before rows appear.
    harness.update(cx, |h: &mut Harness, cx| {
        h.props = props(sample_rows());
        h.listed = 6;
        cx.notify();
    });
    settle_empty(cx, window);
    cx.update(reset_stats);
    repaint_empty(cx, window);
    assert_eq!(
        cx.read(stats).draws_for(ChromeSurface::EmptyFolderBanner),
        0,
        "populated list must draw 0 empty-folder banner textures"
    );

    // Filtered zero-hit list draws 0 texture.
    harness.update(cx, |h: &mut Harness, cx| {
        let mut filtered = props(Vec::new().into());
        filtered.filter = Some("zz".into());
        h.props = filtered;
        h.listed = 3;
        h.find_results = None;
        cx.notify();
    });
    settle_empty(cx, window);
    cx.update(reset_stats);
    repaint_empty(cx, window);
    assert_eq!(
        cx.read(stats).draws_for(ChromeSurface::EmptyFolderBanner),
        0,
        "filtered zero-hit list must draw 0 empty-folder banner textures"
    );

    // Find-results zero-hit list draws 0 texture.
    harness.update(cx, |h: &mut Harness, cx| {
        h.props = props(Vec::new().into());
        h.listed = 0;
        h.find_results = Some(false);
        cx.notify();
    });
    settle_empty(cx, window);
    cx.update(reset_stats);
    repaint_empty(cx, window);
    assert_eq!(
        cx.read(stats).draws_for(ChromeSurface::EmptyFolderBanner),
        0,
        "find-results zero-hit list must draw 0 empty-folder banner textures"
    );

    // True empty folder with ChromeTexture::Off draws 0 total tiles.
    harness.update(cx, |h: &mut Harness, cx| {
        h.find_results = None;
        cx.notify();
    });
    apply_texture(cx, ChromeTexture::Off);
    settle_empty(cx, window);
    cx.update(reset_stats);
    repaint_empty(cx, window);
    assert_eq!(cx.read(stats).total_draws(), 0);
    assert_eq!(cx.read(stats).live_tiles, 0);
}
