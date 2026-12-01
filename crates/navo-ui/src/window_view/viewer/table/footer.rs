//! Column statistics footer bar (count, nulls, distinct, min, max) for the table viewer.

use std::sync::Arc;

use gpui_kit::Role;
use gpui_kit::base::TestSupportExt;
use navo_l10n::{t, tr};
use navo_structured::table::{ColumnStats, column_stats};

use super::TableView;
use super::rows::Rows;
use crate::format;
use crate::prelude::*;
use crate::tokens::Theme;
use crate::window_view::viewer::background::spawn_job;

/// Row count threshold below which column stats compute immediately without background dispatch.
const INLINE_STATS_ROWS: usize = 4_096;

/// Maximum cached column stats entries per table view.
const STATS_CACHE_LIMIT: usize = 32;

/// Maximum characters shown inline for a min or max cell value in the footer.
const MAX_VALUE_CHARS: usize = 36;

impl TableView {
    /// Ensures statistics for the active cursor column are cached or queued on a background worker.
    pub(super) fn ensure_column_stats(&mut self, cx: &mut Context<Self>) {
        let column = self.cursor.1;
        if column >= self.columns() || self.stats.contains_key(&column) {
            return;
        }
        if self
            .stats_job
            .as_ref()
            .is_some_and(|(col, _)| *col == column)
        {
            return;
        }
        match &self.rows {
            Rows::Memory { table, .. } => {
                let partial = self
                    .source
                    .as_ref()
                    .is_some_and(|source| source.is_partial_rows(table.rows.len()));
                if table.rows.len() <= INLINE_STATS_ROWS {
                    self.stats_job = None;
                    let computed = column_stats(&table.rows, column, partial);
                    self.store_column_stats(column, computed);
                } else {
                    let table = Arc::clone(table);
                    let job = spawn_job(
                        cx,
                        move |_, send| send((column, column_stats(&table.rows, column, partial))),
                        Self::column_stats_ready,
                    );
                    self.stats_job = Some((column, job));
                }
            }
            Rows::Indexed(indexed) => {
                self.stats_job = None;
                if let Some(fetched) = &indexed.fetched {
                    let slice = &fetched.rows[..fetched.rows.len().min(INLINE_STATS_ROWS)];
                    let computed = column_stats(slice, column, true);
                    self.store_column_stats(column, computed);
                } else if indexed.index.is_some() && self.rows.len() == 0 {
                    let computed = column_stats(&[], column, false);
                    self.store_column_stats(column, computed);
                }
            }
        }
    }

    /// Invalidates cached stats when indexed rows change and recomputes the active column.
    pub(super) fn refresh_column_stats(&mut self, cx: &mut Context<Self>) {
        self.stats.clear();
        self.stats_job = None;
        self.ensure_column_stats(cx);
    }

    fn column_stats_ready(
        &mut self,
        (column, stats): (usize, ColumnStats),
        cx: &mut Context<Self>,
    ) {
        if self
            .stats_job
            .as_ref()
            .is_some_and(|(col, _)| *col == column)
        {
            self.stats_job = None;
        }
        self.store_column_stats(column, stats);
        cx.notify();
    }

    fn store_column_stats(&mut self, column: usize, stats: ColumnStats) {
        if self.stats.len() >= STATS_CACHE_LIMIT && !self.stats.contains_key(&column) {
            self.stats.clear();
        }
        self.stats.insert(column, stats);
    }

    /// Renders the column stats footer strip for the currently selected column.
    pub(super) fn footer(&self, t: &Theme) -> Option<AnyElement> {
        let column = self.cursor.1;
        let name = self.header.get(column)?;
        let Some(stats) = self.stats.get(&column) else {
            return Some(computing_footer(t, name));
        };
        Some(stats_footer(t, name, stats))
    }
}

fn bar_shell(t: &Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.lg)
        .h(t.spacing.row_height)
        .px(t.spacing.xl)
        .bg(t.colors.rail)
        .border_t_1()
        .border_color(t.colors.line)
        .text_size(t.typography.small)
        .overflow_hidden()
}

fn computing_footer(t: &Theme, column_name: &str) -> AnyElement {
    let text = tr("table-stats-computing");
    bar_shell(t)
        .id("table-stats-footer")
        .role(Role::Status)
        .aria_label(text.clone())
        .test_support()
        .child(column_badge(t, column_name))
        .child(div().text_color(t.colors.muted).child(text))
        .into_any_element()
}

fn stats_footer(t: &Theme, column_name: &str, stats: &ColumnStats) -> AnyElement {
    let count_s = format::bytes(stats.count as u64);
    let nulls_s = format::bytes(stats.nulls as u64);
    let distinct_raw = format::bytes(stats.distinct as u64);
    let distinct_s = if stats.distinct_capped {
        t!("table-stats-capped", count = &distinct_raw)
    } else {
        distinct_raw
    };
    let min_s = format_bound(stats.min.as_deref());
    let max_s = format_bound(stats.max.as_deref());
    let summary = t!(
        "table-stats-summary",
        column = column_name,
        count = &count_s,
        nulls = &nulls_s,
        distinct = &distinct_s,
        min = &min_s,
        max = &max_s
    );

    let mut row = bar_shell(t)
        .id("table-stats-footer")
        .role(Role::Status)
        .aria_label(summary)
        .test_support()
        .child(column_badge(t, column_name))
        .child(stat_item(
            t,
            "table-stat-count",
            tr("table-stats-count"),
            count_s,
        ))
        .child(stat_item(
            t,
            "table-stat-nulls",
            tr("table-stats-nulls"),
            nulls_s,
        ))
        .child(stat_item(
            t,
            "table-stat-distinct",
            tr("table-stats-distinct"),
            distinct_s,
        ))
        .child(stat_item(t, "table-stat-min", tr("table-stats-min"), min_s))
        .child(stat_item(t, "table-stat-max", tr("table-stats-max"), max_s))
        .child(div().flex_1());

    if stats.partial {
        let sampled = tr("table-stats-sampled");
        row = row.child(
            div()
                .id("table-stat-sampled")
                .aria_label(sampled.clone())
                .test_support()
                .flex_none()
                .text_color(t.colors.muted)
                .child(sampled),
        );
    }
    row.into_any_element()
}

fn column_badge(t: &Theme, name: &str) -> Div {
    div()
        .flex_none()
        .max_w(px(160.))
        .truncate()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.accent_text)
        .child(name.to_owned())
}

fn stat_item(t: &Theme, id: &'static str, label: String, value: String) -> impl IntoElement {
    let aria = format!("{label}: {value}");
    div()
        .id(id)
        .aria_label(aria)
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.xs)
        .child(div().text_color(t.colors.muted).child(label))
        .child(
            div()
                .text_color(t.colors.text)
                .font_family(t.typography.numbers_font.clone())
                .font_features(t.typography.numbers_font_features.clone())
                .child(value),
        )
}

fn format_bound(value: Option<&str>) -> String {
    let Some(text) = value else {
        return tr("table-stats-empty");
    };
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(MAX_VALUE_CHARS).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}
