//! Tests for [`FirmwareDiffProvider`] on synthetic `.map` and `.elf` build pairs.

use std::path::{Path, PathBuf};

use navo_automotive::elf_sample::{
    EM_V800, Named, Part, Spec, bss, build, data, func, object, text,
};
use sidewise_host::compare::semantic::{SemanticDiffProvider, SemanticDiffRegistry};

use super::{FIRMWARE_DIFF_PROVIDER_ID, FirmwareDiffProvider, firmware_diff_provider};

const ALLOC: u64 = 2;
const ROM: u64 = 0x8000_0000;
const RAM: u64 = 0x7000_0000;

const BEFORE_MAP: &str = "\
TASKING VX
* Locate Result
| Section | Address | Size | Chip |
| .text.ctrl (1) | 0x80000000 | 0x200 | FLASH |
| .data.cfg (2) | 0x70000000 | 0x40 | RAM |
| .bss.old (3) | 0x70000040 | 0x20 | RAM |
* Memory Usage
| Memory | Code | Data | Reserved | Free | Total |
| FLASH | 512 | 0 | 64 | 3520 | 4096 |
| RAM | 0 | 96 | 32 | 896 | 1024 |
* Symbols (sorted on name)
| Name | Address | Size | Section |
| ctrl_step | 0x80000000 | 128 | .text.ctrl (1) |
| cfg_blob | 0x70000000 | 64 | .data.cfg (2) |
| old_flag | 0x70000040 | 32 | .bss.old (3) |
| steady_sym | 0x80000100 | 16 | .text.ctrl (1) |
";

const AFTER_MAP: &str = "\
TASKING VX
* Locate Result
| Section | Address | Size | Chip |
| .text.ctrl (14) | 0x80000000 | 0x280 | FLASH |
| .data.cfg (15) | 0x70000000 | 0x30 | RAM |
| .rodata.new (16) | 0x90000000 | 0x50 | LMU |
* Memory Usage
| Memory | Code | Data | Reserved | Free | Total |
| FLASH | 640 | 0 | 128 | 3328 | 4096 |
| RAM | 0 | 48 | 32 | 944 | 1024 |
| LMU | 0 | 80 | 0 | 432 | 512 |
* Symbols (sorted on name)
| Name | Address | Size | Section |
| ctrl_step | 0x80000000 | 256 | .text.ctrl (14) |
| cfg_blob | 0x70000000 | 48 | .data.cfg (15) |
| new_lut | 0x90000000 | 80 | .rodata.new (16) |
| steady_sym | 0x80000100 | 16 | .text.ctrl (14) |
";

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

fn build_elf(parts: Vec<Part>, symbols: Vec<Named>) -> Vec<u8> {
    build(&Spec {
        is_64: false,
        is_big: false,
        machine: EM_V800,
        entry: ROM,
        parts,
        symbols: Some(symbols),
        loads: Vec::new(),
        debug: Vec::new(),
    })
    .expect("synthetic ELF must build")
}

fn write_synthetic_elf_pair(dir: &Path) -> (PathBuf, PathBuf) {
    let before_path = dir.join("ecu_v1.elf");
    let after_path = dir.join("ecu_v2.elf");

    let before_elf = build_elf(
        vec![
            named_part(".text.core", text(ROM, 0x300)),
            named_part(".text.legacy", text(ROM + 0x300, 0x100)),
            named_part(".rodata.lut", rodata(ROM + 0x400, 0x200)),
            named_part(".bss.state", bss(RAM, 0x100)),
        ],
        vec![
            func("keep_same", ROM, 0x40, 0),
            func("grow_big", ROM + 0x40, 0x80, 0),
            func("old_handler", ROM + 0x300, 0x100, 1),
            object("calib_table", ROM + 0x400, 0x200, 2),
            object("state_buf", RAM, 0x100, 3),
        ],
    );
    let after_elf = build_elf(
        vec![
            named_part(".text.core", text(ROM, 0x480)),
            named_part(".text.added", text(ROM + 0x480, 0x080)),
            named_part(".rodata.lut", rodata(ROM + 0x500, 0x180)),
            named_part(".bss.state", bss(RAM, 0x140)),
        ],
        vec![
            func("keep_same", ROM, 0x40, 0),
            func("grow_big", ROM + 0x40, 0x180, 0),
            func("new_feature", ROM + 0x480, 0x80, 1),
            object("calib_table", ROM + 0x500, 0x180, 2),
            object("state_buf", RAM, 0x140, 3),
        ],
    );

    std::fs::write(&before_path, before_elf).unwrap();
    std::fs::write(&after_path, after_elf).unwrap();
    (before_path, after_path)
}

