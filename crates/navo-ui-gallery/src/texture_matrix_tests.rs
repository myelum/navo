use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::AppContext as _;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, Bounds, Context, IntoElement, ParentElement, Point, Render, Styled,
    TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};
use navo_core::{Selection, ViewState};
use navo_fs::FsEntry;
use navo_ui::chrome_texture::{ChromeSurface, TILE_BYTES, owner_draws, reset_stats, stats};
use navo_ui::file_list::{FileList, FileListProps, SortKey};
use navo_ui::status_bar::{StatusBar, StatusBarProps};
use navo_ui::tokens::{ChromeTexture, ColorTheme, Mode};

use crate::gallery::{Gallery, Page};
use crate::options::{Options, parse_args};
use crate::pane_page::{ACTIVE_PANE_OWNER, INACTIVE_PANE_OWNER};
use crate::pane_sample;
use crate::texture_audit::{
    MAX_BANNER_MODULATION, MAX_HERO_MODULATION, MAX_STRIP_MODULATION, apply_theme_combo,
    evaluate_matrix, mode_slug, strength_slug, verify_conservative_bounds_for_combo,
};

fn settle(cx: &mut TestAppContext, window: AnyWindowHandle) {
    for _ in 0..3 {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.simulate_next_frame(cx);
        })
        .expect("render and pump frame");
        cx.run_until_parked();
    }
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .expect("final settled frame");
}

fn repaint(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.render_frame(cx);
    })
    .expect("repaint frame");
}

fn open_gallery(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
) -> (AnyWindowHandle, gpui_kit::Entity<Gallery>) {
    cx.update(|cx| {
        navo_ui::init(Mode::Light, cx).expect("bundled fonts load");
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(width), px(height)),
            })),
            ..Default::default()
        };
        navo_ui::open_window(options, cx, |window, cx| {
            cx.new(|cx| Gallery::new(Mode::Light, window, cx))
        })
        .expect("open gallery window")
    })
}

