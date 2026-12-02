//! Terminal header Sync button and polite waiting-reason readout (NV13f).
//!
//! Renders Ready (`Sync to <folder>` + key cap), Waiting (dashed disabled button + inline
//! `Role::Status` reason), or In sync (`✓ In sync`), adapting cleanly below [`SYNC_COMPACT_WIDTH`].

use std::path::Path;
use std::rc::Rc;

use gpui_kit::Role;
use gpui_kit::base::{Button as BaseButton, TestSupportExt};
use navo_term::SyncWait;

use super::session::{SessionState, TerminalSession};
use crate::prelude::*;
use crate::primitives::{IconName, Kbd, Tooltip, icon};
use crate::tokens::{self, Theme};

/// Terminal width threshold below which Sync drops its key cap and shortens its button label.
pub const SYNC_COMPACT_WIDTH: Pixels = px(520.0);
/// Single-row terminal width threshold above which the full waiting-reason sentence fits beside
/// session tabs without squeezing the active tab label.
pub const SYNC_FULL_REASON_WIDTH: Pixels = px(1080.0);

const SYNC_BTN_HEIGHT: f32 = 28.0;
const SYNC_ICON_SIZE: f32 = 14.0;
/// Upper width bound for the Sync button's folder label so very long folder names stay bounded.
const MAX_SYNC_BUTTON_LABEL_WIDTH: f32 = 180.0;
/// Upper width bound for full inline waiting-reason copy.
const MAX_WAITING_REASON_WIDTH: f32 = 360.0;
/// Upper width bound for concise inline waiting-reason copy in moderate single-row headers.
const MAX_COMPACT_REASON_WIDTH: f32 = 220.0;

/// Responsive density flags for the Sync control and inline waiting readout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SyncLayout {
    pub compact_button: bool,
    pub compact_reason: bool,
}

type Callback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Computed Sync button presentation state for the active session and active pane folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SyncStatus {
    Hidden,
    InSync {
        folder_path: SharedString,
    },
    Ready {
        folder_name: SharedString,
        folder_path: SharedString,
    },
    Waiting {
        folder_name: SharedString,
        folder_path: SharedString,
        reason: SyncWait,
    },
}

/// Computes the header [`SyncStatus`] from the active session and active pane's local folder.
pub(crate) fn compute_sync_status(session: &TerminalSession, target: Option<&Path>) -> SyncStatus {
    if !matches!(session.state(), SessionState::Running) {
        return SyncStatus::Hidden;
    }
    let Some(folder) = target.filter(|path| !path.as_os_str().is_empty()) else {
        return SyncStatus::Hidden;
    };
    let folder_path: SharedString = folder.display().to_string().into();
    let folder_name: SharedString = folder_display_name(folder).into();
    if let Some(reason) = session.sync_reason(folder) {
        return SyncStatus::Waiting {
            folder_name,
            folder_path,
            reason,
        };
    }
    if session.is_synced_to(folder) {
        SyncStatus::InSync { folder_path }
    } else {
        SyncStatus::Ready {
            folder_name,
            folder_path,
        }
    }
}

/// Renders the Sync control and optional inline waiting reason, or `None` when [`SyncStatus::Hidden`].
pub(crate) fn render_sync_bar(
    status: SyncStatus,
    layout: SyncLayout,
    on_sync: Callback,
    cx: &App,
) -> Option<AnyElement> {
    let t = tokens::current(cx);
    let content = match status {
        SyncStatus::Hidden => return None,
        SyncStatus::InSync { folder_path } => vec![render_in_sync_button(folder_path, on_sync, t)],
        SyncStatus::Ready {
            folder_name,
            folder_path,
        } => vec![render_ready_button(
            (folder_name, folder_path),
            layout.compact_button,
            on_sync,
            t,
        )],
        SyncStatus::Waiting {
            folder_name,
            reason,
            ..
        } => vec![
            render_waiting_button(folder_name, &reason, layout.compact_button, t),
            render_waiting_reason(&reason, layout.compact_reason, t),
        ],
    };

    Some(
        div()
            .id("terminal-sync")
            .test_support()
            .flex()
            .flex_shrink(1.)
            .items_center()
            .gap(t.spacing.sm)
            .min_w_0()
            .overflow_hidden()
            .children(content)
            .into_any_element(),
    )
}

fn render_in_sync_button(folder_path: SharedString, on_sync: Callback, t: &Theme) -> AnyElement {
    let label = SharedString::from(navo_l10n::tr("terminal-sync-in-sync"));
    let tip = SharedString::from(navo_l10n::t!(
        "terminal-sync-in-sync-tip",
        path = folder_path.as_ref()
    ));
    let hover_bg = t.colors.hover;
    BaseButton::new("terminal-sync-button")
        .focusable(false)
        .accessibility_label(label.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.xs)
        .h(px(SYNC_BTN_HEIGHT))
        .px(t.spacing.sm)
        .rounded(t.radii.md)
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(move |_, window, cx| on_sync(window, cx))
        .child(icon(IconName::Check, px(SYNC_ICON_SIZE), t.colors.ok))
        .child(div().whitespace_nowrap().child(label))
        .into_any_element()
}

