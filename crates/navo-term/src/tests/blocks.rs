//! Command blocks and stable line numbering: eviction, history clear, reflow, alternate screen,
//! the OSC 133 sequences the shipped hooks emit, and soft-wrapped text extraction.

use std::sync::Arc;

use crate::grid::Grid;
use crate::{
    CommandBlock, CommandBlockState, FakeBackend, FakeHandle, Nonce, PromptSink, PtyWriter,
    ShellKind, Sink, Size,
};

const NONCE: &str = "0123456789abcdef0123456789abcdef";

struct Term {
    grid: Arc<Grid>,
    writer: Arc<PtyWriter>,
    handle: FakeHandle,
}

impl Term {
    fn new(cols: u16, rows: u16, scrollback: usize) -> Self {
        let grid = Arc::new(Grid::new(Size { cols, rows }, scrollback, || {}));
        let sink: Arc<dyn Sink> = grid.clone();
        let (backend, handle) = FakeBackend::new(Arc::clone(&sink));
        let writer = Arc::new(PtyWriter::new(
            ShellKind::Bash,
            Some(Nonce::from_hex(NONCE)),
            Box::new(backend),
        ));
        let handle = handle.with_sink(Arc::new(PromptSink::for_writer(&writer, sink)));
        Self {
            grid,
            writer,
            handle,
        }
    }

    fn out(&self, text: &str) {
        self.handle.emit(text.as_bytes());
    }

    fn mark(&self, body: &str) {
        self.out(&format!("\x1b]133;{body}\x1b\\"));
    }

    fn prompt(&self) {
        self.mark(&format!("A;navo={NONCE}"));
        self.out("$ ");
    }

    fn enter(&self, line: &str) {
        self.writer.write_user(line.as_bytes()).expect("type");
        self.out(line);
        self.writer.write_user(b"\r").expect("enter");
        self.out("\r\n");
    }

    fn blocks(&self) -> Vec<CommandBlock> {
        self.writer.blocks().blocks.to_vec()
    }

    fn output_of(&self, block: &CommandBlock) -> Option<String> {
        let metrics = self.grid.metrics();
        let range = block.output_range(metrics.origin + metrics.cursor_line);
        let epoch = self.writer.blocks().epoch;
        self.grid
            .text_in(epoch, range, usize::MAX)
            .map(|extracted| extracted.text)
    }

    /// A command reported by shell integration with `lines` lines of output.
    fn run(&self, tag: &str, lines: usize) {
        self.prompt();
        self.out(&format!("{tag}\r\n"));
        self.mark(&format!("C;{tag}"));
        for n in 1..=lines {
            self.out(&format!("{tag}-{n}\r\n"));
        }
        self.mark("D;0");
    }
}

#[test]
fn eviction_keeps_each_block_on_its_own_output() {
    let term = Term::new(40, 6, 20);
    term.run("one", 20);
    term.run("two", 3);
    term.run("three", 15);
    term.prompt();

    let blocks = term.blocks();
    let two = blocks.iter().find(|b| &*b.command == "two").expect("two");
    assert_eq!(term.output_of(two).as_deref(), Some("two-1\ntwo-2\ntwo-3"));
    let one = blocks.iter().find(|b| &*b.command == "one").expect("one");
    let clipped = term.output_of(one).expect("partly retained");
    assert!(clipped.ends_with("one-20") && !clipped.contains("one-1\n"));

    term.run("four", 30);
    term.prompt();
    assert!(term.blocks().iter().all(|b| &*b.command != "one"));
    assert!(term.grid.metrics().origin > 0);
}

#[test]
fn eviction_is_counted_for_output_arriving_in_one_chunk() {
    let term = Term::new(40, 5, 100);
    let all: String = (0..5_000).map(|n| format!("row{n}\r\n")).collect();
    term.out(&all);
    let metrics = term.grid.metrics();
    assert_eq!(metrics.epoch, 0);
    // 5000 rows plus the empty cursor row.
    assert_eq!(metrics.origin + metrics.total_lines(), 5_001);
    let batch = term.grid.logical_lines(0);
    assert_eq!(batch.lines[0].text, format!("row{}", metrics.origin));
}

#[test]
fn history_clear_reset_and_reflow_change_the_epoch() {
    for sequence in ["\x1b[3J", "\x1bc"] {
        let term = Term::new(40, 5, 100);
        term.run("old", 10);
        let before = term.grid.metrics().epoch;
        term.out(sequence);
        assert_ne!(term.grid.metrics().epoch, before, "{sequence:?}");
        term.run("new", 1);
        term.prompt();
        let commands: Vec<_> = term.blocks().iter().map(|b| b.command.clone()).collect();
        assert!(commands.iter().all(|c| &**c != "old"), "{commands:?}");
    }

    let term = Term::new(40, 5, 100);
    let before = term.grid.metrics().epoch;
    term.grid.resize(Size { cols: 40, rows: 8 });
    assert_eq!(term.grid.metrics().epoch, before, "height keeps numbers");
    term.grid.resize(Size { cols: 20, rows: 8 });
    assert_ne!(term.grid.metrics().epoch, before, "columns reflow");
}

#[test]
fn alternate_screen_output_never_moves_primary_blocks() {
    let term = Term::new(40, 5, 100);
    term.run("keep", 2);
    term.prompt();
    let before = term.blocks();
    term.out("\x1b[?1049h");
    term.out("\x1b[H\x1b[3Jfull screen");
    term.prompt();
    assert!(term.grid.metrics().alt_screen);
    assert_eq!(term.blocks(), before);
    term.out("\x1b[?1049l");
    assert_eq!(term.grid.metrics().epoch, 0);
    assert_eq!(
        term.output_of(&before[0]).as_deref(),
        Some("keep-1\nkeep-2")
    );
}

