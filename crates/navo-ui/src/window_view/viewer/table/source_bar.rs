//! Sheet selector strip and read-only SQL query bar for SQLite and spreadsheet table sources.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::input::InputEvent;
use gpui_kit::{ClickEvent, Focusable, Role, Subscription};
use navo_l10n::{t, tr};
use navo_structured::table::{
    MAX_COLUMNS, QueryResult, SheetInfo, SpreadsheetFormat, SpreadsheetTableSource,
    SqliteTableSource, Table, TablePage, column_widths,
};

use super::rows::Rows;
use super::{TableView, WIDTH_SAMPLE};
use crate::format;
use crate::prelude::*;
use crate::primitives::{TextField, TextFieldState, text_field_state};
use crate::tokens::Theme;
use crate::window_view::viewer::background::{Job, spawn_job};

/// Maximum rows loaded for one table/sheet view into memory.
pub(in crate::window_view::viewer) const SOURCE_ROW_CAP: usize = 10_000;

/// Maximum rows returned by one read-only SQL query in the SQL bar.
pub(super) const SQL_ROW_CAP: usize = 5_000;

/// Kind of multi-sheet structured source backing a table view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::window_view::viewer) enum TableSourceKind {
    Sqlite,
    Spreadsheet(SpreadsheetFormat),
}

impl TableSourceKind {
    pub(super) fn mode_label(self) -> SharedString {
        match self {
            Self::Sqlite => tr("table-mode-sqlite").into(),
            Self::Spreadsheet(SpreadsheetFormat::Xlsx) => tr("table-mode-xlsx").into(),
            Self::Spreadsheet(SpreadsheetFormat::Ods) => tr("table-mode-ods").into(),
        }
    }
}

/// Initial page and sheet metadata loaded off the UI thread for SQLite or XLSX/ODS files.
pub(in crate::window_view::viewer) struct SourceTable {
    pub kind: TableSourceKind,
    pub path: Arc<PathBuf>,
    pub sheets: Vec<SheetInfo>,
    pub active_sheet: Option<String>,
    pub page: TablePage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct QuerySummary {
    rows: usize,
    truncated: bool,
}

struct SqlBarState {
    input: Entity<TextFieldState>,
    running: bool,
    error: Option<SharedString>,
    active_query: Option<QuerySummary>,
    _events: Subscription,
}

pub(super) struct TableSourceState {
    pub kind: TableSourceKind,
    path: Arc<PathBuf>,
    sheets: Vec<SheetInfo>,
    active_sheet: Option<String>,
    total_rows: u64,
    is_cut: bool,
    loading: Option<Job>,
    sql: Option<SqlBarState>,
}

impl TableSourceState {
    pub(super) fn new(
        source: SourceTable,
        window: &mut Window,
        cx: &mut Context<TableView>,
    ) -> Self {
        let sql = (source.kind == TableSourceKind::Sqlite).then(|| build_sql_bar(window, cx));
        Self {
            kind: source.kind,
            path: source.path,
            sheets: source.sheets,
            active_sheet: source.active_sheet,
            total_rows: source.page.total_rows,
            is_cut: source.page.is_cut,
            loading: None,
            sql,
        }
    }

    pub(super) fn is_partial_rows(&self, loaded_rows: usize) -> bool {
        if let Some(summary) = self.sql.as_ref().and_then(|bar| bar.active_query) {
            return summary.truncated;
        }
        self.is_cut || self.total_rows > loaded_rows as u64
    }