fn render_ready_button(
    (folder_name, folder_path): (SharedString, SharedString),
    is_compact: bool,
    on_sync: Callback,
    t: &Theme,
) -> AnyElement {
    let aria_label = SharedString::from(navo_l10n::t!(
        "terminal-sync-to",
        folder = folder_name.as_ref()
    ));
    let tip = SharedString::from(navo_l10n::t!(
        "terminal-sync-tip",
        path = folder_path.as_ref()
    ));
    let hover_bg = t.colors.hover;
    let accent = t.colors.accent;
    let kbd = (!is_compact)
        .then(|| Kbd::new("terminal-sync-kbd", "ctrl-shift-h"))
        .flatten();

    BaseButton::new("terminal-sync-button")
        .focusable(false)
        .accessibility_label(aria_label)
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.sm)
        .h(px(SYNC_BTN_HEIGHT))
        .px(t.spacing.sm)
        .rounded(t.radii.md)
        .bg(t.colors.surface)
        .border_1()
        .border_color(t.colors.line)
        .text_size(t.typography.small)
        .text_color(t.colors.text)
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).border_color(accent))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(move |_, window, cx| on_sync(window, cx))
        .child(icon(
            IconName::RefreshCw,
            px(SYNC_ICON_SIZE),
            t.colors.accent_text,
        ))
        .child(sync_button_label(folder_name, is_compact))
        .children(kbd)
        .into_any_element()
}

fn render_waiting_button(
    folder_name: SharedString,
    reason: &SyncWait,
    is_compact: bool,
    t: &Theme,
) -> AnyElement {
    let aria_label = SharedString::from(navo_l10n::t!(
        "terminal-sync-to",
        folder = folder_name.as_ref()
    ));
    let tip = waiting_reason_text(reason, false);
    let glyph = match reason {
        SyncWait::Running(_) | SyncWait::Typed => IconName::LoaderCircle,
        SyncWait::NeedsIntegration | SyncWait::UnusualName => IconName::RefreshCw,
    };

    BaseButton::new("terminal-sync-button")
        .disabled(true)
        .focusable(false)
        .accessibility_label(aria_label)
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.sm)
        .h(px(SYNC_BTN_HEIGHT))
        .px(t.spacing.sm)
        .rounded(t.radii.md)
        .border_1()
        .border_dashed()
        .border_color(t.colors.line)
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(icon(glyph, px(SYNC_ICON_SIZE), t.colors.muted))
        .child(sync_button_label(folder_name, is_compact))
        .into_any_element()
}

fn sync_button_label(folder_name: SharedString, is_compact: bool) -> AnyElement {
    let text: SharedString = if is_compact {
        navo_l10n::tr("terminal-sync-short").into()
    } else {
        navo_l10n::t!("terminal-sync-to", folder = folder_name.as_ref()).into()
    };
    div()
        .min_w_0()
        .max_w(px(MAX_SYNC_BUTTON_LABEL_WIDTH))
        .whitespace_nowrap()
        .truncate()
        .child(text)
        .into_any_element()
}

fn render_waiting_reason(reason: &SyncWait, is_compact: bool, t: &Theme) -> AnyElement {
    let spoken = waiting_reason_text(reason, is_compact);
    let full_tip = waiting_reason_text(reason, false);
    let max_width = if is_compact {
        MAX_COMPACT_REASON_WIDTH
    } else {
        MAX_WAITING_REASON_WIDTH
    };
    div()
        .id("terminal-sync-reason")
        .role(Role::Status)
        .aria_label(spoken.clone())
        .test_support()
        .flex_shrink(1.)
        .min_w_0()
        .max_w(px(max_width))
        .overflow_hidden()
        .truncate()
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .tooltip(move |window, cx| Tooltip::new(full_tip.clone()).build(window, cx))
        .child(spoken)
        .into_any_element()
}

fn waiting_reason_text(reason: &SyncWait, is_compact: bool) -> SharedString {
    match reason {
        SyncWait::Running(cmd) if !cmd.is_empty() => {
            if is_compact {
                navo_l10n::t!("terminal-sync-wait-running-short", command = cmd.as_str()).into()
            } else {
                navo_l10n::t!("terminal-sync-wait-running", command = cmd.as_str()).into()
            }
        }
        SyncWait::Running(_) if is_compact => {
            navo_l10n::tr("terminal-sync-wait-running-generic-short").into()
        }
        SyncWait::Running(_) => navo_l10n::tr("terminal-sync-wait-running-generic").into(),
        SyncWait::Typed if is_compact => navo_l10n::tr("terminal-sync-wait-typed-short").into(),
        SyncWait::Typed => navo_l10n::tr("terminal-sync-wait-typed").into(),
        SyncWait::NeedsIntegration => navo_l10n::tr("terminal-sync-wait-integration").into(),
        SyncWait::UnusualName if is_compact => {
            navo_l10n::tr("terminal-sync-wait-unusual-short").into()
        }
        SyncWait::UnusualName => navo_l10n::tr("terminal-sync-wait-unusual").into(),
    }
}

fn folder_display_name(path: &Path) -> String {
    if let Some(name) = path.file_name() {
        let text = name.to_string_lossy();
        if !text.is_empty() {
            return text.into_owned();
        }
    }
    path.display().to_string()
}
