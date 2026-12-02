//! Headless GPUI tests for treemap drill-down, breadcrumb navigation, and MemoryStrip sync.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, Entity, FocusHandle, KeyBinding, TestAppContext};
use navo_automotive::elf_sample::{EM_V800, Part as ElfPart, Spec, build, func, text};
use navo_automotive::space::{GroupBy, Grouping, Origin, Owners, lit_blocks};
use navo_automotive::{Elf, ElfReader, Watch, parse_mdf};
use navo_ui::prelude::*;
use navo_ui::test_support::open_window;
use navo_ui::viewer_sdk::actions::Back;
use navo_ui::viewer_sdk::parts::LayoutParts;

use super::keys::{bind_keys, host_context, space_keys};
use super::layout::{RichLook, rich_layout};
use super::model::{GroupingOptions, build_model};
use super::rich::{Pick, RichHost, RichSpace};
use super::sibling::Siblings;
use super::strip::{Item as StripItem, Label, StripData};

const FLASH_MDF: &str = "\
space linear 1 8
chip pflash 1 8 0x10000 rom
map 1 0x08000000 0x10000 1 0
";

fn sample_elf() -> Elf {
    let bytes = build(&Spec {
        is_64: false,
        is_big: false,
        machine: EM_V800,
        entry: 0x0800_0000,
        parts: vec![
            ElfPart {
                name: ".text.can_init",
                ..text(0x0800_0000, 0x1000)
            },
            ElfPart {
                name: ".text.can_send",
                ..text(0x0800_1000, 0x0800)
            },
            ElfPart {
                name: ".text.lin_run",
                ..text(0x0800_2000, 0x0800)
            },
        ],
        symbols: Some(vec![
            func("Can_Init", 0x0800_0000, 0x1000, 0),
            func("Can_Send", 0x0800_1000, 0x0800, 1),
            func("Lin_Run", 0x0800_2000, 0x0800, 2),
        ]),
        loads: Vec::new(),
        debug: Vec::new(),
    })
    .expect("sample ELF builds");
    let cancel = AtomicBool::new(false);
    let mut progress = |_| {};
    let mut watch = Watch {
        cancel: &cancel,
        progress: &mut progress,
    };
    ElfReader::new(std::io::Cursor::new(bytes))
        .parse(&mut watch)
        .expect("sample ELF parses")
}

struct DrillHost {
    elf: Arc<Elf>,
    rich: RichSpace,
    table: FocusHandle,
    back_hits: usize,
}

impl DrillHost {
    fn lit_for(&self, id: u32) -> Vec<Option<Rc<[bool]>>> {
        let Some(model) = &self.rich.model else {
            return Vec::new();
        };
        let Some(group) = model.groups.get(id as usize) else {
            return Vec::new();
        };
        let origin = Origin::Elf {
            elf: &self.elf,
            map: None,
        };
        let by = GroupBy {
            grouping: model.grouping,
            modules: &model.modules,
        };
        model
            .regions
            .iter()
            .map(|region| {
                Some(lit_blocks(&model.owners, origin, region, (&by, &group.name)).into())
            })
            .collect()
    }
}

impl RichHost for DrillHost {
    fn rich(&mut self) -> &mut RichSpace {
        &mut self.rich
    }

    fn space_layout(&self) -> Option<LayoutParts> {
        Some(LayoutParts {
            strip: true,
            bars: true,
            who: true,
            row_bars: false,
        })
    }

    fn table_focus(&self) -> FocusHandle {
        self.table.clone()
    }

    fn picked(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let lit = match pick {
            Pick::Group(id) => self.lit_for(id),
            Pick::Block { .. } => Vec::new(),
        };
        self.rich.set_pick(Some(pick), &lit, cx);
        cx.notify();
    }

    fn regroup(&mut self, _: Grouping, _: &mut Context<Self>) {}
}

