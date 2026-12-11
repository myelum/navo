use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use navo_ui::prelude::*;
use navo_ui::tokens::{ChromeTexture, ColorTheme, Mode};

use crate::gallery::{Gallery, PAGES, Page};
use crate::report;
use crate::rich_page::RICH_PAGES;
use crate::texture_audit::{mode_slug, strength_slug};

const SETTLE: Duration = Duration::from_millis(1500);
const MATRIX_SETTLE: Duration = Duration::from_millis(900);

fn grim(path: &Path) -> Result<(), String> {
    let status = Command::new("grim")
        .arg(path)
        .status()
        .map_err(|error| format!("running grim for {}: {error}", path.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("grim failed for {}: {status}", path.display()))
    }
}

fn file_name(page: Page, mode: Mode) -> String {
    let page = page.info().stem;
    format!("{page}-{}.png", mode_slug(mode))
}

pub struct Shot {
    pub window: AnyWindowHandle,
    pub gallery: Entity<Gallery>,
    pub dir: PathBuf,
    pub pages: Option<Vec<String>>,
}

/// One representative shot in the TX9 textured-theme gallery matrix capture.
pub struct MatrixShot {
    pub page: Page,
    pub palette: ColorTheme,
    pub mode: Mode,
    pub strength: ChromeTexture,
}

impl MatrixShot {
    /// Deterministic output filename encoding page, palette, mode, and strength.
    pub fn file_name(&self) -> String {
        format!(
            "{}-{}-{}-{}.png",
            self.page.info().stem,
            self.palette.toml(),
            mode_slug(self.mode),
            strength_slug(self.strength)
        )
    }
}

/// Representative desktop + 390 px shots covering all 4 new palettes, 1 legacy palette,
/// Light/Dark modes, and Off/Subtle/Rich texture strengths.
pub const REPRESENTATIVE_MATRIX_SHOTS: [MatrixShot; 16] = [
    MatrixShot {
        page: Page::ChromeTextures,
        palette: ColorTheme::PelagicTide,
        mode: Mode::Dark,
        strength: ChromeTexture::Off,
    },
    MatrixShot {
        page: Page::ChromeTextures,
        palette: ColorTheme::PelagicTide,
        mode: Mode::Dark,
        strength: ChromeTexture::Subtle,
    },
    MatrixShot {
        page: Page::ChromeTextures,
        palette: ColorTheme::PelagicTide,
        mode: Mode::Dark,
        strength: ChromeTexture::Rich,
    },
    MatrixShot {
        page: Page::ChromeTextures,
        palette: ColorTheme::PelagicTide,
        mode: Mode::Light,
        strength: ChromeTexture::Rich,
    },
    MatrixShot {
        page: Page::ChromeTextures,
        palette: ColorTheme::NordicSlate,
        mode: Mode::Dark,
        strength: ChromeTexture::Rich,
    },
    MatrixShot {
        page: Page::ChromeTextures,
        palette: ColorTheme::NordicSlate,
        mode: Mode::Light,
        strength: ChromeTexture::Rich,
    },
    MatrixShot {
        page: Page::ChromeTextures,
        palette: ColorTheme::VerdantArchive,
        mode: Mode::Dark,
        strength: ChromeTexture::Rich,
    },
    MatrixShot {
        page: Page::ChromeTextures,
        palette: ColorTheme::VerdantArchive,
        mode: Mode::Light,
        strength: ChromeTexture::Rich,
    },
    MatrixShot {
        page: Page::ChromeTextures,
        palette: ColorTheme::GlacierBrass,
        mode: Mode::Dark,
        strength: ChromeTexture::Rich,
    },
    MatrixShot {
        page: Page::ChromeTextures,
        palette: ColorTheme::GlacierBrass,
        mode: Mode::Light,
        strength: ChromeTexture::Rich,
    },
    MatrixShot {
        page: Page::ChromeTextures,
        palette: ColorTheme::OpenSea,
        mode: Mode::Dark,
        strength: ChromeTexture::Rich,
    },
    MatrixShot {
        page: Page::SettingsWindow1040,
        palette: ColorTheme::PelagicTide,
        mode: Mode::Dark,
        strength: ChromeTexture::Rich,
    },
    MatrixShot {
        page: Page::SettingsWindow1040,
        palette: ColorTheme::PelagicTide,
        mode: Mode::Light,
        strength: ChromeTexture::Rich,
    },
    MatrixShot {
        page: Page::SettingsWindow390,
        palette: ColorTheme::VerdantArchive,
        mode: Mode::Dark,
        strength: ChromeTexture::Rich,
    },
    MatrixShot {
        page: Page::SettingsWindow390,
        palette: ColorTheme::GlacierBrass,
        mode: Mode::Light,
        strength: ChromeTexture::Rich,
    },
    MatrixShot {
        page: Page::Palettes,
        palette: ColorTheme::PelagicTide,
        mode: Mode::Dark,
        strength: ChromeTexture::Off,
    },
];