#[test]
fn matrix_60_combinations_meet_wcag_aa_and_modulation_caps() {
    let report = evaluate_matrix();
    assert_eq!(report.combos.len(), 60, "expected 10 x 2 x 3 = 60 combos");

    let mut seen = HashSet::new();
    let mut failures = Vec::new();
    for combo in &report.combos {
        let key = (
            combo.palette.toml(),
            mode_slug(combo.mode),
            strength_slug(combo.strength),
        );
        assert!(seen.insert(key), "duplicate matrix cell: {key:?}");
        assert!(
            combo.strip_modulation <= MAX_STRIP_MODULATION,
            "{key:?}: strip modulation {:.4} > {MAX_STRIP_MODULATION}",
            combo.strip_modulation
        );
        assert!(
            combo.banner_modulation <= MAX_BANNER_MODULATION,
            "{key:?}: banner modulation {:.4} > {MAX_BANNER_MODULATION}",
            combo.banner_modulation
        );
        assert!(
            combo.hero_modulation <= MAX_HERO_MODULATION,
            "{key:?}: hero modulation {:.4} > {MAX_HERO_MODULATION}",
            combo.hero_modulation
        );
        if combo.strength.is_off() {
            assert_eq!(combo.strip_modulation, 0.0);
            assert_eq!(combo.banner_modulation, 0.0);
            assert_eq!(combo.hero_modulation, 0.0);
            assert_eq!(combo.strip_tile_modulation, 0.0);
            assert_eq!(combo.banner_tile_modulation, 0.0);
            assert_eq!(combo.hero_tile_modulation, 0.0);
        } else {
            assert!(
                combo.strip_modulation > 0.0,
                "{key:?}: expected non-zero strip composite modulation"
            );
            assert!(
                combo.banner_modulation > 0.0,
                "{key:?}: expected non-zero banner composite modulation"
            );
            assert!(
                combo.hero_modulation > 0.0,
                "{key:?}: expected non-zero hero composite modulation"
            );
            assert!(combo.strip_tile_modulation <= combo.strip_modulation + 1e-6);
            assert!(combo.banner_tile_modulation <= combo.banner_modulation + 1e-6);
            assert!(combo.hero_tile_modulation <= combo.hero_modulation + 1e-6);
        }
        for check in &combo.checks {
            if !check.passed() {
                failures.push(format!(
                    "{}/{}/{} {}::{}: {:.3}:1 < {:.1}:1",
                    key.0, key.1, key.2, check.surface, check.item, check.ratio, check.min_required
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "WCAG 2.2 AA contrast failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(report.passed());
    let json = report.to_json();
    assert!(json.contains("\"total_combinations\": 60"));
    assert!(json.contains("\"passed\": true"));
    assert!(json.contains("\"tile_only_modulation\""));
}

#[test]
fn cli_options_parse_palette_texture_contrast_json_and_matrix_dir() {
    let parsed = parse_args(
        [
            "--palette",
            "pelagic-tide",
            "--texture",
            "rich",
            "--contrast-json",
            "out/minima.json",
        ]
        .into_iter()
        .map(str::to_string),
    );
    assert_eq!(
        parsed,
        Ok(Options {
            screenshot_dir: None,
            pages: None,
            palette: Some(ColorTheme::PelagicTide),
            texture: Some(ChromeTexture::Rich),
            contrast_json: Some(PathBuf::from("out/minima.json")),
            texture_matrix_dir: None,
        })
    );
    let matrix = parse_args(
        ["--texture-matrix", "out/tx9"]
            .into_iter()
            .map(str::to_string),
    );
    assert_eq!(
        matrix.map(|o| o.texture_matrix_dir),
        Ok(Some(PathBuf::from("out/tx9")))
    );
    assert!(
        parse_args(["--palette", "unknown"].into_iter().map(str::to_string)).is_err(),
        "unknown palette must error"
    );
    assert!(
        parse_args(["--texture", "loud"].into_iter().map(str::to_string)).is_err(),
        "unknown strength must error"
    );
    assert!(
        parse_args(
            ["--screenshot", "a", "--texture-matrix", "b"]
                .into_iter()
                .map(str::to_string)
        )
        .is_err(),
        "mutually exclusive screenshot flags must error"
    );
}

fn assert_chrome_textures_cell(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    (palette, mode, strength): (ColorTheme, Mode, ChromeTexture),
) {
    let snap = cx.read(stats);
    let label = format!(
        "{}/{}/{}",
        palette.toml(),
        mode_slug(mode),
        strength_slug(strength)
    );
    assert_eq!(
        cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, INACTIVE_PANE_OWNER)),
        0,
        "{label}: inactive pane header drew chrome texture"
    );
    assert_eq!(
        snap.settings_hero_draws, 0,
        "{label}: settings hero must not draw on pane showcase"
    );
    if strength.is_off() {
        assert_eq!(
            snap.total_draws(),
            0,
            "{label}: Off must draw 0 texture tiles"
        );
        assert_eq!(snap.ramp_draws, 0, "{label}: Off must draw 0 ramps");
        assert_eq!(snap.live_tiles, 0, "{label}: Off must evict cached tile");
        assert_eq!(snap.live_bytes, 0, "{label}: Off must hold 0 tile bytes");
    } else {
        assert_eq!(snap.live_tiles, 1, "{label}: bounded 1-tile cache");
        assert!(snap.peak_live_tiles <= 1, "{label}: peak tiles <= 1");
        assert_eq!(snap.live_bytes, TILE_BYTES, "{label}: 64 KiB tile payload");
        assert!(snap.title_bar_draws >= 1, "{label}: TitleBar must draw");
        assert!(
            cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, ACTIVE_PANE_OWNER)) >= 1,
            "{label}: active pane header must draw"
        );
        assert!(
            snap.empty_folder_banner_draws >= 1,
            "{label}: EmptyFolderBanner must draw"
        );
    }
    cx.update_window(window, |_, window, _| {
        assert!(
            window.find(("tx-header", INACTIVE_PANE_OWNER)).visible(),
            "{label}: inactive pane header must be rendered and flat"
        );
        if strength.is_off() {
            assert!(
                window.try_find("list-empty-banner").is_none(),
                "{label}: Off must render flat empty card without banner"
            );
        } else {
            assert!(
                window.find("list-empty-banner").visible(),
                "{label}: empty folder banner must be visible"
            );
            assert!(
                window.find("title-bar").visible(),
                "{label}: title bar must be visible"
            );
        }
    })
    .expect("check cell DOM");
}

#[gpui_kit::test]
fn chrome_textures_page_drives_all_60_combos_with_bounded_cache_and_inactive_guard(
    cx: &mut TestAppContext,
) {
    let (window, gallery) = open_gallery(cx, 1280., 720.);
    cx.update(|cx| gallery.update(cx, |g, cx| g.set_page(Page::ChromeTextures, cx)));

    for palette in ColorTheme::ALL {
        for mode in [Mode::Light, Mode::Dark] {
            for strength in ChromeTexture::ALL {
                cx.update(|cx| {
                    gallery.update(cx, |g, cx| g.set_theme_combo(palette, mode, strength, cx));
                });
                settle(cx, window);
                cx.update(reset_stats);
                repaint(cx, window);
                assert_chrome_textures_cell(cx, window, (palette, mode, strength));
            }
        }
    }
}

#[gpui_kit::test]
fn settings_hero_renders_at_390_and_1040_and_keeps_secondary_title_bar_flat(
    cx: &mut TestAppContext,
) {
    let (window, gallery) = open_gallery(cx, 1280., 900.);
    let cases = [
        (ColorTheme::PelagicTide, Mode::Dark, ChromeTexture::Rich),
        (ColorTheme::NordicSlate, Mode::Light, ChromeTexture::Rich),
        (
            ColorTheme::VerdantArchive,
            Mode::Dark,
            ChromeTexture::Subtle,
        ),
        (ColorTheme::GlacierBrass, Mode::Light, ChromeTexture::Off),
        (ColorTheme::OpenSea, Mode::Dark, ChromeTexture::Rich),
    ];
    for (palette, mode, strength) in cases {
        for (page, expected_width) in [
            (Page::SettingsWindow390, px(390.)),
            (Page::SettingsWindow1040, px(1040.)),
        ] {
            cx.update(|cx| {
                gallery.update(cx, |g, cx| {
                    g.set_page(page, cx);
                    g.set_theme_combo(palette, mode, strength, cx);
                });
            });
            settle(cx, window);
            cx.update(reset_stats);
            repaint(cx, window);
            let snap = cx.read(stats);
            let tag = format!(
                "{page:?} {}/{}/{}",
                palette.toml(),
                mode_slug(mode),
                strength_slug(strength)
            );
            assert_eq!(
                snap.title_bar_draws, 0,
                "{tag}: Settings title bar must stay flat"
            );
            assert_eq!(
                snap.active_pane_header_draws, 0,
                "{tag}: no pane header draw"
            );
            assert_eq!(
                snap.empty_folder_banner_draws, 0,
                "{tag}: no empty banner draw"
            );
            if strength.is_off() {
                assert_eq!(
                    snap.settings_hero_draws, 0,
                    "{tag}: Off must draw 0 hero tiles"
                );
                assert_eq!(snap.live_tiles, 0, "{tag}: Off must evict tile");
            } else {
                assert!(
                    snap.settings_hero_draws >= 1,
                    "{tag}: Appearance hero must draw"
                );
            }
            cx.update_window(window, |_, window, _| {
                let frame = window.find("settings-window").bounds();
                let hero = window.find("settings-appearance-hero").bounds();
                assert_eq!(frame.size.width, expected_width, "{tag}: frame width");
                assert!(
                    hero.size.width > px(0.) && hero.size.height > px(0.),
                    "{tag}: hero visible"
                );
                assert!(
                    hero.left() >= frame.left() && hero.right() <= frame.right(),
                    "{tag}: hero must clip inside settings window bounds"
                );
            })
            .expect("verify Settings hero bounds");
        }
    }
}

#[gpui_kit::test]
fn non_appearance_settings_pages_record_zero_texture_draws(cx: &mut TestAppContext) {
    let (window, gallery) = open_gallery(cx, 1280., 900.);
    cx.update(|cx| {
        gallery.update(cx, |g, cx| {
            g.set_theme_combo(ColorTheme::PelagicTide, Mode::Dark, ChromeTexture::Rich, cx);
        });
    });
    for page in [Page::SettingsFiles, Page::SettingsGit, Page::SearchSettings] {
        cx.update(|cx| gallery.update(cx, |g, cx| g.set_page(page, cx)));
        settle(cx, window);
        cx.update(reset_stats);
        repaint(cx, window);
        assert_eq!(
            cx.read(stats).total_draws(),
            0,
            "{page:?}: non-Appearance settings page must record 0 texture draws"
        );
    }
}

#[gpui_kit::test]
fn disallowed_gallery_surfaces_record_zero_texture_draws_under_rich(cx: &mut TestAppContext) {
    let (window, gallery) = open_gallery(cx, 1280., 720.);
    let disallowed_pages: [(&str, Page); 23] = [
        ("file-list-rows", Page::Pane),
        ("search-command-center", Page::CommandCenter),
        (
            "search-command-center-commands",
            Page::CommandCenterCommands,
        ),
        ("search-command-center-no-match", Page::CommandCenterNoMatch),
        ("f3-hex-viewer", Page::Hex),
        ("f3-text-viewer", Page::PagedText),
        ("f3-tree-viewer", Page::Tree),
        ("f3-table-viewer", Page::Table),
        ("f3-markdown-viewer", Page::Markdown),
        ("f3-markdown-preview", Page::MarkdownPreview),
        ("f3-code-viewer", Page::Code),
        ("f3-archive-viewer", Page::Archive),
        ("f3-font-viewer", Page::Font),
        ("f3-pdf-viewer", Page::PdfCalm),
        ("f3-image-viewer", Page::Image),
        ("f3-memory-viewer", Page::MemoryImage),
        ("f3-elf-viewer", Page::ElfSymbols),
        ("f3-trace-viewer", Page::TraceTable),
        ("f3-map-viewer", Page::MapTables),
        ("compare-folder", Page::Compare),
        ("compare-file-diff", Page::CompareDiff),
        ("compare-stream-diff", Page::CompareStream),
        ("terminal-grid", Page::Terminal),
    ];
    for (palette, mode) in [
        (ColorTheme::PelagicTide, Mode::Dark),
        (ColorTheme::GlacierBrass, Mode::Light),
    ] {
        cx.update(|cx| {
            gallery.update(cx, |g, cx| {
                g.set_theme_combo(palette, mode, ChromeTexture::Rich, cx);
            });
        });
        for (surface_id, page) in disallowed_pages {
            cx.update(|cx| gallery.update(cx, |g, cx| g.set_page(page, cx)));
            settle(cx, window);
            cx.update(reset_stats);
            repaint(cx, window);
            let snap = cx.read(stats);
            assert_eq!(
                snap.total_draws(),
                0,
                "disallowed surface '{surface_id}' ({page:?}) drew texture under {}/{}: {snap:?}",
                palette.toml(),
                mode_slug(mode)
            );
            assert_eq!(
                snap.ramp_draws,
                0,
                "disallowed surface '{surface_id}' ({page:?}) drew ramp under {}/{}: {snap:?}",
                palette.toml(),
                mode_slug(mode)
            );
        }
    }
}

struct DisallowedListProbe {
    mode: ProbeMode,
    rows: Arc<[FsEntry]>,
}

#[derive(Clone, Copy)]
enum ProbeMode {
    PopulatedRowsAndStatusBar,
    FilteredZeroHits,
    SearchEmptyResults,
}

impl Render for DisallowedListProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let empty: Arc<[FsEntry]> = Arc::from([]);
        let list = match self.mode {
            ProbeMode::PopulatedRowsAndStatusBar => FileList::new(
                "probe-rows",
                FileListProps {
                    folder: "commander".into(),
                    rows: self.rows.clone().into(),
                    view: ViewState {
                        cursor: 0,
                        scroll: 0,
                    },
                    marked: Arc::new(Selection::new(self.rows.len() as u64)),
                    is_active: true,
                    filter: None,
                    sort: SortKey::default(),
                    git: None,
                },
            )
            .listing((true, self.rows.len() as u64)),
            ProbeMode::FilteredZeroHits => FileList::new(
                "probe-filtered",
                FileListProps {
                    folder: "commander".into(),
                    rows: empty.into(),
                    view: ViewState {
                        cursor: 0,
                        scroll: 0,
                    },
                    marked: Arc::new(Selection::new(0)),
                    is_active: true,
                    filter: Some("no-such-file".into()),
                    sort: SortKey::default(),
                    git: None,
                },
            )
            .listing((true, 12)),
            ProbeMode::SearchEmptyResults => FileList::new(
                "probe-search",
                FileListProps {
                    folder: "Find results".into(),
                    rows: empty.into(),
                    view: ViewState {
                        cursor: 0,
                        scroll: 0,
                    },
                    marked: Arc::new(Selection::new(0)),
                    is_active: true,
                    filter: None,
                    sort: SortKey::default(),
                    git: None,
                },
            )
            .listing((true, 0))
            .find_results(Some(false)),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(list)
            .child(StatusBar::new("probe-status", StatusBarProps::default()))
    }
}

