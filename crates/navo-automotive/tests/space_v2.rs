#![allow(clippy::unwrap_used, reason = "synthetic test fixtures must parse")]

mod elf_build;

use std::sync::atomic::AtomicBool;

use elf_build::{EM_V800, Named, Part, Spec, bss, build, data, func, object, parse, text};
use navo_automotive::mdf::{RegionTable, parse_mdf};
use navo_automotive::space::{
    Block, BuildInput, ChangeKind, FirmwareDiff, FreeSpan, GroupBy, Grouping, Kind, Origin,
    OwnerRef, Region, RegionBudget, RegionSource, Regions, diff_builds, diff_builds_with_limit,
    diff_regions, group, owners, region_budget, region_budgets, regions_for_elf, regions_for_map,
};
use navo_automotive::{Elf, MapModel, index_map};

const ALLOC: u64 = 2;
const ROM: u64 = 0x8000_0000;
const RAM: u64 = 0x7000_0000;
const EXTRA: u64 = 0x9000_0000;

const MDF_TWO_REGIONS: &str = "\
    space code 1 8\n\
    chip pflash 10 8 4096 rom\n\
    chip dspr 20 8 1024 ram\n\
    map 1 0x80000000 4096 10 0\n\
    map 1 0x70000000 1024 20 0\n";

fn mdf_two() -> RegionTable {
    parse_mdf(MDF_TWO_REGIONS).regions()
}

fn rodata(address: u64, len: usize) -> Part {
    Part {
        name: ".rodata",
        flags: ALLOC,
        ..data(address, len)
    }
}

fn named_part(name: &'static str, part: Part) -> Part {
    Part { name, ..part }
}

fn elf_with_symbols(parts: Vec<Part>, symbols: Vec<Named>) -> Elf {
    parse(&build(&Spec {
        is_64: false,
        is_big: false,
        machine: EM_V800,
        entry: 0,
        parts,
        symbols: Some(symbols),
        loads: Vec::new(),
        debug: Vec::new(),
    }))
}

fn map_of(body: &str) -> MapModel {
    let text = format!("TASKING VX\n{body}");
    index_map(text.as_bytes(), &AtomicBool::new(false), &mut |_| {}).unwrap()
}

fn assert_approx(actual: Option<f64>, expected: f64) {
    let value = actual.unwrap();
    assert!(
        (value - expected).abs() < 1e-6,
        "expected {expected}, got {value}"
    );
}

fn elf_diff_pair() -> (Elf, Elf, RegionTable) {
    let before = elf_with_symbols(
        vec![
            named_part(".text.core", text(ROM, 0x300)),
            named_part(".text.legacy", text(ROM + 0x300, 0x100)),
            named_part(".rodata.lut", rodata(ROM + 0x400, 0x200)),
            named_part(".bss.state", bss(RAM, 0x100)),
        ],
        vec![
            func("keep_same", ROM, 0x40, 0),
            func("grow_small", ROM + 0x40, 0x40, 0),
            func("grow_big", ROM + 0x80, 0x80, 0),
            func("shrink_me", ROM + 0x100, 0xC0, 0),
            func("zero_stay", ROM + 0x1C0, 0, 0),
            func("zero_to_big", ROM + 0x1C0, 0, 0),
            func("shrink_to_zero", ROM + 0x1D0, 0x30, 0),
            func("zero_removed", ROM + 0x200, 0, 0),
            func("old_handler", ROM + 0x300, 0x100, 1),
            object("calib_table", ROM + 0x400, 0x200, 2),
            object("state_buf", RAM, 0x100, 3),
        ],
    );
    let after = elf_with_symbols(
        vec![
            named_part(".text.core", text(ROM, 0x480)),
            named_part(".text.added", text(ROM + 0x480, 0x080)),
            named_part(".rodata.lut", rodata(ROM + 0x500, 0x180)),
            named_part(".bss.state", bss(RAM, 0x100)),
        ],
        vec![
            func("keep_same", ROM, 0x40, 0),
            func("grow_small", ROM + 0x40, 0x60, 0),
            func("grow_big", ROM + 0xA0, 0x180, 0),
            func("shrink_me", ROM + 0x220, 0x40, 0),
            func("zero_stay", ROM + 0x260, 0, 0),
            func("zero_to_big", ROM + 0x260, 0x20, 0),
            func("shrink_to_zero", ROM + 0x280, 0, 0),
            func("zero_added", ROM + 0x280, 0, 0),
            func("new_feature", ROM + 0x480, 0x80, 1),
            object("calib_table", ROM + 0x500, 0x180, 2),
            object("state_buf", RAM, 0x100, 3),
        ],
    );
    (before, after, mdf_two())
}

