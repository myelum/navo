//! Tests for the editor CLI tool runner: refusals (relative, repo-local, shell), the timeout,
//! stdin to stdout, and the output cap.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{
    ToolError, ToolRequest, ToolTrigger, build_request, is_trusted_folder, run_configured_format,
    run_configured_lint, run_tool, run_tool_capped,
};

/// A request for `exe` that edits a file in a fresh temp folder with no `.git` above it.
fn request(exe: &Path, edited_dir: &Path) -> ToolRequest {
    ToolRequest {
        exe: exe.to_path_buf(),
        argv: Vec::new(),
        stdin: Vec::new(),
        cwd: edited_dir.to_path_buf(),
        timeout: Duration::from_secs(5),
        edited_file: edited_dir.join("note.txt"),
    }
}

#[cfg(unix)]
fn echo_exe() -> PathBuf {
    PathBuf::from("/bin/cat")
}

#[cfg(windows)]
fn echo_exe() -> PathBuf {
    PathBuf::from(r"C:\Windows\System32\findstr.exe")
}

#[test]
fn editor_tools_relative_exe_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let result = run_tool(&request(Path::new("cat"), dir.path()));
    assert!(matches!(result, Err(ToolError::NotAbsolute)), "{result:?}");
}

#[test]
fn editor_tools_missing_exe_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let result = run_tool(&request(&dir.path().join("no-such-tool"), dir.path()));
    assert!(matches!(result, Err(ToolError::NotFound)), "{result:?}");
}

#[test]
fn editor_tools_binary_planted_in_repo_is_refused() {
    let repo = tempfile::tempdir().unwrap();
    std::fs::create_dir(repo.path().join(".git")).unwrap();
    std::fs::create_dir_all(repo.path().join("src/deep")).unwrap();
    std::fs::create_dir(repo.path().join("tools")).unwrap();
    let planted = repo
        .path()
        .join("tools")
        .join(echo_exe().file_name().unwrap());
    std::fs::copy(echo_exe(), &planted).unwrap();
    let result = run_tool(&request(&planted, &repo.path().join("src/deep")));
    assert!(matches!(result, Err(ToolError::RepoLocal)), "{result:?}");
}

#[test]
fn editor_tools_binary_next_to_file_without_repo_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let planted = dir.path().join(echo_exe().file_name().unwrap());
    std::fs::copy(echo_exe(), &planted).unwrap();
    let result = run_tool(&request(&planted, dir.path()));
    assert!(matches!(result, Err(ToolError::RepoLocal)), "{result:?}");
}

#[test]
fn editor_tools_shells_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let edited = dir.path().join("edited");
    std::fs::create_dir(&edited).unwrap();
    let shells = dir.path().join("shells");
    std::fs::create_dir(&shells).unwrap();
    let names = [
        "cmd.exe",
        "PowerShell.EXE",
        "pwsh",
        "bash",
        "wsl.exe",
        "env",
        "dash",
        "ksh",
        "csh",
        "busybox",
        "cscript.exe",
        "WScript.exe",
        "mshta.exe",
        "conhost.exe",
    ];
    for name in names {
        let fake = shells.join(name);
        std::fs::copy(echo_exe(), &fake).unwrap();
        let result = run_tool(&request(&fake, &edited));
        assert!(
            matches!(result, Err(ToolError::Shell)),
            "{name}: {result:?}"
        );
    }
    #[cfg(unix)]
    {
        let result = run_tool(&request(Path::new("/bin/sh"), &edited));
        assert!(
            matches!(result, Err(ToolError::Shell)),
            "/bin/sh: {result:?}"
        );
    }
}

#[cfg(unix)]
fn runaway() -> (PathBuf, Vec<String>) {
    (PathBuf::from("/bin/sleep"), vec!["30".to_owned()])
}

#[cfg(windows)]
fn runaway() -> (PathBuf, Vec<String>) {
    let argv = ["-n", "30", "127.0.0.1"].map(str::to_owned).to_vec();
    (PathBuf::from(r"C:\Windows\System32\PING.EXE"), argv)
}