#[gpui_kit::test]
fn filtered_and_search_file_lists_and_status_bar_never_draw_texture(cx: &mut TestAppContext) {
    let (window, probe) = cx.update(|cx| {
        navo_ui::init(Mode::Dark, cx).expect("bundled fonts load");
        apply_theme_combo(
            ColorTheme::VerdantArchive,
            Mode::Dark,
            ChromeTexture::Rich,
            cx,
        );
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(900.), px(500.)),
            })),
            ..Default::default()
        };
        navo_ui::open_window(options, cx, |_, cx| {
            cx.new(|_| DisallowedListProbe {
                mode: ProbeMode::PopulatedRowsAndStatusBar,
                rows: pane_sample::rows(),
            })
        })
        .expect("open probe window")
    });

    for (surface_id, probe_id, mode) in [
        (
            "file-list-rows-and-status-bar",
            "probe-rows",
            ProbeMode::PopulatedRowsAndStatusBar,
        ),
        (
            "filtered-zero-hits-list",
            "probe-filtered",
            ProbeMode::FilteredZeroHits,
        ),
        (
            "search-results-list",
            "probe-search",
            ProbeMode::SearchEmptyResults,
        ),
    ] {
        cx.update(|cx| {
            probe.update(cx, |p, cx| {
                p.mode = mode;
                cx.notify();
            });
        });
        settle(cx, window);
        cx.update(reset_stats);
        repaint(cx, window);
        let snap = cx.read(stats);
        assert_eq!(
            snap.total_draws(),
            0,
            "surface '{surface_id}' must record 0 texture draws under Rich: {snap:?}"
        );
        assert_eq!(
            snap.ramp_draws, 0,
            "surface '{surface_id}' must record 0 ramp draws under Rich: {snap:?}"
        );
        cx.update_window(window, |_, window, _| {
            assert!(
                window.find(probe_id).visible(),
                "surface '{surface_id}' element '{probe_id}' must be rendered"
            );
            assert!(
                window.find("probe-status").visible(),
                "status bar element must be rendered"
            );
            assert!(
                window.try_find("list-empty-banner").is_none(),
                "surface '{surface_id}' must never render list-empty-banner"
            );
        })
        .expect("check probe DOM");
    }
}

