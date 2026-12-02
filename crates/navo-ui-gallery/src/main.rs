#![forbid(unsafe_code)]

mod automotive_sample;
mod bars_page;
mod clip_palette_page;
mod clip_sample;
mod columns_page;
mod command_center_page;
mod compare_diff_page;
mod compare_diff_parts;
mod compare_diff_sample;
mod compare_gutter_sample;
mod compare_page;
mod drag_page;
mod drives_page;
mod gallery;
mod git_badges_page;
mod git_menu_page;
mod image_sample;
mod job_sample;
mod kept_page;
mod kinds_page;
mod map_sample;
mod menu_page;
mod menu_sample;
mod mouse_page;
mod multi_rename_page;
mod multi_rename_preview_page;
mod multi_rename_tool_page;
mod operate_page;
mod options;
mod pages;
mod palettes_page;
mod pane_page;
mod pane_sample;
mod pdf_sample;
mod recent_page;
mod rich_page;
mod rich_sample;
mod screenshot;
mod sections;
mod settings_sample;
mod setup_page;
mod sheet_sample;
mod shortcuts_sample;
mod strip_page;
mod structured_sample;
mod terminal_page;
mod tokens_page;
mod tokens_sample;
mod tray_page;
mod treemap_page;
mod viewer_menu_page;
mod viewer_sample;
mod window_page;
mod window_samples;

#[cfg(test)]
mod tests;

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gallery::Gallery;
use navo_ui::prelude::*;
use navo_ui::tokens::Mode;

#[allow(
    clippy::print_stderr,
    reason = "the gallery reports failures on the terminal"
)]
fn report(message: &str) {
    eprintln!("{message}");
}

fn window_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(1280.), px(720.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        app_id: Some("navo-gallery".into()),
        ..navo_ui::window_options("Navo components")
    }
}

fn main() -> ExitCode {
    let options = match options::parse_args(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            report(&format!("{message}\n{}", options::USAGE));
            return ExitCode::from(2);
        }
    };
    let failed = Arc::new(AtomicBool::new(false));
    let run_failed = failed.clone();
    navo_ui::application().run(move |cx| {
        if let Err(error) = navo_ui::init(Mode::Light, cx) {
            report(&error.to_string());
        }
        navo_ui::clip_palette::bind_keys(cx);
        navo_ui::kit_keys::bind_confirm_dialog(cx);
        navo_ui::prompt_dialog::bind_keys(cx);
        navo_ui::kit_keys::bind_context_menu(cx);
        navo_ui::pane_chrome::bind_keys(cx);
        navo_ui::window_view::bind_viewer_keys(cx);
        navo_ui_automotive::bind_keys(cx);
        let opened = navo_ui::open_window(window_options(cx), cx, |window, cx| {
            cx.new(|cx| Gallery::new(Mode::Light, window, cx))
        });
        let pages = options.pages;
        match (opened, options.screenshot_dir) {
            (Err(error), _) => {
                report(&format!("could not open the gallery window: {error:#}"));
                run_failed.store(true, Ordering::SeqCst);
                cx.quit();
            }
            (Ok((window, gallery)), Some(dir)) => {
                let shot = screenshot::Shot {
                    window,
                    gallery,
                    dir,
                    pages,
                };
                screenshot::capture(shot, run_failed, cx);
            }
            (Ok(_), None) => {}
        }
    });
    if failed.load(Ordering::SeqCst) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
