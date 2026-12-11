//! D7 shown-folder sizes in viewport-first chunks: one size job asks the totals source for the
//! first visible chunk (<= 64 folders) and publishes it immediately, then fetches remaining
//! off-screen folders in a follow-up batch; only unanswered folders fall back to individual walks.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use navo_core::{Location, Tab, TabId};
use navo_fs::{
    CancelToken, FolderSize, JobKind, JobSlot, OwnerGuard, OwnerId, Priority, volume_of,
};

use super::measure::{Asked, Asker, FolderTotalsQuery, Measured, TotalsState};
use super::{Browser, Message, Waker};

const FIRST_CHUNK: usize = 64;

/// What a batch chunk found: `ready` rows to show now, `rest` names to measure one by one, and
/// whether further chunks from the same job are still in flight.
pub(super) struct Answered {
    tab: TabId,
    ready: Vec<Measured>,
    rest: Vec<String>,
    more: bool,
}

impl Answered {
    fn empty(tab: TabId) -> Self {
        Self {
            tab,
            ready: Vec::new(),
            rest: Vec::new(),
            more: false,
        }
    }

    fn is_empty(&self) -> bool {
        self.ready.is_empty() && self.rest.is_empty()
    }
}

struct BatchContext {
    tab: TabId,
    folder: Location,
    owner: OwnerId,
    totals: FolderTotalsQuery,
    sender: Sender<Message>,
    wake: Waker,
}

impl BatchContext {
    /// Streams the first visible chunk (`<= FIRST_CHUNK`) immediately, then fetches any remaining
    /// off-screen folders unless cancelled.
    fn run(&self, mut asked: Vec<(String, Location)>, cancel: &CancelToken) -> Answered {
        let offscreen = if asked.len() > FIRST_CHUNK {
            asked.split_off(FIRST_CHUNK)
        } else {
            Vec::new()
        };
        let has_offscreen = !offscreen.is_empty();
        let first = self.ask_first(asked, has_offscreen, cancel);
        if !has_offscreen {
            return first;
        }
        if !first.is_empty() && !cancel.is_cancelled() {
            self.emit_more(first);
        }
        if cancel.is_cancelled() {
            return Answered::empty(self.tab);
        }
        let states = ask(&self.totals, &offscreen, cancel);
        answer(self.tab, &self.folder, offscreen, states)
    }

    fn ask_first(
        &self,
        asked: Vec<(String, Location)>,
        stream_all: bool,
        cancel: &CancelToken,
    ) -> Answered {
        let targets: Vec<Location> = asked.iter().map(|(_, target)| target.clone()).collect();
        let mut handled = vec![false; asked.len()];
        let mut single_full: Option<Answered> = None;
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let mut on_chunk = |chunk: &[(usize, TotalsState)]| {
                let part = take_chunk(self.tab, &self.folder, &asked, &mut handled, chunk);
                let keep_final = !stream_all && chunk.len() == asked.len() && single_full.is_none();
                self.record_first_part(part, keep_final, &mut single_full, cancel);
            };
            self.totals
                .query_many_chunks(&targets, cancel, &mut on_chunk);
        }));
        let mut leftover = single_full.unwrap_or_else(|| Answered::empty(self.tab));
        for (index, (name, _)) in asked.into_iter().enumerate() {
            if !handled[index] {
                leftover.rest.push(name);
            }
        }
        leftover
    }

    fn record_first_part(
        &self,
        part: Answered,
        keep_final: bool,
        single_full: &mut Option<Answered>,
        cancel: &CancelToken,
    ) {
        if keep_final {
            *single_full = Some(part);
        } else if !part.is_empty() && !cancel.is_cancelled() {
            self.emit_more(part);
        }
    }

    fn emit_more(&self, mut part: Answered) {
        part.more = true;
        let _ = self.sender.send(Message::ShownBatch(self.owner, part));
        (self.wake)();
    }
}