    pub(super) fn status_override(&self, loaded_rows: usize) -> Option<SharedString> {
        if self.loading.is_some() {
            return Some(tr("table-source-loading").into());
        }
        if self.sheets.is_empty() {
            return Some(tr("table-source-empty").into());
        }
        if self
            .sql
            .as_ref()
            .is_some_and(|bar| bar.active_query.is_some())
        {
            return None;
        }
        if self.is_cut || self.total_rows > loaded_rows as u64 {
            let shown = format::bytes(loaded_rows as u64);
            let total = format::bytes(self.total_rows);
            return Some(t!("table-source-capped", shown = shown, total = total).into());
        }
        None
    }
}

fn build_sql_bar(window: &mut Window, cx: &mut Context<TableView>) -> SqlBarState {
    let input = text_field_state(tr("table-sql-placeholder"), window, cx);
    let events = cx.subscribe_in(&input, window, |view, _, event: &InputEvent, _, cx| {
        if let InputEvent::PressEnter { .. } = event {
            view.run_sql_query(cx);
        }
    });
    SqlBarState {
        input,
        running: false,
        error: None,
        active_query: None,
        _events: events,
    }
}

/// Converts a bounded `TablePage` into an in-memory `Table` for grid display and sorting.
pub(super) fn table_from_page(page: &TablePage) -> Table {
    let columns = page.columns.len().min(MAX_COLUMNS);
    Table {
        header: page.columns.iter().take(columns).cloned().collect(),
        rows: page.rows.clone(),
        nulls: page.nulls.clone(),
        columns,
        widest: page.columns.len(),
    }
}

fn table_from_query(result: QueryResult) -> Table {
    let columns = result.columns.len().min(MAX_COLUMNS);
    Table {
        header: result.columns.into_iter().take(columns).collect(),
        rows: result.rows,
        nulls: result.nulls,
        columns,
        widest: columns,
    }
}

impl TableView {
    /// Reports whether the read-only SQL query field currently holds keyboard focus.
    pub(super) fn is_sql_focused(&self, window: &Window, cx: &App) -> bool {
        self.source
            .as_ref()
            .and_then(|source| source.sql.as_ref())
            .is_some_and(|sql| {
                sql.input
                    .read(cx)
                    .focus_handle(cx)
                    .contains_focused(window, cx)
            })
    }

    /// Moves focus out of the SQL field back to the table grid; returns false if unfocused.
    pub(super) fn blur_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.is_sql_focused(window, cx) {
            return false;
        }
        window.focus(&self.focus, cx);
        true
    }

    /// Loads `sheet` on a background worker and replaces the displayed table when ready.
    pub(super) fn select_sheet(&mut self, sheet: String, cx: &mut Context<Self>) {
        let Some(source) = self.source.as_mut() else {
            return;
        };
        let kind = source.kind;
        let path = Arc::clone(&source.path);
        source.active_sheet = Some(sheet.clone());
        if let Some(sql) = source.sql.as_mut() {
            sql.running = false;
            sql.error = None;
            sql.active_query = None;
        }
        let target = sheet.clone();
        let job = spawn_job(
            cx,
            move |_, send| send((target.clone(), load_sheet_page(kind, &path, &target))),
            Self::sheet_loaded,
        );
        if let Some(source) = self.source.as_mut() {
            source.loading = Some(job);
        }
        self.note = None;
        cx.notify();
    }

    fn sheet_loaded(
        &mut self,
        (sheet, result): (String, Result<TablePage, String>),
        cx: &mut Context<Self>,
    ) {
        if let Some(source) = self.source.as_mut() {
            if source.active_sheet.as_deref() != Some(sheet.as_str()) {
                return;
            }
            source.loading = None;
            match result {
                Ok(page) => {
                    source.total_rows = page.total_rows;
                    source.is_cut = page.is_cut;
                    let table = table_from_page(&page);
                    self.replace_memory_table(table, cx);
                }
                Err(error) => {
                    self.note = Some(error.into());
                }
            }
        }
        cx.notify();
    }

    /// Runs the text currently in the SQL input as a strictly read-only SQLite query off-UI.
    pub(super) fn run_sql_query(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.source.as_ref() else {
            return;
        };
        if source.kind != TableSourceKind::Sqlite {
            return;
        }
        let Some(sql_bar) = source.sql.as_ref() else {
            return;
        };
        let query = sql_bar.input.read(cx).value().to_string();
        if query.trim().is_empty() {
            self.reset_sql_query(cx);
            return;
        }
        let path = Arc::clone(&source.path);
        let job = spawn_job(
            cx,
            move |_, send| send(execute_read_only_sql(&path, &query)),
            Self::sql_query_finished,
        );
        if let Some(source) = self.source.as_mut() {
            source.loading = Some(job);
            if let Some(sql_bar) = source.sql.as_mut() {
                sql_bar.running = true;
                sql_bar.error = None;
            }
        }
        self.note = None;
        cx.notify();
    }

