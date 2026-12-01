//! Terminal module command registrations.

use super::Group;
use super::contexts::GLOBAL;

const TERMINAL: &str = "Terminal";

pub(super) const GROUPS: [Group; 2] = [
    Group {
        context: GLOBAL,
        commands: &[
            (
                "navo_window::ToggleTerminal",
                "terminal.toggle",
                "cmd-terminal-toggle",
            ),
            (
                "navo_window::SyncTerminal",
                "terminal.sync",
                "cmd-terminal-sync",
            ),
            (
                "navo_window::InsertTerminalPath",
                "terminal.insert_path",
                "cmd-terminal-insert-path",
            ),
            (
                "navo_window::MoveTerminalPlacement",
                "terminal.move_placement",
                "cmd-terminal-move-placement",
            ),
        ],
    },
    Group {
        context: TERMINAL,
        commands: &[
            (
                "terminal::NewSession",
                "terminal.new_session",
                "cmd-terminal-new-session",
            ),
            (
                "terminal::OpenShellPicker",
                "terminal.open_shell_picker",
                "cmd-terminal-open-shell-picker",
            ),
            (
                "terminal::CloseSession",
                "terminal.close_session",
                "cmd-terminal-close-session",
            ),
            (
                "terminal::NextSession",
                "terminal.next_session",
                "cmd-terminal-next-session",
            ),
            (
                "terminal::PreviousSession",
                "terminal.previous_session",
                "cmd-terminal-previous-session",
            ),
            ("terminal::Copy", "terminal.copy", "cmd-terminal-copy"),
            ("terminal::Paste", "terminal.paste", "cmd-terminal-paste"),
            (
                "terminal::SelectAll",
                "terminal.select_all",
                "cmd-terminal-select-all",
            ),
            ("terminal::Clear", "terminal.clear", "cmd-terminal-clear"),
            (
                "terminal::PreviousCommand",
                "terminal.previous_command",
                "cmd-terminal-previous-command",
            ),
            (
                "terminal::NextCommand",
                "terminal.next_command",
                "cmd-terminal-next-command",
            ),
            (
                "terminal::CopyCommandOutput",
                "terminal.copy_command_output",
                "cmd-terminal-copy-command-output",
            ),
            (
                "terminal::CopyCommand",
                "terminal.copy_command",
                "cmd-terminal-copy-command",
            ),
            ("terminal::Find", "terminal.find", "cmd-terminal-find"),
        ],
    },
];
