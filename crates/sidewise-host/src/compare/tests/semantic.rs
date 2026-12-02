//! Unit tests for [`SemanticDiffRegistry`] and [`SemanticDiffProvider`] dispatch.

use std::path::Path;
use std::sync::Arc;

use crate::compare::diff::hooks::DiffBackend;
use crate::compare::semantic::{
    SemanticDiffProvider, SemanticDiffRegistry, SemanticDiffReport, SemanticRegionDelta,
    SemanticSymbolDelta,
};

struct FakeProvider {
    id: &'static str,
    extension: &'static str,
    fail_with: Option<&'static str>,
}

impl SemanticDiffProvider for FakeProvider {
    fn id(&self) -> &'static str {
        self.id
    }

    fn supports(&self, left: &Path, right: &Path) -> bool {
        let matches = |path: &Path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case(self.extension))
        };
        matches(left) && matches(right)
    }

    fn diff(&self, left: &Path, right: &Path) -> Result<SemanticDiffReport, String> {
        if let Some(message) = self.fail_with {
            return Err(format!(
                "{message}: {} vs {}",
                left.display(),
                right.display()
            ));
        }
        Ok(SemanticDiffReport {
            provider_id: self.id,
            format: self.extension.to_owned(),
            summary: format!("diffed {} -> {}", left.display(), right.display()),
            regions: vec![SemanticRegionDelta {
                name: "FLASH".to_owned(),
                before_bytes: 1024,
                after_bytes: 1152,
                delta_bytes: 128,
                before_capacity: Some(4096),
                after_capacity: Some(4096),
                before_free: Some(3072),
                after_free: Some(2944),
            }],
            top_changed: vec![SemanticSymbolDelta {
                name: "step_fn".to_owned(),
                section: Some(".text".to_owned()),
                before_bytes: 64,
                after_bytes: 192,
                delta_bytes: 128,
            }],
            added: Vec::new(),
            removed: Vec::new(),
            total_before_bytes: 1024,
            total_after_bytes: 1152,
            total_delta_bytes: 128,
        })
    }
}

#[test]
fn empty_registry_reports_empty_and_returns_none() {
    let registry = SemanticDiffRegistry::new();
    assert!(registry.is_empty());
    assert_eq!(registry.len(), 0);
    assert!(
        registry
            .find(Path::new("a.map"), Path::new("b.map"))
            .is_none()
    );
    assert!(
        registry
            .diff(Path::new("a.map"), Path::new("b.map"))
            .is_none()
    );
}

#[test]
fn registry_registers_finds_and_dispatches_first_matching_provider() {
    let mut registry = SemanticDiffRegistry::new();
    registry.register(Arc::new(FakeProvider {
        id: "first-map",
        extension: "map",
        fail_with: None,
    }));
    registry.register(Arc::new(FakeProvider {
        id: "second-map",
        extension: "map",
        fail_with: None,
    }));
    assert!(!registry.is_empty());
    assert_eq!(registry.len(), 2);
    assert_eq!(
        registry.provider_ids().collect::<Vec<_>>(),
        vec!["first-map", "second-map"]
    );

    let matched = registry
        .find(Path::new("old.MAP"), Path::new("new.map"))
        .expect("matching provider");
    assert_eq!(matched.id(), "first-map");

    let report = registry
        .diff(Path::new("old.map"), Path::new("new.map"))
        .expect("matched provider")
        .expect("diff succeeded");
    assert_eq!(report.provider_id, "first-map");
    assert_eq!(report.total_delta_bytes, 128);
    assert_eq!(report.regions.len(), 1);
    assert_eq!(report.regions[0].delta_bytes, 128);
    assert_eq!(report.top_changed[0].name, "step_fn");
}

#[test]
fn registry_returns_none_for_unsupported_or_mismatched_pairs() {
    let mut registry = SemanticDiffRegistry::new();
    registry.register(Arc::new(FakeProvider {
        id: "map-only",
        extension: "map",
        fail_with: None,
    }));

    assert!(
        registry
            .find(Path::new("a.txt"), Path::new("b.txt"))
            .is_none()
    );
    assert!(
        registry
            .diff(Path::new("a.map"), Path::new("b.txt"))
            .is_none()
    );
    assert!(
        registry
            .diff(Path::new("a.elf"), Path::new("b.map"))
            .is_none()
    );
}

#[test]
fn registry_propagates_provider_error() {
    let mut registry = SemanticDiffRegistry::new();
    registry.register(Arc::new(FakeProvider {
        id: "broken-elf",
        extension: "elf",
        fail_with: Some("corrupt header"),
    }));

    let error = registry
        .diff(Path::new("left.elf"), Path::new("right.elf"))
        .expect("provider matched")
        .expect_err("error must propagate");
    assert!(error.contains("corrupt header"), "{error}");
    assert!(error.contains("left.elf"), "{error}");
}

#[test]
fn diff_backend_defaults_to_empty_registry_and_attaches_custom_registry() {
    let default_backend = DiffBackend::default();
    assert!(default_backend.semantic_diff().is_empty());

    let mut registry = SemanticDiffRegistry::new();
    registry.register(Arc::new(FakeProvider {
        id: "fake-sem",
        extension: "bin",
        fail_with: None,
    }));
    let wired = DiffBackend::default().with_semantic_diff(registry);
    assert_eq!(wired.semantic_diff().len(), 1);
    assert_eq!(
        wired
            .semantic_diff()
            .find(Path::new("a.bin"), Path::new("b.bin"))
            .map(SemanticDiffProvider::id),
        Some("fake-sem")
    );
}