fn tasking_map_diff() -> FirmwareDiff {
    let before = map_of(
        "* Locate Result\n\
         | Section | Address | Size | Chip |\n\
         | .text.ctrl (1) | 0x80000000 | 0x200 | pflash |\n\
         | .data.cfg (2) | 0x70000000 | 0x40 | dspr |\n\
         | .bss.old (3) | 0x70000040 | 0x20 | dspr |\n\
         * Memory Usage\n\
         | Memory | Code | Data | Reserved | Free | Total |\n\
         | pflash | 512 | 0 | 64 | 3520 | 4096 |\n\
         | dspr | 0 | 96 | 32 | 896 | 1024 |\n\
         * Symbols (sorted on name)\n\
         | Name | Address | Size | Section |\n\
         | ctrl_step | 0x80000000 | 128 | .text.ctrl (1) |\n\
         | cfg_blob | 0x70000000 | 64 | .data.cfg (2) |\n\
         | old_flag | 0x70000040 | 32 | .bss.old (3) |\n\
         | marker_sym | 0x80000100 | 0 | .text.ctrl (1) |\n",
    );
    let after = map_of(
        "* Locate Result\n\
         | Section | Address | Size | Chip |\n\
         | .text.ctrl (14) | 0x80000000 | 0x280 | PFLASH |\n\
         | .data.cfg (15) | 0x70000000 | 0x30 | dspr |\n\
         | .rodata.new (16) | 0x90000000 | 0x50 | lmu |\n\
         * Memory Usage\n\
         | Memory | Code | Data | Reserved | Free | Total |\n\
         | PFLASH | 640 | 0 | 128 | 3328 | 4096 |\n\
         | dspr | 0 | 48 | 32 | 944 | 1024 |\n\
         | lmu | 0 | 80 | 0 | 432 | 512 |\n\
         * Symbols (sorted on name)\n\
         | Name | Address | Size | Section |\n\
         | ctrl_step | 0x80000000 | 256 | .text.ctrl (14) |\n\
         | cfg_blob | 0x70000000 | 48 | .data.cfg (15) |\n\
         | new_lut | 0x90000000 | 80 | .rodata.new (16) |\n\
         | marker_sym | 0x80000100 | 0 | .text.ctrl (14) |\n",
    );
    diff_builds(BuildInput::map(&before), BuildInput::map(&after))
}

#[test]
fn budget_normal_usage_reports_exact_percentages_headroom_and_free_span() {
    let body = "* Locate Result\n| Section | Address | Size | Chip |\n\
        | .text | 0x80000000 | 1024 | pflash |\n\
        | .rodata | 0x80000400 | 512 | pflash |\n\
        * Memory Usage\n| Memory | Code | Data | Reserved | Free | Total |\n\
        | pflash | 1536 | 0 | 512 | 2048 | 4096 |\n";
    let regions = regions_for_map(&map_of(body), Some(&mdf_two()), None);
    let budgets = region_budgets(&regions);
    assert_eq!(budgets.len(), 1);
    let flash = &budgets[0];
    assert_eq!(flash.name, "pflash");
    assert_eq!(
        (flash.used, flash.reserved, flash.total),
        (1536, 512, Some(4096))
    );
    assert_eq!((flash.free, flash.headroom), (Some(2048), Some(2048)));
    assert!(!flash.overflow);
    assert_eq!(flash.overflow_bytes, 0);
    assert_approx(flash.used_pct, 37.5);
    assert_approx(flash.reserved_pct, 12.5);
    assert_approx(flash.free_pct, 50.0);
    assert_eq!((flash.gap_count, flash.gap_bytes), (0, 0));
    assert_eq!(
        flash.largest_free_span,
        Some(FreeSpan {
            start: ROM + 1536,
            size: 2560,
        })
    );
}

