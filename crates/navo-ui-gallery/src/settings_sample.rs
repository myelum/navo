#[cfg(test)]
use gpui_kit::TestSupportExt;
use navo_ui::NavoTitleBar;
use navo_ui::git::ToolRow;
use navo_ui::prelude::*;
use navo_ui::primitives::TextFieldState;
use navo_ui::settings::{
    self, Change, DefaultShift, Field, Filter, Folds, GitPage, IndexProgress, Moved, SearchPage,
    ServiceStatus, SettingsBody, Split, Value, Values, VolumeProgress, find_field,
};
use navo_ui::tokens::{ChromeTexture, Mode, Theme, ThemeChoice};
use navo_ui::window_view::UpdateView;

#[derive(Clone, Default)]
pub struct Extras {
    pub has_notice: bool,
    pub find: Option<(Entity<TextFieldState>, &'static str)>,
    pub is_scrolled_to_end: bool,
    pub update: Option<UpdateView>,
    /// Selects the fold row that holds the field instead of the field, with the fold closed.
    pub on_fold: bool,
}

pub struct Shown<'a> {
    pub field: Field,
    pub extras: &'a Extras,
}

fn notice() -> Vec<Moved> {
    [
        ("files.sort", "\"name\"", "\"date\""),
        ("files.folders-first", "false", "true"),
    ]
    .iter()
    .filter_map(|(key, old, new)| {
        Moved::of(&DefaultShift {
            key: (*key).to_owned(),
            old: (*old).to_owned(),
            new: (*new).to_owned(),
        })
    })
    .collect()
}

fn index_sample() -> IndexProgress {
    IndexProgress {
        volumes: vec![
            VolumeProgress {
                split: Some(Split {
                    files: 1_301_877,
                    folders: 180_432,
                }),
                ..VolumeProgress::new("C:", 1_482_310, None)
            },
            VolumeProgress {
                split: Some(Split {
                    files: 371_116,
                    folders: 41_790,
                }),
                ..VolumeProgress::new("D:", 412_907, Some(100))
            },
            VolumeProgress {
                percent: Some(37),
                ..VolumeProgress::new("E: (sample)", 86_240, Some(0))
            },
            VolumeProgress::new("F:", 0, Some(0)),
        ],
        memory: Some(214 * 1024 * 1024),
        is_reachable: true,
    }
}

fn tool(id: &str, label: &str, path: &str, selected: bool) -> ToolRow {
    ToolRow {
        id: id.to_owned(),
        label: label.to_owned(),
        path: path.to_owned(),
        selected,
    }
}

const BAD_COMMAND: &str = "git-gui {action}";

/// The Git page with three tools found; the command-row page also picks Other with a bad command.
fn git_sample(values: Values, field: Field) -> (Values, GitPage) {
    let tools = vec![
        tool(
            "tortoisegit",
            "TortoiseGit",
            r"C:\Program Files\TortoiseGit\bin\TortoiseGitProc.exe",
            field != Field::GitToolCommand,
        ),
        tool(
            "fork",
            "Fork",
            r"C:\Users\admin\AppData\Local\Fork\Fork.exe",
            false,
        ),
        tool(
            "git-cli",
            "Git command line",
            r"C:\Program Files\Git\cmd\git.exe",
            false,
        ),
    ];
    if field != Field::GitToolCommand {
        return (values, GitPage::new(tools, None));
    }
    let problem = "The custom Git command needs a {path} argument".to_owned();
    let values = values
        .with(&Change::text(Field::GitTool, "custom"))
        .with(&Change::text(Field::GitToolCommand, BAD_COMMAND));
    (values, GitPage::new(tools, Some(problem)))
}

/// Wraps `body` in the standalone Settings window frame (`NavoTitleBar` + `settings::content`).
pub fn frame(t: &Theme, body: SettingsBody) -> AnyElement {
    let root = div()
        .id("settings-window")
        .size_full()
        .flex()
        .flex_col()
        .bg(t.surfaces.sheet)
        .text_color(t.colors.text)
        .font_family(t.typography.ui_font.clone())
        .text_size(t.typography.body)
        .child(
            NavoTitleBar::new("Settings")
                .menu_arrow(false)
                .on_minimize("Minimise", |_, _| {})
                .on_close(|_, _| {}),
        )
        .child(settings::content(body));
    #[cfg(test)]
    let root = root.test_support();
    root.into_any_element()
}

fn chrome_texture_pick(strength: ChromeTexture) -> usize {
    ChromeTexture::ALL
        .iter()
        .position(|item| *item == strength)
        .unwrap_or(0)
}

/// Builds a Settings window sample for `shown`, optionally constrained to `width` logical px.
pub fn window(t: &Theme, width: Option<f32>, shown: &Shown) -> AnyElement {
    let theme = match t.mode {
        Mode::Light => ThemeChoice::Light,
        Mode::Dark => ThemeChoice::Dark,
    };
    let values = Values::default()
        .with(&Change::theme(theme))
        .with(&Change::color_theme(t.color_theme))
        .with(&Change {
            field: Field::ChromeTexture,
            value: Value::Pick(chrome_texture_pick(t.chrome_texture.strength)),
        })
        .with(&Change::text(Field::EditorPath, r"C:\Tools\code.exe"));
    let (values, git) = git_sample(values, shown.field);
    let fold = shown
        .extras
        .on_fold
        .then(|| settings::fold_row(shown.field));
    let row = fold.flatten().unwrap_or_else(|| shown.field.row());
    let page = SearchPage {
        status: ServiceStatus::NotAvailable,
        is_windows: true,
        is_cleared: false,
    };
    let mut folds = Folds::default();
    folds.reveal(row);
    let body = SettingsBody::new(values, row)
        .filter(Filter::default().folding(folds))
        .search_page(page)
        .git_page(git)
        .index_progress(index_sample())
        .version("0.3.0".into())
        .update(
            shown.extras.update.clone().unwrap_or(UpdateView::Hidden),
            false,
        );
    let body = if shown.extras.is_scrolled_to_end {
        let scroll = ScrollHandle::new();
        scroll.set_offset(point(px(0.), px(-10_000.)));
        body.track_scroll(&scroll)
    } else {
        body
    };
    let body = match &shown.extras.find {
        Some((input, query)) => body
            .filter(Filter::new(query))
            .find(Some(find_field(t, input).into_any_element())),
        None => body,
    };
    let body = match width {
        Some(width) => body.viewport_width(px(width)),
        None => body,
    };
    let body = body.upgrade(if shown.extras.has_notice {
        notice()
    } else {
        Vec::new()
    });
    frame(t, body)
}