#[gpui_kit::test]
fn chrome_textures_focus_swap_moves_active_header_without_tile_regeneration(
    cx: &mut TestAppContext,
) {
    let (window, page) = cx.update(|cx| {
        navo_ui::init(Mode::Dark, cx).expect("bundled fonts load");
        apply_theme_combo(ColorTheme::NordicSlate, Mode::Dark, ChromeTexture::Rich, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1200.), px(700.)),
            })),
            ..Default::default()
        };
        navo_ui::open_window(options, cx, |_, cx| {
            cx.new(crate::pane_page::ChromeTexturesPage::new)
        })
        .expect("open showcase window")
    });
    settle(cx, window);
    cx.update(reset_stats);
    repaint(cx, window);
    assert!(cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, ACTIVE_PANE_OWNER)) >= 1);
    assert_eq!(
        cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, INACTIVE_PANE_OWNER)),
        0
    );

    cx.update(|cx| page.update(cx, |p, cx| p.set_active_left(false, cx)));
    settle(cx, window);
    cx.update(reset_stats);
    repaint(cx, window);
    assert_eq!(cx.read(stats).generations, 0);
    assert_eq!(
        cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, ACTIVE_PANE_OWNER)),
        0
    );
    assert!(
        cx.read(|cx| owner_draws(cx, ChromeSurface::ActivePaneHeader, INACTIVE_PANE_OWNER)) >= 1
    );
}

#[test]
fn conservative_composite_box_encloses_fine_samples_across_all_scales_and_palettes() {
    for palette in ColorTheme::ALL {
        for mode in [Mode::Light, Mode::Dark] {
            for strength in [ChromeTexture::Subtle, ChromeTexture::Rich] {
                verify_conservative_bounds_for_combo(palette, mode, strength);
            }
        }
    }
}
