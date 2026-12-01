//! Converts the visible part of the terminal into Navo's snapshot types: rows, cells,
//! colours, cursor, selection, scrolling and damage.

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{self, Column};
use alacritty_terminal::term::cell::{Cell as TermCell, Flags};
use alacritty_terminal::term::{Term, TermDamage};
use alacritty_terminal::vte::ansi::{self, CursorShape as TermShape, NamedColor};

use super::{
    Cell, Color, Cursor, CursorShape, GridEvents, Point, RowCells, Selection, Width, line_of,
};

/// Moves the view `offset` lines above the bottom; returns whether it moved.
pub(super) fn scroll_to(term: &mut Term<GridEvents>, offset: usize) -> bool {
    let current = term.grid().display_offset();
    let target = offset.min(term.grid().history_size());
    if target == current {
        return false;
    }
    let distance = i32::try_from(target.abs_diff(current)).unwrap_or(i32::MAX);
    let delta = if target > current {
        distance
    } else {
        -distance
    };
    term.scroll_display(Scroll::Delta(delta));
    true
}

pub(super) fn take_damage(term: &mut Term<GridEvents>) -> Vec<u16> {
    let rows = term.screen_lines();
    let mut damaged: Vec<u16> = match term.damage() {
        TermDamage::Full => (0..rows)
            .filter_map(|row| u16::try_from(row).ok())
            .collect(),
        TermDamage::Partial(lines) => lines
            .map(|bounds| bounds.line)
            .filter(|&line| line < rows)
            .filter_map(|line| u16::try_from(line).ok())
            .collect(),
    };
    term.reset_damage();
    damaged.sort_unstable();
    damaged.dedup();
    damaged
}

pub(super) fn rows(term: &Term<GridEvents>) -> Vec<RowCells> {
    let grid = term.grid();
    let offset = grid.display_offset();
    (0..grid.screen_lines())
        .map(|row| {
            let line = &grid[line_of(row, offset)];
            (0..grid.columns())
                .map(|col| cell(&line[Column(col)]))
                .collect()
        })
        .collect()
}

fn cell(cell: &TermCell) -> Cell {
    let flags = cell.flags;
    let width = if flags.contains(Flags::WIDE_CHAR) {
        Width::Wide
    } else if flags.contains(Flags::WIDE_CHAR_SPACER) {
        Width::Spacer
    } else {
        Width::Single
    };
    Cell {
        c: cell.c,
        width,
        fg: color(cell.fg),
        bg: color(cell.bg),
        bold: flags.contains(Flags::BOLD),
        dim: flags.contains(Flags::DIM),
        italic: flags.contains(Flags::ITALIC),
        underline: flags.intersects(Flags::ALL_UNDERLINES),
        inverse: flags.contains(Flags::INVERSE),
        hidden: flags.contains(Flags::HIDDEN),
        strikeout: flags.contains(Flags::STRIKEOUT),
    }
}

fn color(color: ansi::Color) -> Color {
    match color {
        ansi::Color::Spec(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
        ansi::Color::Indexed(index) => Color::Ansi(index),
        ansi::Color::Named(named) => named_color(named),
    }
}

/// Palette names map to their index, dim colours to their base; the rest is the default.
fn named_color(named: NamedColor) -> Color {
    let index = named as usize;
    let first_dim = NamedColor::DimBlack as usize;
    let palette = if index < 16 {
        Some(index)
    } else if (first_dim..=NamedColor::DimWhite as usize).contains(&index) {
        Some(index - first_dim)
    } else {
        None
    };
    palette
        .and_then(|index| u8::try_from(index).ok())
        .map_or(Color::Default, Color::Ansi)
}

pub(super) fn cursor(term: &Term<GridEvents>) -> Option<Cursor> {
    let content = term.renderable_content();
    let shape = match content.cursor.shape {
        TermShape::Block => CursorShape::Block,
        TermShape::HollowBlock => CursorShape::HollowBlock,
        TermShape::Underline => CursorShape::Underline,
        TermShape::Beam => CursorShape::Bar,
        TermShape::Hidden => return None,
    };
    let point = content.cursor.point;
    let row = point
        .line
        .0
        .checked_add(i32::try_from(content.display_offset).ok()?)?;
    let row = u16::try_from(row).ok()?;
    (usize::from(row) < term.screen_lines()).then_some(Cursor {
        row,
        col: u16::try_from(point.column.0).ok()?,
        shape,
    })
}

pub(super) fn selection(term: &Term<GridEvents>) -> Option<Selection> {
    let range = term.renderable_content().selection?;
    let point = |point: index::Point| Point {
        line: point.line.0,
        col: point.column.0,
    };
    Some(Selection {
        start: point(range.start),
        end: point(range.end),
        block: range.is_block,
    })
}
