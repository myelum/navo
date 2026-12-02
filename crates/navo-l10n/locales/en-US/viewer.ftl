trace-format-asc = Vector ASC
trace-format-trc = PEAK TRC
trace-format-trc-version = PEAK TRC { $version }
trace-format-blf = Vector BLF
trace-follow-unavailable = Follow is not available for Vector BLF files
pdf-no-engine-detail = Navo could not load its PDF component, so it cannot draw PDFs. View as Text or View as Hex still works.
pdf-no-helper-detail = Navo could not start the process that reads PDFs. View as Text or View as Hex still works.
pdf-unconfined-title = Cannot open this PDF safely.
pdf-unconfined-detail = Navo could not limit what the PDF reader may access, so it did not start it. View as Hex still works.
pdf-link-page = Page { $page }
pdf-link-unsupported = This link type is not followed
pdf-link-not-opened = Not opened: { $scheme } links
pdf-link-scheme-unknown = unknown
pdf-outline-empty = This PDF has no outline. Use Pages, or Find to jump to a heading.
columns-resize = Resize { $column }
columns-fit-hint = Double-click to fit
pdf-outline-unreadable = Navo could not read this PDF's outline.
viewer-memory-folded = { $count } folded
viewer-memory-padding-gaps = { $count ->
    [one] { $count } padding gap
   *[other] { $count } padding gaps
}
space-strip-label = { $region } memory strip
space-strip-tip = { $name } · { $kind } · { $size } at { $address }
space-strip-tip-object = { $name } · { $kind } · { $size } at { $address } · { $object }
space-strip-sections = { $count } sections · { $size }
space-strip-symbols = { $count } symbols · { $size }
space-kind-code = code
space-kind-rodata = read-only data
space-kind-data = data
space-kind-bss = bss
space-kind-other = other
space-kind-fill = linker fill
space-kind-free = free
space-kind-reserved = reserved
space-usage-label = { $name }: { $percent }% used, { $free } free
space-usage-label-overflow = { $name }: { $percent }% used, overflow by { $overflow }
space-usage-label-unknown = { $name }: { $used } used, free not known
space-usage-label-sizeless = { $name }: { $used } used
space-usage-line = { $used } used · { $free } free · of { $total }
space-usage-line-reserved = { $used } used · { $free } free · { $reserved } reserved · of { $total }
space-usage-line-overflow = { $used } used · overflow by { $overflow } · of { $total }
space-usage-line-overflow-reserved = { $used } used · { $reserved } reserved · overflow by { $overflow } · of { $total }
space-usage-used = { $used } used
space-usage-unknown = free not known: no .map or .mdf beside this file
space-budget-overflow = Overflow by { $overflow } ({ $percent }%)
space-budget-headroom = Headroom { $free } ({ $percent }%)
space-budget-largest-gap = { $count ->
    [one] Largest free gap { $size } ({ $count } gap)
   *[other] Largest free gap { $size } ({ $count } gaps)
}
space-file-bytes-title = File bytes
space-file-bytes-label = File bytes: { $loaded } loaded, { $dwarf } DWARF, { $notes } notes, { $symbols } symbols and strings, { $other } other
space-file-loaded = loaded
space-file-dwarf = DWARF
space-file-notes = notes
space-file-symbols = symbols and strings
space-file-other = other
space-file-part = { $name } · { $size } · { $percent }%
viewer-space-share = { $percent }%
viewer-space-share-estimated = ~{ $percent }%
viewer-space-more = { $count } more
viewer-space-stripped = This file has no symbol table, so bytes cannot be traced to modules.
space-title = Address space
space-scale-compressed = Compress gaps
space-scale-true = True scale
space-loading = Reading the address space…
space-from-regions = regions from { $name }
space-from-regions-and-starts = regions from { $name }, starts from { $starts }
space-only-companion = { $name }, the only .{ $extension } here
space-from-clusters = regions from address clusters
space-from-no-symbols = no symbol table
space-from-map = owners from { $name }
space-from-estimated = owners from symbols ({ $count } estimated)
space-from-symbols = owners from symbols
space-from-flags = kinds from section flags
space-from-names = kinds from section names
space-from-elf = kinds from { $name }
space-from-no-objects = no object file names
space-sibling-too-large = { $name } skipped: too large
space-sibling-not-recognised = { $name } skipped: format not recognised
space-sibling-unreadable = { $name } skipped: could not be read
space-outside = { $count ->
    [one] { $count } section outside the regions from { $name }
   *[other] { $count } sections outside the regions from { $name }
}
space-who-title = Who uses the flash
space-who-hint = { $region } · { $bytes } used
space-who-none = No loaded bytes to trace.
space-open-module = Open
space-all-modules = All modules
space-treemap-all = All
space-treemap-breadcrumb-label = All > { $group }
space-group-module = Module
space-group-source = Source file
space-group-object = Object file
space-group-section = Section
space-group-no-source = No DWARF lines or source file names in this file
space-group-no-object = No object file names: no .map beside this file and no .o file symbols
space-group-no-owners = No owners in this region
space-group-no-object-map = No object file names in this map
space-inspector-block = BLOCK
space-inspector-group = GROUP
space-inspector-largest = LARGEST ITEMS
space-inspector-region = Region
space-inspector-kind = Kind
space-inspector-address = Address
space-inspector-size = Size
space-inspector-items = Items
elf-noise-check = Hide zero-size and ABS
elf-noise-hidden = { $hidden } of { $total } symbols hidden (labels, file names, absolute)
elf-noise-shown = { $count } shown
elf-column-share = Share

