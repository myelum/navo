use super::*;

#[test]
fn appearance_defaults() {
    let a = Settings::default().appearance;
    assert_eq!(a.mode, ThemeMode::System);
    assert_eq!(a.color_theme, ColorTheme::OpenSea);
    assert_eq!(a.chrome_texture, ChromeTexture::Subtle);
    assert_eq!(a.light_theme, "Navo Light");
    assert_eq!(a.dark_theme, "Navo Dark");
    assert_eq!(a.font, "Inter");
    assert_eq!(a.font_size, 13);
    assert_eq!(a.density, Density::Normal);
    assert_eq!(a.modifier_hints, ModifierHints::All);
    assert_eq!(a.modifier_hints_delay_ms, 400);
}

#[test]
fn modifier_hints_read_their_three_values_and_the_delay() {
    for (text, hints) in [
        ("all", ModifierHints::All),
        ("fkeys", ModifierHints::Fkeys),
        ("off", ModifierHints::Off),
    ] {
        let toml =
            format!("[appearance]\nmodifier-hints = \"{text}\"\nmodifier-hints-delay-ms = 650\n");
        let (settings, unknown) = crate::parse_settings(&toml).unwrap();
        assert!(unknown.is_empty());
        assert_eq!(settings.appearance.modifier_hints, hints);
        assert_eq!(settings.appearance.modifier_hints_delay_ms, 650);
    }
}

#[test]
fn alt_f7_opens_reads_palette_and_classic() {
    let (settings, unknown) =
        crate::parse_settings("[search]\nalt-f7-opens = \"classic\"\n").unwrap();
    assert!(unknown.is_empty());
    assert_eq!(settings.search.alt_f7_opens, AltF7Opens::Classic);
    assert_eq!(Settings::default().search.alt_f7_opens, AltF7Opens::Palette);
}

#[test]
fn files_defaults() {
    let f = Settings::default().files;
    assert_eq!(f.hidden_files, HiddenFiles::Shown);
    assert!(!f.show_system);
    assert!(f.folders_first);
    assert_eq!(f.sort, SortKey::Name);
    assert_eq!(f.size_mode, crate::SizeMode::Apparent);
    assert!(!f.measure_shown_folders);
    assert!(!f.sort_descending);
    assert_eq!(f.drop_confirm, DropConfirm::Never);
}

#[test]
fn selection_defaults() {
    let s = Settings::default().selection;
    assert!(s.space_measures_folders);
    assert!(!s.patterns_select_folders);
    assert_eq!(s.right_button, crate::RightButton::TotalCommander);
}

#[test]
fn terminal_defaults() {
    let t = Settings::default().terminal;
    assert_eq!(t.provider, "system");
    assert_eq!(t.command, None);
    assert_eq!(t.shell, "");
    assert_eq!(t.start_in, TerminalStart::Pane);
    assert!(t.prompt_marks);
    assert_eq!(t.font, "JetBrains Mono");
    assert_eq!(t.font_size, 13);
    assert_eq!(t.line_height, LineHeight::default());
    assert_eq!(t.cursor, TerminalCursor::Block);
    assert!(t.blink);
    assert_eq!(t.scheme, TerminalScheme::Navo);
    assert!(t.keep_readable);
    assert_eq!(t.opacity, 100);
    assert_eq!(t.padding, 8);
    assert_eq!(t.drawer_height, 40);
    assert_eq!(t.side_width, 440);
    assert_eq!(t.scrollback, 10_000);
    assert!(!t.copy_on_select);
    assert!(t.ctrl_c_copies);
    assert_eq!(t.bell, TerminalBell::Tab);
}

#[test]
fn line_height_reads_a_tenth_and_refuses_an_out_of_range_value() {
    let (settings, _) = crate::parse_settings("[terminal]\nline-height = 1.4\n").unwrap();
    assert_eq!(settings.terminal.line_height, LineHeight::DEFAULT);
    let (settings, _) = crate::parse_settings("[terminal]\nline-height = 2.0\n").unwrap();
    assert_eq!(settings.terminal.line_height.tenths(), 20);
    assert!(crate::parse_settings("[terminal]\nline-height = 0.1\n").is_err());
    assert!(crate::parse_settings("[terminal]\nline-height = 3.0\n").is_err());
}

