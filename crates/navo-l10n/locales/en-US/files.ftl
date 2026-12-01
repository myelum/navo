
-bin = { PLATFORM() ->
    [windows] Recycle Bin
   *[other] Trash
}
files-marks-restore-none = No saved marks match this folder
files-marks-hidden = { $count ->
    [one] { $count } marked not shown
   *[other] { $count } marked not shown
}
activity-copying = Copying { $count ->
    [one] { $files } file
   *[other] { $files } files
} to { $target }
activity-moving = Moving { $count ->
    [one] { $files } file
   *[other] { $files } files
} to { $target }
activity-recycling = Moving { $count ->
    [one] { $files } file
   *[other] { $files } files
} to the { -bin }
activity-deleting = Deleting { $count ->
    [one] { $files } file
   *[other] { $files } files
}
activity-renaming = Renaming { $count ->
    [one] { $files } file
   *[other] { $files } files
}
activity-linking = Creating { $count ->
    [one] { $files } shortcut
   *[other] { $files } shortcuts
} in { $target }
activity-saving = Saving { $target }
activity-progress = { $done } of { $total }
activity-left = { $time } left
activity-pausing = Pausing…
activity-paused = Paused
activity-copy-failed = { $count ->
    [one] { $files } file could not be copied
   *[other] { $files } files could not be copied
}
activity-move-failed = { $count ->
    [one] { $files } file could not be moved
   *[other] { $files } files could not be moved
}
activity-recycle-failed = { $count ->
    [one] { $files } file could not be moved to the { -bin }
   *[other] { $files } files could not be moved to the { -bin }
}
activity-delete-failed = { $count ->
    [one] { $files } file could not be deleted
   *[other] { $files } files could not be deleted
}
activity-rename-failed = { $count ->
    [one] { $files } file could not be renamed
   *[other] { $files } files could not be renamed
}
activity-undoing = Undoing the rename of { $count ->
    [one] { $items } item
   *[other] { $items } items
}
activity-undone = Undid the rename of { $count ->
    [one] { $items } item
   *[other] { $items } items
}
activity-undo-failed = The undo of the rename of { $count ->
    [one] { $items } item
   *[other] { $items } items
} did not finish
activity-chip-undo = Undo { $percent }
activity-chip-undo-failed = Undo failed
activity-chip-undone = Undid { $count ->
    [one] { $items } item
   *[other] { $items } items
}
activity-undo-hint = { $key } undo
activity-undo-missing = { $count ->
    [one] { $count } file could not be restored
   *[other] { $count } files could not be restored
}
activity-undo-skipped = { $count ->
    [one] { $items } item had changed and was left as it is
   *[other] { $items } items had changed and were left as they are
}
activity-undo-left = { $count ->
    [one] Still under a temporary name: { $names }
   *[other] Still under temporary names: { $names }
}
activity-rename-left = Still renamed: { $names }
activity-link-failed = { $count ->
    [one] { $files } shortcut could not be created
   *[other] { $files } shortcuts could not be created
}
activity-save-failed = The file could not be saved
activity-copied = Copied { $count ->
    [one] { $items } item
   *[other] { $items } items
} to { $target }
activity-moved = Moved { $count ->
    [one] { $items } item
   *[other] { $items } items
} to { $target }
activity-copied-skipped = Copied { $count ->
    [one] { $items } item
   *[other] { $items } items
} to { $target }, skipped { $skipped }
activity-moved-skipped = Moved { $count ->
    [one] { $items } item
   *[other] { $items } items
} to { $target }, skipped { $skipped }
activity-copied-none = Nothing copied: { $count ->
    [one] { $items } item already there was skipped
   *[other] { $items } items already there were skipped
}
activity-moved-none = Nothing moved: { $count ->
    [one] { $items } item already there was skipped
   *[other] { $items } items already there were skipped
}
activity-recycled = Moved { $count ->
    [one] { $items } item
   *[other] { $items } items
} to the { -bin }
activity-deleted = Deleted { $count ->
    [one] { $items } item
   *[other] { $items } items
}
activity-renamed = Renamed { $count ->
    [one] { $items } item
   *[other] { $items } items
}
activity-linked = Created { $count ->
    [one] { $items } shortcut
   *[other] { $items } shortcuts
} in { $target }
activity-saved = Saved { $target }
activity-dragging = Dragging { $count ->
    [one] { $items } item
   *[other] { $items } items
}
activity-drag-keys = Ctrl copy · Shift move · Alt shortcut · Esc cancel
files-copy-confirm = Copy { $items } to { $target }?
files-copy-label = Copy
files-move-confirm = Move { $items } to { $target }?
files-move-label = Move
files-link-confirm = Create shortcuts for { $items } in { $target }?
files-link-label = Create shortcuts
files-keep-structure = Keep folder structure
link-verb = Create shortcuts for
link-verb-running = Creating shortcuts for
link-verb-done = Created shortcuts for
save-verb = Save
save-verb-running = Saving
save-verb-done = Saved
files-save-confirm = Save { $target }?
files-save-label = Save
files-rename-confirm = Rename { $items }?
activity-percent = { $percent }%
activity-chip-copy = Copy { $percent }
activity-chip-move = Move { $percent }
activity-chip-delete = Delete { $percent }
activity-chip-recycle = Recycle { $percent }
activity-chip-rename = Rename { $percent }
activity-chip-link = Shortcuts { $percent }
activity-chip-save = Save { $percent }
activity-chip-paused = { $chip } · Paused
activity-chip-copy-failed = Copy failed
activity-chip-kept = Kept files
activity-chip-move-failed = Move failed
activity-chip-delete-failed = Delete failed
activity-chip-recycle-failed = Recycle failed
activity-chip-rename-failed = Rename failed
activity-chip-link-failed = Shortcuts failed
activity-chip-save-failed = Save failed
activity-chip-copied = Copied { $count ->
    [one] { $items } item
   *[other] { $items } items
}
activity-chip-moved = Moved { $count ->
    [one] { $items } item
   *[other] { $items } items
}
activity-chip-deleted = Deleted { $count ->
    [one] { $items } item
   *[other] { $items } items
}
activity-chip-recycled = Recycled { $count ->
    [one] { $items } item
   *[other] { $items } items
}
activity-chip-renamed = Renamed { $count ->
    [one] { $items } item
   *[other] { $items } items
}
activity-chip-linked = Created { $count ->
    [one] { $items } shortcut
   *[other] { $items } shortcuts
}
activity-chip-saved = Saved
activity-chip-copied-none = Nothing copied
activity-chip-moved-none = Nothing moved
activity-strip = Activity
activity-pause = Pause
activity-resume = Resume
activity-cancel = Cancel
activity-show = Show
activity-dismiss = Dismiss
activity-stop = Stop
activity-open-folder = Open folder
activity-retry = Retry
activity-undo = Undo
perf-recording = Recording performance · { $time }
perf-saved = Performance recording saved
perf-not-saved = Performance recording not saved
perf-no-service = this build cannot save recordings
activity-all = All { $count }
activity-drawer-title = { $count ->
    [one] { $items } activity
   *[other] { $items } activities
}
activity-drawer-close = Close
drag-move = Move { $count ->
    [one] { $count } item
   *[other] { $count } items
} to { $target }
drag-copy = Copy { $count ->
    [one] { $count } item
   *[other] { $count } items
} to { $target }
drag-link = Create { $count ->
    [one] { $count } shortcut
   *[other] { $count } shortcuts
} in { $target }
drag-carry = { $count ->
    [one] { $name }
   *[other] { $count } items
}
drag-keys = Ctrl copy · Shift move · Alt shortcut · Esc cancel
drag-refused-same-folder = Already in this folder
drag-refused-into-itself = Cannot drop a folder into itself
drag-refused-list-changed = The list changed during the drag. Nothing was moved.
drag-refused-results = Search results are not a folder. Choose a real folder.
files-path-copied = { $count ->
    [one] Copied path
   *[other] Copied { $count } paths
}
activity-rename-log-failed = Renamed, but could not write rename.log: { $error }. Check the profile folder.