elf-hidden = { $count } hidden (zero-size, ABS)
elf-hidden-note = Hidden by the zero-size filter; { $key } shows it.
elf-hidden-note-unbound = Hidden by the zero-size filter.
viewer-map-not-read = Not read: { $names }
viewer-map-not-read-more = Not read: { $names } +{ $count } more
viewer-map-no-sizes = This map lists no symbol sizes
viewer-map-not-read-group = Not read
viewer-mdf-mode = Memory definition
viewer-mdf-not-mdf = Not a memory definition.
viewer-mdf-bad-data = The memory definition view got data it cannot show.
viewer-mdf-nothing = Nothing selected
viewer-mdf-read-error = The file could not be read: { $error }
viewer-mdf-head-chip = Chip
viewer-mdf-head-type = Type
viewer-mdf-head-size = Size
viewer-mdf-head-space = Space
viewer-mdf-head-start-space = Start in space
viewer-mdf-head-end = End
viewer-mdf-head-start-chip = Start on chip
viewer-mdf-no-spaces = No spaces defined
viewer-mdf-spaces = Spaces: { $spaces }
viewer-mdf-line = Line { $line }: { $reason }
viewer-mdf-line-cap = Line { $line }: reading stopped at the { $limit } limit
viewer-description-outline = Outline
viewer-description-inspector = Inspector
viewer-description-move = Move
viewer-description-fold = Fold
viewer-description-toggle-group = Toggle group
viewer-description-pick-dbc = Pick a message or a signal.
viewer-description-pick-a2l = Pick a characteristic or a measurement.
viewer-description-bad-data = The description view got data it cannot show.
space-modules-listed = modules: { $count } from your list
viewer-find-place = { $place } of { $total }
viewer-find-counting = … of { $total }
viewer-find-none = No matches
viewer-find-total = { $count ->
    [one] { $shown } match
   *[other] { $shown } matches
}
viewer-guide-title = Navo user guide
viewer-guide-read-only = The user guide is read-only.
viewer-guide-formatted-only = The user guide opens in the formatted view only.
guide-hint = New to Navo? { $key } opens the user guide.
guide-hint-unbound = New to Navo? The user guide is in the Help menu.
viewer-markdown-heading-missing = Not found: { $name }
viewer-language-title = Language
viewer-language-auto = Auto (detected: { $name })
viewer-language-plain = Plain text
viewer-language-log = Log
viewer-language-not-text = Languages apply to the text view. Alt+1 switches to it.
viewer-language-unsaved = Unsaved changes. Ctrl+S saves; choose the language again to discard them.
viewer-language-menu = Language…
viewer-soft-wrap-menu = Soft wrap
viewer-outline-title = Go to symbol
viewer-outline-empty = No symbols found in this file.
viewer-outline-reading = Reading outline…
viewer-outline-menu = Outline…
viewer-language-button = Syntax
viewer-language-tooltip = Syntax colours (Ctrl+Shift+L)
editor-replace-label = Replace
editor-replace-placeholder = Replace with
editor-replace-one = Replace
editor-replace-all = Replace all
viewer-lint-errors = { $count ->
    [one] { $count } error
   *[other] { $count } errors
}
viewer-lint-warnings = { $count ->
    [one] { $count } warning
   *[other] { $count } warnings
}
viewer-status-read-only = Read-only
viewer-status-editing = Editing
viewer-status-unsaved = Unsaved
viewer-status-saved = Saved
viewer-status-saved-at = Saved { $time }
viewer-status-position = Ln { $line }, Col { $column }
viewer-status-line = Line { $line }
viewer-status-line-of = Line { $line } of { $total }
viewer-status-offset = Offset { $hex } ({ $decimal })
viewer-status-bytes = Bytes
viewer-status-overwrite = Overwrite
viewer-status-lf = LF
viewer-status-crlf = CRLF
viewer-status-mixed = Mixed
viewer-status-edit-tooltip = Edit this file (Ctrl+E)
viewer-status-save-tooltip = Save (Ctrl+S)
viewer-status-position-tooltip = Go to line (Ctrl+G)
viewer-status-offset-tooltip = Go to offset (Ctrl+G)
viewer-status-line-ends-tooltip = Line endings
viewer-status-problems-label = Next problem (F8)
viewer-status-crumb-tooltip = Show in files
viewer-status-crumb-unsaved = Unsaved changes. Save with Ctrl+S, then click the folder again.
viewer-image-eyedropper = Eyedropper
viewer-image-colour-hint = Point at a pixel to read its colour; a click copies its Hex.
viewer-image-colour-hex = Hex
viewer-image-colour-rgb = RGB
viewer-image-colour-oklch = OKLCH
viewer-image-colour-copy = Copy { $format }
viewer-image-colour-copied = Copied { $value }
viewer-image-colour-none = Point at a pixel first.
viewer-image-svg-source = SVG source
viewer-image-svg-source-tooltip = Show or hide SVG source (S)
editor-regex-button = Regex
editor-regex-invalid = Invalid pattern:
editor-regex-too-complex = Pattern is too complex
editor-regex-find-all = Find all uses plain text. Turn off Regex (Alt+R) first.
editor-regex-capped = { $shown }+ matches
editor-regex-capped-place = { $place } of { $shown }+
viewer-save-as = Save as
viewer-save-as-encoding = Save as { $name }
viewer-line-endings = Line endings
viewer-line-endings-loaded = Line endings as loaded
viewer-line-endings-lf = Unix line endings (LF)
viewer-line-endings-crlf = Windows line endings (CRLF)
viewer-save-unmappable = Could not save: '{ $character }' on line { $line } cannot be saved in this encoding. Nothing was written.
viewer-save-as-pending = Ctrl+S saves it as { $name } with { $endings ->
    [lf] LF line endings
    [crlf] CRLF line endings
   *[loaded] the loaded line endings
}.
tree-query-label = Query
tree-query-placeholder = $..name
tree-query-error = { $message } at column { $column }
editor-filter-button = Filter lines
editor-filter-keep = Keep matching lines
editor-filter-remove = Remove matching lines
editor-filter-copy = Copy matching lines
editor-filter-bookmark = Bookmark matching lines
editor-filter-edit-first = Keep and Remove change the text. Ctrl+E edits first.
editor-filter-copied = { $count ->
    [one] Copied 1 line.
   *[other] Copied { $count } lines.
}
editor-filter-bookmarked = { $count ->
    [one] Bookmarked 1 line.
   *[other] Bookmarked { $count } lines.
}
hex-inspector-label = Inspector
hex-inspector-title = Offset { $offset }
hex-inspector-button = Inspector (Ctrl+I)
hex-inspector-reading = Reading the bytes…
hex-inspector-move = Move the cursor
hex-inspector-close = Close
hex-inspector-i8 = i8
hex-inspector-u8 = u8
hex-inspector-i16-le = i16 LE
hex-inspector-i16-be = i16 BE
hex-inspector-u16-le = u16 LE
hex-inspector-u16-be = u16 BE
hex-inspector-i32-le = i32 LE
hex-inspector-i32-be = i32 BE
hex-inspector-u32-le = u32 LE
hex-inspector-u32-be = u32 BE
hex-inspector-i64-le = i64 LE
hex-inspector-i64-be = i64 BE
hex-inspector-u64-le = u64 LE
hex-inspector-u64-be = u64 BE
hex-inspector-f32-le = f32 LE
hex-inspector-f32-be = f32 BE
hex-inspector-f64-le = f64 LE
hex-inspector-f64-be = f64 BE
hex-inspector-utf8 = UTF-8 char
hex-inspector-utf16-le = UTF-16 LE char
hex-inspector-utf16-be = UTF-16 BE char
hex-inspector-unix-u32 = Unix time (u32 LE)
hex-inspector-unix-i64 = Unix time (i64 LE)
hex-inspector-bits = Bits
hex-inspector-crc32 = CRC32
hex-inspector-sha256 = SHA-256
hex-inspector-blake3 = BLAKE3
hex-inspector-computing = Computing…
hex-inspector-copy = Copy { $name }
hex-inspector-copied = Copied { $name }
hex-inspector-strings = Strings · { $count }
hex-inspector-strings-capped = Strings · the first { $count } shown
hex-inspector-strings-computing = Strings · computing…
hex-inspector-strings-label = Strings
hex-inspector-tab = Hashes and strings
hex-inspector-enter = Copy or go to
hex-edit-mode = Hex · edit
hex-edit-modified = { $count ->
    [one] 1 byte modified
   *[other] { $count } bytes modified
}
hex-edit-saving = Saving…
hex-edit-conflict = Changed on disk since it was opened. Save refused.
hex-edit-stamp-error = Cannot inspect file stamp: { $error }
hex-edit-stamp-missing = Cannot verify file stamp before saving.
hex-edit-cannot-save = Files cannot be saved here.
hex-edit-save-failed = Could not save.

