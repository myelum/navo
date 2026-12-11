use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, TestAppContext, VisualTestContext, px, size,
};
use navo_store::ChromeTexture as StoredTexture;

use super::{open_options_sized, options_for, switched_on, two_panes};
use crate::chrome_texture::{ChromeSurface, owner_draws, reset_stats, stats};
use crate::settings::{Change, Field};
use crate::tokens::{self, ColorTheme, SystemPalette, SystemPaletteRead, SystemPolicyOverride};
use crate::window_view::NavoWindow;

fn open_textured_two_panes(
    cx: &mut TestAppContext,
    show_single_tab: bool,
    strength: StoredTexture,
) -> (AnyWindowHandle, Entity<NavoWindow>) {
    let fs = super::fake();
    let state = two_panes(&fs);
    let mut options = options_for(fs, state);
    if show_single_tab {
        options = switched_on(options, Field::WindowTabsWithOne);
    }
    let opened = open_options_sized(cx, options, px(1000.));
    VisualTestContext::from_window(opened.0, cx).simulate_resize(size(px(1000.), px(600.)));
    cx.update(|cx| {
        cx.set_reduce_motion(false);
        cx.set_global(SystemPolicyOverride {
            system_palette: Some(SystemPaletteRead::Inactive),
            transparency_effects: Some(Some(true)),
            animations_enabled: Some(Some(true)),
        });
    });
    cx.update_window(opened.0, |_, window, cx| {
        opened.1.update(cx, |view, cx| {
            view.values = view
                .values
                .with(&Change::color_theme(ColorTheme::PelagicTide))
                .with(&Change::chrome_texture(strength));
            view.apply_theme(window, cx);
            cx.notify();
        });
    })
    .expect("apply textured theme");
    settle_frame(cx, opened.0);
    opened
}

fn settle_frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    for _ in 0..4 {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.simulate_next_frame(cx);
        })
        .expect("render and pump frame");
        cx.run_until_parked();
    }
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .expect("final settled render");
}

fn high_contrast_palette() -> SystemPalette {
    SystemPalette {
        window: tokens::from_colorref(0x0000_0000),
        window_text: tokens::from_colorref(0x00ff_ffff),
        highlight: tokens::from_colorref(0x00ff_ff00),
        highlight_text: tokens::from_colorref(0x0000_0000),
        button_face: tokens::from_colorref(0x0000_0000),
        button_text: tokens::from_colorref(0x00ff_ffff),
        gray_text: tokens::from_colorref(0x0000_ff00),
        hot_light: tokens::from_colorref(0x00ff_ff00),
    }
}

fn repaint_all(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.render_frame(cx);
    })
    .expect("fresh repaint");
}

fn active_and_inactive(
    cx: &mut TestAppContext,
    view: &Entity<NavoWindow>,
) -> (navo_core::PaneId, navo_core::PaneId) {
    view.read_with(cx, |view, _| {
        let panes = view.panes();
        assert_eq!(panes.len(), 2);
        let active = view.browser.state().focused_pane();
        let inactive = if panes[0] == active {
            panes[1]
        } else {
            panes[0]
        };
        (active, inactive)
    })
}

#[gpui_kit::test]
fn pane_header_focus_swap_moves_texture_layer_without_regenerating_tile(cx: &mut TestAppContext) {
    let (window, view) = open_textured_two_panes(cx, false, StoredTexture::Rich);
    let (first, second) = active_and_inactive(cx, &view);

    // Focused pane draws ActivePaneHeader; inactive pane stays at 0; tile is cached once.
    assert_eq!(cx.read(stats).live_tiles, 1);
    cx.update(reset_stats);
    repaint_all(cx, window);
    assert!(
        cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, first.get())) >= 1,
        "focused pane header must draw texture layer"
    );
    assert_eq!(
        cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, second.get())),
        0,
        "inactive pane header must stay at 0 texture draws"
    );
    assert_eq!(cx.read(stats).generations, 0);

    // Swap focus to the other pane: authorization moves, tile does NOT regenerate.
    cx.update(reset_stats);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.focus_pane(second);
            cx.notify();
        });
    })
    .expect("swap focus to second pane");
    settle_frame(cx, window);
    assert_eq!(
        cx.read(stats).generations,
        0,
        "focus swap must reuse cached tile without regenerating"
    );
    cx.update(reset_stats);
    repaint_all(cx, window);
    assert_eq!(
        cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, first.get())),
        0,
        "newly inactive pane header must stop drawing texture"
    );
    assert!(
        cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, second.get())) >= 1,
        "newly focused pane header must draw texture"
    );
    let after_swap = cx.read(stats);
    assert_eq!(after_swap.generations, 0);
    assert_eq!(after_swap.live_tiles, 1);

    // Swap back to first pane: still zero extra generations.
    cx.update(reset_stats);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.focus_pane(first);
            cx.notify();
        });
    })
    .expect("swap focus back to first pane");
    settle_frame(cx, window);
    assert_eq!(cx.read(stats).generations, 0);
    cx.update(reset_stats);
    repaint_all(cx, window);
    assert!(cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, first.get())) >= 1);
    assert_eq!(
        cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, second.get())),
        0
    );
    assert_eq!(cx.read(stats).generations, 0);
}

#[gpui_kit::test]
fn pane_header_draws_zero_texture_under_contrast_or_off_and_keeps_focus_state(
    cx: &mut TestAppContext,
) {
    let (window, view) = open_textured_two_panes(cx, true, StoredTexture::Rich);
    let (active, inactive) = active_and_inactive(cx, &view);

    // Sanity: with tabs visible and Rich active, only the focused pane draws.
    cx.update(reset_stats);
    repaint_all(cx, window);
    assert!(cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, active.get())) >= 1);
    assert_eq!(
        cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, inactive.get())),
        0
    );

    // Enable High Contrast: neither pane may draw ActivePaneHeader texture, focus stays clear.
    cx.update(|cx| {
        cx.set_global(SystemPolicyOverride {
            system_palette: Some(SystemPaletteRead::Active(high_contrast_palette())),
            transparency_effects: Some(Some(true)),
            animations_enabled: Some(Some(true)),
        });
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.apply_theme(window, cx);
            cx.notify();
        });
    })
    .expect("apply high contrast");
    settle_frame(cx, window);
    cx.update(reset_stats);
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.render_frame(cx);
        assert_eq!(window.find(("pane", active.get())).selected(), Some(true));
        assert_eq!(
            window.find(("pane", inactive.get())).selected(),
            Some(false)
        );
    })
    .expect("render under high contrast");
    assert_eq!(cx.read(stats).draws_for(ChromeSurface::ActivePaneHeader), 0);
    assert_eq!(cx.read(stats).live_tiles, 0);

    // Switch back to normal OS state with stored ChromeTexture::Off: still zero draws.
    cx.update(|cx| {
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
                .with(&Change::chrome_texture(StoredTexture::Off));
            view.apply_theme(window, cx);
            cx.notify();
        });
    })
    .expect("apply Off");
    settle_frame(cx, window);
    cx.update(reset_stats);
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.render_frame(cx);
        assert_eq!(window.find(("pane", active.get())).selected(), Some(true));
        assert_eq!(
            window.find(("pane", inactive.get())).selected(),
            Some(false)
        );
    })
    .expect("render under Off");
    assert_eq!(cx.read(stats).draws_for(ChromeSurface::ActivePaneHeader), 0);
    assert_eq!(cx.read(stats).live_tiles, 0);
}
