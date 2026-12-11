use proptest::collection::btree_map;
use proptest::option;
use proptest::prelude::*;

use super::*;

const TEXT: &str = "[^\\p{Cc}]{0,24}";

fn appearance() -> impl Strategy<Value = Appearance> {
    let mode = prop_oneof![
        Just(ThemeMode::System),
        Just(ThemeMode::Light),
        Just(ThemeMode::Dark)
    ];
    let density = prop_oneof![
        Just(Density::Compact),
        Just(Density::Normal),
        Just(Density::Comfortable)
    ];
    let hints = prop_oneof![
        Just(ModifierHints::All),
        Just(ModifierHints::Fkeys),
        Just(ModifierHints::Off)
    ];
    let color_theme = prop_oneof![
        Just(ColorTheme::OpenSea),
        Just(ColorTheme::RedBill),
        Just(ColorTheme::BlackCap),
        Just(ColorTheme::FineMesh),
        Just(ColorTheme::Grain),
        Just(ColorTheme::InkAndAmber),
        Just(ColorTheme::PelagicTide),
        Just(ColorTheme::NordicSlate),
        Just(ColorTheme::VerdantArchive),
        Just(ColorTheme::GlacierBrass),
    ];
    let chrome_texture = prop_oneof![
        Just(ChromeTexture::Off),
        Just(ChromeTexture::Subtle),
        Just(ChromeTexture::Rich),
    ];
    let looks = (
        mode,
        color_theme,
        chrome_texture,
        TEXT,
        TEXT,
        TEXT,
        any::<u16>(),
        density,
    );
    (looks, hints, any::<u16>()).prop_map(
        |(
            (mode, color_theme, chrome_texture, light_theme, dark_theme, font, font_size, density),
            modifier_hints,
            modifier_hints_delay_ms,
        )| Appearance {
            mode,
            color_theme,
            chrome_texture,
            light_theme,
            dark_theme,
            font,
            font_size,
            ui_scale: 100,
            density,
            modifier_hints,
            modifier_hints_delay_ms,
        },
    )
}

fn files() -> impl Strategy<Value = Files> {
    let sort = prop_oneof![
        Just(SortKey::Name),
        Just(SortKey::Size),
        Just(SortKey::Date),
        Just(SortKey::Kind)
    ];
    let size_mode = prop_oneof![Just(SizeMode::Apparent), Just(SizeMode::OnDisk)];
    (any::<[bool; 5]>(), sort, size_mode).prop_map(
        |([hidden, system, folders, descending, measure_shown_folders], sort, size_mode)| Files {
            hidden_files: if hidden {
                HiddenFiles::Hidden
            } else {
                HiddenFiles::Shown
            },
            show_system: system,
            folders_first: folders,
            sort,
            sort_descending: descending,
            size_mode,
            measure_shown_folders,
            drop_confirm: DropConfirm::default(),
            rename_log: false,
        },
    )
}

fn automotive() -> impl Strategy<Value = Automotive> {
    let preset = prop_oneof![
        Just(ViewPreset::Simple),
        Just(ViewPreset::Rich),
        Just(ViewPreset::Custom)
    ];
    (preset, any::<[bool; 6]>()).prop_map(
        |(
            preset,
            [
                inspector,
                memory_strip,
                charts,
                row_bars,
                usage_bars,
                who_uses,
            ],
        )| Automotive {
            modules: vec!["Com".to_owned(), "Dio_Cfg".to_owned()],
            view: AutomotiveView {
                preset,
                inspector,
                memory_strip,
                charts,
                row_bars,
                usage_bars,
                who_uses,
            },
        },
    )
}

fn window() -> impl Strategy<Value = WindowSettings> {
    (any::<[bool; 14]>(), any::<[u16; 3]>()).prop_map(|(flags, widths)| {
        let [
            tabs_with_one,
            path_bar,
            drive_button,
            title_search,
            fkey_bar,
            button_bar,
            button_bar_names,
            icons,
            ext_column,
            size_column,
            date_column,
            free_space,
            marked_totals,
            contents,
        ] = flags;
        let [ext_width, size_width, date_width] = widths;
        WindowSettings {
            view: WindowView {
                tabs_with_one,
                path_bar,
                drive_button,
                title_search,
                fkey_bar,
                button_bar,
                button_bar_names,
                icons,
                ext_column,
                size_column,
                date_column,
                free_space,
                marked_totals,
                contents,
                ext_width,
                size_width,
                date_width,
            },
        }
    })
}

fn viewers() -> impl Strategy<Value = (TextViewer, ImageViewer, Automotive, CopySettings)> {
    let syntax = prop_oneof![
        Just(crate::settings::view::SyntaxThemeChoice::OxidisedIron),
        Just(crate::settings::view::SyntaxThemeChoice::Mocha)
    ];
    let text =
        (any::<[bool; 2]>(), syntax).prop_map(|([line_numbers, line_ends], syntax_theme)| {
            TextViewer {
                view: TextView {
                    line_numbers,
                    line_ends,
                    syntax_theme,
                },
            }
        });
    let image = any::<bool>().prop_map(|details| ImageViewer {
        view: ImageView { details },
    });
    let copy =
        prop_oneof![Just(CopyMode::Auto), Just(CopyMode::Standard)].prop_map(|mode| CopySettings {
            mode,
            ..CopySettings::default()
        });
    (text, image, automotive(), copy)
}