drag-refused-platform = These files cannot be dragged here.
drag-refused-effect = The source does not allow this operation.
drag-refused-modal = Close the open dialog before dropping files.
drag-drop-title = Drop files
drag-drop-copy = Copy here
drag-drop-move = Move here
drag-drop-link = Create shortcuts here
drag-drop-cancel = Cancel

path-bar-label = Path
path-edit-label = Edit path
path-edit-tip = Edit path ({ $keys })
path-hidden-menu = Hidden folders
path-hidden-show = Show hidden folders

drag-refused-path = Cannot drop { $path }. Only absolute local paths are supported.

shell-menu-loading = Loading Windows items…
shell-menu-slow = Windows menu is slow
tabs-more = { $count ->
    [one] { $count } more tab
   *[other] { $count } more tabs
}
tabs-hidden-menu = Hidden tabs
tabs-label = Tabs
tabs-close = Close tab

recently-deleted-title = Recently deleted
recently-deleted-loading = Loading…
recently-deleted-empty-title = Nothing deleted recently
recently-deleted-empty-body = Deleted files wait here by day, then go for good.
recently-deleted-today = Today
recently-deleted-yesterday = Yesterday
recently-deleted-summary = { $count ->
    [one] { $count } item
   *[other] { $count } items
} · { $size }
recently-deleted-expires = expires in { $span }
recently-deleted-expiring = expiring now
recently-deleted-in-use = In use
recently-deleted-attention = Needs attention
recently-deleted-working = Working…
recently-deleted-replaced = Replaced
recently-deleted-restore = Restore
recently-deleted-delete = Delete now
recently-deleted-restored = Restored { $name } to { $folder }
recently-deleted-purged = Deleted { $name } for good
recently-deleted-delete-title = Delete { $name } now?
recently-deleted-delete-summary = { $size } leaves Recently deleted for good. This cannot be undone.
recently-deleted-delete-confirm = Delete now

