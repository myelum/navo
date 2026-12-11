#![forbid(unsafe_code)]

pub mod activity;
pub mod activity_strip;
pub mod app_menu;
pub mod browser;
pub mod clip_palette;
pub mod command_center;
pub mod commands;
pub mod crash_notice;
pub mod drag;
pub mod file_list;
pub mod find_results;
pub mod fkey_bar;
pub mod git;
pub mod job_card;
pub mod job_row;
pub mod modifier_hints;
pub mod multi_rename;
mod name_match;
pub mod pane_chrome;
#[cfg(feature = "tester")]
pub mod perf;
#[cfg(not(feature = "tester"))]
#[path = "perf_off.rs"]
pub mod perf;
pub mod primitives;
pub mod prompt_dialog;
pub mod recently_deleted;
pub mod rename;
pub mod settings;
pub mod setup;
pub mod shortcuts;
pub mod side_sheet;
pub mod status_bar;
pub mod syntax_rules;
pub mod terminal;
pub mod window_view;

#[cfg(any(test, feature = "test-support"))]
pub use window_view::test_support;
#[cfg(test)]
mod syntax_lexer_tests;
#[cfg(test)]
use sidewise_kit::test_pointer;
#[cfg(test)]
mod test_window;

pub use commands::kit_keys;
pub use gpui_kit::open_window;
pub use gpui_kit::prelude::FluentBuilder;
pub use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext, Bounds, ClickEvent, Context, Div, ElementId,
    Entity, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, Render, SharedString, StatefulInteractiveElement, Styled,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, relative, size,
};
pub use sidewise_kit::format;
pub use sidewise_kit::title_bar::{BrandMark, HeaderSearch, NavoTitleBar, window_options};
pub use sidewise_kit::{Assets, UiError, application, init};
pub(crate) use sidewise_kit::{assets, dialog_focus, host_os};
pub use sidewise_kit::{
    chrome_texture, confirm_dialog, context_menu, kit_probe, languages, prelude, title_bar, tokens,
};
pub use sidewise_ui::{compare_diff, compare_keys, compare_list, compare_visible, list_actions};
pub use window_view::viewer_sdk;
