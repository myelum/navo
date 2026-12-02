use navo_automotive::space::{Item, Part, Rect, Target, Tile, layout};

use super::palette::palette;
use super::{caption, inner_name, pick_of, shade_of};
use navo_ui::tokens::{Mode, Theme};

fn tile(target: Target, text: bool) -> Tile {
    Tile {
        target,
        value: 2048,
        rect: Rect::new(0., 0., 100., 50.),
        text,
        inner: Vec::new(),
    }
}

#[test]
fn text_follows_the_layout_flag() {
    let name = "Com";
    assert!(caption(&tile(Target::Item(1), false), name, 4096).is_none());
    let (head, detail) = caption(&tile(Target::Item(1), true), name, 4096).expect("text");
    assert_eq!(head, "Com");
    assert!(detail.contains("2.0 KB"));
    assert!(detail.contains("50.0"));
}

#[test]
fn an_inner_tile_named_like_its_parent_draws_no_second_label() {
    let parent = "(not attributed)";
    assert_eq!(inner_name(parent.to_owned(), parent), None);
    assert_eq!(inner_name("Com".to_owned(), parent), Some("Com".to_owned()));
}

#[test]
fn the_more_tile_picks_nothing() {
    assert_eq!(pick_of(&tile(Target::More { count: 3 }, true)), None);
    assert_eq!(pick_of(&tile(Target::Item(7), true)), Some(7));
}

#[test]
fn inner_tiles_take_shades_of_their_group_and_leaves_take_its_base() {
    let theme = Theme::new(Mode::Light);
    let colours = palette(4, Mode::Light);
    let group = colours[2];
    let part = tile(Target::Item(3), true);
    assert_eq!(
        shade_of(&theme, &part, (Some(&group), Some(1))),
        group.part(1)
    );
    assert_eq!(shade_of(&theme, &part, (Some(&group), None)), group.base());
    assert_ne!(
        shade_of(&theme, &part, (Some(&colours[0]), Some(1))).bg,
        shade_of(&theme, &part, (Some(&group), Some(1))).bg
    );
}

#[test]
fn the_more_tile_keeps_the_neutral_style_in_any_group() {
    let theme = Theme::new(Mode::Dark);
    let group = palette(2, Mode::Dark)[1];
    let more = tile(Target::More { count: 4 }, true);
    let shade = shade_of(&theme, &more, (Some(&group), Some(0)));
    assert_eq!(shade.bg, theme.mem.free);
}

#[test]
fn inner_captions_appear_only_on_tiles_above_the_text_threshold() {
    let parts = (0..12)
        .map(|id| Part {
            id,
            value: 4096 >> (id / 2),
        })
        .collect();
    let item = Item {
        id: 0,
        value: 40_000,
        parts,
    };
    let tiles = layout(&[item], Rect::new(0., 0., 800., 500.));
    let inner = &tiles[0].inner;
    let total: u64 = inner.iter().map(|tile| tile.value).sum();
    let captions: Vec<bool> = inner
        .iter()
        .map(|tile| caption(tile, "Part", total).is_some())
        .collect();
    assert!(captions[0]);
    assert!(captions.iter().any(|shown| !shown));
    assert!(
        inner
            .iter()
            .zip(&captions)
            .all(|(tile, shown)| tile.text == *shown)
    );
}

#[test]
fn a_picked_tile_keeps_its_group_background() {
    use super::{Treemap, TreemapGroup};
    use navo_ui::prelude::*;

    for mode in [Mode::Light, Mode::Dark] {
        let theme = Theme::new(mode);
        let tile = tile(Target::Item(7), true);
        let groups = vec![TreemapGroup {
            id: 7,
            name: "Group".into(),
            by_kind: [0; navo_automotive::space::Kind::COUNT],
            parts: Vec::new(),
        }];
        let map =
            Treemap::new("map", groups.clone().into(), vec![tile.clone()].into()).selected(Some(7));
        let colours = palette(1, mode);
        let mut cell = map.tile(&theme, &tile, (Some(&groups[0]), Some(&colours[0])));
        let background = cell
            .style()
            .background
            .as_ref()
            .and_then(|fill| fill.color());
        assert_eq!(background, Some(colours[0].base().bg.into()));
        assert_ne!(background, Some(theme.colors.accent.into()));
    }
}

