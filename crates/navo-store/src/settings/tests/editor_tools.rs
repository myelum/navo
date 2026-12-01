use super::*;

#[test]
fn editor_tools_default_to_empty_and_omit_from_default_toml() {
    let editor = Settings::default().editor;
    assert!(editor.tools.is_empty());
    assert!(editor.trusted_folders.is_empty());
    assert_eq!(editor.tools_for_extension("rs"), None);

    let text = to_toml(&Settings::default());
    assert!(!text.contains("[editor.tools"), "{text}");
    assert!(!text.contains("trusted-folders"), "{text}");
}

#[test]
fn editor_tools_table_parses_lint_and_format_and_round_trips() {
    let toml = r#"
[editor]
path = "code"
trusted-folders = ["/workspace/safe"]

[editor.tools.py.lint]
exe = "/usr/bin/ruff"
args = ["check", "--output-format=json", "--stdin-filename", "{file}", "-"]
output = "json"
timeout-ms = 3500

[editor.tools.py.format]
exe = "/usr/bin/ruff"
args = ["format", "--stdin-filename", "{file}", "-"]
"#;
    let (settings, unknown) = parse(toml).unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert_eq!(settings.editor.path.as_deref(), Some("code"));
    assert_eq!(settings.editor.trusted_folders, ["/workspace/safe"]);

    let py = settings.editor.tools_for_extension("py").unwrap();
    let lint = py.lint.as_ref().unwrap();
    assert_eq!(lint.exe, "/usr/bin/ruff");
    assert_eq!(
        lint.args,
        [
            "check",
            "--output-format=json",
            "--stdin-filename",
            "{file}",
            "-"
        ]
    );
    assert_eq!(lint.output, ToolOutputFormat::Json);
    assert_eq!(lint.timeout_ms, Some(3500));

    let format = py.format.as_ref().unwrap();
    assert_eq!(format.exe, "/usr/bin/ruff");
    assert_eq!(format.output, ToolOutputFormat::Auto);
    assert_eq!(format.timeout_ms, None);

    let serialized = to_toml(&settings);
    let (back, back_unknown) = parse(&serialized).unwrap();
    assert!(back_unknown.is_empty(), "{back_unknown:?}");
    assert_eq!(back, settings);
}

#[test]
fn editor_tools_inline_tables_and_line_format_parse() {
    let toml = r#"
[editor.tools.rs]
lint = { exe = "/usr/bin/clippy-driver", args = ["--edition=2024"], output = "line" }
format = { exe = "/usr/bin/rustfmt" }
"#;
    let (settings, unknown) = parse(toml).unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    let rs = settings.editor.tools_for_extension(".RS").unwrap();
    assert_eq!(rs.lint.as_ref().unwrap().output, ToolOutputFormat::Line);
    assert!(rs.format.as_ref().unwrap().args.is_empty());
}

#[test]
fn editor_tools_lookup_is_case_insensitive_and_strips_leading_dots() {
    let toml = r#"
[editor.tools.TSX.lint]
exe = "/usr/bin/eslint"
"#;
    let (settings, unknown) = parse(toml).unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert!(settings.editor.tools_for_extension("tsx").is_some());
    assert!(settings.editor.tools_for_extension(".tsx").is_some());
    assert!(settings.editor.tools_for_extension("TSX").is_some());
    assert!(settings.editor.tools_for_extension("").is_none());
    assert!(settings.editor.tools_for_extension(".").is_none());
    assert!(settings.editor.tools_for_extension("py").is_none());
}

#[test]
fn editor_tools_unknown_keys_are_reported() {
    let toml = r#"
[editor.tools.rs]
extra = true

[editor.tools.rs.lint]
exe = "/usr/bin/linter"
shell = true
"#;
    let (settings, unknown) = parse(toml).unwrap();
    assert!(settings.editor.tools_for_extension("rs").is_some());
    assert_eq!(
        unknown,
        ["editor.tools.rs.extra", "editor.tools.rs.lint.shell"]
    );
}

#[test]
fn editor_tools_reject_invalid_exe_timeout_output_extension_and_args() {
    let cases = [
        "[editor.tools.rs.lint]\nargs = [\"--check\"]\n",
        "[editor.tools.rs.lint]\nexe = \"\"\n",
        "[editor.tools.rs.lint]\nexe = \"   \"\n",
        "[editor.tools.rs.lint]\nexe = \"/usr/bin/a\\u0000b\"\n",
        "[editor.tools.rs.lint]\nexe = \"/usr/bin/a\\nb\"\n",
        "[editor.tools.rs.lint]\nexe = \"/usr/bin/a\"\nargs = [\"ok\", \"bad\\u0000arg\"]\n",
        "[editor.tools.rs.lint]\nexe = \"/usr/bin/a\"\noutput = \"xml\"\n",
        "[editor.tools.rs.lint]\nexe = \"/usr/bin/a\"\ntimeout-ms = 0\n",
        "[editor.tools.rs.lint]\nexe = \"/usr/bin/a\"\ntimeout-ms = 99\n",
        "[editor.tools.rs.lint]\nexe = \"/usr/bin/a\"\ntimeout-ms = 60001\n",
        "[editor.tools.\"../rs\".lint]\nexe = \"/usr/bin/a\"\n",
        "[editor.tools.\"a.b\".lint]\nexe = \"/usr/bin/a\"\n",
        "[editor]\ntrusted-folders = [\"\"]\n",
        "[editor]\ntrusted-folders = [\"/tmp/a\\u0000b\"]\n",
    ];
    for case in cases {
        assert!(parse(case).is_err(), "expected error for:\n{case}");
    }

    let too_many_args = format!(
        "[editor.tools.rs.lint]\nexe = \"/usr/bin/a\"\nargs = [{}]\n",
        vec!["\"x\""; MAX_TOOL_ARGS + 1].join(", ")
    );
    assert!(parse(&too_many_args).is_err());
}

#[test]
fn complete_and_reconcile_keep_editor_tools_without_unused_note() {
    let before = r#"[editor]
trusted-folders = ["/workspace/safe"]

[editor.tools.rs.lint]
exe = "/usr/bin/linter"
args = ["--json"]
output = "json"
"#;
    let done = reconcile(before, &Ledger::new(), &Settings::default()).unwrap();
    assert!(
        done.text.contains("[editor.tools.rs.lint]\n"),
        "{}",
        done.text
    );
    assert!(
        done.text
            .contains("trusted-folders = [\"/workspace/safe\"]"),
        "{}",
        done.text
    );
    assert!(!done.text.contains(UNUSED_NOTE), "{}", done.text);

    let (parsed, unknown) = parse(&done.text).unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert_eq!(parsed.editor.trusted_folders, ["/workspace/safe"]);
    assert_eq!(
        parsed
            .editor
            .tools_for_extension("rs")
            .unwrap()
            .lint
            .as_ref()
            .unwrap()
            .exe,
        "/usr/bin/linter"
    );
}