fn drive(window: AnyWindowHandle, gallery: &Entity<Gallery>, cx: &mut App) {
    let _ = window.update(cx, |_, window, cx| {
        gallery.update(cx, |gallery, cx| {
            gallery.focus_sample(window, cx);
            gallery.drive_sample(window, cx);
        });
    });
}

fn shots(pages: Option<&[String]>) -> impl Iterator<Item = (Page, Mode)> {
    PAGES
        .iter()
        .filter(move |info| pages.is_none_or(|stems| stems.iter().any(|stem| stem == info.stem)))
        .flat_map(|info| [Mode::Light, Mode::Dark].map(|mode| (info.page, mode)))
}

pub fn capture(shot: Shot, failed: Arc<AtomicBool>, cx: &mut App) {
    let Shot {
        window,
        gallery,
        dir,
        pages,
    } = shot;
    cx.spawn(async move |cx| {
        let mut errors = Vec::new();
        for (page, mode) in shots(pages.as_deref()) {
            gallery.update(cx, |gallery, cx| {
                gallery.set_page(page, cx);
                gallery.set_mode(mode, cx);
            });
            cx.background_executor().timer(SETTLE).await;
            if mode == Mode::Light
                && (matches!(
                    page,
                    Page::Tree
                        | Page::Table
                        | Page::MemoryDrawers
                        | Page::ElfDrawers
                        | Page::TraceDrawers
                        | Page::MapDrawers
                        | Page::MapUnread
                        | Page::PdfDrawers
                        | Page::MouseMarks
                ) || RICH_PAGES.iter().any(|(shown, ..)| *shown == page))
            {
                cx.update(|cx| drive(window, &gallery, cx));
                cx.background_executor().timer(SETTLE).await;
            }
            let path = dir.join(file_name(page, mode));
            let shot = cx
                .background_executor()
                .spawn(async move { grim(&path) })
                .await;
            errors.extend(shot.err());
        }
        for error in &errors {
            report(error);
        }
        failed.store(!errors.is_empty(), Ordering::SeqCst);
        cx.update(|cx| cx.quit());
    })
    .detach();
}

/// Captures [`REPRESENTATIVE_MATRIX_SHOTS`] into `dir`, switching palette, mode, and strength live.
pub fn capture_texture_matrix(
    gallery: Entity<Gallery>,
    dir: PathBuf,
    failed: Arc<AtomicBool>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        let mut errors = Vec::new();
        if let Err(error) = std::fs::create_dir_all(&dir) {
            report(&format!("creating {}: {error}", dir.display()));
            failed.store(true, Ordering::SeqCst);
            cx.update(|cx| cx.quit());
            return;
        }
        for item in &REPRESENTATIVE_MATRIX_SHOTS {
            gallery.update(cx, |gallery, cx| {
                gallery.set_page(item.page, cx);
                gallery.set_theme_combo(item.palette, item.mode, item.strength, cx);
            });
            cx.background_executor().timer(MATRIX_SETTLE).await;
            let path = dir.join(item.file_name());
            let shot = cx
                .background_executor()
                .spawn(async move { grim(&path) })
                .await;
            errors.extend(shot.err());
        }
        for error in &errors {
            report(error);
        }
        failed.store(!errors.is_empty(), Ordering::SeqCst);
        cx.update(|cx| cx.quit());
    })
    .detach();
}
