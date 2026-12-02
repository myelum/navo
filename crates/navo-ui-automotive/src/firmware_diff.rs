//! Firmware build semantic diff provider for Sidewise (`P10`).
//!
//! Compares linker `.map` pairs and `.elf` pairs via `navo_automotive::space::diff` using bounded
//! file reads, returning per-region and per-symbol signed byte deltas.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use navo_automotive::space::diff::{
    BuildInput, FirmwareDiff, RegionDelta, SymbolDelta, diff_builds,
};
use navo_automotive::{Elf, ElfReader, MapModel, Watch, index_map};
use sidewise_host::compare::semantic::{
    SemanticDiffProvider, SemanticDiffReport, SemanticRegionDelta, SemanticSymbolDelta,
};

/// Stable provider identifier registered in `SemanticDiffRegistry`.
pub const FIRMWARE_DIFF_PROVIDER_ID: &str = "firmware-diff";

/// Default upper bound for `.map` input file size in bytes (128 MiB).
pub const MAX_MAP_FILE_BYTES: u64 = 128 * 1024 * 1024;

/// Default upper bound for `.elf` input file size in bytes (256 MiB).
pub const MAX_ELF_FILE_BYTES: u64 = 256 * 1024 * 1024;

const MAP_READ_BUFFER_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtifactKind {
    Map,
    Elf,
}

impl ArtifactKind {
    fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if ext.eq_ignore_ascii_case("map") {
            Some(Self::Map)
        } else if ext.eq_ignore_ascii_case("elf") {
            Some(Self::Elf)
        } else {
            None
        }
    }

    const fn format_name(self) -> &'static str {
        match self {
            Self::Map => "map",
            Self::Elf => "elf",
        }
    }
}

/// Sidewise [`SemanticDiffProvider`] for automotive firmware `.map` and `.elf` build pairs.
#[derive(Debug, Clone, Copy)]
pub struct FirmwareDiffProvider {
    max_map_bytes: u64,
    max_elf_bytes: u64,
}

impl Default for FirmwareDiffProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl FirmwareDiffProvider {
    /// Creates a provider using [`MAX_MAP_FILE_BYTES`] and [`MAX_ELF_FILE_BYTES`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_map_bytes: MAX_MAP_FILE_BYTES,
            max_elf_bytes: MAX_ELF_FILE_BYTES,
        }
    }

    /// Creates a provider with explicit byte limits for `.map` and `.elf` inputs.
    #[must_use]
    pub const fn with_limits(max_map_bytes: u64, max_elf_bytes: u64) -> Self {
        Self {
            max_map_bytes,
            max_elf_bytes,
        }
    }

    fn diff_maps(&self, left: &Path, right: &Path) -> Result<SemanticDiffReport, String> {
        let before = load_map(left, self.max_map_bytes)?;
        let after = load_map(right, self.max_map_bytes)?;
        let diff = diff_builds(BuildInput::map(&before), BuildInput::map(&after));
        Ok(report_from_diff(ArtifactKind::Map, diff))
    }

    fn diff_elfs(&self, left: &Path, right: &Path) -> Result<SemanticDiffReport, String> {
        let before = load_elf(left, self.max_elf_bytes)?;
        let after = load_elf(right, self.max_elf_bytes)?;
        let diff = diff_builds(BuildInput::elf(&before), BuildInput::elf(&after));
        Ok(report_from_diff(ArtifactKind::Elf, diff))
    }
}

impl SemanticDiffProvider for FirmwareDiffProvider {
    fn id(&self) -> &'static str {
        FIRMWARE_DIFF_PROVIDER_ID
    }

    fn supports(&self, left: &Path, right: &Path) -> bool {
        match (
            ArtifactKind::from_path(left),
            ArtifactKind::from_path(right),
        ) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }

    fn diff(&self, left: &Path, right: &Path) -> Result<SemanticDiffReport, String> {
        match (
            ArtifactKind::from_path(left),
            ArtifactKind::from_path(right),
        ) {
            (Some(ArtifactKind::Map), Some(ArtifactKind::Map)) => self.diff_maps(left, right),
            (Some(ArtifactKind::Elf), Some(ArtifactKind::Elf)) => self.diff_elfs(left, right),
            _ => Err(format!(
                "unsupported firmware diff pair: {} vs {}",
                left.display(),
                right.display()
            )),
        }
    }
}

/// Constructs the boxed automotive firmware [`SemanticDiffProvider`] for host registration.
#[must_use]
pub fn firmware_diff_provider() -> Arc<dyn SemanticDiffProvider> {
    Arc::new(FirmwareDiffProvider::new())
}