    fn sql_query_finished(&mut self, result: Result<QueryResult, String>, cx: &mut Context<Self>) {
        let Some(source) = self.source.as_mut() else {
            return;
        };
        source.loading = None;
        match result {
            Ok(query_result) => {
                let summary = QuerySummary {
                    rows: query_result.rows.len(),
                    truncated: query_result.truncated,
                };
                if let Some(sql_bar) = source.sql.as_mut() {
                    sql_bar.running = false;
                    sql_bar.error = None;
                    sql_bar.active_query = Some(summary);
                }
                let table = table_from_query(query_result);
                self.replace_memory_table(table, cx);
            }
            Err(error) => {
                if let Some(sql_bar) = source.sql.as_mut() {
                    sql_bar.running = false;
                    sql_bar.error = Some(error.into());
                }
            }
        }
        cx.notify();
    }

    /// Clears the active SQL result/error and reloads the selected SQLite table or view.
    pub(super) fn reset_sql_query(&mut self, cx: &mut Context<Self>) {
        let sheet = self
            .source
            .as_ref()
            .and_then(|source| source.active_sheet.clone())
            .or_else(|| {
                self.source
                    .as_ref()
                    .and_then(|source| source.sheets.first().map(|info| info.name.clone()))
            });
        if let Some(source) = self.source.as_mut()
            && let Some(sql_bar) = source.sql.as_mut()
        {
            sql_bar.running = false;
            sql_bar.error = None;
            sql_bar.active_query = None;
        }
        if let Some(sheet) = sheet {
            self.select_sheet(sheet, cx);
        } else {
            cx.notify();
        }
    }

    fn replace_memory_table(&mut self, table: Table, cx: &mut Context<Self>) {
        let sample = table.rows.get(..table.rows.len().min(WIDTH_SAMPLE));
        self.widths = Arc::new(column_widths(
            &table.header,
            sample.unwrap_or_default(),
            table.columns,
        ));
        self.header = table.header.clone();
        self.rows = Rows::Memory {
            table: Arc::new(table),
            order: None,
        };
        self.cursor = (0, 0);
        self.left = 0;
        self.sort = None;
        self.sorting = None;
        self.find = None;
        self.scroll.scroll_to(0);
        self.refresh_column_stats(cx);
    }

