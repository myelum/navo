//! Viewer kind for ELF executable and object files.

use navo_automotive::sniff_elf;
use navo_ui::commands::CommandSpec;
use navo_ui::prelude::*;
use navo_ui::window_view::{Attach, Load, Loaded, Slot, Sniff, ViewerBody, ViewerKind};

use super::toggles;
use crate::elf::{ElfBody, ElfFile};

const ELF_IMAGE: u8 = 70;

/// Viewer kind that sniffs ELF magic headers and opens the rich ELF symbol/memory viewer.
pub struct ElfKind;

impl ViewerKind for ElfKind {
    fn id(&self) -> &'static str {
        "elf"
    }

    fn name(&self) -> &'static str {
        "ELF"
    }

    fn slot(&self) -> Slot {
        Slot::Rich
    }

    fn score(&self, sniff: &Sniff<'_>) -> u8 {
        if sniff_elf(sniff.head) { ELF_IMAGE } else { 0 }
    }

    fn load(&self, load: Load<'_>) -> Result<Loaded, String> {
        if !sniff_elf(load.sniff.head) {
            return Err("Not an ELF file.".to_owned());
        }
        Ok(Box::new(ElfFile {
            len: load.sniff.len,
        }))
    }

    fn attach(
        &self,
        attach: Attach,
        _: &mut Window,
        cx: &mut App,
    ) -> Result<Box<dyn ViewerBody>, String> {
        let file = attach
            .loaded
            .downcast::<ElfFile>()
            .map_err(|_| "The ELF view got data it cannot show.".to_owned())?;
        Ok(Box::new(ElfBody::new(&file, &attach.host, cx)))
    }

    fn commands(&self) -> &'static [CommandSpec] {
        toggles::LAYOUT
    }

    fn bind_keys(&self, cx: &mut App) {
        crate::elf::bind_keys(cx);
        crate::space::bind_keys(cx);
    }
}