impl Render for DrillHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = navo_ui::tokens::current(cx).clone();
        let look = RichLook {
            parts: self.space_layout().expect("layout"),
            width: window.viewport_size().width,
            file_bytes: None,
            table: div()
                .id("drill-table")
                .track_focus(&self.table)
                .flex_1()
                .into_any_element(),
        };
        let root = div()
            .id("drill-root")
            .key_context(host_context("DrillTest"))
            .on_action(cx.listener(|view, _: &Back, _, cx| {
                view.back_hits += 1;
                cx.notify();
            }))
            .flex()
            .flex_col()
            .size_full()
            .child(rich_layout(&t, &self.rich, look, cx));
        space_keys(root, cx)
    }
}

fn describe_owner(elf: &Arc<Elf>, owners: &Arc<Owners>, item: StripItem) -> Label {
    match item {
        StripItem::Block(at) => Label {
            name: format!("block_{at}").into(),
            object: None,
        },
        StripItem::Owner(at) => {
            let name = owners
                .items
                .get(at)
                .map_or("", |owner| owners.name(owner, elf, None));
            Label {
                name: name.to_owned().into(),
                object: None,
            }
        }
    }
}

fn rig(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<DrillHost>) {
    cx.update(|cx| {
        bind_keys(cx);
        cx.bind_keys([KeyBinding::new("escape", Back, Some("DrillTest"))]);
    });
    let elf = Arc::new(sample_elf());
    let siblings = Siblings {
        mdf: Some(parse_mdf(FLASH_MDF)),
        ..Siblings::default()
    };
    let model = build_model(
        &elf,
        None,
        &siblings,
        GroupingOptions {
            grouping: Some(Grouping::Module),
            modules: Arc::default(),
        },
    );
    let (window, host) = open_window(cx, |_, cx| DrillHost {
        elf: elf.clone(),
        rich: RichSpace::default(),
        table: cx.focus_handle(),
        back_hits: 0,
    });
    host.update(cx, |host, cx| {
        let elf = host.elf.clone();
        let owners = model.owners.clone();
        host.rich.install(
            model,
            move |region| {
                let (elf, owners) = (elf.clone(), owners.clone());
                StripData {
                    region: region.clone(),
                    owners: Some(owners.clone()),
                    describe: Rc::new(move |item| describe_owner(&elf, &owners, item)),
                }
            },
            cx,
        );
    });
    draw(cx, window);
    draw(cx, window);
    (window, host)
}

fn draw(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .expect("window");
    cx.run_until_parked();
}

fn focus_treemap(cx: &mut TestAppContext, window: AnyWindowHandle, host: &Entity<DrillHost>) {
    let focus = host.read_with(cx, |host, _| {
        host.rich.treemap_focus.clone().expect("treemap focus")
    });
    host.update(cx, |host, _| {
        host.rich.part = super::keys::Part::Treemap;
        host.rich.tile = Some(0);
    });
    cx.update_window(window, |_, window, cx| window.focus(&focus, cx))
        .expect("window");
    draw(cx, window);
}

fn press_key(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
    cx.simulate_keystrokes(window, key);
    draw(cx, window);
}

fn strip_lit(cx: &mut TestAppContext, host: &Entity<DrillHost>) -> Option<Vec<bool>> {
    let strip = host.read_with(cx, |host, _| host.rich.strips[0].clone());
    strip.read_with(cx, |strip, _| strip.lit().map(|lit| lit.to_vec()))
}

fn tile_label(cx: &mut TestAppContext, window: AnyWindowHandle, at: usize) -> String {
    cx.update_window(window, |_, window, _| {
        window
            .find(("treemap-tile", at))
            .label()
            .unwrap_or("")
            .to_owned()
    })
    .expect("window")
}

fn has_element(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) -> bool {
    cx.update_window(window, |_, window, _| window.try_find(id).is_some())
        .expect("window")
}