#[test]
fn editor_tools_runaway_process_dies_at_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let (exe, argv) = runaway();
    let mut req = request(&exe, dir.path());
    req.argv = argv;
    req.timeout = Duration::from_millis(300);
    let started = Instant::now();
    let result = run_tool(&req);
    assert!(matches!(result, Err(ToolError::Timeout)), "{result:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn editor_tools_stdin_reaches_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(&echo_exe(), dir.path());
    if cfg!(windows) {
        req.argv = vec!["^".to_owned()];
    }
    req.stdin = b"hi".to_vec();
    let output = run_tool(&req).unwrap();
    assert_eq!(output.status, Some(0));
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim_end(), "hi");
    assert!(!output.truncated);
}

#[test]
fn editor_tools_output_over_cap_is_truncated() {
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(&echo_exe(), dir.path());
    if cfg!(windows) {
        req.argv = vec!["^".to_owned()];
    }
    req.stdin = vec![b'x'; 4096];
    let output = run_tool_capped(&req, 100).unwrap();
    assert_eq!(output.stdout.len(), 100);
    assert!(output.truncated);
}

#[test]
fn editor_tools_extension_rule_allows_only_exe_and_com_on_windows() {
    use super::guard::is_allowed_extension;
    for name in [
        "fmt.bat", "fmt.cmd", "fmt.BAT", "fmt.Cmd", "fmt.ps1", "fmt.vbs", "fmt",
    ] {
        assert!(
            !is_allowed_extension(Path::new(name), true),
            "windows {name}"
        );
    }
    for name in ["fmt.exe", "fmt.EXE", "fmt.com", "fmt.Com"] {
        assert!(
            is_allowed_extension(Path::new(name), true),
            "windows {name}"
        );
    }
    for name in ["fmt.bat", "fmt.cmd", "fmt.BAT", "fmt.ps1", "fmt.vbs"] {
        assert!(!is_allowed_extension(Path::new(name), false), "unix {name}");
    }
    for name in ["fmt", "fmt.exe", "fmt.com", "python3.12"] {
        assert!(is_allowed_extension(Path::new(name), false), "unix {name}");
    }
}

#[cfg(windows)]
#[test]
fn editor_tools_batch_copies_of_a_real_exe_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let edited = dir.path().join("edited");
    std::fs::create_dir(&edited).unwrap();
    for name in ["fmt.BAT", "fmt.cmd"] {
        let fake = dir.path().join(name);
        std::fs::copy(echo_exe(), &fake).unwrap();
        let result = run_tool(&request(&fake, &edited));
        assert!(
            matches!(result, Err(ToolError::Shell)),
            "{name}: {result:?}"
        );
    }
}

/// A temp repo (`.git` at its root) holding a copy of the echo exe under `tools/`.
fn repo_with_planted_exe() -> (tempfile::TempDir, PathBuf) {
    let repo = tempfile::tempdir().unwrap();
    std::fs::create_dir(repo.path().join(".git")).unwrap();
    std::fs::create_dir(repo.path().join("tools")).unwrap();
    let planted = repo
        .path()
        .join("tools")
        .join(echo_exe().file_name().unwrap());
    std::fs::copy(echo_exe(), &planted).unwrap();
    (repo, planted)
}

#[test]
fn editor_tools_unresolvable_folder_is_refused() {
    let (repo, planted) = repo_with_planted_exe();
    let mut req = request(&planted, repo.path());
    req.edited_file = repo.path().join("missing").join("x.txt");
    let result = run_tool(&req);
    assert!(
        matches!(result, Err(ToolError::FolderUnresolved)),
        "{result:?}"
    );
}

#[cfg(unix)]
#[test]
fn editor_tools_unresolvable_folder_behind_a_symlink_is_refused() {
    let (repo, planted) = repo_with_planted_exe();
    let outside = tempfile::tempdir().unwrap();
    let link = outside.path().join("link");
    std::os::unix::fs::symlink(repo.path(), &link).unwrap();
    let mut req = request(&planted, outside.path());
    req.edited_file = link.join("missing").join("x.txt");
    let result = run_tool(&req);
    assert!(
        matches!(result, Err(ToolError::FolderUnresolved)),
        "{result:?}"
    );
}

