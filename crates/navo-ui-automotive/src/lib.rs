//! Optional in-process automotive and embedded viewers module for Navo.
//!
//! Registers the automotive viewer kinds into `navo_ui::window_view::Kinds` when
//! `[modules] automotive` is enabled, and exposes standalone keybinding hooks for
//! gallery and widget tests.
#![forbid(unsafe_code)]

mod description;
mod elf;
pub mod firmware_diff;
pub mod kinds;
mod map;
mod mdf;
mod memory;
pub mod space;
mod trace;

#[cfg(test)]
mod tests;

use navo_ui::App;
use navo_ui::window_view::Kinds;

/// Appends the optional automotive viewer kinds to `kinds` when `enabled` is true.
///
/// When `enabled` is false, returns `kinds` untouched so no automotive viewer kind is sniffed
/// and no module keybinding is bound.
#[must_use]
pub fn register(kinds: Kinds, enabled: bool) -> Kinds {
    if !enabled {
        return kinds;
    }
    kinds
        .with(kinds::memory::MemoryKind)
        .with(kinds::elf::ElfKind)
        .with(kinds::map::MapKind)
        .with(kinds::mdf::MdfKind)
        .with(kinds::description::DbcKind)
        .with(kinds::description::A2lKind)
        .with(kinds::trace::TraceKind)
}

/// Binds the automotive viewer action namespaces for standalone widget tests and `navo-ui-gallery`.
pub fn bind_keys(cx: &mut App) {
    memory::bind_keys(cx);
    elf::bind_keys(cx);
    map::bind_keys(cx);
    space::bind_keys(cx);
    trace::bind_keys(cx);
}
