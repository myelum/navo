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
mod texture_audit;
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
#[cfg(test)]
mod texture_matrix_tests;

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gallery::Gallery;
use navo_ui::prelude::*;
use navo_ui::tokens::{ChromeTexture, ColorTheme, Mode};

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

fn write_contrast_report(path: &Path) -> Result<(), String> {
    let report = texture_audit::evaluate_matrix();
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("creating {}: {error}", parent.display()))?;
    }
    std::fs::write(path, report.to_json())
        .map_err(|error| format!("writing {}: {error}", path.display()))?;
    if !report.passed() {
        return Err(format!(
            "contrast matrix failed: light text {:.2}:1 ({}), dark text {:.2}:1 ({}), light ctrl {:.2}:1 ({}), dark ctrl {:.2}:1 ({})",
            report.min_light_text,
            report.worst_light_text,
            report.min_dark_text,
            report.worst_dark_text,
            report.min_light_control,
            report.worst_light_control,
            report.min_dark_control,
            report.worst_dark_control,
        ));
    }
    Ok(())
}

fn main() -> ExitCode {
    let options = match options::parse_args(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            report(&format!("{message}\n{}", options::USAGE));
            return ExitCode::from(2);
        }
    };
    let json_path = options.contrast_json.clone().or_else(|| {
        options
            .texture_matrix_dir
            .as_ref()
            .map(|dir| dir.join("contrast-minima.json"))
    });
    if let Some(path) = json_path {
        if let Err(error) = write_contrast_report(&path) {
            report(&error);
            return ExitCode::FAILURE;
        }
        if options.screenshot_dir.is_none() && options.texture_matrix_dir.is_none() {
            return ExitCode::SUCCESS;
        }
    }
    let initial_palette = options.palette.unwrap_or(ColorTheme::OpenSea);
    let initial_texture = options.texture.unwrap_or(ChromeTexture::Off);
    let failed = Arc::new(AtomicBool::new(false));
    let run_failed = failed.clone();
    navo_ui::application().run(move |cx| {
        if let Err(error) = navo_ui::init(Mode::Light, cx) {
            report(&error.to_string());
        }
        texture_audit::apply_theme_combo(initial_palette, Mode::Light, initial_texture, cx);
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
        match (opened, options.screenshot_dir, options.texture_matrix_dir) {
            (Err(error), _, _) => {
                report(&format!("could not open the gallery window: {error:#}"));
                run_failed.store(true, Ordering::SeqCst);
                cx.quit();
            }
            (Ok((window, gallery)), Some(dir), None) => {
                let shot = screenshot::Shot {
                    window,
                    gallery,
                    dir,
                    pages,
                };
                screenshot::capture(shot, run_failed, cx);
            }
            (Ok((_, gallery)), None, Some(dir)) => {
                screenshot::capture_texture_matrix(gallery, dir, run_failed, cx);
            }
            (Ok(_), _, _) => {}
        }
    });
    if failed.load(Ordering::SeqCst) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