#[test]
fn budget_exact_hundred_percent_fit_is_not_overflow() {
    let elf = elf_with_symbols(vec![text(ROM, 3072), rodata(ROM + 3072, 1024)], Vec::new());
    let regions = regions_for_elf(&elf, Some(&mdf_two()));
    let flash = regions.items.iter().find(|r| r.name == "pflash").unwrap();
    let budget = region_budget(flash);
    assert!(!budget.overflow);
    assert_eq!(
        (budget.overflow_bytes, budget.free, budget.headroom),
        (0, Some(0), Some(0))
    );
    assert_approx(budget.used_pct, 100.0);
    assert_approx(budget.reserved_pct, 0.0);
    assert_approx(budget.free_pct, 0.0);
    assert_eq!((budget.gap_count, budget.largest_free_span), (0, None));

    let body = "* Locate Result\n| Section | Address | Size | Chip |\n\
        | .bss | 0x70000000 | 768 | dspr |\n\
        * Memory Usage\n| Memory | Code | Data | Reserved | Free | Total |\n\
        | dspr | 0 | 768 | 256 | 0 | 1024 |\n";
    let map_regions = regions_for_map(&map_of(body), Some(&mdf_two()), None);
    let ram = region_budget(&map_regions.items[0]);
    assert!(!ram.overflow);
    assert_eq!(
        (ram.overflow_bytes, ram.free, ram.headroom),
        (0, Some(0), Some(0))
    );
    assert_approx(ram.used_pct, 75.0);
    assert_approx(ram.reserved_pct, 25.0);
    assert_approx(ram.free_pct, 0.0);
}

#[test]
fn budget_detects_overflow_from_used_and_from_reserved() {
    let elf = elf_with_symbols(vec![text(ROM, 4608)], Vec::new());
    let regions = regions_for_elf(&elf, Some(&mdf_two()));
    let flash = regions.items.iter().find(|r| r.name == "pflash").unwrap();
    let over = region_budget(flash);
    assert!(over.overflow);
    assert_eq!(
        (over.overflow_bytes, over.free, over.headroom),
        (512, Some(0), Some(-512))
    );
    assert_approx(over.used_pct, 112.5);
    assert_approx(over.free_pct, 0.0);
    assert_eq!(over.largest_free_span, None);

    let body = "* Locate Result\n| Section | Address | Size | Chip |\n\
        | .bss | 0x70000000 | 800 | dspr |\n\
        * Memory Usage\n| Memory | Code | Data | Reserved | Free | Total |\n\
        | dspr | 0 | 800 | 300 | 0 | 1024 |\n";
    let map_regions = regions_for_map(&map_of(body), Some(&mdf_two()), None);
    let ram = region_budget(&map_regions.items[0]);
    assert!(ram.overflow);
    assert_eq!(
        (ram.overflow_bytes, ram.free, ram.headroom),
        (76, Some(0), Some(-76))
    );
    assert_approx(ram.used_pct, 800.0 * 100.0 / 1024.0);
    assert_approx(ram.reserved_pct, 300.0 * 100.0 / 1024.0);
    assert_approx(ram.free_pct, 0.0);
}