#[gpui_kit::test]
fn treemap_drill_down_shows_children_breadcrumb_and_zooms_out_with_backspace_esc_and_click(
    cx: &mut TestAppContext,
) {
    let (window, host) = rig(cx);
    assert!(!has_element(cx, window, "treemap-breadcrumb"));
    assert!(
        tile_label(cx, window, 0).starts_with("can, "),
        "root tile 0 should be can: {}",
        tile_label(cx, window, 0)
    );

    // Enter drills into can's children
    focus_treemap(cx, window, &host);
    press_key(cx, window, "enter");
    assert!(
        has_element(cx, window, "treemap-breadcrumb"),
        "breadcrumb must appear when drilled in"
    );
    let crumb_label = cx
        .update_window(window, |_, window, _| {
            window
                .find("treemap-breadcrumb")
                .label()
                .unwrap_or("")
                .to_owned()
        })
        .expect("window");
    assert!(
        crumb_label.contains("All") && crumb_label.contains("can"),
        "breadcrumb should name root and drilled group: {crumb_label}"
    );
    let expected_children: Vec<String> = host.read_with(cx, |host, _| {
        host.rich.model.as_ref().expect("model").groups[0]
            .children
            .iter()
            .map(|child| child.name.clone())
            .collect()
    });
    assert_eq!(
        expected_children.len(),
        2,
        "can group should have 2 children"
    );
    assert!(
        tile_label(cx, window, 0).starts_with(&format!("{}, ", expected_children[0])),
        "drilled child 0 should be {}: {}",
        expected_children[0],
        tile_label(cx, window, 0)
    );
    assert!(
        tile_label(cx, window, 1).starts_with(&format!("{}, ", expected_children[1])),
        "drilled child 1 should be {}: {}",
        expected_children[1],
        tile_label(cx, window, 1)
    );

    // Backspace zooms out
    press_key(cx, window, "backspace");
    assert!(!has_element(cx, window, "treemap-breadcrumb"));
    assert!(tile_label(cx, window, 0).starts_with("can, "));

    // Drill in again and zoom out with Esc (consuming Esc so host Back does NOT fire)
    focus_treemap(cx, window, &host);
    press_key(cx, window, "enter");
    assert!(has_element(cx, window, "treemap-breadcrumb"));
    press_key(cx, window, "escape");
    assert!(!has_element(cx, window, "treemap-breadcrumb"));
    assert_eq!(
        host.read_with(cx, |host, _| host.back_hits),
        0,
        "Esc while drilled in must be consumed and not propagate to host"
    );

    // Esc at root falls through normally to host Back
    press_key(cx, window, "escape");
    assert_eq!(
        host.read_with(cx, |host, _| host.back_hits),
        1,
        "Esc at root must propagate normally"
    );

    // Drill in again and click breadcrumb root to zoom out
    focus_treemap(cx, window, &host);
    press_key(cx, window, "enter");
    assert!(has_element(cx, window, "treemap-breadcrumb"));
    cx.update_window(window, |_, window, cx| {
        window.click("treemap-breadcrumb-root", cx);
    })
    .expect("window");
    draw(cx, window);
    assert!(!has_element(cx, window, "treemap-breadcrumb"));
    assert!(tile_label(cx, window, 0).starts_with("can, "));
}

#[gpui_kit::test]
fn treemap_drill_down_syncs_memory_strip_lit_blocks_and_clears_on_zoom_out(
    cx: &mut TestAppContext,
) {
    let (window, host) = rig(cx);
    assert_eq!(strip_lit(cx, &host), None, "strip starts unlit at root");

    // Drill into Can (blocks 0 and 1 belong to Can; block 2 belongs to Lin)
    focus_treemap(cx, window, &host);
    press_key(cx, window, "enter");
    assert_eq!(
        strip_lit(cx, &host),
        Some(vec![true, true, false]),
        "drilling into Can must light Can's blocks on MemoryStrip"
    );

    // Clicking child 0 (Can_Init) narrows MemoryStrip highlight to block 0
    cx.update_window(window, |_, window, cx| {
        window.click(("treemap-tile", 0usize), cx);
    })
    .expect("window");
    draw(cx, window);
    assert_eq!(
        strip_lit(cx, &host),
        Some(vec![true, false, false]),
        "selecting child Can_Init must highlight only block 0"
    );

    // Clicking child 1 shifts MemoryStrip highlight to block 1
    cx.update_window(window, |_, window, cx| {
        window.click(("treemap-tile", 1usize), cx);
    })
    .expect("window");
    draw(cx, window);
    assert_eq!(
        strip_lit(cx, &host),
        Some(vec![false, true, false]),
        "selecting child 1 must highlight only block 1"
    );

    // Hovering child 0 previews block 0 on MemoryStrip and leaving restores selected child 1
    host.update(cx, |host, cx| {
        host.rich.hover_drill_child(Some(0), cx);
    });
    draw(cx, window);
    assert_eq!(
        strip_lit(cx, &host),
        Some(vec![true, false, false]),
        "hovering child 0 must preview block 0 on MemoryStrip"
    );
    host.update(cx, |host, cx| {
        host.rich.hover_drill_child(None, cx);
    });
    draw(cx, window);
    assert_eq!(
        strip_lit(cx, &host),
        Some(vec![false, true, false]),
        "leaving hover must restore selected child 1 highlight"
    );

    // Zooming out clears MemoryStrip lit state back to pre-drill None
    press_key(cx, window, "escape");
    assert_eq!(
        strip_lit(cx, &host),
        None,
        "zooming out must clear MemoryStrip lit blocks back to root state"
    );
}