#[test]
fn supports_only_matching_map_and_elf_extension_pairs() {
    let provider = firmware_diff_provider();
    assert_eq!(provider.id(), FIRMWARE_DIFF_PROVIDER_ID);

    assert!(provider.supports(Path::new("before.map"), Path::new("after.map")));
    assert!(provider.supports(Path::new("BEFORE.MAP"), Path::new("after.map")));
    assert!(provider.supports(Path::new("v1.elf"), Path::new("v2.elf")));
    assert!(provider.supports(Path::new("v1.ELF"), Path::new("v2.Elf")));

    assert!(!provider.supports(Path::new("a.txt"), Path::new("b.map")));
    assert!(!provider.supports(Path::new("a.map"), Path::new("b.elf")));
    assert!(!provider.supports(Path::new("a.elf"), Path::new("b.txt")));
    assert!(!provider.supports(Path::new("a.txt"), Path::new("b.txt")));
    assert!(!provider.supports(Path::new("no_ext"), Path::new("no_ext")));
}

#[test]
fn diffs_synthetic_map_pair_with_exact_region_and_symbol_deltas() {
    let dir = tempfile::tempdir().unwrap();
    let before_path = dir.path().join("build_v1.map");
    let after_path = dir.path().join("build_v2.map");
    std::fs::write(&before_path, BEFORE_MAP).unwrap();
    std::fs::write(&after_path, AFTER_MAP).unwrap();

    let mut registry = SemanticDiffRegistry::new();
    registry.register(firmware_diff_provider());

    let report = registry
        .diff(&before_path, &after_path)
        .expect("map pair must match firmware provider")
        .expect("map diff must succeed");

    assert_eq!(report.provider_id, FIRMWARE_DIFF_PROVIDER_ID);
    assert_eq!(report.format, "map");
    assert_eq!(
        (
            report.total_before_bytes,
            report.total_after_bytes,
            report.total_delta_bytes
        ),
        (608, 768, 160)
    );

    let region = |name: &str| {
        report
            .regions
            .iter()
            .find(|r| r.name == name)
            .expect("expected region")
    };
    let flash = region("FLASH");
    assert_eq!(
        (flash.before_bytes, flash.after_bytes, flash.delta_bytes),
        (512, 640, 128)
    );
    assert_eq!(
        (flash.before_capacity, flash.after_capacity),
        (Some(4096), Some(4096))
    );
    assert_eq!(
        (flash.before_free, flash.after_free),
        (Some(3520), Some(3328))
    );
    let ram = region("RAM");
    assert_eq!(
        (ram.before_bytes, ram.after_bytes, ram.delta_bytes),
        (96, 48, -48)
    );
    let lmu = region("LMU");
    assert_eq!(
        (lmu.before_bytes, lmu.after_bytes, lmu.delta_bytes),
        (0, 80, 80)
    );

    let added: Vec<_> = report
        .added
        .iter()
        .map(|s| (s.name.as_str(), s.section.as_deref(), s.delta_bytes))
        .collect();
    assert_eq!(added, vec![("new_lut", Some(".rodata.new"), 80)]);

    let removed: Vec<_> = report
        .removed
        .iter()
        .map(|s| (s.name.as_str(), s.section.as_deref(), s.delta_bytes))
        .collect();
    assert_eq!(removed, vec![("old_flag", Some(".bss.old"), -32)]);

    let top_changed: Vec<_> = report
        .top_changed
        .iter()
        .map(|s| (s.name.as_str(), s.delta_bytes))
        .collect();
    assert_eq!(
        top_changed,
        vec![
            ("ctrl_step", 128),
            ("new_lut", 80),
            ("old_flag", -32),
            ("cfg_blob", -16),
        ]
    );
}