#[test]
fn budget_accounts_for_alignment_gaps_fill_and_largest_free_span() {
    let elf = elf_with_symbols(
        vec![
            text(ROM + 0x040, 0x0C0),
            named_part("$fill", rodata(ROM + 0x100, 0x040)),
            rodata(ROM + 0x180, 0x180),
            named_part(".text.tail", text(ROM + 0x700, 0x800)),
        ],
        Vec::new(),
    );
    let regions = regions_for_elf(&elf, Some(&mdf_two()));
    let flash = regions.items.iter().find(|r| r.name == "pflash").unwrap();
    let budget = region_budget(flash);
    assert_eq!((budget.used, budget.fill), (0x0C0 + 0x180 + 0x800, 0x040));
    assert_eq!((budget.gap_count, budget.gap_bytes), (2, 0x080 + 0x400));
    assert_eq!(
        budget.gaps,
        vec![
            FreeSpan {
                start: ROM + 0x100,
                size: 0x080,
            },
            FreeSpan {
                start: ROM + 0x300,
                size: 0x400,
            },
        ]
    );
    assert_eq!(
        budget.largest_free_span,
        Some(FreeSpan {
            start: ROM + 0x300,
            size: 0x400,
        })
    );
    assert_eq!(budget.largest_free_span.unwrap().end(), ROM + 0x700);

    let ram = regions.items.iter().find(|r| r.name == "dspr").unwrap();
    let ram_budget = region_budget(ram);
    assert_eq!((ram_budget.gap_count, ram_budget.gap_bytes), (0, 0));
    assert_eq!(
        ram_budget.largest_free_span,
        Some(FreeSpan {
            start: RAM,
            size: 1024,
        })
    );

    let clusters = regions_for_elf(&elf, None);
    let cluster_budget = region_budget(&clusters.items[0]);
    assert_eq!(
        (
            cluster_budget.total,
            cluster_budget.free,
            cluster_budget.headroom
        ),
        (None, None, None)
    );
    assert!(!cluster_budget.overflow);
    assert_eq!(cluster_budget.gap_count, 2);
    assert_eq!(
        cluster_budget.largest_free_span,
        Some(FreeSpan {
            start: ROM + 0x300,
            size: 0x400,
        })
    );
}

#[test]
fn budget_merges_overlapping_unsorted_blocks() {
    let raw = Region {
        name: "OVERLAY".to_owned(),
        start: Some(0x1000),
        start_estimated: false,
        total: Some(0x1000),
        chip: None,
        reserved: None,
        used: 0x500,
        by_kind: [0x500, 0, 0, 0, 0, 0],
        blocks: vec![
            Block {
                start: 0x1400,
                size: 0x200,
                kind: Kind::Code,
                owner: OwnerRef::ElfSection(2),
            },
            Block {
                start: 0x1000,
                size: 0x200,
                kind: Kind::Code,
                owner: OwnerRef::ElfSection(0),
            },
            Block {
                start: 0x1100,
                size: 0x200,
                kind: Kind::Code,
                owner: OwnerRef::ElfSection(1),
            },
        ],
        source: RegionSource::Mdf,
    };
    let merged = region_budget(&raw);
    assert_eq!(merged.gap_count, 1);
    assert_eq!(
        merged.gaps,
        vec![FreeSpan {
            start: 0x1300,
            size: 0x100,
        }]
    );
}

#[test]
fn budget_ranks_top_consumers() {
    let elf = elf_with_symbols(
        vec![
            named_part(".text.alpha", text(ROM, 0x100)),
            named_part(".text.gamma", text(ROM + 0x100, 0x400)),
            named_part(".rodata.beta", rodata(ROM + 0x500, 0x200)),
        ],
        vec![
            func("alpha_fn", ROM, 0x100, 0),
            func("gamma_fn", ROM + 0x100, 0x400, 1),
            object("beta_lut", ROM + 0x500, 0x200, 2),
        ],
    );
    let regions = regions_for_elf(&elf, Some(&mdf_two()));
    let flash = regions.items.iter().find(|r| r.name == "pflash").unwrap();
    let elf_owners = owners(&elf, None, None);
    let groups = group(
        &elf_owners,
        Origin::Elf {
            elf: &elf,
            map: None,
        },
        flash,
        &GroupBy {
            grouping: Grouping::Section,
            modules: &[],
        },
    );
    let budget = RegionBudget::for_region(flash).with_top_consumers(&groups, 2);
    assert_eq!(budget.top_consumers.len(), 2);
    assert_eq!(
        (
            budget.top_consumers[0].name.as_str(),
            budget.top_consumers[0].bytes
        ),
        (".text.gamma", 0x400)
    );
    assert_approx(budget.top_consumers[0].share_of_region, 25.0);
    assert_approx(
        budget.top_consumers[0].share_of_used,
        (0x400 as f64) * 100.0 / (0x700 as f64),
    );
    assert_eq!(
        (
            budget.top_consumers[1].name.as_str(),
            budget.top_consumers[1].bytes
        ),
        (".rodata.beta", 0x200)
    );
    assert!(
        RegionBudget::for_region(flash)
            .with_top_consumers(&groups, 0)
            .top_consumers
            .is_empty()
    );
}