fn markdown_and_preview() -> impl Strategy<Value = (MarkdownViewer, PreviewViewer)> {
    let markdown = any::<bool>().prop_map(|preview_split| MarkdownViewer {
        view: MarkdownView { preview_split },
    });
    let preview = (any::<[bool; 4]>(), 280u16..=560).prop_map(
        |([type_bars, largest_files, inspector, inspector_properties], inspector_width)| {
            PreviewViewer {
                inspector,
                inspector_width,
                inspector_properties,
                view: PreviewView {
                    type_bars,
                    largest_files,
                },
            }
        },
    );
    (markdown, preview)
}

fn selection() -> impl Strategy<Value = SelectionSettings> {
    (any::<[bool; 2]>(), any::<bool>()).prop_map(|([space, patterns], windows)| SelectionSettings {
        space_measures_folders: space,
        patterns_select_folders: patterns,
        right_button: if windows {
            RightButton::Windows
        } else {
            RightButton::TotalCommander
        },
    })
}

fn editor_tool_command() -> impl Strategy<Value = EditorToolCommand> {
    let output = prop_oneof![
        Just(ToolOutputFormat::Auto),
        Just(ToolOutputFormat::Json),
        Just(ToolOutputFormat::Line),
    ];
    let exe = "[a-zA-Z0-9/_.-]{1,20}";
    let args = proptest::collection::vec(TEXT, 0..4);
    let timeout_ms = option::of(MIN_TOOL_TIMEOUT_MS..=MAX_TOOL_TIMEOUT_MS);
    (exe, args, output, timeout_ms).prop_map(|(exe, args, output, timeout_ms)| EditorToolCommand {
        exe,
        args,
        output,
        timeout_ms,
    })
}

fn editor() -> impl Strategy<Value = Editor> {
    let folder = "[a-zA-Z0-9/_.-]{1,20}";
    let ext = "[a-z][a-z0-9_-]{0,6}";
    let tools_entry = (
        option::of(editor_tool_command()),
        option::of(editor_tool_command()),
    )
        .prop_map(|(lint, format)| EditorTools { lint, format });
    let lsp_server = (
        any::<bool>(),
        TEXT,
        proptest::collection::vec(TEXT, 0..3),
        option::of(TEXT),
    )
        .prop_map(|(enabled, command, args, language_id)| LspServerConfig {
            enabled,
            command,
            args,
            language_id,
        });
    (
        option::of(TEXT),
        proptest::collection::vec(folder, 0..3),
        btree_map(ext, tools_entry, 0..3),
        btree_map("[a-z]{1,6}", lsp_server, 0..3),
    )
        .prop_map(|(path, trusted_folders, tools, lsp)| Editor {
            path,
            trusted_folders,
            tools,
            lsp,
        })
}

pub(super) fn settings() -> impl Strategy<Value = Settings> {
    let selection = selection();
    let terminal = (TEXT, option::of(TEXT)).prop_map(|(provider, command)| Terminal {
        provider,
        command,
        ..Terminal::default()
    });
    let modules = btree_map(TEXT, any::<bool>(), 0..4).prop_map(|entries| {
        let mut modules = Modules::default();
        for (id, enabled) in entries {
            modules.set(id, enabled);
        }
        modules
    });
    let experimental = btree_map(TEXT, any::<bool>(), 0..4);
    let editor = editor();
    (
        appearance(),
        files(),
        selection,
        (
            terminal,
            editor,
            window(),
            viewers(),
            markdown_and_preview(),
        ),
        (modules, experimental),
    )
        .prop_map(
            |(
                appearance,
                files,
                selection,
                (terminal, editor, window, (text, image, automotive, copy), (markdown, preview)),
                (modules, experimental),
            )| Settings {
                appearance,
                files,
                selection,
                terminal,
                editor,
                window,
                text,
                image,
                markdown,
                preview,
                copy,
                automotive,
                modules,
                experimental,
                ..Settings::default()
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn settings_survive_to_toml_then_parse(settings in settings()) {
        let text = to_toml(&settings);
        prop_assert_eq!(parse(&text).unwrap(), (settings, Vec::new()));
    }
}

#[test]
fn inspector_defaults_are_used_when_keys_are_missing() {
    for text in ["", "[preview.view]\ntype-bars = false\n"] {
        let (settings, unknown) = parse(text).unwrap();
        assert!(unknown.is_empty());
        assert!(!settings.preview.inspector);
        assert_eq!(settings.preview.inspector_width, 360);
        assert!(settings.preview.inspector_properties);
    }
}

#[test]
fn inspector_width_is_clamped_when_parsed() {
    for (width, expected) in [
        (0, 280),
        (279, 280),
        (280, 280),
        (420, 420),
        (560, 560),
        (561, 560),
        (u16::MAX, 560),
    ] {
        let text = format!("[preview]\ninspector-width = {width}\n");
        let (settings, unknown) = parse(&text).unwrap();
        assert!(unknown.is_empty());
        assert_eq!(settings.preview.inspector_width, expected);
    }
}