impl Browser {
    /// Asks the totals source, on one idle size job, for the viewport-ordered shown folders
    /// `names` of `tab` that nobody asked for yet; answers arrive as `Message::ShownBatch`.
    pub(super) fn measure_shown(&mut self, tab: &Tab, names: Vec<String>) {
        let (tab_id, folder) = (tab.id(), tab.location().clone());
        let Some(work) = self.sizes.work.get_mut(&tab_id) else {
            return;
        };
        let Some(owner) = work.shown_owner.as_ref().map(OwnerGuard::id) else {
            return;
        };
        let asked: Vec<(String, Location)> = names
            .into_iter()
            .filter(|name| !work.asked.contains_key(name))
            .filter_map(|name| tab.entry_location(&name).ok().map(|target| (name, target)))
            .collect();
        if asked.is_empty() {
            return;
        }
        let keys: Vec<String> = asked.iter().map(|(name, _)| name.clone()).collect();
        let slot = JobSlot {
            volume: volume_of(&folder),
            priority: Priority::Idle,
            owner,
        };
        let context = BatchContext {
            tab: tab_id,
            folder,
            owner,
            totals: Arc::clone(&self.folder_totals),
            sender: self.sender.clone(),
            wake: Arc::clone(&self.wake),
        };
        let (sender, wake) = (self.sender.clone(), Arc::clone(&self.wake));
        work.shown_pending += 1;
        let job = self.pools.queue(JobKind::Size).submit_then(
            slot,
            move |cancel| context.run(asked, cancel),
            move |answered| {
                let _ = sender.send(Message::ShownBatch(owner, answered));
                wake();
            },
        );
        for key in keys {
            let asker = Asker::Shown;
            work.asked.insert(key, Asked { job, asker });
        }
    }

    /// Shows the batch's ready sizes in one drain and measures the rest one by one once the final
    /// chunk arrives; an answer for a listing the tab has left, or for cancelled shown sizes, is
    /// dropped.
    pub(super) fn accept_shown_batch(&mut self, owner: OwnerId, answered: Answered) -> bool {
        let Answered {
            tab,
            ready,
            rest,
            more,
        } = answered;
        let Some(work) = self
            .sizes
            .work
            .get_mut(&tab)
            .filter(|work| work.owns(owner))
        else {
            return false;
        };
        if more {
            work.shown_pending += ready.len();
            self.buffer_shown_fallback(tab, owner, rest);
            return self.accept_sizes(ready.into_iter().map(|row| (owner, row)).collect());
        }
        // The batch counted once; each ready row is settled on its own by `accept_sizes`.
        work.shown_pending = work.shown_pending.saturating_sub(1) + ready.len();
        let mut all_rest = self.take_shown_fallback(tab, owner);
        all_rest.extend(rest);
        let alone = self.claim_shown_fallbacks(tab, all_rest);
        let changed = self.accept_sizes(ready.into_iter().map(|row| (owner, row)).collect());
        let Some(tab) = self.state.tab(tab).cloned() else {
            return changed;
        };
        for (name, asker) in alone {
            self.measure_entry(&tab, name, asker);
        }
        changed
    }

    fn buffer_shown_fallback(&mut self, tab: TabId, owner: OwnerId, rest: Vec<String>) {
        if rest.is_empty() {
            return;
        }
        match self.sizes.shown.fallbacks.get_mut(&tab) {
            Some((held, names)) if *held == owner => names.extend(rest),
            _ => {
                self.sizes.shown.fallbacks.insert(tab, (owner, rest));
            }
        }
    }

    fn take_shown_fallback(&mut self, tab: TabId, owner: OwnerId) -> Vec<String> {
        self.sizes
            .shown
            .fallbacks
            .remove(&tab)
            .filter(|(held, _)| *held == owner)
            .map_or_else(Vec::new, |(_, names)| names)
    }

