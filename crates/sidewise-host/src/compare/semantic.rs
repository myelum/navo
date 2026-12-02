//! Semantic diff provider trait, report DTOs, and provider registry for Sidewise compare hosts.
//!
//! Host crates register domain-specific semantic diff providers (for example, firmware linker-map
//! and ELF build diffs) without coupling `sidewise-host` to optional modules.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

/// Signed byte delta for one named memory or storage region between two artifacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticRegionDelta {
    /// Region identifier (for example, `"FLASH"` or `"RAM"`).
    pub name: String,
    /// Used bytes in the left (before) artifact.
    pub before_bytes: u64,
    /// Used bytes in the right (after) artifact.
    pub after_bytes: u64,
    /// Signed change (`after_bytes - before_bytes`, saturated to `i64` bounds).
    pub delta_bytes: i64,
    /// Optional total region capacity in bytes in the left artifact.
    pub before_capacity: Option<u64>,
    /// Optional total region capacity in bytes in the right artifact.
    pub after_capacity: Option<u64>,
    /// Optional free bytes remaining in the left artifact.
    pub before_free: Option<u64>,
    /// Optional free bytes remaining in the right artifact.
    pub after_free: Option<u64>,
}

/// Signed byte delta for one named symbol or logical item between two artifacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticSymbolDelta {
    /// Symbol or item name.
    pub name: String,
    /// Optional owning section or region name.
    pub section: Option<String>,
    /// Size in bytes in the left (before) artifact.
    pub before_bytes: u64,
    /// Size in bytes in the right (after) artifact.
    pub after_bytes: u64,
    /// Signed change (`after_bytes - before_bytes`, saturated to `i64` bounds).
    pub delta_bytes: i64,
}

/// Complete semantic diff report produced by a [`SemanticDiffProvider`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticDiffReport {
    /// Stable identifier of the provider that produced this report.
    pub provider_id: &'static str,
    /// Artifact format label (for example, `"map"` or `"elf"`).
    pub format: String,
    /// Concise single-line summary of the comparison result.
    pub summary: String,
    /// Per-region signed byte deltas.
    pub regions: Vec<SemanticRegionDelta>,
    /// Highest-impact changed symbols ordered by descending magnitude.
    pub top_changed: Vec<SemanticSymbolDelta>,
    /// Symbols present only in the right (after) artifact.
    pub added: Vec<SemanticSymbolDelta>,
    /// Symbols present only in the left (before) artifact.
    pub removed: Vec<SemanticSymbolDelta>,
    /// Total used bytes across regions in the left (before) artifact.
    pub total_before_bytes: u64,
    /// Total used bytes across regions in the right (after) artifact.
    pub total_after_bytes: u64,
    /// Total signed byte delta across regions (`after - before`).
    pub total_delta_bytes: i64,
}

/// Extension point for domain-specific semantic comparison of two file paths.
pub trait SemanticDiffProvider: Send + Sync {
    /// Stable identifier for this provider (for example, `"firmware-diff"`).
    fn id(&self) -> &'static str;

    /// Reports whether this provider supports semantically comparing `left` and `right`.
    fn supports(&self, left: &Path, right: &Path) -> bool;

    /// Computes a semantic diff report for `left` (before) and `right` (after).
    fn diff(&self, left: &Path, right: &Path) -> Result<SemanticDiffReport, String>;
}

/// Ordered registry of [`SemanticDiffProvider`] implementations.
#[derive(Clone, Default)]
pub struct SemanticDiffRegistry {
    providers: Vec<Arc<dyn SemanticDiffProvider>>,
}

impl fmt::Debug for SemanticDiffRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids: Vec<&str> = self
            .providers
            .iter()
            .map(|provider| provider.id())
            .collect();
        f.debug_struct("SemanticDiffRegistry")
            .field("providers", &ids)
            .finish()
    }
}

impl SemanticDiffRegistry {
    /// Creates an empty semantic diff provider registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            providers: Vec::new(),
        }
    }

    /// Appends a provider to the registry; earlier registrations match first.
    pub fn register(&mut self, provider: Arc<dyn SemanticDiffProvider>) {
        self.providers.push(provider);
    }

    /// Returns the first registered provider supporting the `(left, right)` pair.
    #[must_use]
    pub fn find(&self, left: &Path, right: &Path) -> Option<&dyn SemanticDiffProvider> {
        self.providers
            .iter()
            .find(|provider| provider.supports(left, right))
            .map(Arc::as_ref)
    }

    /// Dispatches to the first supporting provider, or returns `None` if no provider matches.
    pub fn diff(&self, left: &Path, right: &Path) -> Option<Result<SemanticDiffReport, String>> {
        self.find(left, right)
            .map(|provider| provider.diff(left, right))
    }

    /// Returns the number of registered providers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.providers.len()
    }

    /// Reports whether the registry contains no providers.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }

    /// Iterates over registered provider identifiers in registration order.
    pub fn provider_ids(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.providers.iter().map(|provider| provider.id())
    }
}