#[test]
fn firmware_diff_elf_computes_exact_region_and_section_deltas() {
    let (before, after, mdf) = elf_diff_pair();
    let diff = diff_builds(
        BuildInput::elf_with_mdf(&before, Some(&mdf)),
        BuildInput::elf_with_mdf(&after, Some(&mdf)),
    );

    assert_eq!(diff.regions.len(), 2);
    let flash = &diff.regions[0];
    assert_eq!(
        (flash.name.as_str(), flash.status),
        ("pflash", ChangeKind::Grown)
    );
    assert_eq!(
        (flash.before_used, flash.after_used, flash.delta_used),
        (0x600, 0x680, 0x80)
    );
    assert_eq!(flash.delta_free, Some(-0x80));
    assert_eq!(flash.by_kind_delta[Kind::Code.index()], 0x100);
    assert_eq!(flash.by_kind_delta[Kind::Rodata.index()], -0x80);
    assert_eq!(flash.by_kind_delta[Kind::Bss.index()], 0);

    let ram = &diff.regions[1];
    assert_eq!(
        (ram.name.as_str(), ram.status, ram.delta_used),
        ("dspr", ChangeKind::Unchanged, 0)
    );

    assert_eq!(
        (
            diff.total_before_used,
            diff.total_after_used,
            diff.total_delta_used
        ),
        (0x700, 0x780, 0x80)
    );
    assert_eq!(diff.by_kind_delta[Kind::Code.index()], 0x100);
    assert_eq!(diff.by_kind_delta[Kind::Rodata.index()], -0x80);

    let sec = |name: &str| diff.sections.iter().find(|s| s.name == name).unwrap();
    assert_eq!(
        (sec(".text.core").status, sec(".text.core").delta),
        (ChangeKind::Grown, 0x180)
    );
    assert_eq!(sec(".text.core").region.as_deref(), Some("pflash"));
    assert_eq!(
        (sec(".text.legacy").status, sec(".text.legacy").delta),
        (ChangeKind::Removed, -0x100)
    );
    assert_eq!(
        (sec(".text.added").status, sec(".text.added").delta),
        (ChangeKind::Added, 0x80)
    );
    assert_eq!(
        (sec(".rodata.lut").status, sec(".rodata.lut").delta),
        (ChangeKind::Shrunk, -0x80)
    );
    assert_eq!(
        (sec(".bss.state").status, sec(".bss.state").delta),
        (ChangeKind::Unchanged, 0)
    );

    let top_sec_reg: Vec<_> = diff
        .top_section_regressions(2)
        .into_iter()
        .map(|s| (s.name.as_str(), s.delta))
        .collect();
    assert_eq!(
        top_sec_reg,
        vec![(".text.core", 0x180), (".text.added", 0x80)]
    );
}

