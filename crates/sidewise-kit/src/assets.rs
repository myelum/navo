use std::borrow::Cow;
use std::sync::OnceLock;

use gpui_kit::assets::{Assets as KitAssets, icon_assets};
use gpui_kit::{App, AssetSource, Global, SharedString};

use crate::UiError;

macro_rules! font {
    ($file:literal) => {
        Cow::Borrowed(
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/fonts/",
                $file,
                ".ttf"
            ))
            .as_slice(),
        )
    };
}

icon_assets!(
    NavoIcons,
    [
        Activity,
        AppWindow,
        ArrowDownToLine,
        ArrowRight,
        ArrowUp,
        ArrowUpDown,
        ArrowUpFromLine,
        BookOpen,
        Brackets,
        CaseSensitive,
        ChevronDown,
        ChevronLeft,
        ChevronRight,
        CircleDashed,
        CircleDot,
        CircleQuestionMark,
        CircuitBoard,
        Clipboard,
        ClipboardPaste,
        Cloud,
        CodeXml,
        Columns2,
        Columns3,
        Command,
        Contrast,
        Copy,
        Cpu,
        Database,
        Diff,
        Disc,
        EyeOff,
        FileArchive,
        FileBraces,
        FileCode,
        FileCog,
        FileImage,
        FileKey,
        FileMusic,
        FilePen,
        FilePlay,
        FilePlus,
        FileSpreadsheet,
        FileTerminal,
        FileText,
        FileType,
        Files,
        Folder,
        FolderInput,
        FolderPlus,
        GitBranch,
        GitCommitHorizontal,
        GitCompare,
        HardDrive,
        Keyboard,
        Layers,
        LayoutGrid,
        Link,
        List,
        ListOrdered,
        Lock,
        Map,
        MemoryStick,
        MousePointer,
        Network,
        PanelLeft,
        Pencil,
        Pin,
        Plus,
        Power,
        Presentation,
        Regex,
        RefreshCw,
        Replace,
        RotateCcw,
        RotateCcwClock,
        Rows3,
        Search,
        Shield,
        SlidersHorizontal,
        SquareChevronRight,
        SquareMenu,
        SquarePlus,
        SquareTerminal,
        Trash,
        TriangleAlert,
        Type,
        Usb,
        Wrench,
        X,
    ]
);

/// The two leaves of the folder mark, tinted separately; see `primitives::folder_icon`.
pub(crate) const FOLDER_BACK: &str = "navo/folder-back.svg";
pub(crate) const FOLDER_FRONT: &str = "navo/folder-front.svg";

fn own_icon(path: &str) -> Option<&'static [u8]> {
    match path {
        FOLDER_BACK => Some(include_bytes!("../icons/folder-back.svg")),
        FOLDER_FRONT => Some(include_bytes!("../icons/folder-front.svg")),
        _ => None,
    }
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = own_icon(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        match NavoIcons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => KitAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut names = NavoIcons.list(path)?;
        names.extend(KitAssets.list(path)?);
        Ok(names)
    }
}

pub fn load_fonts(cx: &mut App) -> Result<(), UiError> {
    let fonts = vec![
        font!("Inter-Regular"),
        font!("Inter-Medium"),
        font!("Inter-SemiBold"),
        font!("Inter-Bold"),
        font!("SpaceGrotesk-SemiBold"),
    ];
    cx.text_system()
        .add_fonts(fonts)
        .map_err(|error| UiError::Fonts(format!("{error:#}")))?;
    cx.set_global(MonoFonts::default());
    Ok(())
}

#[derive(Default)]
struct MonoFonts(OnceLock<Result<(), UiError>>);

impl Global for MonoFonts {}

pub fn load_mono_fonts(cx: &App) {
    let Some(fonts) = cx.try_global::<MonoFonts>() else {
        return;
    };
    let _ = fonts.0.get_or_init(|| {
        cx.text_system()
            .add_fonts(vec![
                font!("JetBrainsMono-Regular"),
                font!("JetBrainsMono-Medium"),
                font!("JetBrainsMono-SemiBold"),
                font!("JetBrainsMono-Bold"),
            ])
            .map_err(|error| {
                tracing::error!(%error, "loading bundled monospace fonts failed");
                UiError::Fonts(format!("{error:#}"))
            })
    });
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    #[cfg_attr(windows, ignore = "the headless Windows platform has no text system")]
    fn bundled_fonts_register_the_expected_families(cx: &mut TestAppContext) {
        let platform = gpui_kit::platform::current_platform(true);
        let cx = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            platform.text_system(),
        );
        cx.update(|cx| {
            super::load_fonts(cx).expect("bundled fonts load");
            assert!(cx.global::<super::MonoFonts>().0.get().is_none());
            super::load_mono_fonts(cx);
            assert!(
                cx.global::<super::MonoFonts>()
                    .0
                    .get()
                    .is_some_and(Result::is_ok)
            );
            let families = cx.text_system().all_font_names();
            for family in ["Inter", "Space Grotesk", "JetBrains Mono"] {
                assert!(families.iter().any(|name| name == family), "{families:?}");
            }
            assert!(!families.iter().any(|name| name == "Archivo"));
        });
    }
}