#[test]
fn an_old_terminal_file_gets_every_module_default() {
    let old = "[terminal]\nprovider = \"windows-terminal\"\n";
    let (settings, unknown) = crate::parse_settings(old).unwrap();
    assert!(unknown.is_empty());
    let t = settings.terminal;
    assert_eq!(t.provider, "windows-terminal");
    assert_eq!(t.shell, "");
    assert_eq!(t.start_in, TerminalStart::Pane);
    assert!(t.prompt_marks);
    assert_eq!(t.font, "JetBrains Mono");
    assert_eq!(t.font_size, 13);
    assert_eq!(t.line_height, LineHeight::default());
    assert_eq!(t.cursor, TerminalCursor::Block);
    assert!(t.blink);
    assert_eq!(t.scheme, TerminalScheme::Navo);
    assert!(t.keep_readable);
    assert_eq!(t.opacity, 100);
    assert_eq!(t.padding, 8);
    assert_eq!(t.drawer_height, 40);
    assert_eq!(t.side_width, 440);
    assert_eq!(t.scrollback, 10_000);
    assert!(!t.copy_on_select);
    assert!(t.ctrl_c_copies);
    assert_eq!(t.bell, TerminalBell::Tab);
}

#[test]
fn experimental_defaults_to_empty() {
    assert!(Settings::default().experimental.is_empty());
}

#[test]
fn no_editor_is_chosen_by_default() {
    assert_eq!(Settings::default().editor.path, None);
}

#[test]
fn a_chosen_editor_round_trips_through_toml() {
    let mut settings = Settings::default();
    settings.editor.path = Some(r"C:\Program Files\Notepad++\notepad++.exe".to_owned());
    let text = crate::settings_to_toml(&settings);
    let (back, unknown) = crate::parse_settings(&text).unwrap();
    assert!(unknown.is_empty());
    assert_eq!(back.editor, settings.editor);
}

#[test]
fn editor_lsp_is_off_by_default_and_round_trips_per_extension() {
    assert!(Settings::default().editor.lsp.is_empty());
    assert!(Settings::default().editor.lsp_for_extension("rs").is_none());

    let toml = concat!(
        "[editor.lsp.rs]\n",
        "enabled = true\n",
        "command = \"/usr/bin/rust-analyzer\"\n",
        "args = [\"--log-file\", \"/tmp/ra.log\"]\n",
        "language-id = \"rust\"\n",
        "\n",
        "[editor.lsp.py]\n",
        "enabled = false\n",
        "command = \"/usr/bin/pylsp\"\n",
    );
    let (parsed, unknown) = crate::parse_settings(toml).unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    let rs = parsed.editor.lsp_for_extension(".RS").expect("enabled rs");
    assert_eq!(rs.command, "/usr/bin/rust-analyzer");
    assert_eq!(rs.args, ["--log-file", "/tmp/ra.log"]);
    assert_eq!(rs.language_id.as_deref(), Some("rust"));
    assert!(parsed.editor.lsp_for_extension("py").is_none());
    assert!(parsed.editor.lsp_for_extension("go").is_none());

    let serialized = crate::settings_to_toml(&parsed);
    let (back, unknown_back) = crate::parse_settings(&serialized).unwrap();
    assert!(unknown_back.is_empty(), "{unknown_back:?}");
    assert_eq!(back.editor.lsp, parsed.editor.lsp);
}

#[test]
fn editor_lsp_rejects_nul_and_overlong_args() {
    let nul =
        "[editor.lsp.rs]\nenabled = true\ncommand = \"/usr/bin/ra\"\nargs = [\"bad\\u0000arg\"]\n";
    assert!(crate::parse_settings(nul).is_err());

    let long = "a".repeat(crate::MAX_TOOL_ARG_LEN + 1);
    let overlong = format!(
        "[editor.lsp.rs]\nenabled = true\ncommand = \"/usr/bin/ra\"\nargs = [\"{long}\"]\n"
    );
    assert!(crate::parse_settings(&overlong).is_err());
}

#[test]
fn the_automotive_view_starts_simple_with_every_rich_part_off() {
    let view = Settings::default().automotive.view;
    assert_eq!(view.preset, crate::ViewPreset::Simple);
    assert!(!(view.inspector || view.memory_strip || view.charts || view.row_bars));
}

#[test]
fn the_automotive_view_reads_its_own_table() {
    let text = "[automotive.view]\npreset = \"custom\"\ninspector = true\nrow-bars = true\n";
    let (settings, unknown) = crate::parse_settings(text).unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert_eq!(settings.automotive.view.preset, crate::ViewPreset::Custom);
    assert!(settings.automotive.view.inspector && settings.automotive.view.row_bars);
}

#[test]
fn the_text_view_shows_line_numbers_and_hides_line_ends_by_default() {
    let view = Settings::default().text.view;
    assert!(view.line_numbers);
    assert!(!view.line_ends);
}