    fn claim_shown_fallbacks(&mut self, tab: TabId, rest: Vec<String>) -> Vec<(String, Asker)> {
        let Some(work) = self.sizes.work.get_mut(&tab) else {
            return Vec::new();
        };
        let mut alone = Vec::new();
        for name in rest {
            let asker = match work.asked.get(&name).map(|asked| asked.asker) {
                Some(Asker::Shown) => Asker::Shown,
                Some(Asker::ShownThenSpace) => Asker::Space,
                _ => continue,
            };
            work.asked.remove(&name);
            alone.push((name, asker));
        }
        alone
    }
}

/// Runs on the size job: one `query_many` for all `asked` folders, stopped by the job's
/// `cancel`. A panicking source answers nothing.
fn ask(
    totals: &FolderTotalsQuery,
    asked: &[(String, Location)],
    cancel: &CancelToken,
) -> Vec<TotalsState> {
    let targets: Vec<Location> = asked.iter().map(|(_, target)| target.clone()).collect();
    catch_unwind(AssertUnwindSafe(|| totals.query_many(&targets, cancel))).unwrap_or_default()
}

/// Sorts one streamed chunk into ready rows and fallback names, marking each handled index.
fn take_chunk(
    tab: TabId,
    folder: &Location,
    asked: &[(String, Location)],
    handled: &mut [bool],
    chunk: &[(usize, TotalsState)],
) -> Answered {
    let (mut ready, mut rest) = (Vec::new(), Vec::new());
    for (index, state) in chunk {
        let Some((name, _)) = asked.get(*index) else {
            continue;
        };
        if std::mem::replace(&mut handled[*index], true) {
            continue;
        }
        push_state(tab, folder, name.clone(), state, &mut ready, &mut rest);
    }
    Answered {
        tab,
        ready,
        rest,
        more: false,
    }
}

/// Sorts the batch `states` for `asked`: a complete total is ready; anything else or a short
/// answer leaves the folder to be measured alone.
fn answer(
    tab: TabId,
    folder: &Location,
    asked: Vec<(String, Location)>,
    states: Vec<TotalsState>,
) -> Answered {
    let mut states = states.into_iter();
    let (mut ready, mut rest) = (Vec::new(), Vec::new());
    for (name, _) in asked {
        let state = states.next().unwrap_or(TotalsState::Unavailable);
        push_state(tab, folder, name, &state, &mut ready, &mut rest);
    }
    Answered {
        tab,
        ready,
        rest,
        more: false,
    }
}

