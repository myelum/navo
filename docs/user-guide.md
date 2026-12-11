# Navo user guide

This guide is for people who try Navo for the first time. You do not need to know Total Commander. It lists what Navo does today. Keys are written like `Ctrl+K`.

## Contents

- [Start here](#start-here)
- [Moving around](#moving-around)
- [Finding things](#finding-things)
- [Working with files](#working-with-files)
- [Safety net and undo](#safety-net-and-undo)
- [Viewing and editing](#viewing-and-editing)
- [Layouts, panes and workspaces](#layouts-panes-and-workspaces)
- [Clipboard history](#clipboard-history)
- [Git](#git)
- [Compare](#compare)
- [Built-in terminal](#built-in-terminal)
- [Settings and themes](#settings-and-themes)
- [Installing and uninstalling](#installing-and-uninstalling)
- [Updates](#updates)
- [Portable copies and profiles](#portable-copies-and-profiles)
- [Tips for Total Commander users](#tips-for-total-commander-users)
- [Reporting a problem](#reporting-a-problem)

## Start here

Navo is a file manager that you run from the keyboard. It shows folders in panes, side by side. You copy and move files from one pane to the other. The mouse works too, but every action has a key.

Navo is in alpha. Some things are rough. Please tell us what you find.

### The 10 keys to learn first

| Key | What it does |
| --- | --- |
| `Tab` | Switch to the other pane |
| `Enter` | Open the folder or file under the cursor |
| `Backspace` | Go up to the parent folder |
| `Ctrl+K` | Open the command center: find commands, folders and files |
| `F3` | View the file under the cursor |
| `F5` | Copy to the other pane |
| `F6` | Move to the other pane |
| `F7` | Make a new folder |
| `F8` or `Delete` | Delete (to the Recycle Bin on Windows, the Trash on Linux) |
| `Ctrl+Z` | Undo the last file operation |

Two more keys help a lot. `Ctrl+,` opens Settings. `F10` opens the app menu, so you can find any command with the mouse.

If you forget a key, press `Ctrl+K` and type the name of what you want to do.

## Moving around

### Panes

Navo shows up to four panes. The active pane is the one that has the cursor. Press `Tab` to move to the other pane and `Shift+Tab` to go back. Click anywhere on a pane's header to make that pane active.

`F5` and `F6` send files to the target pane. The target has a dashed outline and an "F5/F6" tag.

Press `Ctrl+Shift+1` to `Ctrl+Shift+4` to jump to pane 1 to 4. Panes are numbered from top to bottom, then left to right.

### In the file list

- `Up`, `Down`, `PgUp`, `PgDn`, `Home` and `End` move the cursor.
- `Enter` opens a folder, or opens a file with its default app.
- `Backspace` goes to the parent folder.
- `Alt+Left` goes back. `Alt+Right` goes forward. This works like history in a browser.
- `Ctrl+R` reloads the folder.
- `Ctrl+F3`, `Ctrl+F4`, `Ctrl+F5` and `Ctrl+F6` sort by name, extension, date and size.
- `F9` copies the full path of the item under the cursor.

### Tabs

Each pane holds any number of tabs.

- `Ctrl+T` opens a new tab.
- `Ctrl+W` closes the tab.
- Every tab has an X. On the active tab it is always visible. On other tabs it shows when you hover.
- Middle-click on a tab closes it.
- Closing the last tab of a pane closes the pane. If it is the only pane, Navo leaves a fresh tab instead.
- `Ctrl+Tab` and `Ctrl+PgDn` go to the next tab. `Ctrl+Shift+Tab` and `Ctrl+PgUp` go to the previous tab.
- `Ctrl+1` to `Ctrl+8` go to tab 1 to 8. `Ctrl+9` goes to the last tab.
- `Ctrl+Shift+Up` clones the tab into the other pane.

### Path bar and drives

- Click a part of the path to jump to that folder.
- `Alt+D` edits the path as text. Type a path and press `Enter`.
- `Alt+F1` opens the drive list for pane 1. `Alt+F2` opens it for pane 2.
- You can also use the drive buttons above each pane.

## Finding things

### Quick filter

Start typing in a file list. Navo filters the list at once.

- The text can be anywhere in the name. Typing `4999` finds `file-4999`.
- The matched part is highlighted. The cursor lands on the first name that starts with your text.
- `^text` keeps only names that start with `text`.
- `*` stands for any text. `?` stands for one character.
- `;` separates alternatives. `*.jpg;*.png` shows both kinds.
- `Esc` clears the filter.

Your marks stay while you filter. The footer says how many marked items are hidden.

### Command center (Ctrl+K)

`Ctrl+K` opens one box for commands, folders and files. Nothing leaves your computer.

- Type a few letters of a command, such as "new folder". Press `Enter` to run it.
- Type part of a folder or file name. Results come in groups: Top hit, Commands, Folders and Files.
- With nothing typed, the box shows your recent commands and most used folders.
- Start with `>` to see commands only.
- Start with `/` to see files and folders only.
- Start with a drive letter, `\\` or `~` to type a path. `Tab` completes folder names.
- `ext:rs,toml` limits results to those extensions.
- `Tab` and `Shift+Tab` switch between Names and Content. Content searches inside files.

Keys in the box:

| Key | What it does |
| --- | --- |
| `Enter` | Run or open the row |
| `Shift+Enter` | Show the item in its folder |
| `Ctrl+Enter` | Do the same in the other pane |
| `Alt+Enter` | Open in a new tab |
| `Ctrl+Shift+C` | Copy the full path |
| `Esc` | Clear the text, then close the box |

Some commands ask for a value, such as Go to folder or Mark by pattern. The box turns into a step. Type the value and press `Enter`.

### Button bar

The button bar adds one row of your own buttons under the title bar. It is off by default.

- Turn it on in **Settings** → **Window** → **Button bar**, or from the View menu (`Alt+V`).
- Turn on **Show names** (in Settings or the bar's right-click menu) to show labels beside icons.
- Extra buttons fold into a `»` menu on narrow windows. The bar hides in the viewer.

**Using the bar**

- Click a button to run a Navo command, a user command or a program. Menu buttons open a list.
- Press `Ctrl+Shift+B` to focus the bar. `Left` and `Right` move, `Enter` runs, `Down` opens a menu, and `Esc` returns to the pane.
- Right-click a button, or press `Shift+F10`, to open the context menu (`Edit buttons…`, `Edit this button…`, `Remove this button`, `Show names`, `Hide button bar`).
- Drag files from a pane or Explorer onto buttons that take `{file}` or `{marked}` to run them with those files.

**Editing buttons and icons**

Choose `Edit buttons…` to open the editor overlay. Drag buttons in the top strip to reorder, or use `Alt+Left`/`Alt+Right` to move, `Ins` to add, `Del` to remove, `Ctrl+D` to duplicate and `Ctrl+Z` to undo. Changes save to `buttonbar.toml` at once.

- **Bundled sets:** search or filter across Lucide, Tabler, Phosphor and Brands.
- **Maker:** build an icon from one or two letters on a shape, or a Lucide glyph with a coloured dot.
- **Import:** pick a local SVG, PNG, ICO or WebP. Navo strips unsafe content and stores a cleaned copy in `buttonbar-icons\`.
- **Get more icons…:** optionally download Fluent, Material Symbols or Carbon from Navo's pinned GitHub release with a SHA-256 check.

The `Licences` link in the icon picker lists every set's licence; the release ships the full text in `licenses/icons/NOTICE.txt`.

**File format (`buttonbar.toml`)**

`buttonbar.toml` lives beside `navo.toml` and reloads live. If a line fails to load, Navo keeps the last working bar and shows the error line on the status bar.

```toml
# Navo button bar. Each [[item]] is one button, separator or menu.
[[item]]
name = "Edit"
icon = "lucide:file-pen"
user = "Open in Notepad"          # a command from user-commands.toml

[[item]]
name = "Terminal here"
icon = "tabler:terminal-2"
program = "wt.exe"                # inline program
args = "-d {folder}"
console = "hide"

[[item]]
separator = true

[[item]]
name = "Compare"
icon = { letters = "C", shape = "soft", tone = "accent" }
navo = "compare.with_other_pane"  # a Navo command id

[[item]]
name = "Tools"
icon = "lucide:archive"
  [[item.menu]]
  name = "Hash file"
  icon = { glyph = "hash", tone = "kind-code", dot = "ok" }
  program = "certutil.exe"
  args = "-hashfile {file} SHA256"
  [[item.menu]]
  name = "GitHub folder"
  icon = { set = "brands", name = "github", colour = "brand" }
  program = "explorer.exe"
  args = "{folder}"
```

### Searching inside files

Press `Alt+F7` to search inside files in the current folder, or switch `Ctrl+K` to Content mode with `Tab`. Press `Ctrl+Enter` to open the search as a tab in the **Find Results** window.

Inside a Git repository, the search skips ignored files. Add `git:off` to include them. Useful tokens:

- `name:*.rs;!target*` or `name:/regex/` filters file names.
- `in:"C:\folder"` searches one or more folders; `depth:N` limits subfolder depth.
- `word:on`, `case:on`, `not:on`, `hex:4D5A`, `enc:utf8,utf16,ansi,dos`, `docs:on` (Word, Excel, PowerPoint, OpenDocument, EPUB), and `mod:7d`.

In the **Find Results** window (`Ctrl+Shift+J` switches focus between Navo and the window):

- `Enter` reveals the file in Navo; `Shift+Enter` reveals and focuses Navo; `Ctrl+U` swaps the target pane.
- `Space` marks files; `F3` views at the matched line; `F5` copies and `F6` moves marked files; `Ctrl+Shift+Enter` opens the search as a pane tab.
- `Ctrl+T` opens a new tab, `Ctrl+W` closes one, `Ctrl+L` edits the query, `Alt+G` switches Folders/Flat, `Alt+H` toggles hit lines, and `Ctrl+S` saves the search or a file snapshot.

To open a tabbed **Classic Find** dialog (`General`, `Text`, `Filters`, `Saved`) on `Alt+F7`, change **Settings** → **Search** → **Alt+F7 opens** to **Classic**.

### Recently deleted

Type "Recently deleted" in `Ctrl+K` to see files the safety net still keeps. See [Safety net and undo](#safety-net-and-undo).

## Working with files

### Copy, move and new items

| Key | What it does |
| --- | --- |
| `F5` | Copy the marked files, or the file under the cursor, to the target pane |
| `F6` | Move them to the target pane |
| `F7` | Make a new folder |
| `Shift+F7` | Make a new file |
| `Ctrl+C`, `Ctrl+X`, `Ctrl+V` | Copy, cut and paste with the clipboard |

A copy or move runs as a job. Progress shows in the activity strip. You can pause or cancel a job. Press `Alt+J` to focus the strip and `Ctrl+J` to open the job list.

### Delete

- `F8` or `Delete` moves files to the Recycle Bin (Windows) or the Trash (Linux).
- `Shift+Delete` or `Shift+F8` deletes permanently. See the next section for how the safety net helps.

### Rename

- `F2` or `Shift+F6` renames the item under the cursor.
- `Ctrl+M` opens multi-rename for the marked files.
- `F2` on two or more marked files also opens multi-rename.

Multi-rename shows every old and new name in a table before anything changes. You build names from a pattern, such as `[N]` for the name, `[E]` for the extension and `[C]` for a counter. You can also search and replace, change case and clean up spaces. Problems, such as duplicate names, block the rename. The whole batch succeeds or nothing changes. `Ctrl+Z` undoes the last batch.

### Marking files

Marks pick the files for the next action. A mark is not the cursor.

- `Space` marks or unmarks the item under the cursor.
- `Insert` marks the item and moves down.
- `Shift+Up` and `Shift+Down` extend a range. `Shift+PgUp`, `Shift+PgDn`, `Shift+Home` and `Shift+End` work too.
- `Ctrl+A` marks all. `Ctrl+Shift+A` unmarks all.
- `/` (numeric keypad) brings back the marks you last cleared.
- `+` marks by pattern. `-` unmarks by pattern. `*` inverts the marks.
- `Alt++` marks every file with the same extension as the cursor file. `Alt+-` unmarks them.

With the mouse, `Ctrl+click` toggles a row and `Shift+click` marks a range. A right-button drag over rows paints marks. A left-button drag from empty space draws a box around rows.

### Drag and drop

Drag marked files, or one file, onto the other pane, a folder, a tab, a path segment or a drive button.

- With no key, a drop moves files on the same drive and copies them to another drive.
- Hold `Ctrl` to copy. Hold `Shift` to move. Hold `Alt` to make shortcuts.
- A label near the pointer says what will happen.
- `Esc` cancels the drag.
- Hold a drag over a folder for a moment and Navo opens it.

You can also drag files to and from Explorer on Windows. On Linux, files dropped from other apps are always copied.

### Right-click menu

Right-click an item or empty folder background to open Navo's native menu. From the keyboard, press `Menu`, `Shift+F10` or `Alt+M`, then move with `Up`/`Down`, open a submenu with `Right`, step back with `Left`, run with `Enter` or dismiss with `Esc`.

Navo provides two routes to Windows shell items:

- **Windows options**: the submenu at the bottom of Navo's menu loads installed Windows shell extensions on demand when you hover or press `Right` on it. Hold `Shift` while right-clicking to open `Windows options` immediately with extended verbs. Everyday Navo actions stay available right away, while `Windows options` can take longer because third-party Windows shell extensions are queried only after you open that branch.
- **Classic system menu**: press `Shift+F10` again while the menu is open to open the native Windows menu directly. If `Windows options` is slow, fails to load, or has no readable items, a `Classic menu` fallback item also appears inside that submenu.

## Safety net and undo

Navo keeps files that you delete or overwrite. This is the safety net. It is on by default.

- Deleted files and files replaced by a copy or move are kept for 3 days.
- `Ctrl+Z` brings back the last change.
- "Recently deleted" in `Ctrl+K` lists kept files, so you can restore older ones.
- Expired files are removed by themselves.

Navo keeps the files in a hidden folder on the same drive. This is not a backup. The files go after the set time, or sooner when space runs short.

You can change the safety net in Settings (`Ctrl+,`), in the section Safety net:

- Keep deleted files.
- Keep overwritten files.
- Keep for days (1 to 7).
- Space per drive.
- Stop below free space.

Some drives cannot keep deleted files. Navo tells you before it deletes, and the delete cannot be undone.

`Ctrl+Z` also undoes multi-rename, and brings back a deleted workspace.

## Viewing and editing

### The viewer (F3)

`F3` opens the file under the cursor in the viewer. Navo picks a view that fits the file.

| View | Key | Use |
| --- | --- | --- |
| Text | `1` | Plain text and code, with colours |
| Hex | `3` | The raw bytes |
| Rich | `5` | A readable view of the file type, such as Markdown, CSV/TSV, SQLite, Excel/ODS spreadsheets, trees, images, SVG, PDF, ELF and MAP files |

In table views and while you type or edit, hold `Alt`: `Alt+1`, `Alt+3` and `Alt+5`.

- `Esc` closes the viewer.
- `N` and `P` move to the next and previous file.
- `Ctrl+G` goes to a line.
- `Alt+L` shows line ends. `Alt+F` follows the end of a growing file.
- `Ctrl+Shift+E` chooses the text encoding.
- `Alt+V` opens the View menu. `Ctrl+B` and `Ctrl+I` show or hide the side drawers.
- On a folder, `F3` shows a preview. It counts the size and the files. `Esc` closes it at once, even while it counts.

### Find in the viewer

Press `Ctrl+F` in the viewer. Find works in Text, Hex, Table, Tree and Markdown views. The box shows your position, for example "3 of 17".

- `Enter` or `F3` goes to the next match.
- `Shift+F3` goes to the previous match.
- `Alt+C` turns Match case on or off.
- `Alt+Enter` lists all matches.
- `Up` and `Down` in the box bring back older searches.

### Tables, spreadsheets and SQLite

CSV, TSV, SQLite databases and spreadsheets (`.xlsx`, `.xlsm`, `.xlam`, `.ods`) open in Table view (read-only).

- Use the sheet bar at the top to switch tables or worksheets.
- The footer shows live column statistics (`Count`, `Nulls`, `Distinct`, `Min`, `Max`) for the active column.
- On SQLite files, type a read-only `SELECT` query in the **SQL** bar and press **Run** (or **Reset** to return to the table). Write statements are refused.

### Log tools and JSONL columns

In large-file and log text views, open **Log tools** from the viewer bar:

- Toggle `ERROR`, `WARN`, `INFO`, `DEBUG` and `TRACE` chips to show or hide severity levels.
- Filter lines with **Include** and **Exclude** regular expressions while keeping original line numbers.
- Toggle **Δt** to display elapsed time deltas between visible lines.
- Toggle **JSONL** to display JSON Lines keys as aligned columns.

### Images and SVG source

In the Image viewer, press `E` for the eyedropper (copy Hex, RGB or OKLCH). On `.svg` and `.svgz` files, press `S` (or click **SVG source**) to show syntax-highlighted XML beside the rendered picture.

### Automotive and embedded viewers (optional module)

Viewers for Linker Map (`.map`), ELF, Intel HEX and S-Record memory images, DBC, A2L, MDF and CAN traces live in an optional module.

- Turn the module on or off in **Settings** → **Modules** → **Automotive** (`[modules] automotive` in `navo.toml`, on by default), then restart Navo. When it is off, those files open as plain text or hex.
- In Linker Map and ELF views, usage bars show per-region headroom, the largest contiguous free gap when a region is fragmented, and a danger overflow indicator when used plus reserved space exceeds capacity.
- Press `Enter` or click a treemap group to drill down into its child items with an `All > Group` breadcrumb. Press `Backspace` or `Esc` to zoom back out without closing the viewer. The memory strip highlights the active group and selected item in sync.

### The editor (F4)

`F4` opens the file in the editor. `Ctrl+S` saves. `Ctrl+E` switches the viewer to the editor. `Shift+F4` lets you choose another program. On a folder, `F4` opens the folder in your editor.

A status line at the bottom shows the file path (click any folder to reveal it), save state, problem count (`F8`), cursor line and column (`Ctrl+G`), line endings, encoding (`Ctrl+Shift+E`) and language.

- **Multi-cursor and lines:** `Ctrl+Alt+Up`/`Ctrl+Alt+Down` add cursors above or below, `Ctrl+D` selects the next match, `Ctrl+Alt+D` selects all matches, `Alt+Up`/`Alt+Down` move lines, `Ctrl+Shift+D` duplicates a line, and `Ctrl+/` toggles line comments.
- **Regex find, replace and Filter Lines:** In `Ctrl+F`, switch on **Regex** for pattern search, capture replacement, or **Filter Lines** (keep, remove, copy or bookmark matching lines).
- **Diff gutter and crash-safe drafts:** Changed lines show added, modified and deleted marks beside the line numbers compared to the saved file on disk. Unsaved edits autosave every second; if Navo closes unexpectedly, reopening the file offers **Restore (`Alt+Shift+R`)** or **Discard (`Alt+Shift+D`)**.
- **Transforms and formatting:** Press `Ctrl+K` while editing for line sorting, deduplication, case conversion, Base64/URL/JSON codecs, invisible-character scanning, line-ending conversion, and JSON/TOML/XML formatting.
- **Markdown preview:** `Ctrl+Shift+V` shows or hides a live preview.
- **Optional CLI tools and LSP (`navo.toml`):** Power users can configure allowlisted linters/formatters under `[editor.tools.<ext>]` and opt-in language servers under `[editor.lsp.<ext>]` (`enabled = true`), allowed to start only inside folders listed in `editor.trusted-folders`.

## Layouts, panes and workspaces

### Layouts

`Ctrl+L` opens the layout switcher. Pick a built-in layout with `1` to `5`:

1. Side by side
2. Three columns
3. Wide + 2
4. Two by two
5. Main + 3

Your own layouts come after these, as `6` to `9`. Press `Ctrl+S` in the switcher to save the current layout under a name.

Applying a layout keeps your folders and tabs. A smaller layout moves the tabs of removed panes into the last pane.

### Splitting and closing panes

- `Ctrl+Alt+V` splits the pane to the right.
- `Ctrl+Alt+B` splits the pane below.
- `Ctrl+Alt+W` closes the pane.

Four panes is the most.

### Resizing

- Drag a divider to resize. Double-click it to make that split even.
- In the Two by two layout, each row has its own vertical divider. Dragging it, or pressing `Ctrl+Left` and `Ctrl+Right` in the switcher, moves only that row.
- `Ctrl+Alt+0` makes all dividers even. `Ctrl+Shift+0` also works.
- Hold `Shift` and drag a pane header onto another pane to swap them.

Windows narrower than 900 px show one pane with a strip of buttons, one for each pane.

### Workspaces

A workspace is a saved arrangement of panes, tabs and folders. Use one per task.

- `Alt+1` to `Alt+9` switch to workspace 1 to 9.
- Hold `Alt` in the file list to see a card for each workspace.
- `Alt+N` makes a new workspace from the current layout.
- `F2` on a card renames it. `Alt+Shift+Left` and `Alt+Shift+Right` move it.
- You can delete a workspace from its card. `Ctrl+Z` brings it back.

Workspaces save themselves. They come back when you restart Navo.

## Clipboard history

Navo keeps what you copy on this PC: text, links and file lists. It also keeps saved items, secrets (protected by your Windows sign-in, shown masked, cleared from the clipboard after 30 s; other programs you run can read them) and folder notes. Secrets need Windows. It is on by default. Copies that password managers or Windows mark as private are never recorded. The history stays in your profile folder and keeps the newest 500 entries.

| Key | What it does |
| --- | --- |
| `Ctrl+Shift+V` | Open the clipboard palette in the Navo window |
| `Win+Alt+V` | Open the palette over any app; `Enter` pastes back into that app |
| `Tab`, `Shift+Tab` | Switch tabs |
| `Enter` | Use the entry |
| `Ctrl+C` | Copy the entry without pasting |
| `Ctrl+K` | Actions for the entry |
| `Delete` | Remove the entry |
| `Ctrl+N` | New saved item or secret |
| `Ctrl+S` | Save a history row as a snippet or path item |
| `F2` | Manage view: list and edit everything |
| `Esc` | Clear the search, then close |

The `Win+Alt+V` pop-up keeps its size and place after a restart. In Settings, under Clipboard, Pop-up position sets where it opens. Choose Last place (the default), At cursor or Center. If the saved screen is gone, the pop-up opens in the middle of the cursor's screen, or of the main screen.

Type "clipboard" in `Ctrl+K` to pause the history, clear it or delete all clipboard data. Delete all cannot be undone. Turn the history off in Settings under Clipboard. See [Clipboard history](features/clipboard.md) for the details.

## Git

Folders that are Git repositories get a badge in the left column. It shows conflict, changed, ahead, behind, diverged or clean. Click the badge, or press `Alt+G`, to open a menu for your Git tool: Commit, Pull, Push, Log and Diff, as far as the tool supports them. With the Git command line, Navo runs Pull and Push itself. Pull only fast-forwards, Push is never forced, and both ask first. Choose the tool in Settings under Git. See [Git status and menu](features/git.md) for the details.

`Alt+G` also works in an empty folder inside a repository. It opens that repository's menu.

## Compare

Press `Ctrl+Shift+D` to compare the two panes. You can also run "Compare with the other pane" from `Ctrl+K`.

### Folders in the panes

A narrow column between the two panes names the result for each row in one short word.

- `changed`: the item exists on both sides and differs.
- `◀ only`: the item is only in the left pane.
- `only ▶`: the item is only in the right pane.
- `type ≠`: one side is a file and the other is a folder, or a link.
- `3 inside`: a folder with differences below it. The number counts them. Hover the word to see "contains differences".
- `same*`: the same once your compare rules are applied, such as ignoring whitespace.
- A percentage: Navo is still checking the item.
- Nothing: the item is identical.

An item that is missing on one side reads "not in left" or "not in right". Rows Navo has not checked yet show `…` or "unchecked". A row it cannot read shows "can't read".

When both sides exist, the newer side shows its size and date in bold with a `▲` mark. The older side is muted.

A thin change map runs along the right edge of the list. It shows where the differences are in the whole folder.

### The file diff

Press `Enter` on a file pair to open it as a full-window diff. `Esc` closes it.

- Changed lines have a coloured background and a bar on the edge.
- Words that changed inside a line have a stronger fill.
- Text shows syntax colours, as in the viewer. A very large file stays plain.
- `Alt+Down` and `Alt+Up` jump to the next and previous difference.
- `Alt+V` opens the View menu. It sets the layout (side by side or unified), the changed words and the change map.

### Long lines

Lines do not wrap by default. Both sides scroll sideways together, so matching text stays level. Line numbers, edge bars and the change map stay where they are.

- Hold `Shift` and turn the mouse wheel.
- Swipe sideways on a touchpad.
- Drag the bar under each side.
- Press `Left` or `Right`.

To wrap long lines instead, press `Alt+Z` or choose View, then Wrap lines. Both sides keep their rows aligned: a wrapped pair is as tall as its taller side. Press `Alt+Z` again to turn wrap off. Navo keeps your choice until you close the compare screen.

The hex view for binary files never wraps and never scrolls sideways.

### The Stream

Press `Alt+F` to see every difference under the current folder as cards in one scroll. Text cards show syntax colours. `Alt+Z` wraps their long lines. Cards never scroll sideways. Press `Enter` on a card to open its file diff.

## Built-in terminal

The built-in terminal is an optional module. Turn it on in **Settings** → **Modules** → **Terminal** (no restart needed), then customise appearance and shells in **Settings** → **Terminal**.

| Key | What it does |
| --- | --- |
| `Ctrl+\`` | Show, focus, or hide the terminal |
| `Ctrl+Shift+M` | Move sessions between bottom drawer, side panel, and pop-out window |
| `Ctrl+Shift+H` | Sync the shell to the active pane's folder (when at an idle prompt) |
| `Ctrl+Shift+Enter` | Insert the selected file or folder path (quoted, without pressing Enter) |
| `Ctrl+Shift+T` / `Ctrl+Shift+W` | New session tab / close session tab |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous session tab |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | Copy / bracketed paste (`Ctrl+C` also copies when text is selected) |
| `Ctrl+Up` / `Ctrl+Down` | Jump to the previous / next command block |
| `Ctrl+Shift+O` | Copy the current command block's output |
| `Ctrl+Shift+F` | Find in terminal scrollback (`Alt+C` case, `Alt+R` regex, `F3`/`Shift+F3` next/prev) |

With the module off, `Ctrl+\`` offers quick buttons to turn it on or launch your external terminal.

## Settings and themes

Press `Ctrl+,` from Navo, Find Results or the viewer to open Settings. Settings opens in its own floating window above Navo, with no extra taskbar button. Navo stays usable while Settings is open, and each change applies at once.

- Drag Settings by its title bar to move it. Click the minimise button to hide it; press `Ctrl+,` to bring it back at its saved place. Settings remembers its size and position per monitor setup.
- Below 640 px wide, the sidebar becomes a page picker and the inspector appears inline under the focused row.
- `Up` and `Down` move between rows. `Left` and `Right` change a value.
- `Space` flips an on/off setting.
- `Enter` or `F2` edits a text value.
- `Tab` and `Shift+Tab` move between focus stops (Find, changed chip, page picker when narrow, row and inspector actions).
- `Ctrl+Tab` and `Ctrl+PgDn` / `Ctrl+PgUp` switch pages.
- `Ctrl+F` searches settings and shortcuts.
- `F8` resets a value to its default. `Ctrl+Z` undoes a change.
- `F3` jumps to the setting in `navo.toml`.
- `Esc` steps back one level at a time (close picker, cancel edit, return from inspector, clear Find, clear changed filter, then close Settings). `Ctrl+,` inside Settings closes it at once.

Settings are stored in a plain text file, `navo.toml`. You can edit it by hand. Changes show at once.

Under Colour theme you can choose Open sea, Red bill, Black cap, Fine mesh, Grain or Ink and amber. Each has a light and a dark version. You can follow the system, or keep light or dark. A separate Syntax theme sets the colours of code in the viewer and the editor.

Other sections cover the file index for `Ctrl+K`, rename options, the clipboard, the safety net and diagnostics.

In **Settings** → **Modules**, enable or disable optional first-party modules. **Terminal** applies immediately; **Automotive** applies after you restart Navo.

In **Settings** → **Keyboard & Shortcuts**, filter commands by **All**, **Customised** or **Unbound**, inspect details in the side panel, and resolve shortcut conflicts directly with **Replace binding** or **Cancel**.

In **Settings** → **Index**, check live build percentages and per-volume states (`Ready`, `Building`, `Updating`, `Catching up`, `Rebuild waiting`, `Not updating`), or click **Rebuild now** to trigger a manual refresh.

Press `F1` anywhere in Navo to open this guide in a 2-pane viewer with live cross-chapter search, Quick Start cards, and a toggleable **Keyboard Cheat Sheet**.

## Installing and uninstalling

**Not released yet.** The Navo installer wizard is built and tested, but no release includes it. v0.7.0 waits for it. Until then, use the portable zip or the plain installer on the releases page. The text below describes the wizard.

`Navo-Setup.exe` is a guided installer for one user. It never asks for administrator rights and needs no network. It has five pages: Welcome, Licence, Install folder, Shortcuts and Finish. Enter presses the main button. Esc closes the wizard before the install starts. Alt+B goes back and Alt+N goes next.

### Choosing the folder

The default folder is `Programs\Navo` inside your Local AppData folder. Browse picks a parent folder. Setup then creates a new `Navo` folder inside it.

Setup deletes this whole folder when you uninstall Navo. Keep your own files elsewhere.

Setup refuses:

- a folder that already exists;
- a path with `%`, `^`, `&` or `!` in it;
- a network drive, a `subst` drive, a system folder, your profile folder and OneDrive folders;
- a drive with too little free space.

Setup warns, but still installs, when other people on the PC could change a folder above the one you chose. This happens with a folder you made under `C:\`, such as `C:\Tools`. It happens with a drive root that lets others delete or rename its contents, and with FAT32 and exFAT drives. The warning reads: "Other people on this PC can change a folder above this one. Navo still works here, but a folder directly on a drive, such as C:\Navo, is safer." Next stays available.

A folder made directly under `C:\`, such as `C:\Navo`, works for a standard user.

### Installing

- Only one Navo is installed at a time. A newer Setup updates it in place. Your settings and shortcuts stay.
- If the same or a newer version is installed, Setup starts nothing. To go back to an older version, uninstall Navo first.
- If Navo runs from the install folder, Setup asks you to close it. Setup never closes Navo itself. A Navo that starts during the install can still be stopped by the update step.
- If you start Setup as administrator, it asks you to start it again normally.
- If Setup says "Repair by uninstalling first", remove Navo in Windows Settings → Apps. Then run Setup again.
- If the install ends but Setup cannot confirm it, it tells you to remove Navo in Windows Settings → Apps. It never offers to delete the folder.
- The Finish page says "Navo is installed." The folder is on its own line below.

An unticked shortcut is deleted after a fresh install. An update never creates shortcuts again.

### Uninstalling

Remove Navo in Windows Settings → Apps.

- Uninstall deletes the install folder with everything inside.
- It also deletes every shortcut that points into that folder, including ones you made.
- Your settings and data folders stay.
- Uninstall removes the index service after one administrator prompt. It waits at most 25 seconds, also when you refuse the prompt. If the service stays, remove it in an administrator window with `sc.exe delete "Navo Index"`.

### Known limits

- Windows UI Automation shows an empty access key on every element. The Alt keys still work.
- The installer is not signed yet, so Windows may warn about it.
- The details are in [features/install.md](features/install.md).

## Updates

When **Check for updates automatically** is on, Navo checks for a new version when an installed copy starts. While it stays in the tray, it checks again every 24 hours. Time that the computer sleeps counts toward the 24 hours.

The 24-hour check runs only when both of these are on:

- Check for updates automatically, in the Help section of Settings.
- Keep in tray, in the Tray section of Settings.

Check now, in Help, checks at any time. Automatic checks work only in a copy installed with the Navo installer.

When an update is ready, a ready line appears with a Restart button. You find it in Help, in Settings and on the status bar. `Ctrl+K` also has "Restart to update".

A restart never cancels work. Running jobs, undo restores, Recently deleted work and Git actions finish first. Navo then offers two buttons: "Restart when they finish" and "Cancel".

A restart stops if the viewer has unsaved changes. Save or close the viewer, then restart.

Portable copies do not update themselves. They show no Restart button.

## Portable copies and profiles

A profile holds your settings, your clipboard history and your data. Navo picks the profile folder as follows.

- A `navo.toml` file beside `navo.exe` makes that folder the profile. Copy the whole folder to take the profile with you.
- An installed copy keeps its settings in `%APPDATA%\Navo` and its data in `%LOCALAPPDATA%\Navo`. An update does not move them.
- To make an installed copy portable, put an empty file named `.portable` beside `Update.exe`.
- A copy without `navo.toml` shares the app data profile with the installed copy.

## Tips for Total Commander users

### What is the same

- Two panes, `Tab` to switch, `F5` copy, `F6` move, `F7` new folder, `F8` delete.
- `F3` views and `F4` edits.
- Marks are separate from the cursor. `Space`, `Insert`, `+`, `-` and `*` work as you expect.
- `Alt+F1` and `Alt+F2` open the drive lists.
- `Alt+F7` searches inside files.
- `Ctrl+F3`, `Ctrl+F4`, `Ctrl+F5` and `Ctrl+F6` sort the list.
- `Shift+F4` edits with another program. `Shift+F6` renames.
- Right-drag paints marks.
- In the viewer, `1`, `3` and `5` switch between text, hex and rich view. In tables and while editing, use `Alt` with them.

### What differs

- `Ctrl+K` replaces most menus. Type what you want.
- Typing in a file list filters it. It does not jump with Quick Search.
- Editing the path is `Alt+D`. `Ctrl+L` opens the layout switcher.
- Navo has up to four panes, not only two.
- Workspaces replace saved tab sets. `Alt+1` to `Alt+9` switch them.
- Delete goes through the safety net, and `Ctrl+Z` undoes file operations.
- `F10` opens Navo's own app menu.
- `Alt+F4` quits.
- Navo is not a clone. The look is new. Settings use `navo.toml`, not `wincmd.ini`.

## Reporting a problem

Tell us what you did, what you expected and what happened. A screenshot helps.

### Crash notice

If Navo closed unexpectedly, the next start shows a notice. It offers these actions:

- `Enter` saves a report.
- `Alt+O` opens the folder with the kept data.
- `Esc` dismisses the notice.
- `Ctrl+Shift+R` brings focus back to the notice.

### Diagnostic report

Type "Save a diagnostic report" in `Ctrl+K`, or use the Help entry in the app menu. Navo saves a ZIP file named `navo-report-<date>.zip`, normally on your Desktop. It holds a readable `report.json`. You can open it before you share it.

The crash notice has its own report.

### Disk use

The Diagnostics section of Settings shows the disk space that Navo uses. It lists each part, such as the listing cache, the journal and the logs.

- A database and its side files count as one row.
- Rows show real paths on screen.
- Only the saved report hides paths.
- The saved report marks a folder that you cannot read as not readable.

### Log files

Navo keeps a rolling log in the `logs` folder inside its profile. On Windows this is `%LOCALAPPDATA%\Navo\logs`. The log has private data removed.

If you cannot start Navo normally because the safety net or the job journal fails, start it with `--no-retention` to work without the safety net.
