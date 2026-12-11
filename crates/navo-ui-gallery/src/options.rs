use std::path::PathBuf;

use navo_ui::tokens::{ChromeTexture, ColorTheme};

use crate::pages::PAGES;
use crate::texture_audit::{parse_palette, parse_texture};

pub const USAGE: &str = "usage: navo-ui-gallery [--screenshot <dir> [--pages <stem,stem,...>]] [--palette <id>] [--texture <off|subtle|rich>] [--contrast-json <path>] [--texture-matrix <dir>]";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub screenshot_dir: Option<PathBuf>,
    pub pages: Option<Vec<String>>,
    pub palette: Option<ColorTheme>,
    pub texture: Option<ChromeTexture>,
    pub contrast_json: Option<PathBuf>,
    pub texture_matrix_dir: Option<PathBuf>,
}

pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut options = Options::default();
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--screenshot" => {
                let dir = args.next().ok_or("--screenshot needs a directory")?;
                options.screenshot_dir = Some(PathBuf::from(dir));
            }
            "--pages" => {
                let list = args.next().ok_or("--pages needs a list of page stems")?;
                options.pages = Some(parse_pages(&list)?);
            }
            "--palette" => {
                let id = args.next().ok_or("--palette needs a palette id")?;
                options.palette = Some(parse_palette(&id)?);
            }
            "--texture" => {
                let id = args.next().ok_or("--texture needs off, subtle, or rich")?;
                options.texture = Some(parse_texture(&id)?);
            }
            "--contrast-json" => {
                let path = args.next().ok_or("--contrast-json needs a file path")?;
                options.contrast_json = Some(PathBuf::from(path));
            }
            "--texture-matrix" => {
                let dir = args.next().ok_or("--texture-matrix needs a directory")?;
                options.texture_matrix_dir = Some(PathBuf::from(dir));
            }
            _ => return Err(format!("unknown argument {flag}")),
        }
    }
    if options.pages.is_some() && options.screenshot_dir.is_none() {
        return Err("--pages needs --screenshot".to_string());
    }
    if options.screenshot_dir.is_some() && options.texture_matrix_dir.is_some() {
        return Err("--screenshot and --texture-matrix cannot be combined".to_string());
    }
    Ok(options)
}

fn parse_pages(list: &str) -> Result<Vec<String>, String> {
    let stems: Vec<String> = list.split(',').map(str::to_string).collect();
    let unknown: Vec<&str> = stems
        .iter()
        .map(String::as_str)
        .filter(|stem| !PAGES.iter().any(|info| info.stem == *stem))
        .collect();
    if unknown.is_empty() {
        Ok(stems)
    } else {
        Err(format!("unknown page {}", unknown.join(", ")))
    }
}