# In-App User Guide (F1 / Shift+F1) shell, search, Quick Start cards, and Keyboard Cheat Sheet.
guide-search-placeholder = Search guide & shortcuts…
guide-search-label = Search user guide
guide-search-clear = Clear search
guide-search-count = { $count ->
    [one] { $count } match
   *[other] { $count } matches
}
guide-search-summary = Showing { $count ->
    [one] { $count } match
   *[other] { $count } matches
} for “{ $query }”
guide-search-empty-title = No matches found
guide-search-empty-body = Try a different keyword or clear the search filter.
guide-toc-heading = Chapters
guide-toc-region = Guide chapters
guide-toc-cheatsheet = Keyboard cheat sheet
guide-cheatsheet-btn = Cheat sheet
guide-cheatsheet-title = Keyboard cheat sheet
guide-cheatsheet-lead = Compact shortcut reference for daily Navo workflows.
guide-quickstart-heading = Quick start
guide-qs-1-title = Navigate panes
guide-qs-1-desc = Switch panes with Tab, open folders with Enter, and step up with Backspace.
guide-qs-2-title = Mark & operate
guide-qs-2-desc = Mark items with Space or Insert, copy with F5, move with F6, and undo with Ctrl+Z.
guide-qs-3-title = Jump anywhere
guide-qs-3-desc = Open Command Center with Ctrl+K for commands and files, or Alt+F7 to search inside files.
guide-cheat-group-navigation = Navigation & Panes
guide-cheat-group-tabs = Tabs & Path Bar
guide-cheat-group-marking = Selecting & Marking
guide-cheat-group-file-ops = File Ops & Safety Net
guide-cheat-group-find = Command Center & Find
guide-cheat-group-viewers = Viewer, Editor & Compare
guide-cheat-switch-pane = Switch active pane
guide-cheat-open-item = Open folder or launch file
guide-cheat-parent = Parent folder
guide-cheat-history = Back / Forward history
guide-cheat-layout = Layout switcher
guide-cheat-reload = Reload folder
guide-cheat-new-tab = New tab
guide-cheat-close-tab = Close tab
guide-cheat-next-tab = Next / Previous tab
guide-cheat-clone-tab = Clone tab to other pane
guide-cheat-edit-path = Edit path as text
guide-cheat-drives = Drive picker
guide-cheat-copy-path = Copy full path
guide-cheat-toggle-mark = Toggle mark on cursor
guide-cheat-mark-step = Mark and step down
guide-cheat-range-mark = Extend range mark
guide-cheat-mark-all = Mark all / Unmark all
guide-cheat-copy = Copy to target pane
guide-cheat-move = Move to target pane
guide-cheat-new-folder = New folder
guide-cheat-rename = Rename / Multi-rename
guide-cheat-delete = Delete to Trash / Bin
guide-cheat-delete-perm = Permanent delete
guide-cheat-undo = Undo last operation
guide-cheat-command-center = Command Center
guide-cheat-find-content = Search inside files
guide-cheat-reveal = Reveal in parent folder
guide-cheat-other-pane = Open hit in other pane
guide-cheat-new-tab-hit = Open hit in new tab
guide-cheat-clipboard = Clipboard history
guide-cheat-view-file = View file (Text / Hex / Rich)
guide-cheat-edit-file = Edit file / Switch to editor
guide-cheat-find-viewer = Find in viewer
guide-cheat-follow = Follow growing file (tail)
guide-cheat-compare = Compare two panes
guide-cheat-diff-change = Next / Previous diff change
guide-cheat-git = Git repository menu
guide-cheat-settings = Open Settings

