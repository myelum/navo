use std::sync::Arc;

use navo_core::find::{FileHits, FindQuery};
use navo_core::{Location, ProviderPath, Step};
use navo_fs::find::{FindProgress, FoundBatch, FoundFile};
use navo_fs::{Attributes, EntryKind, FsEntry};

use super::*;
use crate::browser::{PasteRefusal, drop_refusal};

const TWINS: [&str; 2] = ["src/can/a.c", "lib/a.c"];

fn found(names: &'static [&'static str]) -> FoundBatch {
    FoundBatch {
        files: names
            .iter()
            .map(|name| FoundFile {
                relative: ProviderPath::from_text(name),
                entry: FsEntry {
                    name: ProviderPath::from_text("a.c"),
                    kind: EntryKind::File,
                    size: 1,
                    modified_ms: None,
                    attributes: Attributes::default(),
                },
                hits: FileHits::default(),
                origin: Default::default(),
            })
            .collect(),
        progress: FindProgress::default(),
    }
}

fn results(names: &'static [&'static str]) -> (Arc<FakeFs>, Browser) {
    let fs = fake();
    fs.add_file("w/src/can/a.c", 3);
    fs.add_file("w/lib/a.c", 4);
    fs.add_file("w/top.c", 5);
    let mut browser = browser(&fs, home_beside_dest(&fs));
    browser.find_walk = Arc::new(move |_, _, _, sink| {
        let _ = sink(found(names));
        Ok(FindProgress::default())
    });
    let pane = browser.state.focused_pane();
    browser.start_find(pane, FindQuery::parse("x"), fs.location("w"));
    settle(&mut browser);
    for _ in names {
        browser.command(&Command::SelectionToggleDown).unwrap();
    }
    (fs, browser)
}

fn planned(browser: &mut Browser, kind: OpKind) -> &super::super::PendingOp {
    assert!(browser.prepare(kind));
    settle(browser);
    browser.pending().expect("a plan")
}

fn places(step: &Step) -> Vec<&Location> {
    match step {
        Step::CopyFile { source, target, .. } | Step::Rename { source, target } => {
            vec![source, target]
        }
        Step::MakeFolder { target } => vec![target],
        Step::WriteFile { target, staged, .. } => vec![target, staged],
        Step::RemoveFile { location }
        | Step::RemoveFolder { location }
        | Step::RemoveLink { location }
        | Step::Recycle { location } => vec![location],
        Step::MakeLink { target_of, at } => vec![target_of, at],
    }
}

fn assert_no_find(pending: &super::super::PendingOp) {
    let plan = &pending.plan;
    let all = plan
        .steps
        .iter()
        .flat_map(places)
        .chain(plan.conflicts.iter().flat_map(|c| [&c.source, &c.target]))
        .chain(&pending.sources)
        .chain(&pending.target);
    for place in all {
        assert_ne!(place.provider().as_str(), "find", "{place:?}");
    }
}

#[test]
fn copy_from_results_keeps_the_folder_structure_by_default() {
    let (fs, mut browser) = results(&TWINS);
    let pending = planned(&mut browser, OpKind::Copy);
    assert_eq!(
        pending.sources,
        [fs.location("w/src/can/a.c"), fs.location("w/lib/a.c")]
    );
    assert!(pending.structure.as_ref().is_some_and(|s| s.keep));
    assert_no_find(pending);
    assert!(browser.confirm());
    settle(&mut browser);
    assert!(exists(&fs, "dest/src/can/a.c"));
    assert!(exists(&fs, "dest/lib/a.c"));
    assert!(!exists(&fs, "dest/a.c"));
}

#[test]
fn flat_copy_asks_about_the_twin_and_never_overwrites_it() {
    let (fs, mut browser) = results(&TWINS);
    planned(&mut browser, OpKind::Copy);
    assert!(browser.toggle_structure());
    settle(&mut browser);
    let pending = browser.pending().expect("a new plan");
    assert!(pending.structure.as_ref().is_some_and(|s| !s.keep));
    assert_eq!(pending.plan.conflicts.len(), 1);
    assert_eq!(pending.plan.conflicts[0].source, fs.location("w/lib/a.c"));
    assert_no_find(pending);
    assert!(browser.confirm());
    settle(&mut browser);
    let landed = fs.metadata(&fs.location("dest/a.c")).unwrap();
    assert_eq!(landed.size, 3);
    assert!(!exists(&fs, "dest/src"));
}

#[test]
fn a_move_from_results_plans_real_locations_only() {
    let (fs, mut browser) = results(&TWINS);
    let pending = planned(&mut browser, OpKind::Move);
    assert_no_find(pending);
    assert!(
        pending
            .plan
            .steps
            .iter()
            .any(|step| matches!(step, Step::Rename { .. }))
    );
    browser.confirm();
    settle(&mut browser);
    assert!(exists(&fs, "dest/src/can/a.c"));
    assert!(!exists(&fs, "w/src/can/a.c"));
    assert!(exists(&fs, "w/top.c"));
}

#[test]
fn confirm_waits_while_the_choice_replans_and_a_cancel_stays_closed() {
    let (fs, mut browser) = results(&TWINS);
    planned(&mut browser, OpKind::Copy);
    assert!(browser.toggle_structure());
    assert!(
        browser
            .pending()
            .is_some_and(super::super::PendingOp::is_planning)
    );
    assert!(!browser.confirm());
    assert!(browser.dismiss());
    settle(&mut browser);
    assert!(browser.pending().is_none());
    assert!(!exists(&fs, "dest/a.c"));
}

