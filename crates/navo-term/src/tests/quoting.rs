//! Contract tests for NV12e folder-sync quoting: POSIX single quotes, Git Bash path
//! conversion (including rejected drive-relative forms) and WSL `wslpath`.

use std::path::Path;

use crate::prompt::{SyncWait, quote_insert_path, quote_insert_paths, quote_sync_command};
use crate::shells::ShellKind;

const BAD_NAMES: &[&str] = &[
    "a\nb",
    "a\rb",
    "a\0b",
    "a\x1bb",
    "a\tb",
    "a\u{2028}b",
    "a\u{2029}b",
    "",
];

#[test]
fn posix_shells_quote_with_single_quotes_and_reject_controls() {
    for kind in [ShellKind::Bash, ShellKind::Zsh] {
        assert_eq!(
            quote_sync_command(kind, Path::new("it's here")),
            Ok(String::from("cd -- 'it'\\''s here'\r")),
            "apostrophe quoting for {kind:?}"
        );
        assert_eq!(
            quote_sync_command(kind, Path::new("/home/a b")),
            Ok(String::from("cd -- '/home/a b'\r")),
            "space quoting for {kind:?}"
        );
        for bad in BAD_NAMES {
            assert_eq!(
                quote_sync_command(kind, Path::new(bad)),
                Err(SyncWait::UnusualName),
                "expected UnusualName for {bad:?} in {kind:?}"
            );
        }
    }
}

#[test]
fn git_bash_converts_windows_paths_then_posix_quotes() {
    assert_eq!(
        quote_sync_command(ShellKind::GitBash, Path::new(r"C:\Users\it's here")),
        Ok(String::from("cd -- '/c/Users/it'\\''s here'\r"))
    );
    assert_eq!(
        quote_sync_command(ShellKind::GitBash, Path::new(r"C:\Users\a b")),
        Ok(String::from("cd -- '/c/Users/a b'\r"))
    );
    assert_eq!(
        quote_sync_command(ShellKind::GitBash, Path::new("c:/Users/a b")),
        Ok(String::from("cd -- '/c/Users/a b'\r"))
    );
    for bad in BAD_NAMES {
        assert_eq!(
            quote_sync_command(ShellKind::GitBash, Path::new(bad)),
            Err(SyncWait::UnusualName),
            "expected UnusualName for {bad:?}"
        );
    }
    // UNC, extended-length and non-local paths are unsupported.
    for bad in [
        r"\\server\share",
        r"\\?\C:\Users",
        "relative/dir",
        "/unix/path",
    ] {
        assert_eq!(
            quote_sync_command(ShellKind::GitBash, Path::new(bad)),
            Err(SyncWait::UnusualName),
            "expected UnusualName for {bad:?}"
        );
    }
}

#[test]
fn git_bash_rejects_drive_relative_and_bare_drive_paths() {
    // `C:foo` means "the current folder of drive C" on Windows; mapping it to `/cfoo`
    // would silently `cd` somewhere the user never chose.
    for bad in [r"C:foo", "C:", r"c:Users", r"C:foo\bar"] {
        assert_eq!(
            quote_sync_command(ShellKind::GitBash, Path::new(bad)),
            Err(SyncWait::UnusualName),
            "expected UnusualName for {bad:?}"
        );
    }
    // A drive root is absolute: `C:\` and `C:/` are the root of `C:`.
    for root in [r"C:\", "C:/"] {
        assert_eq!(
            quote_sync_command(ShellKind::GitBash, Path::new(root)),
            Ok(String::from("cd -- '/c'\r")),
            "wrong conversion for {root:?}"
        );
    }
}

#[test]
fn wsl_sync_uses_wslpath_with_posix_quoting() {
    assert_eq!(
        quote_sync_command(ShellKind::Wsl, Path::new(r"C:\Users\a b")),
        Ok(String::from("cd -- \"$(wslpath -u 'C:\\Users\\a b')\"\r"))
    );
    assert_eq!(
        quote_sync_command(ShellKind::Wsl, Path::new(r"C:\Users\it's here")),
        Ok(String::from(
            "cd -- \"$(wslpath -u 'C:\\Users\\it'\\''s here')\"\r"
        ))
    );
    for bad in BAD_NAMES {
        assert_eq!(
            quote_sync_command(ShellKind::Wsl, Path::new(bad)),
            Err(SyncWait::UnusualName),
            "expected UnusualName for {bad:?}"
        );
    }
}

#[test]
fn fish_escapes_backslashes_and_apostrophes_for_sync_and_insert() {
    let tricky = Path::new(r"/tmp/a\b'c");
    assert_eq!(
        quote_sync_command(ShellKind::Fish, tricky),
        Ok(String::from(r"cd -- '/tmp/a\\b\'c'").to_owned() + "\r")
    );
    assert_eq!(
        quote_insert_path(ShellKind::Fish, tricky),
        Ok(String::from(r"'/tmp/a\\b\'c'"))
    );
    assert_eq!(
        quote_insert_paths(
            ShellKind::Fish,
            &[Path::new(r"/tmp/dir\one"), Path::new("/tmp/it's here")]
        ),
        Ok(String::from(r"'/tmp/dir\\one' '/tmp/it\'s here'"))
    );
    for bad in BAD_NAMES {
        assert_eq!(
            quote_sync_command(ShellKind::Fish, Path::new(bad)),
            Err(SyncWait::UnusualName)
        );
        assert_eq!(
            quote_insert_path(ShellKind::Fish, Path::new(bad)),
            Err(SyncWait::UnusualName)
        );
    }
}

#[test]
fn insert_paths_quotes_for_each_shell_without_newline() {
    let paths = [
        Path::new(r"C:\Users\hello world.txt"),
        Path::new(r"C:\Users\it's here.txt"),
    ];
    let pwsh = quote_insert_paths(ShellKind::Pwsh, &paths).unwrap();
    assert_eq!(
        pwsh,
        r"'C:\Users\hello world.txt' 'C:\Users\it''s here.txt'"
    );
    assert!(!pwsh.contains('\r') && !pwsh.contains('\n'));

    let cmd = quote_insert_paths(ShellKind::Cmd, &paths).unwrap();
    assert_eq!(
        cmd,
        r#""C:\Users\hello world.txt" "C:\Users\it's here.txt""#
    );
    assert!(!cmd.contains('\r') && !cmd.contains('\n'));

    let posix = quote_insert_paths(
        ShellKind::Bash,
        &[Path::new("/tmp/a b"), Path::new("/tmp/it's c")],
    )
    .unwrap();
    assert_eq!(posix, "'/tmp/a b' '/tmp/it'\\''s c'");
    assert!(!posix.contains('\r') && !posix.contains('\n'));

    let git_bash = quote_insert_paths(ShellKind::GitBash, &paths).unwrap();
    assert_eq!(
        git_bash,
        "'/c/Users/hello world.txt' '/c/Users/it'\\''s here.txt'"
    );

    let wsl = quote_insert_paths(ShellKind::Wsl, &paths).unwrap();
    assert_eq!(
        wsl,
        "'/mnt/c/Users/hello world.txt' '/mnt/c/Users/it'\\''s here.txt'"
    );
    assert_eq!(
        quote_insert_path(ShellKind::Other, Path::new("/tmp/x y")).unwrap(),
        "'/tmp/x y'"
    );
    assert_eq!(
        quote_insert_path(ShellKind::Bash, Path::new("a\rb")),
        Err(SyncWait::UnusualName)
    );
}