#[test]
fn the_syntax_theme_defaults_to_oxidised_iron_and_reads_mocha() {
    assert_eq!(
        Settings::default().text.view.syntax_theme,
        crate::settings::view::SyntaxThemeChoice::OxidisedIron
    );
    let (settings, unknown) =
        crate::parse_settings("[text.view]\nsyntax-theme = \"mocha\"\n").unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert_eq!(
        settings.text.view.syntax_theme,
        crate::settings::view::SyntaxThemeChoice::Mocha
    );
}

#[test]
fn the_image_view_starts_without_details() {
    assert!(!Settings::default().image.view.details);
}

#[test]
fn the_text_and_image_views_read_their_own_tables() {
    let text =
        "[text.view]\nline-numbers = false\nline-ends = true\n\n[image.view]\ndetails = true\n";
    let (settings, unknown) = crate::parse_settings(text).unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert!(!settings.text.view.line_numbers && settings.text.view.line_ends);
    assert!(settings.image.view.details);
}

#[test]
fn a_fresh_window_hides_the_extra_chrome_and_shows_the_rest() {
    let view = Settings::default().window.view;
    assert_eq!(view, crate::WindowView::default());
    assert!(!view.tabs_with_one && !view.ext_column && !view.fkey_bar && !view.button_bar);
    assert!(view.path_bar && view.drive_button && view.title_search && view.icons);
    assert!(view.size_column && view.date_column);
    assert!(view.free_space && view.marked_totals && view.contents);
}

#[test]
fn the_window_view_reads_its_own_table() {
    let text = "[window.view]\npath-bar = false\next-column = false\ncontents = false\n";
    let (settings, unknown) = crate::parse_settings(text).unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    let view = settings.window.view;
    assert!(!view.path_bar && !view.ext_column && !view.contents);
    assert!(view.drive_button && view.size_column && view.free_space);
}

#[test]
fn copy_mode_defaults_to_auto() {
    assert_eq!(Settings::default().copy.mode, crate::CopyMode::Auto);
}

#[test]
fn copy_mode_reads_both_values() {
    for (text, mode) in [
        ("auto", crate::CopyMode::Auto),
        ("standard", crate::CopyMode::Standard),
    ] {
        let (settings, unknown) =
            crate::parse_settings(&format!("[copy]\nmode = \"{text}\"\n")).unwrap();
        assert!(unknown.is_empty(), "{unknown:?}");
        assert_eq!(settings.copy.mode, mode);
    }
}

#[test]
fn copy_verify_always_round_trips_through_toml() {
    let (settings, unknown) = crate::parse_settings("[copy]\nverify = \"always\"\n").unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert_eq!(settings.copy.verify, view::VerifyMode::Always);
    let text = crate::settings_to_toml(&settings);
    assert_eq!(crate::parse_settings(&text).unwrap().0, settings);
}

#[test]
fn copy_verify_reads_auto_when_the_key_is_missing() {
    let (settings, _) = crate::parse_settings("[copy]\nmode = \"standard\"\n").unwrap();
    assert_eq!(settings.copy.verify, view::VerifyMode::Auto);
}

#[test]
fn an_unknown_copy_mode_is_reported_with_its_place() {
    let error = crate::parse_settings("[copy]\nmode = \"turbo\"\n").unwrap_err();
    assert!(
        matches!(
            error,
            crate::SettingsError::Invalid {
                line: 2,
                column: 8,
                ..
            }
        ),
        "{error:?}"
    );
}

#[test]
fn the_markdown_split_is_on_by_default_and_reads_its_own_table() {
    assert!(Settings::default().markdown.view.preview_split);
    let (settings, unknown) =
        crate::parse_settings("[markdown.view]\npreview-split = false\n").unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert!(!settings.markdown.view.preview_split);
}

#[test]
fn the_preview_sheet_shows_type_bars_and_largest_files_by_default() {
    let view = Settings::default().preview.view;
    assert!(view.type_bars && view.largest_files);
    let text = "[preview.view]\nlargest-files = false\n";
    let (settings, unknown) = crate::parse_settings(text).unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert!(settings.preview.view.type_bars && !settings.preview.view.largest_files);
}

#[test]
fn search_defaults() {
    let search = Settings::default().search;
    assert_eq!(search.index, SearchIndex::Auto);
    assert!(search.drives.is_empty());
    assert!(search.walk_roots.is_empty());
    assert_eq!(
        search.exclude,
        ["$Recycle.Bin", "System Volume Information"]
    );
    assert!(!search.network && !search.removable);
    assert!(search.remember);
}