    /// Renders the selectable sheet/table tabs bar for multi-sheet sources (SQLite, XLSX, ODS).
    pub(super) fn sheet_bar(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let source = self.source.as_ref()?;
        if source.sheets.is_empty() {
            return None;
        }
        let active = source.active_sheet.as_deref();
        let query_active = source
            .sql
            .as_ref()
            .is_some_and(|bar| bar.active_query.is_some());
        let tabs = source.sheets.iter().enumerate().map(|(index, sheet)| {
            let is_shown = !query_active && active == Some(sheet.name.as_str());
            let name = sheet.name.clone();
            let click_name = name.clone();
            div()
                .id(("table-sheet", index))
                .role(Role::Button)
                .aria_label(name.clone())
                .test_support()
                .flex()
                .flex_none()
                .items_center()
                .h(t.spacing.tab_height - t.spacing.sm)
                .px(t.spacing.lg)
                .rounded(t.radii.md)
                .cursor_pointer()
                .text_size(t.typography.small)
                .when(is_shown, |tab| {
                    tab.bg(t.colors.selection)
                        .text_color(t.colors.on_selection)
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!is_shown, |tab| {
                    tab.text_color(t.colors.muted)
                        .hover(|style| style.bg(t.colors.hover))
                })
                .child(name)
                .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
                    window.focus(&view.focus, cx);
                    view.select_sheet(click_name.clone(), cx);
                }))
        });

        Some(
            div()
                .id("table-sheet-bar")
                .flex()
                .flex_none()
                .items_center()
                .gap(t.spacing.xs)
                .h(t.spacing.tab_height)
                .px(t.spacing.xl)
                .bg(t.colors.rail)
                .border_b_1()
                .border_color(t.colors.line)
                .overflow_hidden()
                .child(
                    div()
                        .id("table-sheets")
                        .role(Role::TabList)
                        .aria_label(tr("table-source-sheets"))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap(t.spacing.xs)
                        .children(tabs),
                )
                .into_any_element(),
        )
    }

    /// Renders the read-only SQL query bar (input, Run, Reset, status, and error alert) for SQLite.
    pub(super) fn sql_bar(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sql = self.source.as_ref()?.sql.as_ref()?;
        let label: SharedString = tr("table-sql-label").into();
        let run_label = tr("table-sql-run");
        let reset_label = tr("table-sql-reset");
        let status = sql_status_text(sql);

        let bar = div()
            .flex()
            .items_center()
            .gap(t.spacing.sm)
            .h(t.spacing.path_height)
            .child(small_text(t, t.colors.muted).child(label.clone()))
            .child(div().flex_1().min_w_0().child(TextField::new(
                "table-sql-input",
                &sql.input,
                label,
            )))
            .child(sql_action_button(
                t,
                "table-sql-run",
                run_label,
                true,
                cx.listener(|view, _: &ClickEvent, _, cx| view.run_sql_query(cx)),
            ))
            .child(sql_action_button(
                t,
                "table-sql-reset",
                reset_label,
                false,
                cx.listener(|view, _: &ClickEvent, window, cx| {
                    window.focus(&view.focus, cx);
                    view.reset_sql_query(cx);
                }),
            ))
            .children(status.map(|text| {
                small_text(t, t.colors.muted)
                    .id("table-sql-status")
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .test_support()
                    .child(text)
            }));

        let error = sql.error.clone().map(|error| {
            small_text(t, t.colors.mark)
                .id("table-sql-error")
                .role(Role::Alert)
                .aria_label(error.clone())
                .test_support()
                .pb(t.spacing.sm)
                .child(error)
        });

        Some(
            div()
                .id("table-sql-bar")
                .flex()
                .flex_col()
                .flex_none()
                .px(t.spacing.xl)
                .border_b_1()
                .border_color(t.colors.line)
                .bg(t.colors.rail)
                .child(bar)
                .children(error)
                .into_any_element(),
        )
    }
}

fn sql_status_text(sql: &SqlBarState) -> Option<SharedString> {
    if sql.running {
        return Some(tr("table-sql-running").into());
    }
    let summary = sql.active_query?;
    let count = format::bytes(summary.rows as u64);
    let text = if summary.truncated {
        t!("table-sql-result-capped", count = count)
    } else {
        t!("table-sql-result", count = summary.rows)
    };
    Some(text.into())
}

fn sql_action_button(
    t: &Theme,
    id: &'static str,
    label: String,
    primary: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .h(t.spacing.tab_height - t.spacing.sm)
        .px(t.spacing.md)
        .rounded(t.radii.md)
        .cursor_pointer()
        .text_size(t.typography.small)
        .when(primary, |btn| {
            btn.bg(t.colors.selection)
                .text_color(t.colors.on_selection)
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(!primary, |btn| {
            btn.text_color(t.colors.muted)
                .hover(|style| style.bg(t.colors.hover))
        })
        .child(label)
        .on_click(on_click)
}

fn small_text(t: &Theme, color: Hsla) -> Div {
    div()
        .flex_none()
        .text_size(t.typography.small)
        .text_color(color)
}

fn load_sheet_page(
    kind: TableSourceKind,
    path: &std::path::Path,
    sheet: &str,
) -> Result<TablePage, String> {
    match kind {
        TableSourceKind::Sqlite => {
            let source = SqliteTableSource::open(path).map_err(|err| err.to_string())?;
            source
                .read_page(sheet, 0, SOURCE_ROW_CAP)
                .map_err(|err| err.to_string())
        }
        TableSourceKind::Spreadsheet(_) => {
            let mut source = SpreadsheetTableSource::open(path).map_err(|err| err.to_string())?;
            source
                .read_page(sheet, 0, SOURCE_ROW_CAP)
                .map_err(|err| err.to_string())
        }
    }
}

fn execute_read_only_sql(path: &std::path::Path, sql: &str) -> Result<QueryResult, String> {
    let source = SqliteTableSource::open(path).map_err(|err| err.to_string())?;
    source
        .query_read_only(sql, SQL_ROW_CAP)
        .map_err(|err| err.to_string())
}