#[test]
fn firmware_diff_elf_tracks_added_removed_and_zero_size_symbols() {
    let (before, after, mdf) = elf_diff_pair();
    let diff = diff_builds(
        BuildInput::elf_with_mdf(&before, Some(&mdf)),
        BuildInput::elf_with_mdf(&after, Some(&mdf)),
    );

    let added: Vec<_> = diff
        .added_symbols
        .iter()
        .map(|s| (s.name.as_str(), s.after_size, s.delta))
        .collect();
    assert_eq!(
        added,
        vec![("new_feature", 0x80, 0x80), ("zero_added", 0, 0)]
    );

    let removed: Vec<_> = diff
        .removed_symbols
        .iter()
        .map(|s| (s.name.as_str(), s.before_size, s.delta))
        .collect();
    assert_eq!(
        removed,
        vec![("old_handler", 0x100, -0x100), ("zero_removed", 0, 0)]
    );

    let sym = |name: &str| diff.symbols.iter().find(|s| s.name == name).unwrap();
    assert_eq!(
        (sym("zero_stay").status, sym("zero_stay").delta),
        (ChangeKind::Unchanged, 0)
    );
    assert_eq!(
        (sym("zero_to_big").status, sym("zero_to_big").delta),
        (ChangeKind::Grown, 0x20)
    );
    assert_eq!(
        (sym("shrink_to_zero").status, sym("shrink_to_zero").delta),
        (ChangeKind::Shrunk, -0x30)
    );

    let unchanged: Vec<_> = diff.unchanged_symbols().map(|s| s.name.as_str()).collect();
    assert_eq!(unchanged, vec!["keep_same", "state_buf", "zero_stay"]);
}

#[test]
fn firmware_diff_elf_sorts_top_changed_regressions_and_savings() {
    let (before, after, mdf) = elf_diff_pair();
    let diff = diff_builds(
        BuildInput::elf_with_mdf(&before, Some(&mdf)),
        BuildInput::elf_with_mdf(&after, Some(&mdf)),
    );

    let top_changed: Vec<_> = diff
        .top_changed_symbols
        .iter()
        .map(|s| (s.name.as_str(), s.delta))
        .collect();
    assert_eq!(
        top_changed,
        vec![
            ("grow_big", 0x100),
            ("old_handler", -0x100),
            ("new_feature", 0x80),
            ("calib_table", -0x80),
            ("shrink_me", -0x80),
            ("shrink_to_zero", -0x30),
            ("grow_small", 0x20),
            ("zero_to_big", 0x20),
        ]
    );

    let regressions: Vec<_> = diff
        .top_regressions(3)
        .into_iter()
        .map(|s| (s.name.as_str(), s.delta))
        .collect();
    assert_eq!(
        regressions,
        vec![
            ("grow_big", 0x100),
            ("new_feature", 0x80),
            ("grow_small", 0x20)
        ]
    );

    let savings: Vec<_> = diff
        .top_savings(2)
        .into_iter()
        .map(|s| (s.name.as_str(), s.delta))
        .collect();
    assert_eq!(
        savings,
        vec![("old_handler", -0x100), ("calib_table", -0x80)]
    );

    let capped = diff_builds_with_limit(
        BuildInput::elf_with_mdf(&before, Some(&mdf)),
        BuildInput::elf_with_mdf(&after, Some(&mdf)),
        3,
    );
    assert_eq!(
        (capped.top_changed_symbols.len(), capped.symbols.len()),
        (3, diff.symbols.len())
    );
}

#[test]
fn firmware_diff_tasking_maps_matches_regions_and_unnumbered_sections() {
    let diff = tasking_map_diff();

    assert_eq!(diff.regions.len(), 3);
    assert_eq!(
        (diff.regions[0].name.as_str(), diff.regions[0].status),
        ("PFLASH", ChangeKind::Grown)
    );
    assert_eq!(
        (
            diff.regions[0].delta_used,
            diff.regions[0].delta_reserved,
            diff.regions[0].delta_free
        ),
        (128, 64, Some(-192))
    );
    assert_eq!(diff.regions[0].by_kind_delta[Kind::Code.index()], 128);

    assert_eq!(
        (diff.regions[1].name.as_str(), diff.regions[1].status),
        ("dspr", ChangeKind::Shrunk)
    );
    assert_eq!(diff.regions[1].delta_used, -48);
    assert_eq!(diff.regions[1].by_kind_delta[Kind::Data.index()], -16);
    assert_eq!(diff.regions[1].by_kind_delta[Kind::Bss.index()], -32);

    assert_eq!(
        (diff.regions[2].name.as_str(), diff.regions[2].status),
        ("lmu", ChangeKind::Added)
    );
    assert_eq!(
        (
            diff.regions[2].before_used,
            diff.regions[2].after_used,
            diff.regions[2].delta_used
        ),
        (0, 80, 80)
    );
    assert_eq!(diff.regions[2].by_kind_delta[Kind::Rodata.index()], 80);

    let sec = |name: &str| diff.sections.iter().find(|s| s.name == name).unwrap();
    assert_eq!(
        (sec(".text.ctrl").status, sec(".text.ctrl").delta),
        (ChangeKind::Grown, 128)
    );
    assert_eq!(
        (sec(".data.cfg").status, sec(".data.cfg").delta),
        (ChangeKind::Shrunk, -16)
    );
    assert_eq!(
        (sec(".bss.old").status, sec(".bss.old").delta),
        (ChangeKind::Removed, -32)
    );
    assert_eq!(
        (sec(".rodata.new").status, sec(".rodata.new").delta),
        (ChangeKind::Added, 80)
    );
}

