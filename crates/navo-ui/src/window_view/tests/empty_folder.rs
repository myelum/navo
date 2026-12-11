//! The empty-folder line shows for a finished listing only: not while a folder loads or reloads.

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext, VisualTestContext, px, size};
use navo_core::{Command, FsErrorKind, PaneId};
use navo_store::ChromeTexture as StoredTexture;

use super::drive_fs::{Rig, Setup, drive_window, local};
use super::offline::{enter_slow, stalled};
use super::{fake, open_options, options_for, press, two_panes};
use crate::chrome_texture::{ChromeSurface, reset_stats, stats};
use crate::settings::Change;
use crate::tokens::{self, ColorTheme, Mode, SystemPaletteRead, SystemPolicyOverride};

/// True when the pane's list draws the empty-folder line this frame.
fn has_line(rig: &Rig, cx: &mut TestAppContext, pane: PaneId) -> bool {
    rig.frame(cx, |window, _| {
        window
            .within(("list", pane.get()))
            .try_find("list-empty")
            .is_some()
    })
}

#[gpui_kit::test]
fn a_reloading_empty_folder_shows_no_line_until_the_new_listing_lands(cx: &mut TestAppContext) {
    let (rig, pane) = stalled(cx);
    enter_slow(&rig, cx);
    assert!(!has_line(&rig, cx, pane), "loading shows no line");
    rig.fs.release();
    rig.settle_until(cx, |view| {
        view.browser.state().active_tab().listing().is_some() && !view.browser.loading()
    });
    assert!(has_line(&rig, cx, pane), "a finished empty folder says so");
    rig.view.update(cx, |view, cx| {
        view.browser.refresh_unwatched(&[local(r"D:\slow")]);
        cx.notify();
    });
    assert!(
        !has_line(&rig, cx, pane),
        "a reload keeps the old listing but shows no line"
    );
    rig.settle_until(cx, |view| !view.browser.loading());
    assert!(has_line(&rig, cx, pane), "the reloaded listing is finished");
}

#[gpui_kit::test]
fn dual_pane_empty_folder_renders_active_bar_and_empty_card(cx: &mut TestAppContext) {
    let fs = fake();
    fs.add_folder("home/empty");
    let state = two_panes(&fs);
    let (window, view) = open_options(cx, options_for(fs.clone(), state));
    let pane = view.read_with(cx, |view, _| view.browser.state().focused_pane());
    view.update(cx, |view, cx| {
        let _ = view.browser.command(&navo_core::Command::PaneNavigate {
            location: fs.location("home/empty"),
        });
        cx.notify();
    });
    super::settle(cx, &view);
    for mode in [Mode::Light, Mode::Dark] {
        cx.update(|cx| tokens::apply(mode, cx));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .within(("list", pane.get()))
                    .find("list-empty-card")
                    .visible()
            );
        })
        .expect("window");
    }
}

#[gpui_kit::test]
fn failed_listing_renders_error_card_and_tab_keeps_pane_focus(cx: &mut TestAppContext) {
    let rig = drive_window(cx, Setup::default());
    let panes = rig.panes(cx);
    assert_eq!(panes.len(), 2);
    let pane = rig.focused(cx);
    let other = panes.into_iter().find(|p| *p != pane).expect("other pane");
    rig.fs.fail_list("D/work", 1, FsErrorKind::AccessDenied);
    rig.view.update(cx, |view, cx| {
        let _ = view.browser.command(&Command::PaneOpenTab {
            location: Some(local(r"D:\work")),
        });
        cx.notify();
    });
    rig.settle_until(cx, |view| !view.browser.loading());
    rig.frame(cx, |window, _| {
        assert!(window.find(("pane-error-card", pane.get())).visible());
        assert!(window.find(("pane-error-retry", pane.get())).visible());
    });
    press(cx, rig.window, &rig.view, "tab");
    assert_eq!(rig.focused(cx), other);
}

fn settle_frames(cx: &mut TestAppContext, window: AnyWindowHandle) {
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

fn repaint_window(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.render_frame(cx);
    })
    .expect("repaint");
}

#[gpui_kit::test]
fn empty_folder_banner_draws_in_empty_pane_and_stops_when_populated_or_off(
    cx: &mut TestAppContext,
) {
    let fs = fake();
    fs.add_folder("home/empty");
    let state = two_panes(&fs);
    let (window, view) = open_options(cx, options_for(fs.clone(), state));
    VisualTestContext::from_window(window, cx).simulate_resize(size(px(1000.), px(600.)));
    cx.update(|cx| {
        cx.set_reduce_motion(false);
        cx.set_global(SystemPolicyOverride {
            system_palette: Some(SystemPaletteRead::Inactive),
            transparency_effects: Some(Some(true)),
            animations_enabled: Some(Some(true)),
        });
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.values = view
                .values
                .with(&Change::color_theme(ColorTheme::PelagicTide))
                .with(&Change::chrome_texture(StoredTexture::Rich));
            view.apply_theme(window, cx);
            let _ = view.browser.command(&Command::PaneNavigate {
                location: fs.location("home/empty"),
            });
            cx.notify();
        });
    })
    .expect("navigate to empty folder");
    super::settle(cx, &view);
    settle_frames(cx, window);

    // Empty folder draws EmptyFolderBanner.
    cx.update(reset_stats);
    repaint_window(cx, window);
    assert!(
        cx.read(stats).draws_for(ChromeSurface::EmptyFolderBanner) >= 1,
        "empty folder pane must draw EmptyFolderBanner"
    );

    // Navigate to populated folder -> 0 EmptyFolderBanner draws.
    view.update(cx, |view, cx| {
        let _ = view.browser.command(&Command::PaneNavigate {
            location: fs.location("home"),
        });
        cx.notify();
    });
    super::settle(cx, &view);
    settle_frames(cx, window);
    cx.update(reset_stats);
    repaint_window(cx, window);
    assert_eq!(
        cx.read(stats).draws_for(ChromeSurface::EmptyFolderBanner),
        0,
        "populated pane must draw 0 EmptyFolderBanner textures"
    );

    // Navigate back to empty folder and set ChromeTexture::Off -> 0 total draws.
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.values = view
                .values
                .with(&Change::chrome_texture(StoredTexture::Off));
            view.apply_theme(window, cx);
            let _ = view.browser.command(&Command::PaneNavigate {
                location: fs.location("home/empty"),
            });
            cx.notify();
        });
    })
    .expect("switch Off in empty folder");
    super::settle(cx, &view);
    settle_frames(cx, window);
    cx.update(reset_stats);
    repaint_window(cx, window);
    assert_eq!(cx.read(stats).total_draws(), 0);
    assert_eq!(cx.read(stats).live_tiles, 0);
}