#[test]
fn editor_tools_missing_job_kills_the_child_and_refuses() {
    let (exe, argv) = runaway();
    let mut child = std::process::Command::new(exe).args(argv).spawn().unwrap();
    let result = super::process::require_job::<()>(&mut child, None);
    assert!(matches!(result, Err(ToolError::Spawn(_))), "{result:?}");
    let status = child.try_wait().unwrap();
    assert!(status.is_some(), "the unconfined child is still running");
}

fn echo_tool_command(output: navo_store::ToolOutputFormat) -> navo_store::EditorToolCommand {
    let args = if cfg!(windows) {
        vec!["^".to_owned()]
    } else {
        Vec::new()
    };
    navo_store::EditorToolCommand {
        exe: echo_exe().to_string_lossy().into_owned(),
        args,
        output,
        timeout_ms: Some(5_000),
    }
}

#[test]
fn editor_tools_automatic_run_requires_trusted_folder() {
    let root = tempfile::tempdir().unwrap();
    let safe = root.path().join("safe");
    let safe_nested = safe.join("nested");
    let evil_sibling = root.path().join("safe-evil");
    std::fs::create_dir_all(&safe_nested).unwrap();
    std::fs::create_dir_all(&evil_sibling).unwrap();

    let trusted = vec![safe.to_string_lossy().into_owned()];
    assert!(is_trusted_folder(&safe_nested.join("a.rs"), &trusted).unwrap());
    assert!(!is_trusted_folder(&evil_sibling.join("a.rs"), &trusted).unwrap());
    assert!(!is_trusted_folder(&safe_nested.join("a.rs"), &["relative/safe".to_owned()]).unwrap());

    let mut editor = navo_store::Editor {
        trusted_folders: trusted,
        ..Default::default()
    };
    editor.tools.insert(
        "rs".to_owned(),
        navo_store::EditorTools {
            lint: Some(echo_tool_command(navo_store::ToolOutputFormat::Line)),
            format: Some(echo_tool_command(navo_store::ToolOutputFormat::Auto)),
        },
    );

    let untrusted_file = evil_sibling.join("a.rs");
    let auto_lint = run_configured_lint(
        &editor,
        &untrusted_file,
        "a.rs:1:1: error: boom\n",
        ToolTrigger::Automatic,
    );
    assert_eq!(auto_lint, Err(ToolError::Untrusted));

    let auto_fmt = run_configured_format(
        &editor,
        &untrusted_file,
        "fn main() {}\n",
        ToolTrigger::Automatic,
    );
    assert_eq!(auto_fmt, Err(ToolError::Untrusted));

    let explicit_fmt = run_configured_format(
        &editor,
        &untrusted_file,
        "fn main() {}\n",
        ToolTrigger::Explicit,
    )
    .unwrap()
    .unwrap();
    assert_eq!(explicit_fmt.formatted.trim_end(), "fn main() {}");

    let trusted_file = safe_nested.join("a.rs");
    let trusted_fmt = run_configured_format(
        &editor,
        &trusted_file,
        "fn ok() {}\n",
        ToolTrigger::Automatic,
    )
    .unwrap()
    .unwrap();
    assert_eq!(trusted_fmt.formatted.trim_end(), "fn ok() {}");
}

#[cfg(unix)]
#[test]
fn editor_tools_symlink_escape_from_trusted_folder_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let safe = root.path().join("safe");
    let outside = root.path().join("outside");
    std::fs::create_dir_all(&safe).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let link = safe.join("escape");
    std::os::unix::fs::symlink(&outside, &link).unwrap();

    let trusted = vec![safe.to_string_lossy().into_owned()];
    assert!(!is_trusted_folder(&link.join("a.rs"), &trusted).unwrap());
}

