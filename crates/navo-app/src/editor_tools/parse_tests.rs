//! Tests for parsing CLI linter output (JSON and `file:line:col: severity: message`) into
//! `navo_structured::lint::Diagnostic` values with accurate UTF-8 byte ranges.

use navo_store::ToolOutputFormat;
use navo_structured::lint::Severity;

use super::{MAX_DIAGNOSTICS, ToolOutput, parse_diagnostics, parse_tool_output};

#[test]
fn line_parser_handles_standard_unix_and_windows_paths() {
    let source = "fn main() {\n    let x = 1;\n    println!(\"{x}\");\n}\n";
    let output = concat!(
        "src/main.rs:2:9: warning: unused variable: `x`\n",
        "C:\\Users\\admin\\main.rs:3:5: error: expected `;`: found `}`\n",
        "\\\\?\\C:\\long\\main.rs:1:4: error[E0308]: mismatched types\n",
        "<stdin>:2:1: note: defined here\n",
    );
    let diags = parse_diagnostics(output, source, ToolOutputFormat::Line);
    assert_eq!(diags.len(), 4, "{diags:?}");

    assert_eq!((diags[0].line, diags[0].col), (2, 9));
    assert_eq!(diags[0].severity, Severity::Warning);
    assert_eq!(diags[0].message, "unused variable: `x`");
    assert_eq!(&source[diags[0].range.clone()], "x");

    assert_eq!((diags[1].line, diags[1].col), (3, 5));
    assert_eq!(diags[1].severity, Severity::Error);
    assert_eq!(diags[1].message, "expected `;`: found `}`");
    assert_eq!(&source[diags[1].range.clone()], "p");

    assert_eq!((diags[2].line, diags[2].col), (1, 4));
    assert_eq!(diags[2].severity, Severity::Error);
    assert_eq!(diags[2].message, "[E0308] mismatched types");
    assert_eq!(&source[diags[2].range.clone()], "m");

    assert_eq!((diags[3].line, diags[3].col), (2, 1));
    assert_eq!(diags[3].severity, Severity::Warning);
    assert_eq!(diags[3].message, "defined here");
}

#[test]
fn line_parser_handles_missing_column_missing_severity_ansi_and_ignores_noise() {
    let source = "alpha\nbeta\ngamma\n";
    let output = concat!(
        "\n",
        "2026-12-01 12:34:56 INFO linter started\n",
        "error: aborting due to previous error\n",
        "\x1b[31m",
        "app.py:1:2: warning: trailing space\x1b[0m\n",
        "app.py:2: error: bad indent\n",
        "app.py:3:4: missing semicolon\n",
    );
    let diags = parse_diagnostics(output, source, ToolOutputFormat::Line);
    assert_eq!(diags.len(), 3, "{diags:?}");

    assert_eq!((diags[0].line, diags[0].col), (1, 2));
    assert_eq!(diags[0].severity, Severity::Warning);
    assert_eq!(diags[0].message, "trailing space");
    assert_eq!(&source[diags[0].range.clone()], "l");

    assert_eq!((diags[1].line, diags[1].col), (2, 1));
    assert_eq!(diags[1].severity, Severity::Error);
    assert_eq!(diags[1].message, "bad indent");
    assert_eq!(&source[diags[1].range.clone()], "b");

    assert_eq!((diags[2].line, diags[2].col), (3, 4));
    assert_eq!(diags[2].severity, Severity::Error);
    assert_eq!(diags[2].message, "missing semicolon");
    assert_eq!(&source[diags[2].range.clone()], "m");
}

#[test]
fn json_parser_handles_flat_array_with_ranges() {
    let source = "let alpha = 1;\nlet beta = 2;\n";
    let output = r#"[
        {"line": 1, "col": 5, "end_line": 1, "end_col": 10, "severity": "warning", "message": "unused alpha"},
        {"line": 2, "column": 5, "level": "error", "msg": "bad beta"}
    ]"#;
    let diags = parse_diagnostics(output, source, ToolOutputFormat::Json);
    assert_eq!(diags.len(), 2, "{diags:?}");

    assert_eq!((diags[0].line, diags[0].col), (1, 5));
    assert_eq!(diags[0].severity, Severity::Warning);
    assert_eq!(diags[0].message, "unused alpha");
    assert_eq!(&source[diags[0].range.clone()], "alpha");

    assert_eq!((diags[1].line, diags[1].col), (2, 5));
    assert_eq!(diags[1].severity, Severity::Error);
    assert_eq!(diags[1].message, "bad beta");
    assert_eq!(&source[diags[1].range.clone()], "b");
}