fn push_state(
    tab: TabId,
    folder: &Location,
    name: String,
    state: &TotalsState,
    ready: &mut Vec<Measured>,
    rest: &mut Vec<String>,
) {
    match state {
        TotalsState::Ready(found) if found.complete => ready.push(Measured {
            tab,
            folder: folder.clone(),
            name,
            size: Some(FolderSize::apparent_only(found.bytes)),
        }),
        _ => rest.push(name),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use navo_core::Location;
    use navo_fs::{CancelToken, FakeFs, FakeOp, VolumeKind};

    use crate::browser::tests::{browser_at, settle};
    use crate::browser::{Browser, FolderTotals, FolderTotalsSource, TotalsState};

    /// Answers by folder name and counts single and batch calls apart.
    #[derive(Default)]
    struct Batched {
        singles: AtomicUsize,
        batches: AtomicUsize,
    }

    /// `gone` folders have no totals, `part` folders an incomplete total, the rest 42 bytes.
    fn answer(folder: &Location) -> TotalsState {
        let path = folder.as_str();
        let complete = !path.ends_with("part");
        if path.ends_with("gone") {
            return TotalsState::Unavailable;
        }
        TotalsState::Ready(FolderTotals {
            bytes: 42,
            files: 1,
            folders: 0,
            complete,
        })
    }

    impl FolderTotalsSource for Batched {
        fn query(&self, folder: &Location) -> TotalsState {
            self.singles.fetch_add(1, Ordering::SeqCst);
            answer(folder)
        }

        fn query_many(&self, folders: &[Location], _: &CancelToken) -> Vec<TotalsState> {
            self.batches.fetch_add(1, Ordering::SeqCst);
            folders.iter().map(answer).collect()
        }
    }

    /// A browser in `list` with the shown sizes on, the batch source set and every job done.
    fn shown(names: &[String]) -> (Browser, Arc<FakeFs>, Arc<Batched>) {
        let fs = FakeFs::new();
        for name in names {
            fs.add_file(&format!("list/{name}/one.bin"), 7);
        }
        let fs = Arc::new(fs);
        let mut browser = browser_at(&fs, "list");
        settle(&mut browser);
        browser.set_volume_kinds(Arc::new(|_| VolumeKind::Ssd));
        let source = Arc::new(Batched::default());
        browser.set_folder_totals(source.clone());
        browser.set_measures_shown_folders(true);
        settle(&mut browser);
        (browser, fs, source)
    }

    fn sizes(browser: &Browser) -> Vec<(String, u64)> {
        let tab = browser.state().active_tab().id();
        browser
            .details(tab)
            .iter()
            .map(|row| (row.name.to_text(), row.size))
            .collect()
    }

    #[test]
    fn thirty_ready_folders_take_one_source_call_and_no_walk() {
        let names: Vec<String> = (0..30).map(|n| format!("f{n:02}")).collect();
        let (browser, fs, source) = shown(&names);
        assert_eq!(source.batches.load(Ordering::SeqCst), 1, "one batch call");
        assert_eq!(
            source.singles.load(Ordering::SeqCst),
            0,
            "no folder asked alone"
        );
        assert!(sizes(&browser).iter().all(|(_, size)| *size == 42));
        for name in &names {
            assert_eq!(
                fs.calls(&format!("list/{name}"), FakeOp::List),
                0,
                "{name} walked"
            );
        }
    }

    #[test]
    fn unanswered_and_incomplete_folders_are_measured_alone() {
        let names: Vec<String> = ["a", "b-gone", "c-part", "d"].map(String::from).to_vec();
        let (browser, fs, source) = shown(&names);
        assert_eq!(source.batches.load(Ordering::SeqCst), 1);
        assert_eq!(
            source.singles.load(Ordering::SeqCst),
            2,
            "only the two left over"
        );
        let expected = [("a", 42), ("b-gone", 7), ("c-part", 7), ("d", 42)]
            .map(|(name, size)| (name.to_owned(), size));
        assert_eq!(sizes(&browser), expected);
        assert_eq!(
            fs.calls("list/a", FakeOp::List),
            0,
            "a Ready folder is not walked"
        );
    }

    /// A batch path that panics; single asks have no totals.
    struct Broken;

    impl FolderTotalsSource for Broken {
        fn query(&self, _: &Location) -> TotalsState {
            TotalsState::Unavailable
        }

        fn query_many(&self, _: &[Location], _: &CancelToken) -> Vec<TotalsState> {
            panic!("batch path broke")
        }
    }

    #[test]
    fn a_panicking_batch_leaves_every_folder_to_be_measured_alone() {
        let names: Vec<String> = ["a", "b"].map(String::from).to_vec();
        let (mut browser, fs, _) = shown(&names);
        browser.set_folder_totals(Arc::new(Broken));
        browser.set_measures_shown_folders(false);
        browser.set_measures_shown_folders(true);
        settle(&mut browser);
        assert_eq!(sizes(&browser), [("a".to_owned(), 7), ("b".to_owned(), 7)]);
        assert_eq!(
            fs.calls("list/a", FakeOp::List),
            1,
            "walked once after the panic"
        );
    }

    /// A batch that holds its job until the job's token fires (at most 5 s), as a long chunked
    /// request does, and records whether it saw the cancel.
    #[derive(Default)]
    struct Held {
        entered: AtomicBool,
        done: AtomicBool,
        saw_cancel: AtomicBool,
    }

    impl FolderTotalsSource for Held {
        fn query(&self, _: &Location) -> TotalsState {
            TotalsState::Unavailable
        }

        fn query_many(&self, folders: &[Location], cancel: &CancelToken) -> Vec<TotalsState> {
            self.entered.store(true, Ordering::SeqCst);
            cancel.wait_cancelled(Duration::from_secs(5));
            self.saw_cancel
                .store(cancel.is_cancelled(), Ordering::SeqCst);
            self.done.store(true, Ordering::SeqCst);
            vec![TotalsState::Unavailable; folders.len()]
        }
    }

    /// Polls `browser` until `flag` is set, failing after 10 s.
    fn wait_for(browser: &mut Browser, flag: &AtomicBool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !flag.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the batch job never got there");
            browser.poll();
            std::thread::yield_now();
        }
    }

    #[test]
    fn leaving_shown_sizes_cancels_the_running_batch() {
        let names: Vec<String> = ["a", "b"].map(String::from).to_vec();
        let (mut browser, _, _) = shown(&names);
        let held = Arc::new(Held::default());
        browser.set_folder_totals(held.clone());
        browser.set_measures_shown_folders(false);
        browser.set_measures_shown_folders(true);
        wait_for(&mut browser, &held.entered);
        browser.set_measures_shown_folders(false);
        wait_for(&mut browser, &held.done);
        assert!(
            held.saw_cancel.load(Ordering::SeqCst),
            "the batch must see the size job's token fire"
        );
    }

    fn scrolled_browser(count: usize, scroll: u64, page_rows: u64) -> (Browser, Arc<FakeFs>) {
        let fs = FakeFs::new();
        for n in 0..count {
            fs.add_file(&format!("list/f{n:03}/one.bin"), 7);
        }
        fs.add_folder("away");
        let fs = Arc::new(fs);
        let mut browser = browser_at(&fs, "list");
        settle(&mut browser);
        let pane = browser.state().focused_pane();
        browser.event(navo_core::Event::PageRowsChanged {
            pane,
            rows: page_rows,
        });
        browser
            .command(&navo_core::Command::PaneScroll { to: scroll })
            .unwrap();
        browser.set_volume_kinds(Arc::new(|_| VolumeKind::Ssd));
        (browser, fs)
    }

    fn folder_name(location: &Location) -> String {
        location
            .as_str()
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_owned()
    }

    /// Records every `query_many` batch's folder names; optionally blocks the second batch until
    /// `release` or `cancel` fires.
    struct GatedBatches {
        calls: std::sync::Mutex<Vec<Vec<String>>>,
        second_entered: AtomicBool,
        second_done: AtomicBool,
        second_saw_cancel: AtomicBool,
        release_second: AtomicBool,
        gate_second: bool,
    }

    impl GatedBatches {
        fn recording() -> Arc<Self> {
            Arc::new(Self {
                calls: std::sync::Mutex::new(Vec::new()),
                second_entered: AtomicBool::new(false),
                second_done: AtomicBool::new(false),
                second_saw_cancel: AtomicBool::new(false),
                release_second: AtomicBool::new(true),
                gate_second: false,
            })
        }

        fn gated_second() -> Arc<Self> {
            Arc::new(Self {
                calls: std::sync::Mutex::new(Vec::new()),
                second_entered: AtomicBool::new(false),
                second_done: AtomicBool::new(false),
                second_saw_cancel: AtomicBool::new(false),
                release_second: AtomicBool::new(false),
                gate_second: true,
            })
        }
        fn wait_second_release(&self, cancel: &CancelToken) {
            self.second_entered.store(true, Ordering::SeqCst);
            let deadline = Instant::now() + Duration::from_secs(5);
            while !self.release_second.load(Ordering::SeqCst)
                && !cancel.is_cancelled()
                && Instant::now() < deadline
            {
                let _ = cancel.wait_cancelled(Duration::from_millis(5));
            }
            self.second_saw_cancel
                .store(cancel.is_cancelled(), Ordering::SeqCst);
            self.second_done.store(true, Ordering::SeqCst);
        }
    }

    impl FolderTotalsSource for GatedBatches {
        fn query(&self, folder: &Location) -> TotalsState {
            answer(folder)
        }

        fn query_many(&self, folders: &[Location], cancel: &CancelToken) -> Vec<TotalsState> {
            let call_index = {
                let mut calls = self.calls.lock().unwrap();
                calls.push(folders.iter().map(folder_name).collect());
                calls.len()
            };
            if self.gate_second && call_index == 2 {
                self.wait_second_release(cancel);
            }
            folders.iter().map(answer).collect()
        }
    }

    #[test]
    fn scrolled_listing_queries_visible_viewport_folders_first() {
        let (mut browser, _) = scrolled_browser(500, 200, 30);
        let source = GatedBatches::recording();
        browser.set_folder_totals(source.clone());
        browser.set_measures_shown_folders(true);
        settle(&mut browser);

        let calls = source.calls.lock().unwrap();
        assert!(
            calls.len() >= 2,
            "500 folders must split visible chunk from off-screen batch, got {}",
            calls.len()
        );
        let first = &calls[0];
        assert!(first.len() <= 64, "first chunk must fit one pipe request");
        let expected_visible: Vec<String> = (200..230).map(|n| format!("f{n:03}")).collect();
        assert_eq!(
            &first[..30],
            expected_visible.as_slice(),
            "visible rows 200..230 must lead the first batch"
        );
        for row in 0..64 {
            let top = format!("f{row:03}");
            assert!(
                !first.contains(&top),
                "off-screen row {top} must not preempt visible viewport rows"
            );
        }
        assert!(sizes(&browser).iter().all(|(_, size)| *size == 42));
    }

    #[test]
    fn visible_viewport_totals_publish_before_offscreen_chunk_completes() {
        let (mut browser, _) = scrolled_browser(500, 200, 30);
        let source = GatedBatches::gated_second();
        browser.set_folder_totals(source.clone());
        browser.set_measures_shown_folders(true);
        wait_for(&mut browser, &source.second_entered);
        // Drain any message emitted by the first visible chunk before releasing the second.
        let deadline = Instant::now() + Duration::from_secs(5);
        while sizes(&browser)[200].1 != 42 {
            assert!(
                Instant::now() < deadline,
                "visible viewport sizes never published while off-screen batch was held"
            );
            browser.poll();
            std::thread::yield_now();
        }
        let mid = sizes(&browser);
        assert!(
            mid[200..230].iter().all(|(_, size)| *size == 42),
            "all visible rows 200..230 must already have totals"
        );
        assert!(
            mid[..64].iter().all(|(_, size)| *size == 0),
            "off-screen rows 0..64 must still be pending"
        );
        assert!(browser.measuring());
        source.release_second.store(true, Ordering::SeqCst);
        settle(&mut browser);
        assert!(sizes(&browser).iter().all(|(_, size)| *size == 42));
        assert!(!browser.measuring());
    }

    #[test]
    fn navigating_away_cancels_offscreen_batch_after_visible_chunk() {
        let (mut browser, fs) = scrolled_browser(500, 200, 30);
        let source = GatedBatches::gated_second();
        browser.set_folder_totals(source.clone());
        browser.set_measures_shown_folders(true);
        wait_for(&mut browser, &source.second_entered);
        browser
            .command(&navo_core::Command::PaneNavigate {
                location: fs.location("away"),
            })
            .unwrap();
        wait_for(&mut browser, &source.second_done);
        assert!(
            source.second_saw_cancel.load(Ordering::SeqCst),
            "navigating away must cancel the in-flight off-screen batch"
        );
        settle(&mut browser);
        assert!(!browser.loading());
    }
}
