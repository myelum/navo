//! What each hit carries about where it lives: a file ID for disk files, a member path for
//! archive files.

use tempfile::TempDir;

use super::archives::zip_bytes;
use super::{location, search, write};
use crate::find::{FoundFile, FoundOrigin};
use crate::{LocalFs, ProviderOps};

fn found(tree: &TempDir, input: &str) -> Vec<FoundFile> {
    search(tree, input)
        .into_iter()
        .flat_map(|batch| batch.files)
        .collect()
}

#[test]
fn a_disk_hit_carries_the_file_id_the_search_saw() {
    let tree = TempDir::new().unwrap();
    write(&tree, "a/hit.txt", b"needle");
    let hit = found(&tree, "needle").remove(0);
    let file = location(&tree)
        .join(&navo_core::ProviderPath::from_text("a"))
        .unwrap()
        .join(&navo_core::ProviderPath::from_text("hit.txt"))
        .unwrap();
    let identity = LocalFs::new().file_identity(&file).unwrap().unwrap();
    assert_eq!(hit.origin, FoundOrigin::Identity(identity));
}

#[test]
fn an_archive_hit_carries_its_member_path_below_a_platform_path_to_the_archive() {
    let tree = TempDir::new().unwrap();
    write(
        &tree,
        "a/pack.zip",
        zip_bytes(&[("deep/inside.txt", b"needle")]),
    );
    let hit = found(&tree, "needle arc:on").remove(0);
    assert_eq!(
        hit.origin,
        FoundOrigin::Member("deep/inside.txt".to_owned())
    );
    assert_eq!(
        hit.relative.to_text(),
        ["a", "pack.zip", "deep", "inside.txt"].join(std::path::MAIN_SEPARATOR_STR)
    );
}