#[test]
fn the_selection_outline_sits_outside_the_tile() {
    use super::{SELECTED_WIDTH, place, selection_outline};
    use navo_ui::prelude::*;

    for mode in [Mode::Light, Mode::Dark] {
        let theme = Theme::new(mode);
        let rect = Rect::new(20., 30., 100., 50.);
        let mut cell = place(rect);
        let cell = cell.style().clone();
        let mut outline = selection_outline(&theme, rect);
        let outline = outline.style();
        assert_eq!(
            outline.inset.left,
            Some(px(rect.x as f32 - SELECTED_WIDTH).into())
        );
        assert_eq!(
            outline.inset.top,
            Some(px(rect.y as f32 - SELECTED_WIDTH).into())
        );
        assert_eq!(
            outline.size.width,
            Some(px(rect.w as f32 - super::GAP + 2. * SELECTED_WIDTH).into())
        );
        assert_eq!(
            outline.size.height,
            Some(px(rect.h as f32 - super::GAP + 2. * SELECTED_WIDTH).into())
        );
        assert_ne!(outline.inset.left, cell.inset.left);
        assert_ne!(outline.inset.top, cell.inset.top);
        assert_eq!(outline.border_widths.left, Some(px(SELECTED_WIDTH).into()));
        assert!(outline.background.is_none());
    }
}

#[gpui_kit::test]
fn a_focused_module_outline_never_paints_over_its_children(cx: &mut gpui_kit::TestAppContext) {
    use super::{Treemap, TreemapGroup};
    use navo_ui::prelude::*;

    struct Empty;
    impl Render for Empty {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }
    let (window, _) = navo_ui::test_support::open_window(cx, |_, _| Empty);
    for mode in [Mode::Light, Mode::Dark] {
        cx.update_window(window, |_, window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let group = TreemapGroup {
                id: 7,
                name: "Module".into(),
                by_kind: [0; navo_automotive::space::Kind::COUNT],
                parts: Vec::new(),
            };
            let mut module = tile(Target::Item(7), true);
            module.inner.push(tile(Target::Item(0), true));
            let map = Treemap::new("map", vec![group].into(), vec![module].into())
                .selected(Some(7))
                .focus(Some(focus), Some(7));
            let mut ring = map
                .cursor_ring(&Theme::new(mode), window)
                .expect("focused module");
            assert!(ring.style().background.is_none());
            assert!(
                ring.style().box_shadow.as_ref().is_none_or(Vec::is_empty),
                "a shadow on a transparent overlay fills its interior"
            );
            assert_eq!(
                ring.style().border_widths.left,
                Some(px(super::SELECTED_WIDTH).into())
            );
        })
        .expect("window");
    }
}

#[gpui_kit::test]
fn standalone_treemap_breadcrumb_zooms_out_on_click_and_escape(cx: &mut gpui_kit::TestAppContext) {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::FocusHandle;
    use gpui_kit::test::TestWindowExt;
    use navo_ui::prelude::*;

    use super::{Treemap, TreemapGroup};

    struct Host {
        focus: FocusHandle,
        zoom_outs: Rc<Cell<usize>>,
    }
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let group = TreemapGroup {
                id: 0,
                name: "Can_Init".into(),
                by_kind: [0; navo_automotive::space::Kind::COUNT],
                parts: Vec::new(),
            };
            let tile = tile(Target::Item(0), true);
            let hits = Rc::clone(&self.zoom_outs);
            div().w(px(400.)).h(px(200.)).child(
                Treemap::new("map", vec![group].into(), vec![tile].into())
                    .focus(Some(self.focus.clone()), Some(0))
                    .breadcrumb(Some("Can".into()))
                    .on_zoom_out(move |_, _| {
                        hits.set(hits.get() + 1);
                    }),
            )
        }
    }

    let zoom_outs = Rc::new(Cell::new(0usize));
    let (window, host) = navo_ui::test_support::open_window(cx, |_, cx| Host {
        focus: cx.focus_handle(),
        zoom_outs: Rc::clone(&zoom_outs),
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("treemap-breadcrumb").is_some());
        window.click("treemap-breadcrumb-root", cx);
    })
    .expect("window");
    assert_eq!(zoom_outs.get(), 1);
    let focus = host.read_with(cx, |host, _| host.focus.clone());
    cx.update_window(window, |_, window, cx| {
        window.focus(&focus, cx);
        window.render_frame(cx);
    })
    .expect("window");
    cx.simulate_keystrokes(window, "escape");
    assert_eq!(zoom_outs.get(), 2);
}