#[test]
fn json_parser_handles_ruff_eslint_and_rustc_ndjson_formats() {
    let source = "import os\nconst x = 1;\nlet y = 2;\n";

    let ruff = r#"[{
        "code": "F401",
        "message": "`os` imported but unused",
        "filename": "app.py",
        "location": {"row": 1, "column": 8},
        "end_location": {"row": 1, "column": 10}
    }]"#;
    let diags = parse_diagnostics(ruff, source, ToolOutputFormat::Auto);
    assert_eq!(diags.len(), 1);
    assert_eq!((diags[0].line, diags[0].col), (1, 8));
    assert_eq!(&source[diags[0].range.clone()], "os");

    let eslint = r#"[{
        "filePath": "app.js",
        "messages": [
            {"severity": 1, "message": "prefer let", "line": 2, "column": 1, "endLine": 2, "endColumn": 6},
            {"severity": 2, "message": "unused x", "line": 2, "column": 7, "endLine": 2, "endColumn": 8}
        ]
    }]"#;
    let diags = parse_diagnostics(eslint, source, ToolOutputFormat::Auto);
    assert_eq!(diags.len(), 2);
    assert_eq!(diags[0].severity, Severity::Warning);
    assert_eq!(&source[diags[0].range.clone()], "const");
    assert_eq!(diags[1].severity, Severity::Error);
    assert_eq!(&source[diags[1].range.clone()], "x");

    let rustc_ndjson = concat!(
        r#"{"reason":"compiler-message","message":{"message":"unused variable: `y`","level":"warning","spans":[{"file_name":"src/lib.rs","line_start":3,"line_end":3,"column_start":5,"column_end":6,"is_primary":true}]}}"#,
        "\n",
        r#"{"reason":"compiler-message","message":{"message":"aborting","level":"error","spans":[]}}"#,
        "\n",
    );
    let diags = parse_diagnostics(rustc_ndjson, source, ToolOutputFormat::Auto);
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert_eq!((diags[0].line, diags[0].col), (3, 5));
    assert_eq!(diags[0].severity, Severity::Warning);
    assert_eq!(&source[diags[0].range.clone()], "y");
}

#[test]
fn auto_mode_handles_empty_json_and_falls_back_on_non_json_brackets() {
    let source = "hello\n";
    assert!(parse_diagnostics("[]\n", source, ToolOutputFormat::Auto).is_empty());
    assert!(parse_diagnostics(r#"{"diagnostics":[]}"#, source, ToolOutputFormat::Auto).is_empty());

    let line_with_bracket = "[linter] app.rs:1:2: warning: check this\n";
    let diags = parse_diagnostics(line_with_bracket, source, ToolOutputFormat::Auto);
    assert_eq!(diags.len(), 1);
    assert_eq!((diags[0].line, diags[0].col), (1, 2));
    assert_eq!(diags[0].severity, Severity::Warning);
    assert_eq!(diags[0].message, "check this");
}

#[test]
fn byte_ranges_respect_utf8_bom_crlf_and_out_of_bounds_positions() {
    let source = "\u{feff}aé🚀z\r\nsecond\r\n";
    let output = concat!(
        "f.txt:1:1: error: first char after bom\n",
        "f.txt:1:3: warning: rocket emoji\n",
        "f.txt:1:4: error: ascii after emoji\n",
        "f.txt:2:1: error: after crlf\n",
        "f.txt:99:50: warning: past eof\n",
        "f.txt:0:0: error: zero clamped\n",
    );
    let diags = parse_diagnostics(output, source, ToolOutputFormat::Line);
    assert_eq!(diags.len(), 6);

    assert_eq!(&source[diags[0].range.clone()], "a");
    assert_eq!(&source[diags[1].range.clone()], "🚀");
    assert_eq!(&source[diags[2].range.clone()], "z");
    assert_eq!(&source[diags[3].range.clone()], "s");
    assert_eq!(diags[4].range, source.len()..source.len());
    assert_eq!((diags[5].line, diags[5].col), (1, 1));
    assert_eq!(&source[diags[5].range.clone()], "a");

    let empty = parse_diagnostics("f.txt:1:1: error: empty", "", ToolOutputFormat::Line);
    assert_eq!(empty.len(), 1);
    assert_eq!(empty[0].range, 0..0);
}

#[test]
fn parse_tool_output_combines_stdout_and_stderr_and_enforces_cap() {
    let source = "x\n";
    let output = ToolOutput {
        status: Some(1),
        stdout: b"a.rs:1:1: warning: from stdout\n".to_vec(),
        stderr: b"a.rs:1:1: error: from stderr\n".to_vec(),
        truncated: false,
    };
    let diags = parse_tool_output(&output, source, ToolOutputFormat::Auto);
    assert_eq!(diags.len(), 2);
    assert_eq!(diags[0].message, "from stdout");
    assert_eq!(diags[1].message, "from stderr");

    let mut noisy = String::new();
    for index in 0..(MAX_DIAGNOSTICS + 250) {
        noisy.push_str(&format!("a.rs:1:1: warning: msg {index}\n"));
    }
    let capped = parse_diagnostics(&noisy, source, ToolOutputFormat::Line);
    assert_eq!(capped.len(), MAX_DIAGNOSTICS);
}