/// Sequences of the first POSIX hooks (`133;A` only) and of PowerShell (`D;code` then `A`).
#[test]
fn status_is_unknown_without_a_finish_mark_and_failed_with_one() {
    let term = Term::new(40, 6, 100);
    term.prompt();
    term.enter("false");
    term.prompt();
    assert_eq!(term.blocks()[0].state, CommandBlockState::Unknown);

    term.enter("false");
    term.mark("D;1");
    term.prompt();
    assert_eq!(term.blocks()[1].state, CommandBlockState::Failed(1));
}

/// Bash, Zsh and Fish: `C` before the output, then `D;$?` and `A`.
#[test]
fn shipped_posix_sequence_gives_status_and_output() {
    let term = Term::new(40, 6, 100);
    term.mark("D;0");
    term.prompt();
    term.enter("false");
    term.mark("C");
    term.out("nope\r\n");
    term.mark("D;1");
    term.prompt();
    let blocks = term.blocks();
    assert_eq!(blocks[0].state, CommandBlockState::Failed(1));
    assert_eq!(&*blocks[0].command, "false");
    assert_eq!(term.output_of(&blocks[0]).as_deref(), Some("nope"));
}

#[test]
fn empty_enter_and_its_stale_status_create_no_command() {
    let term = Term::new(40, 6, 100);
    term.prompt();
    term.enter("");
    term.mark("D;1");
    term.prompt();
    assert!(term.blocks().iter().all(|b| !b.is_command()));
}

#[test]
fn wrapped_command_line_is_not_output() {
    let term = Term::new(20, 8, 100);
    term.prompt();
    term.enter(&"w".repeat(45));
    term.out("result\r\n");
    term.prompt();
    assert_eq!(term.output_of(&term.blocks()[0]).as_deref(), Some("result"));
}

#[test]
fn long_commands_are_kept_whole_or_not_at_all() {
    let term = Term::new(40, 6, 2_000);
    let long = format!("echo {}", "b".repeat(400));
    term.prompt();
    term.enter(&long);
    term.prompt();
    assert_eq!(&*term.blocks()[0].command, long);

    term.enter(&"c".repeat(20_000));
    term.prompt();
    assert_eq!(&*term.blocks()[1].command, "");
}

#[test]
fn extraction_joins_soft_wraps_keeps_combining_marks_and_caps_bytes() {
    let term = Term::new(10, 5, 100);
    term.out("abcdefghijKLM\r\ncafe\u{301}\r\n");
    let batch = term.grid.logical_lines(0);
    assert_eq!(batch.lines[0].text, "abcdefghijKLM");
    assert_eq!(batch.lines[1].text, "cafe\u{301}");
    let span = batch.lines[0].span(8..12).expect("span");
    assert_eq!(
        (span.start_line, span.start_col, span.end_line, span.end_col),
        (0, 8, 1, 2)
    );
    let all = term.grid.text_in(0, 0..3, usize::MAX).expect("text");
    assert_eq!(all.text, "abcdefghijKLM\ncafe\u{301}");
    assert!(!all.truncated);
    let capped = term.grid.text_in(0, 0..3, 4).expect("text");
    assert!(capped.truncated);
    assert_eq!(term.grid.text_in(7, 0..3, usize::MAX), None);
}

#[test]
fn column_reflow_drops_prior_blocks_on_epoch_bump() {
    let term = Term::new(80, 12, 100);
    term.run("before-ok", 2);
    term.prompt();
    term.enter("before-fail");
    term.mark("C;before-fail");
    term.out("boom\r\n");
    term.mark("D;7");
    term.prompt();

    let before_epoch = term.grid.metrics().epoch;
    assert_eq!(term.writer.blocks().epoch, before_epoch);
    assert!(
        term.blocks()
            .iter()
            .any(|b| &*b.command == "before-fail" && b.state == CommandBlockState::Failed(7))
    );

    // Height-only resize keeps the epoch and existing blocks intact.
    term.grid.resize(Size { cols: 80, rows: 16 });
    assert_eq!(term.grid.metrics().epoch, before_epoch);
    assert_eq!(
        term.output_of(&term.blocks()[0]).as_deref(),
        Some("before-ok-1\nbefore-ok-2")
    );

    // Column reflow bumps the epoch so stale blocks are invalidated rather than remapped.
    term.grid.resize(Size { cols: 25, rows: 16 });
    let after_epoch = term.grid.metrics().epoch;
    assert_ne!(after_epoch, before_epoch);
    assert_ne!(term.writer.blocks().epoch, after_epoch);
    assert_eq!(term.output_of(&term.blocks()[0]), None);

    // Next mark in the new epoch clears all prior blocks cleanly and tracks only new commands.
    term.run("after-reflow", 1);
    term.prompt();
    let after_set = term.writer.blocks();
    assert_eq!(after_set.epoch, after_epoch);
    let commands: Vec<_> = after_set.blocks.iter().map(|b| &*b.command).collect();
    assert!(commands.contains(&"after-reflow"), "{commands:?}");
    assert!(!commands.contains(&"before-ok"), "{commands:?}");
    assert!(!commands.contains(&"before-fail"), "{commands:?}");
    let after_block = after_set
        .blocks
        .iter()
        .find(|b| &*b.command == "after-reflow")
        .expect("after-reflow block");
    assert_eq!(
        term.output_of(after_block).as_deref(),
        Some("after-reflow-1")
    );
}
