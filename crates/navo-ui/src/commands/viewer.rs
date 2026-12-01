use super::Group;

pub(super) const GROUPS: [Group; 6] = [
    Group {
        context: "Viewer",
        commands: &[
            ("viewer::SaveFile", "viewer.save", "cmd-viewer-save"),
            ("viewer::CloseViewer", "viewer.close", "cmd-viewer-close"),
            ("viewer::EditFile", "viewer.edit", "cmd-viewer-edit"),
            (
                "viewer::ShowText",
                "viewer.show_text",
                "cmd-viewer-show-text",
            ),
            ("viewer::ShowHex", "viewer.show_hex", "cmd-viewer-show-hex"),
            (
                "viewer::ShowRich",
                "viewer.show_rich",
                "cmd-viewer-show-rich",
            ),
            (
                "viewer::ListerText",
                "lister.show_text",
                "cmd-lister-show-text",
            ),
            (
                "viewer::ListerHex",
                "lister.show_hex",
                "cmd-lister-show-hex",
            ),
            (
                "viewer::ListerRich",
                "lister.show_rich",
                "cmd-lister-show-rich",
            ),
            (
                "viewer::FindOnEnter",
                "lister.find_next",
                "cmd-lister-find-next",
            ),
            (
                "viewer::SpaceKey",
                "lister.page_or_next_image",
                "cmd-lister-page-or-next-image",
            ),
            (
                "viewer::BackspaceKey",
                "lister.previous_image",
                "cmd-lister-previous-image",
            ),
            (
                "viewer::NextFile",
                "viewer.next_file",
                "cmd-viewer-next-file",
            ),
            (
                "viewer::PreviousFile",
                "viewer.previous_file",
                "cmd-viewer-previous-file",
            ),
            ("viewer::RowUp", "viewer.line_up", "cmd-viewer-line-up"),
            (
                "viewer::RowDown",
                "viewer.line_down",
                "cmd-viewer-line-down",
            ),
            ("viewer::PageUp", "viewer.page_up", "cmd-viewer-page-up"),
            (
                "viewer::PageDown",
                "viewer.page_down",
                "cmd-viewer-page-down",
            ),
            (
                "viewer::GoStart",
                "viewer.go_to_start",
                "cmd-viewer-go-to-start",
            ),
            ("viewer::GoEnd", "viewer.go_to_end", "cmd-viewer-go-to-end"),
            (
                "viewer::ScrollLeft",
                "viewer.scroll_left",
                "cmd-viewer-scroll-left",
            ),
            (
                "viewer::ScrollRight",
                "viewer.scroll_right",
                "cmd-viewer-scroll-right",
            ),
            (
                "viewer::OpenGoTo",
                "viewer.go_to_line",
                "cmd-viewer-go-to-line",
            ),
            ("viewer::Back", "viewer.back", "cmd-viewer-back"),
            (
                "viewer::ShowLineEnds",
                "viewer.show_line_ends",
                "cmd-viewer-show-line-ends",
            ),
            ("viewer::ToggleFollow", "viewer.follow", "cmd-viewer-follow"),
            (
                "viewer::ShowMenu",
                "viewer.context_menu",
                "cmd-viewer-context-menu",
            ),
            (
                "viewer::ViewMenu",
                "viewer.view_menu",
                "cmd-viewer-view-menu",
            ),
            (
                "viewer::ChooseEncoding",
                "viewer.encoding",
                "cmd-viewer-encoding",
            ),
            (
                "viewer::ChooseLanguage",
                "viewer.language",
                "cmd-viewer-language",
            ),
            (
                "viewer::LeftDrawer",
                "view.left_drawer",
                "cmd-view-left-drawer",
            ),
            (
                "viewer::RightDrawer",
                "view.right_drawer",
                "cmd-view-right-drawer",
            ),
            (
                "viewer::ToggleLineNumbers",
                "view.line_numbers",
                "cmd-view-line-numbers",
            ),
            (
                "viewer::ToggleOpensInspector",
                "view.opens_inspector",
                "cmd-view-opens-inspector",
            ),
            (
                "viewer::ToggleMemoryStrip",
                "view.memory_strip",
                "cmd-view-memory-strip",
            ),
            ("viewer::ToggleCharts", "view.charts", "cmd-view-charts"),
            (
                "viewer::ToggleRowBars",
                "view.row_bars",
                "cmd-view-row-bars",
            ),
            (
                "viewer::ToggleUsageBars",
                "view.usage_bars",
                "cmd-view-usage-bars",
            ),
            (
                "viewer::ToggleWhoUses",
                "view.who_uses",
                "cmd-view-who-uses",
            ),
            ("viewer::ViewSimple", "view.simple", "cmd-view-simple"),
            ("viewer::ViewRich", "view.rich", "cmd-view-rich"),
            ("viewer::ViewCustom", "view.custom", "cmd-view-custom"),
            (
                "viewer::KeepViewDefault",
                "view.keep_as_default",
                "cmd-view-keep-as-default",
            ),
            (
                "viewer::ResetView",
                "view.reset_to_defaults",
                "cmd-view-reset-to-defaults",
            ),
            (
                "viewer::CopyPathLine",
                "viewer.copy_path_line",
                "cmd-viewer-copy-path-line",
            ),
            ("viewer::OpenFind", "find.open", "cmd-find-open"),
            ("viewer::FindNext", "find.next", "cmd-find-next"),
            ("viewer::FindPrevious", "find.previous", "cmd-find-previous"),
            (
                "viewer::FindSelection",
                "find.selection",
                "cmd-find-selection",
            ),
            (
                "viewer::MatchCase",
                "find.match_case",
                "cmd-find-match-case",
            ),
            ("viewer::OpenReplace", "find.replace", "cmd-find-replace"),
            (
                "viewer::ReplaceAll",
                "find.replace_all",
                "cmd-find-replace-all",
            ),
            ("viewer::ToggleRegex", "find.regex", "cmd-find-regex"),
            ("viewer::Mark1", "mark.colour_one", "cmd-mark-colour-one"),
            ("viewer::Mark2", "mark.colour_two", "cmd-mark-colour-two"),
            (
                "viewer::Mark3",
                "mark.colour_three",
                "cmd-mark-colour-three",
            ),
            ("viewer::Mark4", "mark.colour_four", "cmd-mark-colour-four"),
            ("viewer::Mark5", "mark.colour_five", "cmd-mark-colour-five"),
            ("viewer::Mark6", "mark.colour_six", "cmd-mark-colour-six"),
            (
                "viewer::Mark7",
                "mark.colour_seven",
                "cmd-mark-colour-seven",
            ),
            (
                "viewer::Mark8",
                "mark.colour_eight",
                "cmd-mark-colour-eight",
            ),
            ("viewer::ClearMarks", "mark.clear", "cmd-mark-clear"),
            (
                "viewer::ToggleBookmark",
                "bookmark.toggle",
                "cmd-bookmark-toggle",
            ),
            ("viewer::NextBookmark", "bookmark.next", "cmd-bookmark-next"),
            (
                "viewer::PreviousBookmark",
                "bookmark.previous",
                "cmd-bookmark-previous",
            ),
            (
                "viewer::TogglePreview",
                "editor.toggle_preview",
                "cmd-editor-toggle-preview",
            ),
            (
                "viewer::FocusPreview",
                "editor.focus_preview",
                "cmd-editor-focus-preview",
            ),
            (
                "viewer::NextProblem",
                "editor.next_problem",
                "cmd-editor-next-problem",
            ),
            (
                "viewer::PreviousProblem",
                "editor.previous_problem",
                "cmd-editor-previous-problem",
            ),
        ],
    },
    Group {
        context: "Editor",
        commands: &[
            (
                "input::AddCursorAbove",
                "editor.add_cursor_above",
                "cmd-editor-add-cursor-above",
            ),
            (
                "input::AddCursorBelow",
                "editor.add_cursor_below",
                "cmd-editor-add-cursor-below",
            ),
            (
                "viewer::SelectNextOccurrence",
                "editor.select_next_occurrence",
                "cmd-editor-select-next-occurrence",
            ),
            (
                "viewer::SelectAllOccurrences",
                "editor.select_all_occurrences",
                "cmd-editor-select-all-occurrences",
            ),
            (
                "viewer::MoveLineUp",
                "editor.move_line_up",
                "cmd-editor-move-line-up",
            ),
            (
                "viewer::MoveLineDown",
                "editor.move_line_down",
                "cmd-editor-move-line-down",
            ),
            (
                "viewer::DuplicateLine",
                "editor.duplicate_line",
                "cmd-editor-duplicate-line",
            ),
            (
                "viewer::ToggleLineComment",
                "editor.toggle_line_comment",
                "cmd-editor-toggle-line-comment",
            ),
            (
                "viewer::ToggleSoftWrap",
                "editor.toggle_soft_wrap",
                "cmd-editor-toggle-soft-wrap",
            ),
            (
                "viewer::ShowOutline",
                "editor.outline",
                "cmd-editor-outline",
            ),
            (
                "viewer::KeepMatchingLines",
                "editor.keep_matching_lines",
                "cmd-editor-keep-matching-lines",
            ),
            (
                "viewer::RemoveMatchingLines",
                "editor.remove_matching_lines",
                "cmd-editor-remove-matching-lines",
            ),
            (
                "viewer::CopyMatchingLines",
                "editor.copy_matching_lines",
                "cmd-editor-copy-matching-lines",
            ),
            (
                "viewer::BookmarkMatchingLines",
                "editor.bookmark_matching_lines",
                "cmd-editor-bookmark-matching-lines",
            ),
            (
                "viewer::RestoreDraft",
                "editor.restore_draft",
                "cmd-editor-restore-draft",
            ),
            (
                "viewer::DiscardDraft",
                "editor.discard_draft",
                "cmd-editor-discard-draft",
            ),
        ],
    },
    Group {
        context: "MarkdownPreview",
        commands: &[(
            "viewer::LeavePreview",
            "editor.leave_preview",
            "cmd-editor-leave-preview",
        )],
    },
    Group {
        context: "ViewerFind",
        commands: &[
            (
                "viewer::OlderSearch",
                "find.older_search",
                "cmd-find-older-search",
            ),
            (
                "viewer::NewerSearch",
                "find.newer_search",
                "cmd-find-newer-search",
            ),
            ("viewer::FindAll", "find.all", "cmd-find-all"),
        ],
    },
    Group {
        context: "FindAll",
        commands: &[
            ("viewer::ListUp", "find.result_up", "cmd-find-result-up"),
            (
                "viewer::ListDown",
                "find.result_down",
                "cmd-find-result-down",
            ),
            (
                "viewer::ListGo",
                "find.go_to_result",
                "cmd-find-go-to-result",
            ),
            (
                "viewer::ListClose",
                "find.close_results",
                "cmd-find-close-results",
            ),
        ],
    },
    Group {
        context: "Image",
        commands: &[
            ("viewer::FitImage", "image.fit", "cmd-image-fit"),
            (
                "viewer::ActualSize",
                "image.actual_size",
                "cmd-image-actual-size",
            ),
            ("viewer::ZoomIn", "image.zoom_in", "cmd-image-zoom-in"),
            ("viewer::ZoomOut", "image.zoom_out", "cmd-image-zoom-out"),
            (
                "viewer::ToggleInfo",
                "image.toggle_info",
                "cmd-image-toggle-info",
            ),
            ("viewer::CopyImage", "image.copy", "cmd-image-copy"),
            (
                "viewer::ToggleEyedropper",
                "image.eyedropper",
                "cmd-image-eyedropper",
            ),
            (
                "viewer::CopyColourHex",
                "image.copy_hex",
                "cmd-image-copy-hex",
            ),
            (
                "viewer::CopyColourRgb",
                "image.copy_rgb",
                "cmd-image-copy-rgb",
            ),
            (
                "viewer::CopyColourOklch",
                "image.copy_oklch",
                "cmd-image-copy-oklch",
            ),
            (
                "viewer::CopyFilePath",
                "image.copy_path",
                "cmd-image-copy-path",
            ),
        ],
    },
];
