find-window-new-tab = New search
find-window-add-tab = New search tab
find-window-pin = Keep above other windows
find-window-unpin = Stop keeping above other windows
find-window-minimize = Minimise
find-status-chip = Find results
find-status-chip-count = Find results ({ $count })
find-query-placeholder = Search text or filters…
find-query-strip-label = Search query
find-query-case = Aa
find-query-regex = .*
find-query-stop = Stop
find-query-run-again = Run again
find-query-remove-token = Remove { $token }
find-query-more-tokens = +{ $count }
find-progress-searching = Searching files
find-summary-hits = { $count ->
    [one] { $count } hit
   *[other] { $count } hits
}
find-summary-files = { $count ->
    [one] { $count } file
   *[other] { $count } files
}
find-summary-counts = { $hits } in { $files }
find-summary-searched = { $count ->
    [one] { $count } file searched
   *[other] { $count } files searched
}
find-summary-with-searched = { $counts } · { $searched }
find-summary-roots = { $count ->
    [one] { $count } folder
   *[other] { $count } folders
}
find-summary-unreachable = { $count ->
    [one] { $count } unreachable
   *[other] { $count } unreachable
}
find-summary-part = { $base } · { $extra }
find-summary-view-mode = View mode
find-summary-folders = Folders
find-summary-flat = Flat
find-summary-lines = Lines
find-summary-keep = Keep
find-results-list-label = Search results
find-row-more = +{ $count } more
find-row-not-stored = +{ $count } not stored
find-root-folder = .
find-state-empty-title = No hits
find-state-empty-remove-filter = Remove { $token }
find-state-empty-show-lines = Show match lines (Alt+H)
find-state-empty-edit = Edit query (Ctrl+L)
find-state-edit-query = Edit query (Ctrl+L)
find-state-unreachable-title = { $count ->
    [one] 1 folder could not be searched
   *[other] { $count } folders could not be searched
}
find-state-unreachable-summary = { $heading }: { $paths }
find-list-separator = { ", " }
find-state-search-rest = Search the rest
find-state-skipped-count = { $count ->
    [one] 1 file skipped
   *[other] { $count } files skipped
}
find-state-show-skipped = Show skipped
find-state-hide-skipped = Hide skipped
find-state-skipped-summary = Binary, oversized, or unreadable files were skipped during search.
find-state-trimmed = Earlier hit lines were trimmed to stay within the memory budget.
find-state-lines-stopped = Hit line storage paused at the memory limit; file and hit counts continue.
find-state-offsets-full = Result buffer limit reached; narrow your query to see more matches.
find-footer-label = Find results footer
find-footer-reveal-in = Reveal in { $pane }
find-footer-swap = swap
find-footer-ops-to = F5 F6 → { $pane }
find-footer-pane-chip-sep = |
find-footer-pane-chip-label = { $reveal } | { $swap } | { $ops }
find-footer-open-pane-tab = Open as pane tab
find-pane-left = Left
find-pane-right = Right
find-pane-numbered = Pane { $number }
find-pane-tab-one-folder = Pane tabs search one folder
find-op-archive-excluded = { $count ->
    [one] 1 file inside an archive was skipped
   *[other] { $count } files inside archives were skipped
}
find-keep-title = Keep results
find-keep-name-label = Name
find-keep-name-placeholder = Name this collection…
find-keep-kind-label = Save as
find-keep-saved-search-label = Saved search
find-keep-saved-search-hint = Query and folders
find-keep-snapshot-label = Snapshot
find-keep-snapshot-hint = { $count ->
    [one] 1 matched file
   *[other] { $count } matched files
}
find-keep-save = Save
find-keep-cancel = Cancel
find-keep-name-empty = Enter a name before saving.
find-keep-snapshot-too-many = Snapshots support up to { $limit } files ({ $count } matched). Save as a search instead.
find-keep-saved-search = Saved search “{ $name }”.
find-keep-saved-snapshot = { $count ->
    [one] Saved snapshot “{ $name }” (1 file).
   *[other] Saved snapshot “{ $name }” ({ $count } files).
}
find-keep-save-failed = Could not save: { $error }

cmd-find-results-focus = Go to find results
cmd-find-results-up = Up
cmd-find-results-down = Down
cmd-find-results-page-up = Page up
cmd-find-results-page-down = Page down
cmd-find-results-first = First row
cmd-find-results-last = Last row
cmd-find-results-reveal = Reveal in pane
cmd-find-results-reveal-and-leave = Reveal and switch to Navo
cmd-find-results-back-to-navo = Switch to Navo
cmd-find-results-copy = Copy to target pane
cmd-find-results-move = Move to target pane
cmd-find-results-swap-target = Swap target pane
cmd-find-results-view = View file
cmd-find-results-mark = Mark file
cmd-find-results-open-as-pane-tab = Open as pane tab
cmd-find-results-next-tab = Next search tab
cmd-find-results-previous-tab = Previous search tab
cmd-find-results-new-tab = New search tab
cmd-find-results-close-tab = Close search tab
cmd-find-results-edit-query = Edit query
cmd-find-results-run-again = Run search again
cmd-find-results-toggle-case = Match case
cmd-find-results-toggle-regex = Regular expression
cmd-find-results-toggle-groups = Group by folder
cmd-find-results-toggle-lines = Show or hide match lines
cmd-find-results-keep = Save search or snapshot
cmd-find-results-stop = Stop search
