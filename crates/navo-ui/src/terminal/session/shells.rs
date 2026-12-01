//! Shell resolution and session spawning helpers for [`super::TerminalSession`].

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, AppContext as _, Entity, SharedString};
use navo_term::{Session, ShellKind, ShellSpec, Sink, Size, TermError};

use super::TerminalSession;

/// Spawner hook creating a [`Session`] for `(shell, cwd, size, sink)`.
pub type SessionSpawner =
    Rc<dyn Fn(&ShellSpec, &Path, Size, Arc<dyn Sink>) -> Result<Session, TermError>>;

/// Returns the production spawner backed by [`Session::spawn`].
pub fn real_spawner() -> SessionSpawner {
    Rc::new(Session::spawn)
}

/// Parameters shared when spawning or falling back a [`TerminalSession`].
#[derive(Clone)]
pub struct SpawnOptions {
    pub cwd: PathBuf,
    pub size: Size,
    pub scrollback: usize,
    pub spawner: SessionSpawner,
}

/// Information displayed when a session's configured shell could not be found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingShellInfo {
    /// Configured shell name or path that was not found.
    pub missing: SharedString,
    /// Next detected shell offered on `Enter` without changing the saved setting.
    pub fallback: Option<ShellSpec>,
}

/// Result of resolving a configured `terminal.shell` string against detected shells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellChoice {
    /// A matching (or default first detected) shell is ready to spawn.
    Ready(ShellSpec),
    /// The configured shell is missing; offers the next detected shell as fallback.
    Missing {
        missing: String,
        fallback: Option<ShellSpec>,
    },
}

/// Spawns a session for `configured` against `detected`, returning a missing-shell session if
/// the configured shell is absent or fails to spawn.
pub fn spawn_default_session(
    configured: &str,
    detected: &[ShellSpec],
    options: &SpawnOptions,
    cx: &mut App,
) -> Entity<TerminalSession> {
    match resolve_configured_shell(configured, detected) {
        ShellChoice::Ready(shell) => {
            let fallback = detected
                .iter()
                .find(|candidate| candidate.program != shell.program)
                .cloned();
            spawn_specific_session(shell, fallback, options, cx)
        }
        ShellChoice::Missing { missing, fallback } => cx.new(|cx| {
            TerminalSession::missing_shell(
                missing,
                fallback,
                options.cwd.clone(),
                options.size,
                options.scrollback,
                cx,
            )
        }),
    }
}

/// Spawns an explicitly chosen `shell`, falling back to a missing-shell empty state on failure.
pub fn spawn_specific_session(
    shell: ShellSpec,
    fallback: Option<ShellSpec>,
    options: &SpawnOptions,
    cx: &mut App,
) -> Entity<TerminalSession> {
    let cwd = options.cwd.clone();
    let size = options.size;
    let scrollback = options.scrollback;
    let spawner = Rc::clone(&options.spawner);
    cx.new(
        |cx| match TerminalSession::spawn_with(&shell, &cwd, size, scrollback, &spawner, cx) {
            Ok(session) => session,
            Err(TermError::ShellMissing(missing)) => {
                TerminalSession::missing_shell(missing, fallback, cwd, size, scrollback, cx)
            }
            Err(_) => {
                TerminalSession::missing_shell(shell.label, fallback, cwd, size, scrollback, cx)
            }
        },
    )
}

/// Resolves the configured shell name (`""` = first detected shell) against `detected`.
#[must_use]
pub fn resolve_configured_shell(configured: &str, detected: &[ShellSpec]) -> ShellChoice {
    let trimmed = configured.trim();
    if trimmed.is_empty() {
        return match detected.first().cloned() {
            Some(spec) => ShellChoice::Ready(spec),
            None => ShellChoice::Missing {
                missing: String::new(),
                fallback: None,
            },
        };
    }
    if let Some(found) = detected
        .iter()
        .find(|spec| matches_configured(spec, trimmed))
    {
        return ShellChoice::Ready(found.clone());
    }
    ShellChoice::Missing {
        missing: trimmed.to_owned(),
        fallback: detected.first().cloned(),
    }
}

/// Returns the index in `detected` matching `configured` (or `0` when blank).
#[must_use]
pub fn default_shell_index(configured: &str, detected: &[ShellSpec]) -> Option<usize> {
    let trimmed = configured.trim();
    if trimmed.is_empty() {
        return (!detected.is_empty()).then_some(0);
    }
    detected
        .iter()
        .position(|spec| matches_configured(spec, trimmed))
}

fn matches_configured(spec: &ShellSpec, configured: &str) -> bool {
    if spec.label.eq_ignore_ascii_case(configured) {
        return true;
    }
    if spec
        .program
        .to_string_lossy()
        .eq_ignore_ascii_case(configured)
    {
        return true;
    }
    let file_name_match = spec
        .program
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(configured));
    let stem_match = spec
        .program
        .file_stem()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(configured));
    file_name_match || stem_match || matches_kind_alias(spec.kind, configured)
}

fn matches_kind_alias(kind: ShellKind, configured: &str) -> bool {
    match kind {
        ShellKind::Pwsh => configured.eq_ignore_ascii_case("pwsh"),
        ShellKind::WindowsPowerShell => configured.eq_ignore_ascii_case("powershell"),
        ShellKind::Cmd => configured.eq_ignore_ascii_case("cmd"),
        ShellKind::GitBash => {
            configured.eq_ignore_ascii_case("git-bash")
                || configured.eq_ignore_ascii_case("gitbash")
        }
        ShellKind::Bash => configured.eq_ignore_ascii_case("bash"),
        ShellKind::Zsh => configured.eq_ignore_ascii_case("zsh"),
        ShellKind::Fish => configured.eq_ignore_ascii_case("fish"),
        ShellKind::Wsl | ShellKind::Other => false,
    }
}