#[test]
fn the_choice_is_offered_only_for_results_with_relative_folders() {
    let (_, mut browser) = results(&["top.c"]);
    assert!(planned(&mut browser, OpKind::Copy).structure.is_none());
    let fs = fake();
    let mut plain = browser_at_home(&fs);
    assert!(planned(&mut plain, OpKind::Copy).structure.is_none());
}

fn browser_at_home(fs: &Arc<FakeFs>) -> Browser {
    browser(fs, home_beside_dest(fs))
}

fn rows(browser: &Browser) -> Vec<String> {
    let tab = browser.state.active_tab();
    let listing = tab.listing().expect("a results listing");
    listing.entries().iter().map(|e| e.name.clone()).collect()
}

fn run(browser: &mut Browser, kind: OpKind) {
    planned(browser, kind);
    assert!(browser.confirm());
    settle(browser);
}

#[test]
fn a_move_from_results_drops_the_moved_rows_and_keeps_a_failed_one() {
    let (fs, mut browser) = results(&TWINS);
    fs.fault(
        "w/lib/a.c",
        FakeOp::Rename,
        1,
        Fault::Fail(FsErrorKind::AccessDenied),
    );
    browser.set_copy_mode(navo_fs::CopyMode::Standard);
    run(&mut browser, OpKind::Move);
    assert!(exists(&fs, "w/lib/a.c"));
    assert!(!exists(&fs, "w/src/can/a.c"));
    assert_eq!(rows(&browser), ["lib/a.c"]);
    let tab = browser.state.active_tab().id();
    let hits = browser.find_results(tab).map(|r| r.hits.len());
    assert_eq!(hits, Some(1));
}

#[test]
fn a_delete_from_results_removes_the_real_file_and_its_row() {
    let (fs, mut browser) = results(&TWINS);
    browser.command(&Command::SelectionClear).unwrap();
    run(&mut browser, OpKind::Delete);
    assert!(!exists(&fs, "w/lib/a.c"));
    assert!(exists(&fs, "w/src/can/a.c"));
    assert_eq!(rows(&browser), ["src/can/a.c"]);
}

#[test]
fn a_recycle_from_results_drops_every_recycled_row() {
    let (fs, mut browser) = results(&TWINS);
    run(&mut browser, OpKind::Recycle);
    assert!(!exists(&fs, "w/lib/a.c"));
    assert!(!exists(&fs, "w/src/can/a.c"));
    assert!(rows(&browser).is_empty());
}

#[test]
fn a_copy_from_results_keeps_every_row() {
    let (fs, mut browser) = results(&TWINS);
    run(&mut browser, OpKind::Copy);
    assert!(exists(&fs, "dest/lib/a.c"));
    assert_eq!(rows(&browser), TWINS);
}

#[test]
fn copy_into_a_results_tab_is_refused() {
    let (fs, mut browser) = results(&TWINS);
    browser.state.focus_number(2).unwrap();
    assert_eq!(browser.state.active_tab().location(), &fs.location("dest"));
    assert_eq!(
        browser.operate_refusal(OpKind::Copy),
        Some(PasteRefusal::IntoResults)
    );
    assert!(!browser.prepare(OpKind::Copy));
    assert!(!browser.prepare(OpKind::Move));
    settle(&mut browser);
    assert!(browser.pending().is_none());
    assert!(browser.jobs().is_empty());
    assert_eq!(browser.operate_refusal(OpKind::Recycle), None);
}

#[test]
fn a_drop_or_paste_onto_a_results_tab_is_refused() {
    let (fs, mut browser) = results(&TWINS);
    let results = browser.state.active_tab().location().clone();
    let sources = vec![fs.location("home/a.txt")];
    assert_eq!(
        drop_refusal(&results, &sources),
        Some(PasteRefusal::IntoResults)
    );
    assert_eq!(
        browser.paste(OpKind::Copy, sources),
        Err(PasteRefusal::IntoResults)
    );
    settle(&mut browser);
    assert!(browser.jobs().is_empty());
    assert!(exists(&fs, "home/a.txt"));
}

#[test]
fn the_clipboard_sources_of_results_are_the_real_files() {
    let (fs, browser) = results(&TWINS);
    assert_eq!(
        browser.selected_sources(),
        [fs.location("w/src/can/a.c"), fs.location("w/lib/a.c")]
    );
}

fn removable(_: &Location) -> navo_fs::DriveClass {
    navo_fs::DriveClass::Removable
}

#[test]
fn a_structure_replan_keeps_verify_off_after_the_user_turned_it_off() {
    let (_fs, mut browser) = results(&TWINS);
    browser.set_class_of(removable);
    let id = planned(&mut browser, OpKind::Copy).id;
    assert!(browser.verifies(id).is_some());
    assert!(!browser.toggle_verify());
    assert!(browser.toggle_structure());
    settle(&mut browser);
    assert_eq!(browser.pending().expect("a new plan").id, id);
    assert!(browser.verifies(id).is_none());
}

#[test]
fn a_structure_flip_keeps_the_picked_conflict_policy() {
    let (_fs, mut browser) = results(&TWINS);
    planned(&mut browser, OpKind::Copy);
    assert!(browser.pick_policy(navo_core::ConflictPolicy::Rename));
    settle(&mut browser);
    assert!(browser.toggle_structure());
    settle(&mut browser);
    let pending = browser.pending().expect("a new plan");
    assert!(pending.structure.as_ref().is_some_and(|s| !s.keep));
    assert_eq!(pending.replan.policy, navo_core::ConflictPolicy::Rename);
    assert!(matches!(
        pending.plan.conflicts[0].resolution,
        navo_core::Resolution::Rename(_)
    ));
}