#[test]
fn firmware_diff_tasking_maps_tracks_symbols_and_zero_size_markers() {
    let diff = tasking_map_diff();

    assert_eq!(diff.added_symbols.len(), 1);
    assert_eq!(diff.added_symbols[0].name, "new_lut");
    assert_eq!(
        diff.added_symbols[0].section.as_deref(),
        Some(".rodata.new")
    );
    assert_eq!(diff.removed_symbols.len(), 1);
    assert_eq!(diff.removed_symbols[0].name, "old_flag");
    assert_eq!(
        diff.unchanged_symbols()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        vec!["marker_sym"]
    );
    let regressions: Vec<_> = diff
        .top_regressions(5)
        .into_iter()
        .map(|s| (s.name.as_str(), s.delta))
        .collect();
    assert_eq!(regressions, vec![("ctrl_step", 128), ("new_lut", 80)]);
}

fn region_fixture(
    name: &str,
    start: u64,
    total: u64,
    reserved: u64,
    by_kind: [u64; Kind::COUNT],
) -> Region {
    let used = by_kind[..Kind::Fill.index()].iter().sum();
    Region {
        name: name.to_owned(),
        start: Some(start),
        start_estimated: false,
        total: Some(total),
        chip: None,
        reserved: Some(reserved),
        used,
        by_kind,
        blocks: Vec::new(),
        source: RegionSource::Mdf,
    }
}

#[test]
fn diff_regions_handles_added_and_removed_regions_directly() {
    let before = Regions {
        items: vec![
            region_fixture("FLASH", ROM, 4096, 0, [1000, 0, 0, 0, 0, 0]),
            region_fixture("OLD_RAM", RAM, 512, 0, [0, 0, 0, 256, 0, 0]),
        ],
        outside: 0,
    };
    let after = Regions {
        items: vec![
            region_fixture("flash", ROM, 8192, 100, [1100, 100, 0, 0, 0, 0]),
            region_fixture("EXTRA_RAM", EXTRA, 1024, 0, [0, 0, 64, 0, 0, 0]),
        ],
        outside: 0,
    };

    let deltas = diff_regions(&before, &after);
    assert_eq!(deltas.len(), 3);
    assert_eq!(
        (
            deltas[0].name.as_str(),
            deltas[0].status,
            deltas[0].delta_used
        ),
        ("flash", ChangeKind::Grown, 200)
    );
    assert_eq!(deltas[0].delta_total, Some(4096));
    assert_eq!(deltas[0].by_kind_delta[Kind::Code.index()], 100);
    assert_eq!(deltas[0].by_kind_delta[Kind::Rodata.index()], 100);
    assert_eq!(
        (
            deltas[1].name.as_str(),
            deltas[1].status,
            deltas[1].delta_used
        ),
        ("OLD_RAM", ChangeKind::Removed, -256)
    );
    assert_eq!(deltas[1].by_kind_delta[Kind::Bss.index()], -256);
    assert_eq!(
        (
            deltas[2].name.as_str(),
            deltas[2].status,
            deltas[2].delta_used
        ),
        ("EXTRA_RAM", ChangeKind::Added, 64)
    );
    assert_eq!(deltas[2].by_kind_delta[Kind::Data.index()], 64);
}
