//! Normalizes ELF and linker-map builds into regions, sections, and symbols for diffing.

use std::collections::BTreeMap;

use object::elf::{STT_FILE, STT_SECTION};

use crate::elf::{Elf, Place, Symbol, SymbolKind};
use crate::map::MapModel;
use crate::mdf::RegionTable;

use super::BuildInput;
use crate::space::elf_kinds::ElfKinds;
use crate::space::kind::takes_no_address_space;
use crate::space::{Kind, OwnerRef, Regions, regions_for_elf, regions_for_map, unnumbered};

pub(super) struct RawSection {
    pub(super) size: u64,
    pub(super) kind: Kind,
    pub(super) region: Option<String>,
}

pub(super) struct RawSymbol {
    pub(super) size: u64,
    pub(super) section: Option<String>,
}

pub(super) struct Snapshot {
    pub(super) regions: Regions,
    pub(super) sections: BTreeMap<String, RawSection>,
    pub(super) symbols: BTreeMap<String, RawSymbol>,
}

impl Snapshot {
    pub(super) fn from_input(input: BuildInput<'_>) -> Self {
        match input {
            BuildInput::Elf { elf, mdf } => Self::from_elf(elf, mdf),
            BuildInput::Map { map, mdf, elf } => Self::from_map(map, mdf, elf),
        }
    }

    fn from_elf(elf: &Elf, mdf: Option<&RegionTable>) -> Self {
        let regions = regions_for_elf(elf, mdf);
        let owners = section_regions(&regions, elf.sections.len(), true);
        let mut sections = BTreeMap::new();
        for (idx, sec) in elf.sections.iter().enumerate() {
            if sec.is_loaded() && !takes_no_address_space(sec) && !sec.name.is_empty() {
                let region = owners.get(idx).and_then(Clone::clone);
                add_section(
                    &mut sections,
                    &sec.name,
                    (sec.size, Kind::of_section(sec), region),
                );
            }
        }
        let mut symbols = BTreeMap::new();
        for sym in &elf.symbols {
            let name = elf.name(sym);
            if sym.place != Place::Undefined && !is_metadata_symbol(sym) && !name.is_empty() {
                let sec = elf.section_of(sym).map(|s| s.name.clone());
                add_symbol(&mut symbols, name, sym.size, sec);
            }
        }
        Self {
            regions,
            sections,
            symbols,
        }
    }

    fn from_map(map: &MapModel, mdf: Option<&RegionTable>, elf: Option<&Elf>) -> Self {
        let regions = regions_for_map(map, mdf, elf);
        let kinds = ElfKinds::new(elf);
        let owners = section_regions(&regions, map.sections.len(), false);
        let mut sections = BTreeMap::new();
        for (idx, sec) in map.sections.iter().enumerate() {
            let name = unnumbered(&sec.name);
            if !name.is_empty() {
                let region = owners
                    .get(idx)
                    .and_then(Clone::clone)
                    .or_else(|| sec.region.clone());
                add_section(&mut sections, name, (sec.size, kinds.of(sec), region));
            }
        }
        let mut symbols = BTreeMap::new();
        for sym in &map.symbols {
            if !sym.name.is_empty() {
                let sec = sym.section.as_deref().map(|s| unnumbered(s).to_owned());
                add_symbol(&mut symbols, &sym.name, sym.size.unwrap_or(0), sec);
            }
        }
        Self {
            regions,
            sections,
            symbols,
        }
    }
}

fn section_regions(regions: &Regions, count: usize, is_elf: bool) -> Vec<Option<String>> {
    let mut owners = vec![None; count];
    for region in &regions.items {
        for block in &region.blocks {
            let idx = match (is_elf, block.owner) {
                (true, OwnerRef::ElfSection(i)) | (false, OwnerRef::MapSection(i)) => Some(i),
                _ => None,
            };
            if let Some(slot) = idx.and_then(|i| owners.get_mut(i))
                && slot.is_none()
            {
                *slot = Some(region.name.clone());
            }
        }
    }
    owners
}

fn add_section(
    sections: &mut BTreeMap<String, RawSection>,
    name: &str,
    (size, kind, region): (u64, Kind, Option<String>),
) {
    sections
        .entry(name.to_owned())
        .and_modify(|item| item.size = item.size.saturating_add(size))
        .or_insert(RawSection { size, kind, region });
}

fn add_symbol(
    symbols: &mut BTreeMap<String, RawSymbol>,
    name: &str,
    size: u64,
    section: Option<String>,
) {
    symbols
        .entry(name.to_owned())
        .and_modify(|item| {
            item.size = item.size.saturating_add(size);
            if item.section.is_none() {
                item.section.clone_from(&section);
            }
        })
        .or_insert(RawSymbol { size, section });
}

fn is_metadata_symbol(symbol: &Symbol) -> bool {
    matches!(
        symbol.kind,
        SymbolKind::Other(kind) if matches!(object::elf::SymbolType(kind), STT_FILE | STT_SECTION)
    )
}