#[test]
fn diffs_synthetic_elf_pair_with_exact_region_and_symbol_deltas() {
    let dir = tempfile::tempdir().unwrap();
    let (before_path, after_path) = write_synthetic_elf_pair(dir.path());

    let report = firmware_diff_provider()
        .diff(&before_path, &after_path)
        .expect("elf diff must succeed");

    assert_eq!(report.provider_id, FIRMWARE_DIFF_PROVIDER_ID);
    assert_eq!(report.format, "elf");
    assert_eq!(
        (
            report.total_before_bytes,
            report.total_after_bytes,
            report.total_delta_bytes
        ),
        (0x700, 0x7C0, 0xC0)
    );

    let region = |name: &str| {
        report
            .regions
            .iter()
            .find(|r| r.name == name)
            .expect("expected cluster region")
    };
    let ram_cluster = region("0x70000000");
    assert_eq!(
        (
            ram_cluster.before_bytes,
            ram_cluster.after_bytes,
            ram_cluster.delta_bytes
        ),
        (0x100, 0x140, 0x40)
    );
    let rom_cluster = region("0x80000000");
    assert_eq!(
        (
            rom_cluster.before_bytes,
            rom_cluster.after_bytes,
            rom_cluster.delta_bytes
        ),
        (0x600, 0x680, 0x80)
    );

    let added: Vec<_> = report
        .added
        .iter()
        .map(|s| (s.name.as_str(), s.section.as_deref(), s.delta_bytes))
        .collect();
    assert_eq!(added, vec![("new_feature", Some(".text.added"), 0x80)]);

    let removed: Vec<_> = report
        .removed
        .iter()
        .map(|s| (s.name.as_str(), s.section.as_deref(), s.delta_bytes))
        .collect();
    assert_eq!(removed, vec![("old_handler", Some(".text.legacy"), -0x100)]);

    let top_changed: Vec<_> = report
        .top_changed
        .iter()
        .map(|s| (s.name.as_str(), s.delta_bytes))
        .collect();
    assert_eq!(
        top_changed,
        vec![
            ("grow_big", 0x100),
            ("old_handler", -0x100),
            ("new_feature", 0x80),
            ("calib_table", -0x80),
            ("state_buf", 0x40),
        ]
    );
}

#[test]
fn rejects_inputs_exceeding_file_size_limit_and_malformed_files() {
    let dir = tempfile::tempdir().unwrap();
    let big_left = dir.path().join("big_left.map");
    let big_right = dir.path().join("big_right.map");
    std::fs::write(&big_left, "TASKING VX\n".repeat(16)).unwrap();
    std::fs::write(&big_right, "TASKING VX\n").unwrap();

    let strict = FirmwareDiffProvider::with_limits(64, 64);
    let err = strict
        .diff(&big_left, &big_right)
        .expect_err("oversized map must be rejected");
    assert!(err.contains("limit"), "{err}");

    let bad_left = dir.path().join("bad_left.elf");
    let bad_right = dir.path().join("bad_right.elf");
    std::fs::write(&bad_left, b"not an elf binary").unwrap();
    std::fs::write(&bad_right, b"not an elf binary").unwrap();

    let err = FirmwareDiffProvider::new()
        .diff(&bad_left, &bad_right)
        .expect_err("malformed elf must return error");
    assert!(
        err.contains("ELF") || err.contains("elf") || err.contains("parse"),
        "{err}"
    );
}