/// Opens a regular file and bounds all reads and seeks to `max_bytes`.
struct BoundedFile {
    file: File,
    len: u64,
    max_bytes: u64,
    pos: u64,
}

impl BoundedFile {
    fn open(path: &Path, max_bytes: u64) -> Result<Self, String> {
        let file =
            File::open(path).map_err(|err| format!("failed to open {}: {err}", path.display()))?;
        let metadata = file
            .metadata()
            .map_err(|err| format!("failed to stat {}: {err}", path.display()))?;
        if !metadata.is_file() {
            return Err(format!("{} is not a regular file", path.display()));
        }
        let len = metadata.len();
        if len > max_bytes {
            return Err(format!(
                "{} is {len} bytes, exceeding the {max_bytes}-byte size limit",
                path.display()
            ));
        }
        Ok(Self {
            file,
            len,
            max_bytes,
            pos: 0,
        })
    }
}

impl Read for BoundedFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let remaining = self.max_bytes.saturating_sub(self.pos);
        if remaining == 0 {
            let mut probe = [0u8; 1];
            if self.file.read(&mut probe)? > 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("file grew past the {}-byte size limit", self.max_bytes),
                ));
            }
            return Ok(0);
        }
        let cap = usize::try_from(remaining)
            .unwrap_or(usize::MAX)
            .min(buf.len());
        let read = self.file.read(&mut buf[..cap])?;
        self.pos = self.pos.saturating_add(read as u64);
        Ok(read)
    }
}

impl Seek for BoundedFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let target = match pos {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::Current(delta) => self.pos.checked_add_signed(delta),
            SeekFrom::End(delta) => self.len.checked_add_signed(delta),
        }
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before start of file"))?;
        if target > self.max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("seek target exceeds the {}-byte size limit", self.max_bytes),
            ));
        }
        let actual = self.file.seek(SeekFrom::Start(target))?;
        self.pos = actual;
        Ok(actual)
    }
}

fn load_map(path: &Path, max_bytes: u64) -> Result<MapModel, String> {
    let bounded = BoundedFile::open(path, max_bytes)?;
    let reader = BufReader::with_capacity(MAP_READ_BUFFER_BYTES, bounded);
    let cancel = AtomicBool::new(false);
    index_map(reader, &cancel, &mut |_| {})
        .map_err(|err| format!("failed to parse linker map {}: {err}", path.display()))
}

fn load_elf(path: &Path, max_bytes: u64) -> Result<Elf, String> {
    let bounded = BoundedFile::open(path, max_bytes)?;
    let cancel = AtomicBool::new(false);
    let mut progress = |_| {};
    let mut watch = Watch {
        cancel: &cancel,
        progress: &mut progress,
    };
    ElfReader::new(bounded)
        .parse(&mut watch)
        .map_err(|err| format!("failed to parse ELF {}: {err}", path.display()))
}

fn report_from_diff(kind: ArtifactKind, diff: FirmwareDiff) -> SemanticDiffReport {
    let format = kind.format_name().to_owned();
    let summary = format!(
        "{}: {:+} B across {} regions ({} added, {} removed)",
        kind.format_name(),
        diff.total_delta_used,
        diff.regions.len(),
        diff.added_symbols.len(),
        diff.removed_symbols.len()
    );
    SemanticDiffReport {
        provider_id: FIRMWARE_DIFF_PROVIDER_ID,
        format,
        summary,
        regions: diff.regions.into_iter().map(convert_region).collect(),
        top_changed: diff
            .top_changed_symbols
            .into_iter()
            .map(convert_symbol)
            .collect(),
        added: diff.added_symbols.into_iter().map(convert_symbol).collect(),
        removed: diff
            .removed_symbols
            .into_iter()
            .map(convert_symbol)
            .collect(),
        total_before_bytes: diff.total_before_used,
        total_after_bytes: diff.total_after_used,
        total_delta_bytes: diff.total_delta_used,
    }
}

fn convert_region(region: RegionDelta) -> SemanticRegionDelta {
    SemanticRegionDelta {
        name: region.name,
        before_bytes: region.before_used,
        after_bytes: region.after_used,
        delta_bytes: region.delta_used,
        before_capacity: region.before_total,
        after_capacity: region.after_total,
        before_free: region.before_free,
        after_free: region.after_free,
    }
}

fn convert_symbol(symbol: SymbolDelta) -> SemanticSymbolDelta {
    SemanticSymbolDelta {
        name: symbol.name,
        section: symbol.section,
        before_bytes: symbol.before_size,
        after_bytes: symbol.after_size,
        delta_bytes: symbol.delta,
    }
}

#[cfg(test)]
mod tests;