#[test]
fn search_settings_parse_and_round_trip() {
    for (name, index) in [
        ("auto", SearchIndex::Auto),
        ("service", SearchIndex::Service),
        ("walk", SearchIndex::Walk),
        ("off", SearchIndex::Off),
    ] {
        let text = format!(
            r#"[search]
index = "{name}"
drives = ['C:', 'D:']
walk-roots = ['C:\Users\admin']
exclude = ['cache']
network = true
removable = true
remember = false
"#
        );
        let (settings, unknown) = parse(&text).unwrap();
        assert!(unknown.is_empty(), "{unknown:?}");
        assert_eq!(settings.search.index, index);
        assert_eq!(settings.search.drives, ["C:", "D:"]);
        assert_eq!(settings.search.walk_roots, [r"C:\Users\admin"]);
        assert_eq!(settings.search.exclude, ["cache"]);
        assert!(settings.search.network && settings.search.removable);
        assert!(!settings.search.remember);
        assert_eq!(parse(&to_toml(&settings)).unwrap().0, settings);
    }
}

#[test]
fn invalid_search_values_keep_defaults_and_report_the_error() {
    for value in [
        "index = 'turbo'",
        "index = false",
        "drives = ['C:', 1]",
        "walk-roots = false",
        "exclude = [1]",
        "network = 'yes'",
        "removable = 1",
        "remember = []",
    ] {
        let dir = tmp();
        let path = settings_file(&dir);
        write(&path, &format!("[search]\n{value}\n"));
        let (store, report) = SettingsStore::load(&path);
        assert_eq!(store.current().search, Search::default());
        assert!(
            matches!(report.error, Some(SettingsError::Invalid { line: 2, .. })),
            "{report:?}"
        );
    }
}

#[test]
fn unknown_search_keys_follow_the_existing_warning_path() {
    let (settings, unknown) = parse("[search]\nremember = false\nfuture = true\n").unwrap();
    assert!(!settings.search.remember);
    assert_eq!(unknown, ["search.future"]);
}

#[test]
fn file_size_settings_parse_and_round_trip() {
    for (name, mode) in [
        ("apparent", crate::SizeMode::Apparent),
        ("on-disk", crate::SizeMode::OnDisk),
    ] {
        for measure in [false, true] {
            let text =
                format!("[files]\nsize-mode = \"{name}\"\nmeasure-shown-folders = {measure}\n");
            let (settings, unknown) = parse(&text).unwrap();
            assert!(unknown.is_empty(), "{unknown:?}");
            assert_eq!(settings.files.size_mode, mode);
            assert_eq!(settings.files.measure_shown_folders, measure);
            assert_eq!(
                settings.value_at("files.size-mode"),
                Some(SettingValue::Text(name.to_owned()))
            );
            assert_eq!(
                settings.value_at("files.measure-shown-folders"),
                Some(SettingValue::Bool(measure))
            );
            assert_eq!(parse(&to_toml(&settings)).unwrap().0, settings);
        }
    }
}

#[test]
fn an_unknown_size_mode_is_rejected() {
    let error = parse("[files]\nsize-mode = \"allocated\"\n").unwrap_err();
    assert!(invalid_at(2, 13)(&error), "{error:?}");
}

#[test]
fn an_unknown_size_mode_keeps_defaults_and_reports_on_initial_load() {
    let dir = tmp();
    let path = settings_file(&dir);
    write(
        &path,
        "[files]\nsize-mode = \"allocated\"\nmeasure-shown-folders = true\n",
    );
    let (store, report) = SettingsStore::load(&path);
    assert_eq!(store.current(), &Settings::default());
    assert!(
        report.error.as_ref().is_some_and(invalid_at(2, 13)),
        "{report:?}"
    );
}

#[test]
fn updates_defaults_have_no_skipped_version() {
    let updates = Settings::default().updates;
    assert!(updates.check);
    assert_eq!(updates.skipped_version, None);
}

#[test]
fn skipped_version_round_trips_through_toml() {
    let mut settings = Settings::default();
    settings.updates.skipped_version = Some("0.9.3".to_owned());
    let text = crate::settings_to_toml(&settings);
    let (back, unknown) = crate::parse_settings(&text).unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert_eq!(back.updates.skipped_version, Some("0.9.3".to_owned()));
}

#[test]
fn skipped_version_is_absent_from_toml_when_none() {
    let settings = Settings::default();
    let text = crate::settings_to_toml(&settings);
    assert!(!text.contains("skipped-version"));
}

#[test]
fn old_settings_without_skipped_version_parse_cleanly() {
    let old_toml = "[updates]\ncheck = true\n";
    let (settings, unknown) = crate::parse_settings(old_toml).unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert!(settings.updates.check);
    assert_eq!(settings.updates.skipped_version, None);
}
