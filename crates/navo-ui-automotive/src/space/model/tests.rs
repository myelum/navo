use std::sync::atomic::AtomicBool;

use navo_automotive::elf_sample::{Spec, build, demo, firmware};
use navo_automotive::space::{Grouping, Kind};
use navo_automotive::{Elf, ElfReader, Watch, index_map, parse_mdf};

use super::{GroupingOptions, build_model};
use crate::space::sibling::{SiblingNames, SiblingProblem, Siblings};

pub(crate) const DEMO_MDF: &str = "\
space linear 1 8
chip pflash 1 8 0x10000 rom
chip dsram 2 8 0x8000 ram
map 1 0x8000 0x10000 1 0
map 1 0x20000000 0x8000 2 0
";

fn parse(bytes: Vec<u8>) -> Elf {
    let cancel = AtomicBool::new(false);
    let mut progress = |_| {};
    let mut watch = Watch {
        cancel: &cancel,
        progress: &mut progress,
    };
    ElfReader::new(std::io::Cursor::new(bytes))
        .parse(&mut watch)
        .expect("the sample parses")
}

fn with_mdf() -> Siblings {
    Siblings {
        mdf: Some(parse_mdf(DEMO_MDF)),
        names: SiblingNames {
            mdf: Some("app.mdf".into()),
            map: None,
            elf: None,
            ..SiblingNames::default()
        },
        ..Siblings::default()
    }
}

#[test]
fn a_sole_companion_is_named_as_such_in_the_provenance() {
    let elf = parse(demo().expect("demo"));
    let mut siblings = with_mdf();
    siblings.names.only_mdf = true;
    let model = build_model(&elf, None, &siblings, GroupingOptions::default());
    assert!(model.provenance.contains("app.mdf, the only .mdf here"));
}

#[test]
fn map_regions_with_mdf_starts_name_both_files() {
    let elf = parse(demo().expect("demo"));
    let text = "TASKING VX\n* Memory Usage\n\
        | Memory | Code | Data | Reserved | Free | Total |\n\
        | pflash | 256 | 0 | 0 | 65280 | 65536 |\n\
        | dsram | 0 | 64 | 0 | 32704 | 32768 |\n";
    let map = index_map(text.as_bytes(), &AtomicBool::new(false), &mut |_| {}).expect("map");
    let mut siblings = with_mdf();
    siblings.map = Some(std::sync::Arc::new(map));
    siblings.names.map = Some("app.map".into());
    let model = build_model(&elf, None, &siblings, GroupingOptions::default());
    assert!(
        model
            .provenance
            .starts_with("regions from app.map, starts from app.mdf · "),
        "{}",
        model.provenance
    );
    assert_eq!(model.region_source.as_deref(), Some("app.map"));
}

#[test]
fn without_a_sibling_regions_are_clusters_with_used_only() {
    let elf = parse(demo().expect("demo"));
    let model = build_model(&elf, None, &Siblings::default(), GroupingOptions::default());
    assert_eq!(model.regions.len(), 2);
    assert!(model.regions.iter().all(|region| region.total.is_none()));
    assert_eq!(
        model.provenance,
        "regions from address clusters · owners from symbols · kinds from section flags"
    );
    assert_eq!(model.region_source, None);
}

#[test]
fn an_mdf_sibling_names_the_regions_and_the_provenance() {
    let elf = parse(demo().expect("demo"));
    let model = build_model(&elf, None, &with_mdf(), GroupingOptions::default());
    let names: Vec<&str> = model.regions.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["pflash", "dsram"]);
    assert_eq!(model.flash, Some(0));
    assert_eq!(model.regions[0].total, Some(0x10000));
    assert!(model.provenance.starts_with("regions from app.mdf · "));
    assert_eq!(model.outside, 0);
}

#[test]
fn the_treemap_adds_up_to_the_used_bytes_of_the_flash() {
    let elf = parse(demo().expect("demo"));
    let model = build_model(&elf, None, &with_mdf(), GroupingOptions::default());
    let flash = &model.regions[model.flash.expect("a flash region")];
    let (groups, items) = model.treemap();
    let total: u64 = items.iter().map(|item| item.value).sum();
    assert_eq!(total, flash.used);
    assert!(!groups.is_empty());
    assert!(flash.by_kind[Kind::Code.index()] > 0);
}

#[test]
fn every_part_reaches_the_layout_with_its_own_kinds() {
    let elf = parse(demo().expect("demo"));
    let model = build_model(&elf, None, &with_mdf(), GroupingOptions::default());
    let (groups, items) = model.treemap();
    for (item, group) in items.iter().zip(groups.iter()) {
        let parts: u64 = item.parts.iter().map(|part| part.value).sum();
        assert_eq!(parts, item.value);
        for part in &group.parts {
            assert!(part.by_kind.iter().sum::<u64>() > 0);
        }
    }
}

#[test]
fn an_unusable_grouping_falls_back_to_the_default() {
    let elf = parse(demo().expect("demo"));
    let model = build_model(
        &elf,
        None,
        &with_mdf(),
        GroupingOptions {
            grouping: Some(Grouping::ObjectFile),
            ..GroupingOptions::default()
        },
    );
    assert!(!model.usable[Grouping::ObjectFile as usize]);
    assert_eq!(model.grouping, Grouping::Module);
    let model = build_model(
        &elf,
        None,
        &with_mdf(),
        GroupingOptions {
            grouping: Some(Grouping::Section),
            ..GroupingOptions::default()
        },
    );
    assert_eq!(model.grouping, Grouping::Section);
}

#[test]
fn a_stripped_file_says_it_has_no_symbol_table() {
    let spec = Spec {
        symbols: None,
        ..firmware(false, false)
    };
    let elf = parse(build(&spec).expect("builds"));
    let model = build_model(&elf, None, &Siblings::default(), GroupingOptions::default());
    assert!(
        model.provenance.contains("no symbol table"),
        "{}",
        model.provenance
    );
}

#[test]
fn sibling_problems_join_the_provenance_line() {
    let elf = parse(demo().expect("demo"));
    let siblings = Siblings {
        problems: vec![SiblingProblem::NotRecognised {
            name: "app.map".into(),
        }],
        ..Siblings::default()
    };
    let model = build_model(&elf, None, &siblings, GroupingOptions::default());
    assert!(
        model
            .provenance
            .ends_with("app.map skipped: format not recognised"),
        "{}",
        model.provenance
    );
}