#[test]
fn editor_tools_build_request_validates_args_and_expands_file_placeholder() {
    let dir = tempfile::tempdir().unwrap();
    let edited = dir.path().join("demo.rs");
    let canonical_dir = std::fs::canonicalize(dir.path()).unwrap();

    let cmd = navo_store::EditorToolCommand {
        exe: echo_exe().to_string_lossy().into_owned(),
        args: vec!["--stdin-filename".to_owned(), "{file}".to_owned()],
        output: navo_store::ToolOutputFormat::Auto,
        timeout_ms: Some(1),
    };
    let req = build_request(&cmd, &[], &edited, Vec::new(), ToolTrigger::Explicit).unwrap();
    assert_eq!(req.cwd, canonical_dir);
    assert_eq!(
        req.argv,
        vec![
            "--stdin-filename".to_owned(),
            canonical_dir.join("demo.rs").to_string_lossy().into_owned(),
        ]
    );
    assert_eq!(
        req.timeout,
        Duration::from_millis(navo_store::MIN_TOOL_TIMEOUT_MS)
    );

    let bad_nul = navo_store::EditorToolCommand {
        exe: echo_exe().to_string_lossy().into_owned(),
        args: vec!["bad\0arg".to_owned()],
        output: navo_store::ToolOutputFormat::Auto,
        timeout_ms: None,
    };
    assert_eq!(
        build_request(&bad_nul, &[], &edited, Vec::new(), ToolTrigger::Explicit).unwrap_err(),
        ToolError::InvalidArg
    );

    let too_many = navo_store::EditorToolCommand {
        exe: echo_exe().to_string_lossy().into_owned(),
        args: vec!["x".to_owned(); navo_store::MAX_TOOL_ARGS + 1],
        output: navo_store::ToolOutputFormat::Auto,
        timeout_ms: None,
    };
    assert_eq!(
        build_request(&too_many, &[], &edited, Vec::new(), ToolTrigger::Explicit).unwrap_err(),
        ToolError::InvalidArg
    );
}

#[test]
fn editor_tools_configured_lint_parses_line_and_json_and_skips_unconfigured_ext() {
    let dir = tempfile::tempdir().unwrap();
    let mut editor = navo_store::Editor::default();
    editor.tools.insert(
        "rs".to_owned(),
        navo_store::EditorTools {
            lint: Some(echo_tool_command(navo_store::ToolOutputFormat::Auto)),
            format: None,
        },
    );

    let unconfigured = dir.path().join("note.txt");
    assert_eq!(
        run_configured_lint(&editor, &unconfigured, "hi\n", ToolTrigger::Explicit).unwrap(),
        None
    );

    let rs_file = dir.path().join("demo.rs");
    let line_source = "demo.rs:1:1: warning: echoed diagnostic\n";
    let run = run_configured_lint(&editor, &rs_file, line_source, ToolTrigger::Explicit)
        .unwrap()
        .unwrap();
    assert_eq!(run.status, Some(0));
    assert!(!run.truncated);
    assert_eq!(run.diagnostics.len(), 1, "{run:?}");
    assert_eq!(
        run.diagnostics[0].severity,
        navo_structured::lint::Severity::Warning
    );
    assert_eq!(run.diagnostics[0].message, "echoed diagnostic");
    assert_eq!((run.diagnostics[0].line, run.diagnostics[0].col), (1, 1));

    let json_source = r#"[{"line":1,"col":2,"severity":"error","message":"bad json token"}]"#;
    let run = run_configured_lint(&editor, &rs_file, json_source, ToolTrigger::Explicit)
        .unwrap()
        .unwrap();
    assert_eq!(run.diagnostics.len(), 1, "{run:?}");
    assert_eq!(
        run.diagnostics[0].severity,
        navo_structured::lint::Severity::Error
    );
    assert_eq!(run.diagnostics[0].message, "bad json token");
    assert_eq!(&json_source[run.diagnostics[0].range.clone()], "{");
}

#[cfg(unix)]
#[test]
fn editor_tools_configured_format_refuses_non_zero_exit() {
    let dir = tempfile::tempdir().unwrap();
    let mut editor = navo_store::Editor::default();
    editor.tools.insert(
        "rs".to_owned(),
        navo_store::EditorTools {
            lint: None,
            format: Some(navo_store::EditorToolCommand {
                exe: "/bin/false".to_owned(),
                args: Vec::new(),
                output: navo_store::ToolOutputFormat::Auto,
                timeout_ms: Some(5_000),
            }),
        },
    );
    let err = run_configured_format(
        &editor,
        &dir.path().join("a.rs"),
        "fn x() {}\n",
        ToolTrigger::Explicit,
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            ToolError::NonZeroExit {
                status: Some(1),
                ..
            }
        ),
        "{err:?}"
    );
}
