//! Pure tests of the scan cap and of discarding stale scan results.

use std::sync::atomic::AtomicBool;

use navo_term::Sink as _;
use navo_term::Size;
use navo_term::grid::Grid;
use regex::Regex;

use super::{FindResults, FindState, ScanTarget, scan};

fn grid_with(text: &str) -> Grid {
    let grid = Grid::new(Size { cols: 20, rows: 4 }, 1_000, || {});
    grid.output(text.as_bytes());
    grid
}

#[test]
fn scan_stops_at_the_cap_and_says_so() {
    let grid = grid_with(&"xx\r\n".repeat(600));
    let regex = Regex::new("x").expect("regex");
    let live = AtomicBool::new(false);

    let capped = scan(&grid, &regex, 5, &live).expect("results");
    assert!(capped.truncated);
    assert_eq!(capped.matches.len(), 5);
    assert_eq!(capped.match_lines, vec![0, 1, 2]);

    let exact = scan(&grid, &regex, 1_200, &live).expect("results");
    assert!(!exact.truncated, "exactly the cap is not truncated");
    assert_eq!(exact.matches.len(), 1_200);
}

#[test]
fn a_cancelled_scan_returns_nothing() {
    let grid = grid_with("x\r\n");
    let regex = Regex::new("x").expect("regex");
    assert_eq!(scan(&grid, &regex, 5, &AtomicBool::new(true)), None);
}

#[test]
fn results_of_an_older_generation_are_discarded() {
    let mut find = FindState::default();
    find.open();
    let target = ScanTarget {
        session_id: 1,
        revision: 1,
    };
    let old = find.begin_scan(target);
    let new = find.begin_scan(target);
    assert!(old.cancel.load(std::sync::atomic::Ordering::Relaxed));

    let results = FindResults {
        truncated: true,
        ..FindResults::default()
    };
    assert!(!find.apply(old.generation, Some(results.clone())));
    assert!(find.apply(new.generation, Some(results)));

    find.close();
    assert!(
        !find.apply(new.generation, None),
        "closed find takes nothing"
    );
}