#[gpui_kit::test]
fn reload_while_drilled_in_clears_drill_cleanly_and_keeps_strip_highlight_consistent(
    cx: &mut TestAppContext,
) {
    let (window, host) = rig(cx);
    focus_treemap(cx, window, &host);
    press_key(cx, window, "enter");
    assert!(has_element(cx, window, "treemap-breadcrumb"));
    assert_eq!(strip_lit(cx, &host), Some(vec![true, true, false]));

    // Simulate file reload while drilled in (same pattern as ElfView::model_ready).
    let siblings = Siblings {
        mdf: Some(parse_mdf(FLASH_MDF)),
        ..Siblings::default()
    };
    host.update(cx, |host, cx| {
        let model = build_model(
            &host.elf,
            None,
            &siblings,
            GroupingOptions {
                grouping: Some(Grouping::Module),
                modules: Arc::default(),
            },
        );
        let elf = host.elf.clone();
        let owners = model.owners.clone();
        let relight = host.rich.install(
            model,
            move |region| {
                let (elf, owners) = (elf.clone(), owners.clone());
                StripData {
                    region: region.clone(),
                    owners: Some(owners.clone()),
                    describe: Rc::new(move |item| describe_owner(&elf, &owners, item)),
                }
            },
            cx,
        );
        if let Some(id) = relight {
            let lit = host.lit_for(id);
            host.rich.set_pick(Some(Pick::Group(id)), &lit, cx);
        }
    });
    draw(cx, window);

    assert!(
        !host.read_with(cx, |host, _| host.rich.is_drilled()),
        "reload while drilled in must exit drill so no stale pre_drill/group_lit masks remain"
    );
    assert!(!has_element(cx, window, "treemap-breadcrumb"));
    assert!(tile_label(cx, window, 0).starts_with("can, "));
    assert_eq!(
        strip_lit(cx, &host),
        Some(vec![true, true, false]),
        "previously drilled group must stay cleanly highlighted on reload"
    );

    // Re-drilling after reload captures fresh masks and zooms out back to the reloaded pick.
    focus_treemap(cx, window, &host);
    press_key(cx, window, "enter");
    assert!(has_element(cx, window, "treemap-breadcrumb"));
    host.update(cx, |host, cx| host.rich.hover_drill_child(Some(0), cx));
    draw(cx, window);
    assert_eq!(strip_lit(cx, &host), Some(vec![true, false, false]));
    host.update(cx, |host, cx| host.rich.hover_drill_child(None, cx));
    draw(cx, window);
    assert_eq!(
        strip_lit(cx, &host),
        Some(vec![true, true, false]),
        "leaving hover after re-drill must restore full group mask"
    );
    press_key(cx, window, "escape");
    assert_eq!(
        strip_lit(cx, &host),
        Some(vec![true, true, false]),
        "zooming out after re-drill must restore the pre-drill group selection"
    );
}