command-center-content-footer-open = { $key } open hit
command-center-content-footer-pane = { $key } results to pane
command-center-content-footer-flags = Alt+R regex · Alt+C case
command-center-content-case = Case
command-center-content-regex = Regex

find-title-empty = Search
find-path = search: { $text }
find-path-filtered = search: { $text } · { $filters }
find-counts = { $hits } hits in { $files } files
find-searching = Searching · { $counts } · Esc stop
find-token-error-unclosed-quote = Unclosed quote
find-token-error-size = size: needs a number, like <50MB
find-token-error-modified = mod: use 7d, <7d, >2026-10-01 or today
find-token-error-attribute = attr: use hidden, readonly, system or archive; prefix - to exclude
find-token-error-within = in: needs a folder
find-token-error-archives = arc: use on or off
find-token-error-git = git: use on or off
find-token-error-regex = re: needs a pattern
find-token-error-regex-syntax = re: { $error }
find-token-error-extensions = ext: needs extensions, like c,h,map
find-token-error-name = name: use masks like *.rs;!test* or /regex/
find-token-error-depth = depth: use a number from 0 to { $max }
find-token-error-toggle = { $key }: use on or off
find-token-error-hex = hex: use pairs like 4D 5A, up to { $max } bytes
find-token-error-encoding = enc: use auto, ansi, dos, utf8 or utf16
find-column-folder = Folder
find-save-off = Saving is off
files-recycle-confirm = Move { $items } to the { -bin }?
job-route-recycle = { $from } → { -bin }

pane-empty-folder = This folder is empty
pane-empty-folder-hint = Drop files here or press F7 to create a folder.
pane-empty-filter = No files match the filter. Esc clears it.
pane-empty-filter-title = No items match
pane-empty-filter-hint = Items in this folder are hidden by the active filter.
pane-empty-clear-filter = Clear filter
pane-error-title = Could not open this folder
pane-error-retry = Retry
pane-nav-back = Back
pane-nav-forward = Forward
pane-nav-up = Parent folder
pane-nav-tip = { $label } ({ $keys })

# The bar over a pane's list while items are marked.
selection-bar-label = Marked items
selection-bar-count = { $count } marked
selection-bar-copy = Copy
selection-bar-move = Move
selection-bar-rename = Rename
selection-bar-delete = Delete
selection-bar-clear = Unmark all
selection-bar-tip = { $label } ({ $keys })
pane-git-changed = { $count } changed
pane-git-conflicts = { $count ->
    [one] { $count } conflict
   *[other] { $count } conflicts
}
files-cloud-placeholder = Online-only file — opens after download
files-date-yesterday = Yesterday

archive-unsafe-parent = Unsafe name: it leads out of the archive (..)
archive-unsafe-absolute = Unsafe name: it starts at a disk root
archive-unsafe-drive = Unsafe name: it names a drive
archive-unsafe-nul = Unsafe name: it holds a null character
archive-unsafe-windows = Unsafe name: Windows cannot use it
archive-read-only = Archives are read-only here. Copy files out with F5.
archive-no-clipboard = Archive entries can't go on the clipboard. Copy them out with F5.
archive-skipped-unsafe = { $count ->
    [one] 1 item skipped: unsafe name
   *[other] { $count } items skipped: unsafe names
}
activity-kept = { $name }: completed with problems
