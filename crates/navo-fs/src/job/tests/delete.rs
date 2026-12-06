use super::*;

fn delete_three(fs: &FakeFs) -> OperationPlan {
    plan(&PlanRequest {
        target: None,
        existing: Vec::new(),
        ..request(
            fs,
            OpKind::Delete,
            &["src/one.txt", "src/two.txt", "src/three.txt"],
            "dst",
        )
    })
}

fn bytes_and_files(harness: &Harness) -> Option<(u64, u64, u64, u64)> {
    harness
        .progress
        .last()
        .map(|p| (p.bytes_done, p.bytes_total, p.files_done, p.files_total))
}

#[test]
fn a_delete_counts_files_not_bytes() {
    let fs = three_files();
    let plan = delete_three(&fs);
    let (outcome, harness) = run(&fs, &plan);
    assert_eq!(
        (outcome, bytes_and_files(&harness)),
        (JobOutcome::Done, Some((0, 0, 3, 3)))
    );
}

#[test]
fn a_parallel_delete_counts_files_not_bytes() {
    let fs = three_files();
    let plan = delete_three(&fs);
    let (outcome, harness) = run_in(4, &fs, &plan);
    assert_eq!(
        (outcome, bytes_and_files(&harness)),
        (JobOutcome::Done, Some((0, 0, 3, 3)))
    );
}

#[test]
fn a_delete_of_empty_folders_and_links_counts_every_removal_step() {
    let fs = fixture(&[]);
    fs.add_folder("src/empty/nested");
    add_link(&fs, "src", "shortcut");
    let plan = plan(&PlanRequest {
        target: None,
        existing: Vec::new(),
        ..request(&fs, OpKind::Delete, &["src"], "dst")
    });
    let expected = u64::try_from(plan.steps.len()).unwrap();
    assert!(expected >= 4);
    for workers in [1, 4] {
        let fs = fixture(&[]);
        fs.add_folder("src/empty/nested");
        add_link(&fs, "src", "shortcut");
        let (outcome, harness) = if workers == 1 {
            run(&fs, &plan)
        } else {
            run_in(workers, &fs, &plan)
        };
        assert_eq!(
            (outcome, bytes_and_files(&harness)),
            (JobOutcome::Done, Some((0, 0, expected, expected))),
            "workers={workers}"
        );
        let done: Vec<u64> = harness.progress.iter().map(|p| p.files_done).collect();
        assert!(
            done.iter().any(|&count| count > 0 && count < expected),
            "workers={workers}: expected intermediate progress, got {done:?}"
        );
    }
}