viewer-draft-found = Unsaved draft found.
viewer-draft-found-changed = Unsaved draft found (file changed on disk).
viewer-draft-restore = Restore
viewer-draft-discard = Discard
viewer-draft-restore-tooltip = Restore unsaved draft (Alt+Shift+R)
viewer-draft-discard-tooltip = Discard unsaved draft (Alt+Shift+D)
editor-transform-edit-first = This command changes the text. Ctrl+E edits first.
editor-codec-invalid = Could not decode at byte { $at }: { $reason }.
editor-codec-not-utf8 = Decoded bytes are not valid UTF-8.
editor-invisible-none = No invisible characters found.
editor-invisible-found = { $count ->
    [one] 1 invisible character ({ $kind } on line { $line }).
   *[other] { $count } invisible characters (first: { $kind } on line { $line }).
}
editor-invisible-zero-width = zero-width character
editor-invisible-bidi = bidi mark
editor-invisible-bom = mid-file BOM
editor-invisible-nbsp = non-breaking space
editor-invisible-smart-quote = smart quote
editor-format-unsupported = Formatting supports JSON, TOML, and XML files.
editor-format-error = Cannot format: line { $line }: { $message }

table-stats-count = Count
table-stats-nulls = Nulls
table-stats-distinct = Distinct
table-stats-min = Min
table-stats-max = Max
table-stats-empty = —
table-stats-computing = Computing column stats…
table-stats-sampled = Loaded rows
table-stats-capped = { $count }+
table-stats-summary = { $column } · Count { $count } · Nulls { $nulls } · Distinct { $distinct } · Min { $min } · Max { $max }
table-mode-sqlite = SQLite
table-mode-xlsx = XLSX
table-mode-ods = ODS
table-source-local-only = Only local files can open as structured tables.
table-source-loading = Loading sheet…
table-source-empty = No tables or sheets in this file.
table-source-sheets = Sheets
table-source-capped = Showing { $shown } of { $total } rows
table-sql-label = SQL
table-sql-placeholder = SELECT * FROM … (read-only)
table-sql-run = Run
table-sql-reset = Reset
table-sql-running = Running query…
table-sql-result = { $count ->
    [one] 1 row
   *[other] { $count } rows
}
table-sql-result-capped = First { $count } rows

log-tools-button = Log tools
log-tools-tooltip = Filter log levels and lines
log-tools-include-label = Include
log-tools-include-placeholder = Include regex…
log-tools-exclude-label = Exclude
log-tools-exclude-placeholder = Exclude regex…
log-tools-clear = Clear
log-tools-level-on = { $level } shown
log-tools-level-off = { $level } hidden
log-tools-matched = { $count ->
    [one] 1 line
   *[other] { $shown } lines
}
log-tools-matching = { $shown }+ lines…
log-tools-regex-invalid = Invalid filter: { $error }
log-tools-regex-too-complex = Filter pattern is too complex
log-tools-empty = No lines match the current filter.
log-tools-delta = Δt
log-tools-delta-tooltip = Show time delta between visible lines
log-tools-jsonl = JSONL
log-tools-jsonl-tooltip = Show JSONL keys as structured columns
log-tools-jsonl-none = No JSON objects on this page.
