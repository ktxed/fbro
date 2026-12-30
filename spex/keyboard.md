# fbro — Keyboard & Input Ownership

Keyboard input belongs to the highest-priority active UI surface. This keeps a
covered modal, panel, or global shortcut from responding to a key intended for
the surface the user can currently interact with.

Modal stacking, focus containment, and restoration are specified in
[Modal Stack](modal-stack.md).

---

## 1. Input Priority

| Priority | Surface | Key handling |
|---:|---|---|
| 1 | Top modal layer | Own handler; focus is trapped within the layer |
| 2 | Context menu or other transient overlay | Overlay-specific handler |
| 3 | Focused panel or embedded viewer | Navigation and selection commands |
| 4 | Toolbar window listener | Global command bindings |

Only the highest applicable surface may act. Modal presence is derived from
the registered modal stack, rather than duplicated booleans for individual
dialog types.

---

## 2. Current Implementation

Settings Sharing's folder input uses Enter to add the entered path exactly once;
its suggestion select keeps native keyboard behavior. Alt+Down opens existing
input history, whose arrows/Enter select a path and whose Escape closes history
before Settings. Add hands focus to the path input before submission; unchecking
a focused user-added folder does likewise before its row is removed. Replies
and sharing patches do not move focus. Covered Settings controls remain inert.

- `ModalStackProvider` captures key and focus events and routes them to the top
  `ModalLayer`.
- `Layout` passes `hasActiveModal || pendingContextMenu || pendingSourceMenu || pendingChromeMenu || bookmarksOpen` to panels as their
  modal guard. A guarded panel suppresses keyboard actions and focus intents.
- `Toolbar` uses the same conditions to suppress modal-opening and file-command
  shortcuts. Zoom shortcuts remain global.
- Right-clicking the shared toolbar or bottom button bar opens the toolbar
  context menu. Enter or Space opens Settings on the Toolbar tab. Escape or
  an outside click dismisses the menu. Dismissal and closing Settings return
  focus to the opener. The Settings command still opens the modal from the
  keyboard.
- Shared toolbar clicks preserve listing focus. Buttons are outside the Tab
  order. The command palette includes visible toolbar Bros, folders and
  programs by label, alongside the regular commands. Shift with click or
  Enter opens a folder in the opposite panel. Toolbar settings use native
  placement radios and a single tab stop for the ordered list, with Up,
  Down, Home and End. The existing Shortcuts tab remains last.
- Settings → Display's **Show bottom button bar** checkbox and the command
  palette's **Toggle Button Bar** command control persistent visibility. There
  is no default binding for the toggle. `Toolbar` stays mounted when hidden,
  retaining global shortcut handling and all existing input guards; only its
  visible buttons are omitted. Closing Settings or the palette restores its
  opener through the modal stack as usual.
- **Keyboard Cheat Sheet** (`app.cheat_sheet`, default `?`) is the first
  command-palette entry. It opens a `ModalLayer` (`cheat-sheet`) listing the
  common registry shortcuts by section (navigation, selection, panel, tabs,
  files, app) plus the fixed zoom keys, read from the live registry so
  customized bindings show. Button-bar commands (`TOOLBAR_COMMAND_IDS`) and
  plain arrow/page movement are omitted; unbound commands point to the palette.
  macOS renders modifiers as ⌃ ⌥ ⇧ ⌘ icons in Apple order; other platforms spell
  them out. The scrollable body takes initial focus, so arrows and Page keys
  scroll it. Escape or the sheet's own binding closes it and focus returns to
  the opener. A printable sheet binding typed in the panel filter stays text.
- Each modal owns its feature-specific keys on its layer or descendants.
- Single-item Copy confirmation uses `N` to focus and select the destination
  name for editing. The label displays the mnemonic; it does not intercept
  typing in editable fields.
- Multi-file search-result Copy uses `U` to focus Repeated filenames. The native
  selector owns its selection keys; changing the policy does not submit.
- The bookmark popover initially focuses the add/remove current-folder action
  (`+`/`−`). It is the first navigation position, followed by the saved bookmarks.
  Home focuses that action; End selects the last bookmark (or the action when
  the list is empty). Up/Down cycle through all positions: ArrowUp from the
  action selects the last bookmark, ArrowDown from the action selects the first
  bookmark, and ArrowDown from the last bookmark returns to the action. An empty
  list keeps focus on the action. Adding/removing a bookmark returns focus to
  the action. The list has no active bookmark while the action is focused.
  Enter opens the active list bookmark. Right reveals and focuses its toolbar pin, and
  Left returns focus to the list on the same bookmark. Enter or Space
  activates the focused pin or current-folder button natively. Pinning keeps
  the popover open and preserves focus. Escape closes the
  popover; while it is open the underlying panel and global commands are held
  back.
- The **tab list** (`panel.tab.list`, Ctrl/Cmd+Shift+L, or the tab strip's count
  button; `tabs.md` §7.4) is a transient overlay like the bookmark popover: it
  owns the keyboard while open. Its root handler stops propagation, and the
  panel handler swallows anything that still reaches it, so panel and global
  shortcuts stay inert and printable keys go to the search field. Up/Down move
  the highlighted row with wrap, Home/End jump to the ends, PageUp/PageDown move
  by a visible page, and each move keeps the row in view. The search field is
  the only Tab stop; Tab out closes the list. Enter activates the highlighted
  tab and closes the widget, but never when another control — a row's own `×`
  button — is the native activation target. Delete or Ctrl/Cmd+W closes the
  highlighted tab (an editor tab flushes first) and leaves the list open;
  Escape closes it and changes nothing. A row's `×` is taken by Right, never by
  Tab: Right moves focus from the field onto the highlighted
  row's close button (while a caret is still inside the query the caret
  moves instead) and Left returns focus to the field; a second Right does
  nothing, so a button never walks the rows on its own and another row means
  moving the cursor first. Enter or Space activates the focused button.
  Every list arrow — Up/Down/Home/End/PageUp/PageDown — moves the highlight and
  hands focus back to the field, which is what announces the highlighted row, so
  an armed button never follows the cursor; typing does the same, and when a row
  closes its close-button focus goes back to the field rather than to the row
  beside it. Focus is captured from the opener —
  listing, filter input, terminal, or editor — with `useFocusReturn`, and handed
  back on Escape, an outside click, Tab out, and unmount. After a switch the
  newly active tab takes focus through its normal activation path; when the
  opener's tab was closed from the list, focus falls back to the active listing.
- Built-in editor tabs own their keys (§3a); nothing typed there reaches
  panel or global shortcuts.
- Embedded terminal keys go to the PTY for the shell to interpret. On macOS,
  fbro can start interactive zsh sessions with Emacs bindings when the backend
  `zshEmacsKeymap` setting is enabled; it passes `-o emacs` at launch. The
  setting is hidden and has no effect on other platforms. It does not inject
  text into the PTY or change a running session.
- `panel.terminal.maximize` (Ctrl/Cmd+Shift+M) and `panel.terminal.promote`
  (Ctrl/Cmd+Shift+T, second binding Ctrl/Cmd+Shift+Enter) are the only registry
  chords a focused terminal hands back to fbro. The terminal's action toolbar
  fades out of pointer reach, so these commands keep maximize and promote
  keyboard-reachable; they are matched with modified-key strokes inside xterm's
  custom key handler, before the Escape branch, and the keydown is not passed on
  to the PTY. Every other key, including plain Ctrl+M (a real carriage return),
  stays the shell's. From the listing the same chords run as panel commands.
  `panel.tab.list` (Ctrl/Cmd+Shift+L) is deliberately **not** among them in v1:
  from a focused terminal the tab list is reached through the strip's count
  button or the command palette. Releasing it would extend this list.
- Tab and Shift+Tab cycle among enabled, visible controls in the top modal,
  except inside a list marked `data-modal-owns-tab` (Pass to Bro), where they
  move the selection like ArrowDown/ArrowUp (`modal-stack.md` §4).
- Enter belongs to the focused native control. A modal-level default action
  may run only when the event target is not another interactive control and a
  child has not already consumed the event.
- Modal tablists and selectable lists use roving/composite focus: one Tab stop,
  arrows within the component, and synchronized focus and selection.
  Jobs omits Thumbnails for native OS providers; arrows and Home/End navigate
  only the views enabled by the backend's `supportsManagedThumbnails` capability.
- Every modal declares its default focus according to `modal-stack.md` §6.
  In-place workflow changes use `ModalLayer.focusKey`; progress updates do not
  steal focus. Negative-tabindex controls are excluded from the shared Tab
  cycle, and Enter on a focused secondary action keeps its native behavior.
- The removable-source picker is a `ModalLayer` opened from the command
  palette or source context menu. Its native list control owns selection keys;
  Escape closes and restores focus. The source menu owns arrows, Enter, and
  Escape while open. `app.source_menu` (Cmd/Ctrl+Shift+E) opens it for the
  active panel's source when that source is remote or removable; Escape first
  disarms a pending Disconnect/Remove confirmation, then closes the menu.
- The panel-chrome menu (`ChromeContextMenu`, right-click on a tab chip or a
  breadcrumb) is mouse-opened only — no binding yet. Once open it behaves like
  the source menu: it owns arrows, Home/End, Enter, and Escape, and closing it
  returns focus to the panel listing that held it.
- Up/Down from an open [inline preview](inline-operations.md) returns focus
  to the listing. The preview follows the backend cursor through adjacent
  images until a non-previewable row or another navigation action closes it.
- Enter and ArrowRight on a local directory symlink open its resolved target
  as a panel location. F3 on a local file symlink views the target file; a
  broken symlink reports an error instead of opening a viewer.

---

## Source bar controls

Clicking List, Grid, Show hidden files or Calculate folder sizes acts on the
displayed tab of that panel and preserves the active panel and current focus,
including focus in a filter input. Clicking the selected view sends no intent.
The buttons are outside the Tab order. The existing registry commands
`panel.toggle_view_mode`, `panel.toggle_hidden` and
`panel.selection.calculate_sizes` provide keyboard access for the active panel.
Filter inputs and covering modals retain their normal input ownership. The
covered buttons are disabled. The pressed and busy states reflect backend
state, including after a rejected action.

## Panel selection and folder sizes

Panel tab reordering is mouse-only. During an active tab drag, Escape cancels
the gesture before reaching the listing or PTY, without changing focus or
activating the dragged tab. A modal/menu opening cancels the drag and retains
the existing input priority. Clicking and the existing tab navigation commands
keep their normal behavior. See [Tabs](tabs.md) for the drag contract.

In list and grid listings, `+` opens **Select Files** and `-` opens
**Deselect Files**. The registry commands are `panel.selection.select_by_mask`
and `panel.selection.deselect_by_mask`; symbol matching includes Shift-produced
and numpad symbols, while Ctrl/Cmd zoom keeps its existing bindings. Held-key
repeats do not open or reopen the prompt. Text inputs, embedded terminals,
menus, and covered panels retain ownership of their keys.

The mask input initially has focus and selected text. Its default is the cursor
file's final extension (`*.txt`), or `*.*` for directories, extensionless names,
and empty listings. An unloaded cursor entry is fetched with `RequestWindow`.
Confirmation waits for the listing and initial lookup to be ready. Enter submits
once; Enter on Cancel cancels. Escape dismisses input history first, then the
dialog, returning focus through the shared modal stack. The command palette
also exposes both actions.

Patterns are whitespace-separated, case-insensitive whole-filename matches;
`*` matches any text and `?` one character. `*.*` matches all files, including
extensionless files. Select adds matches and Deselect removes matches from the
complete backend listing, including outside render windows, without changing
the cursor or unrelated selections. Directories and directory symlinks never
match; regular files and known file symlinks do. Existing selected directories
remain selected. Hidden and filtered-out entries are outside the operation.

In both list and grid listings, `Space` toggles the cursor entry's selection
without moving the cursor. When it selects a real folder with no displayed size,
it also starts a size calculation unless one is already queued or running.
Known sizes, including zero, are reused. Deselecting a folder leaves its size
calculation running. Mouse selection, range selection, and Select All do not
automatically calculate sizes.

`Shift+Space` leaves selection unchanged and toggles size calculations for the
selected folders, or all folders in the current listing when nothing is selected.
Running or queued calculations are cancelled; idle folders are freshly calculated
even if their size is already displayed. Targets come from the complete backend
listing, including entries outside the frontend render window. Jobs also provides
per-folder cancellation. Holding either shortcut does not repeat its action.

Size calculation supports local filesystem folders and ZIP/7z directories.
Other sources and directory symlinks remain selectable without an automatic scan.
Calculation completion, failure, cancellation, or timeout never changes selection.
The existing input-ownership rules apply; quick-preview video Space retains its
play/pause action instead of selecting the video.

## 3. Quick preview and separate viewer

`Ctrl+F3` (macOS: the registry's `Cmd+3`) toggles quick preview in the other
panel slots. It leaves focus in the source listing and follows its backend
cursor and active tab. Tab enters the preview content; Tab/Shift+Tab traverse
content and header controls and return to the source listing at the boundaries.
Clicking the preview activates its panel through `SwitchFocus` without cancelling
native media pointer events or text selection.

Quick preview shares file loading and rendering with F3, but chooses its
renderer automatically. Markdown defaults to the rendered document. It has no
renderer selectors, DOS, word wrap, find, editing, file-navigation letters, or
maximize action; their shortcuts are also inactive. Scroll, image zoom/pan,
PDF and diagram controls, and native audio/video controls remain available.
Media Space toggles playback; Left/Right seek five seconds, bounded by the clip.
When quick preview displays a video, unmodified Space in its source listing
also plays/pauses that video, preserving listing focus and selection. Holding
Space does not repeatedly toggle playback. Other entries keep the usual selection
and optional folder-size action; inputs, native controls and covered panels keep their
own keyboard ownership.
PDF uses the same arrows, PageUp/PageDown and Home/End scrolling as text.
A native button keeps its Space/Enter activation without a second viewer action.

The header's **Open viewer** action and the registry's `file.view` binding open
the displayed backend-resolved file, rather than the hidden listing in the
preview slot. Quick preview remains open. Closing the separate window preserves
its available opener in the preview; closing quick preview returns to the source
listing. Escape first dismisses an expanded diagram, then closes the preview.

Viewer keyboard and copy handlers are scoped to their content root. Background
previews do not respond to keys from menus or modals. The source listing explicitly
delegates video Space to the shared playback action. Input history
handles Alt+Down only for its own focused input. Replacing a preview content
session hands focus through its persistent panel root without taking an outside
control's focus.

When the quick preview's source slot shows a built-in editor tab, the preview
displays the edited file and refreshes after every autosave (§3a), keeping its
scroll position, and scrolls to keep the editor's cursor line roughly level
with the matching rendered block. Focus stays in the editor: its `panel.viewer.embed` binding
saves and toggles the preview without leaving the editor. Switching back to
the origin listing makes the preview follow the listing cursor again.

## 3a. Built-in editor tabs

`notes.new` (Ctrl+Shift+F4; macOS Cmd+Alt+4, because macOS takes Cmd+Shift+4
for screenshots before the app sees it) creates a note and opens it in an
editor tab next to the current tab; it also works from inside an editor tab.
`file.edit_builtin` (context menu and command palette, no default binding)
opens the cursor file in an editor tab; `notes.open` (command palette, or the
Scratch source-bar entry) opens the notes folder. New File stays on Shift+F4.
Edit (`file.edit`, F4; macOS `4`) on a file inside the notes folder opens it
in an editor tab too; elsewhere, or when the editor refuses the file (binary,
over 2 MiB), Edit still launches the external editor.
See [Tabs](tabs.md) §5a.

**Ownership.** While the editor has focus it receives every key. Its root
stops propagation, `Panel` ignores keys from `.panel-editor`, and the Toolbar
skips editable targets, so panel-scoped bindings such as Shift+S and letter
commands type text. Only these leave the editor:

| Key | Action |
|---|---|
| Escape | After CodeMirror's own layers (find panel, multi-selection): in full screen, restore the layout; otherwise save, then return to the origin tab (`ReturnToOriginTab`). The editor tab stays open. |
| Ctrl/Cmd+Shift+M | Toggle full screen (also the header's maximize button) |
| Ctrl/Cmd+S | Save now; while autosave is paused, open the conflict dialog |
| Ctrl/Cmd+W | Save, then close the editor tab |
| `file.view` binding (F3) | Save, then open the separate viewer on the file. Only bindings with a modifier or an F-key pass through: macOS binds `file.view` to plain `3`, which types. |
| `panel.viewer.embed` binding (Ctrl+F3, macOS Cmd+3) | Save, then toggle quick preview |
| `notes.new` binding (Ctrl+Shift+F4, macOS Cmd+Alt+4) | Save, then create another note in a tab after this one |
| `panel.tab.next` / `panel.tab.prev` (Ctrl+Tab / Ctrl+Shift+Tab, literal Ctrl on macOS too) | Save, then activate the next/previous tab in the slot (wraps) |
| `panel.tab.list` (Ctrl/Cmd+Shift+L) | Open the tab list (CodeMirror's Select All Occurrences on that key is removed) |
| `app.command_palette` (Ctrl/Cmd+Shift+P) | Open the command palette; closing it returns focus to the editor |
| Alt+Z / Alt+N / Alt+W (macOS Option) | Toggle word wrap / line numbers / whitespace marks. Editor-local; each sends `SetGeneralOption` (`editorWordWrap`, `editorLineNumbers`, `editorShowWhitespace`), so the setting is global and the view follows the backend patch. `codemirror.ts` matches the physical key (`KeyZ`/`KeyN`/`KeyW`) in one capture listener on the editor content. CodeMirror skips its physical-key fallback for plain Option and drops keydowns while a composition is open, so a `key: "Alt-z"` binding never fires and a bubble handler never sees macOS Option+N. Option+Z and Option+W are ordinary keydowns (Ω/∑ on a US layout); preventing the keydown stops the insert. Option+N is a dead key (`key` is `Dead`): the composition and "˜" land before keydown, and that chord reverts the composition and ends it so the next character is not accented. Other Option dead keys are left alone. Labels render `Option` on macOS. None of the three is bound in CodeMirror's `defaultKeymap`; Alt+L (Select Line) is why line numbers use N. |
| F1 | Open the editor shortcut sheet (`editor-cheat-sheet` modal), not the app's `?` sheet: `?` types in an editor, and F1 is only Pass to Bro on the listing. Escape or F1 closes it and focus returns to the editor. Its rows mix fixed editor and CodeMirror chords with live registry bindings (`file.view`, `panel.viewer.embed`, `notes.new`, tab cycling, the palette). |
| Tab / Shift+Tab | Indent / un-indent (CodeMirror `indentWithTab`), so Next Source (Shift+Tab) is unavailable in an editor tab; Escape is the way out, per CodeMirror's guidance for Tab-capturing editors |

**Header buttons.** Wrap, line numbers, whitespace (`aria-pressed`, `data-testid`
`editor-wrap`, `editor-line-numbers`, `editor-whitespace`) and the shortcut sheet
(`editor-cheat-sheet`) sit before maximize; like the others they are not tab stops.

**Language keys.** Each file gets its language from `src/editor/language.ts`
(`@codemirror/language-data` by file name, a small alias table, then the `#!`
line). `closeBrackets` owns Backspace inside an empty pair. `foldKeymap` adds
Ctrl+Shift+[ / ] (macOS Cmd+Alt+[ / ]) to fold and unfold at the cursor. Its
Fold All / Unfold All bindings (Ctrl+Alt+[ / ]) are removed: on Windows, AltGr
arrives as Ctrl+Alt and types `[` on German, Polish and similar layouts, and
CodeMirror matches the exact `Ctrl-Alt-[` name before its AltGr guard, so typing
`[` would fold the whole file. Markdown's list-continuing Enter applies only to
Markdown files. None of these keys are registry commands or pass-through keys.

CodeMirror's find panel uses Ctrl/Cmd+F, Enter, Ctrl/Cmd+G; its F3 binding is
removed because F3 belongs to the viewer. Its `searchKeymap` keeps
Ctrl/Cmd+Shift+L (select all matches): `panel.tab.list` is not released inside
an editor tab in v1, so an editor tab reaches the tab list through the strip's
count button or the command palette.

The capture-phase window/document listeners (`ModalStack`, input history and
its dropdown, `ContextMenu`, tab-reorder drag) act only when their own layer is
open or their input has focus, so they leave editor keys alone. Under a modal
the editor host is `inert` and its handlers ignore keys.

**Autosave.** Every user change bumps a revision; the frontend saves about
1 s after the last change (400 ms while quick preview shows the file), with at
most one save in flight. It also saves on Escape, Ctrl/Cmd+W, the tab chip's
close button, switching away from the tab, window blur, and quitting. The tab
chip shows a dot while a save is pending and a warning icon when autosave is
paused or a save failed.

**Conflicts.** When the file changes on disk (`EditorFileChanged`) and the
buffer is fully saved, the editor reloads it silently. With unsaved changes, or
when a save is refused (`STALE` / `MISSING`), autosave pauses and a
non-modal bar says so without taking focus. Ctrl/Cmd+S or the bar's button
opens a dialog: **Overwrite** (O, primary) / **Reload** (R) / **Keep both** (K) /
Cancel; for a deleted file **Save it again** (S) / Cancel. Escape cancels; the
modal stack returns focus to the editor. A failed write (`IO`) shows the error
in the bar and is retried by the next change.

**Focus.** Activating an editor tab focuses CodeMirror once it has loaded;
`Panel`'s activation and window-focus handlers leave editor tabs to it.
Closing the tab or returning to the origin hands focus to the listing tab the
backend activates.

### Photo and video information

In the separate viewer and focused quick preview, plain I toggles a non-modal
overlay on images and video. While visible, A toggles all fields and C copies
all metadata including GPS. Ignore key repeats. Escape collapses details, then
hides the overlay before normal close handling. Tab reaches the scroll area
(arrows, Page Up/Down, Home/End), expansion and copy buttons. Opening preserves
focus and playback. Restore the opener on removal of focused controls. Keep
visibility and expansion per viewer across navigation, including listing-driven
preview changes. A focused listing keeps its keys.

### Separate viewer window

The viewer uses number keys for renderer selection and letters for actions or
text transformations:

| Key | Action |
|---|---|
| `1` | Raw text; explicitly leaves Markdown preview |
| `2` | Image/media renderer |
| `3` | Hex |
| `4` | Markdown preview for `.md`, `.markdown`, and `.mdown` files |
| `M` | Toggle maximize/restore, matching the compare window |
| `S` | Toggle DOS/CP437 decoding in raw text mode |
| `W` | Toggle word wrapping in raw text mode |
| `F` | Open find; Markdown preview first returns to raw text |
| `Enter` / `Shift+Enter` | Next/previous occurrence while find is open, from its input or file content |
| `E` / `F4` | Edit a real local file |
| `J` / `K` | Next/previous file (down/up in listing order) |
| `Space` | Play/pause directly rendered local video or MP3 audio |
| `Left` / `Right` | Scroll text, Hex, Markdown or PDF horizontally by 80 pixels; seek directly rendered media backward/forward five seconds |
| `Esc` | Dismiss find history, find or media information before closing the viewer; leave native fullscreen first on macOS |

Markdown is a distinct presentation of text rather than a second simultaneous
toggle: only `1 Text` or `4 MD` is shown as active. When focus is in the find
input, printable viewer shortcuts are not intercepted.
Find navigation wraps at either end and preserves the current focus, including
when there are no matches. Enter on a focused button retains native activation
and acts only once. In the find input, history selection consumes Enter before
match navigation; Escape dismisses history before closing find. Closing find
returns focus to its available opener without overriding an outside focus move.
IME composition and Ctrl/Cmd/Alt+Enter do not navigate matches.
Left/Right keep native cursor movement in the find input. Horizontal scrolling
also works for large files with virtual vertical scrolling and in quick preview.

Mermaid diagrams in the Markdown preview have a hover toolbar (zoom out, zoom
in, fit, expand); `Ctrl`/`Cmd`+wheel over a diagram zooms it in place, while a
plain wheel keeps scrolling the document. Expand shows the diagram over the
whole viewer body, where the wheel zooms at the cursor and dragging pans.
While it is open it owns the keyboard, and other viewer shortcuts are held back:

| Key | Action |
|---|---|
| `+` / `=` / `-` | Zoom in / out |
| `0` | Fit the diagram to the viewer |
| Arrows | Pan |
| `M` | Toggle maximize/restore |
| `Esc` | Return to the document (the viewer stays open) |

`Ctrl`/`Cmd`+`=`/`-`/`0` keep adjusting the global font size.

The Git changes/log lists use `J` to move down and `K` to move up.
`Ctrl`+`ArrowDown` (`Cmd`+`ArrowDown` on macOS) on a Changes row or an expanded
Log file row sends `GitRevealPath { panelId, path }` and closes the modal; the
backend opens the file's folder in that panel with the cursor on the file, and
focus returns to the listing. Deleted files have no jump action.
In the Git log, Tab visits the active commit/file row itself and its enabled
inline actions, then leaves the listing. Inactive rows and their actions are
excluded from Tab order. Shift+Tab reverses that order; entering from before
the listing reaches the active row. Arrows, J/K, Home/End, and PageUp/PageDown
move the active item, including expanded file rows and message-load controls.
History Load more is excluded from Tab order to avoid scrolling to it; Space
from a commit row still loads the next page, and the button remains clickable.
The diff viewer uses the same file order as the separate viewer: `J` opens
the next changed file, and `K` opens the previous changed file.
In the diff viewer, Up/Down jump between change blocks when there are multiple
blocks. With zero or one block (including an entirely new or deleted file),
Up/Down scroll by one line instead. Split panes scroll together. P/N always
select the previous/next change block; Home/End and PageUp/PageDown scroll.
`F` (or `Shift+F`, which also steps to the previous match) opens the same find
bar as the viewer, searching the visible rows (an equal row counts once in
split view); Enter/Shift+Enter step through matches. While the bar is open
Escape closes it first, and only a further Escape closes the window; keys typed
in the bar are never diff shortcuts.
Ctrl+Tab/Ctrl+Shift+Tab select the next/previous panel tab.

---

## 4. Design Rules

Empty folder listings focus the first available suggestion in the active panel
after loading completes. Suggestions form one roving Tab stop: Up/Down and
Home/End move between actions, while Enter/Space activate the native button
once without also running panel entry navigation. Tab still switches panels;
Shift+Tab retains the Next Source binding. Returning from the New File dialog
restores suggestion focus if the folder remains empty; when entries appear,
focus returns to the listing.
Create a new file is first, followed by Create a new folder where supported.
Returning from either creation dialog restores the suggestion that opened it;
if that opener is unavailable, the first available suggestion receives focus.
If navigation completes while an overlay covers the listing, that navigation's
initial suggestion focus waits until the listing is uncovered.
Inactive panels, modal-covered panels, filter inputs, and embedded terminals
must not lose focus to suggestions.

1. Derive ownership from rendered UI state; do not toggle an input mode in
   response to key presses.
2. A full-screen dialog must use `ModalLayer` and must not install its own
   window-level key listener.
3. Prevent browser defaults before returning from a handler that consumes a
   key.
4. Focus follows ownership: the focused panel owns panel input, and the top
   modal owns modal input.
5. A transient overlay outside the modal stack must participate in both panel
   and global-command guards.
6. Escape closes or backgrounds the top modal without changing an underlying
   job. A visibly nested confirmation or expanded state may consume the first
   Escape before the containing modal closes.
7. Every modal control must have a visible `:focus-visible` presentation.
8. Temporary focus owners capture their opener before moving focus and hand it
   back after removal. Bookmarks and context menus use `useFocusReturn`; modal
   layers use the stack. An unavailable opener falls back to the active listing
   or its empty-folder suggestion. A menu launching a dialog carries the
   original opener through the handoff. Outside clicks that deliberately focus
   another control keep that focus. Portaled owners register on their actual DOM
   mount, not a parent effect that may run before the portal exists. Menu actions
   hand focus to the opener before dispatching a successor dialog. Filter inputs
   remain openers for temporary surfaces; listing navigation explicitly leaves
   the editor, and the sort selector returns to it through its own close path.
9. Informational toasts and mouse activation of app toolbar/job-bar actions
   preserve existing focus. Toast arrival and expiry never move focus. A removed
   focused inline action hands focus to its listing. Panel activation and native
   window return remain explicit focus transitions; clearing an overlay guard
   alone does not refocus the panel, and there is no hover or polling recovery.

Each job in the jobs bar groups separate native buttons for opening the job,
pausing or resuming it when supported, and cancelling it or discarding search
results. Enter or Space activates only the focused button, once. The progress
indicator takes no focus. Pause and Resume share one button so a state change
preserves keyboard focus. If a focused control disappears, focus returns to
the active listing unless another control or dialog has taken focus.

Jobs headers accept Enter/Right to expand the file list and enter its first
row. Right reenters an expanded list; Up/Down navigate its files, Home/End
reach the first/last file, and PageUp/PageDown move by a file page. Pagination
follows keyboard focus and keeps the active item visible. Left returns to the
parent job, then collapses its list. Escape from a file collapses the list
before dismissing Jobs. Tab visits the active file row, its enabled Copy and
Jump buttons, then the next job (or Close). Shift+Tab reverses that row/action
order, then goes to the preceding job (or the tablist). Inactive file rows and
their actions stay outside the Tab sequence. Header buttons retain normal Tab
access and native activation.

Each file with a backend-resolved location offers Copy path (`C`) and Jump to
location (`G`, or Enter on its row). Copy uses the shared clipboard feedback
and preserves the active row; Jump closes Jobs and reveals the file in the
active panel. Unavailable locations disable these actions. Job progress does
not move focus, and covered panels remain inert.

The `j` Jobs modal includes a Notifications tab. Its tablist uses Left/Right
and Home/End with one Tab stop. The history list also exposes one Tab stop;
Up/Down and Home/End move the active entry and keep it visible. Incoming
notifications preserve the entry being browsed. Clear history is a native
button, and Escape or `j` closes the modal through normal opener restoration.
Queued toasts never take focus; each expiry removes only its own active ID.

## Git repository initialization

`git.init` (Initialize Git repository…) has no default binding and is available
from the palette and single-directory local context menus. The palette targets
the current folder; the menu targets its directory entry. Its branch input
initially receives focus and Enter submits once. Input history consumes its own
keys first; Enter on Cancel closes without submission. Escape closes an idle
form or backgrounds a started initialization. Panels and global commands remain
blocked while the dialog is open, and the shared focus handoff restores its opener.

## Git branch name entry

The Git modal's branch picker is a custom searchable dropdown. `B` focuses its
trigger; Enter, Space, or ArrowDown opens it and focuses the search input.
The dropdown groups backend-provided branches under Local and Remote; remote
names include their remote prefix. Typing filters both groups by case-insensitive
literal substring. Group headings are not selectable. Up/Down and Home/End highlight results without moving input focus;
Enter switches to the highlighted branch once. Options are not separate Tab
stops. Escape dismisses the dropdown before other Git nested state. Tab or
Shift+Tab uses the modal's normal focus cycle and dismisses without selecting.
An outside click dismisses and preserves intentionally moved focus. The picker
cannot open or switch during Git activity; its trigger remains focusable so
checkout dismissal can return focus to it. Modified editing keys and IME
composition retain native input behavior.

Selecting a remote branch creates or reuses a local tracking branch. When the
backend requests another local name, the existing inline branch form opens with
the selected remote as its source. Enter submits once; failure retains the name
for retry. Cancel/Escape restores the branch picker, and successful checkout
closes the form and restores the refreshed picker. The picker is unavailable
while either branch form is open; its trigger remains focusable.

The Git modal's New branch action uses local `N` outside editable fields. It
opens an inline toolbar form and focuses the name input. Enter submits once;
input history consumes its own navigation and Enter/Escape first. Escape
collapses an idle form before closing the modal; during creation it closes the
modal and backgrounds the activity without cancelling. Cancel restores focus
to New branch; success restores focus to the refreshed branch selector.

Check hashes follows the Pass to Bro list/form keyboard flow. Enter activates
its options, Space toggles Save result, and Tab reaches Launch. Its results view
has one Close action; Enter/Escape dismiss it without cancelling a running job.
The result scroll region accepts keyboard scrolling, while the covered panel
and global commands remain inert. Cancellation is available through Jobs.

Generate hashes follows the Check hashes results keyboard contract: the
Overwrite existing checkbox uses native Space activation, launch occurs once
from its primary button, and the results modal initially focuses Close.
Enter/Escape dismiss the view without cancelling; completion retains focus and
Jobs remains the cancellation entry point.

Settings → General → Notifications first exposes an **About OS notifications**
info button. Focus, hover, or Enter/Space opens a tooltip containing the event,
permission, and development-build guidance. Escape dismisses it without closing
Settings or moving focus; Tab/blur dismisses it as focus moves to the next control.
It never takes focus, adds a modal layer, or installs a global keyboard handler.

The section exposes **Open notification settings** where
the backend supports it (macOS and Windows). Tab reaches the button after the delivery
checkbox; native Enter/Space activates it once. While opening, an aria-disabled
guard blocks duplicate activation without removing the focused control. Opening
system settings retains the fbro modal and its focused button so returning to
fbro resumes there; replies and inline errors do not move focus. In a bare macOS
or Windows development run the delivery checkbox is disabled, so Tab reaches the settings
button after the info control; explanatory text remains available through the tooltip.

## Configurable registry shortcuts

Settings → Shortcuts lists every backend registry command, including
unassigned commands. Search covers titles, IDs, categories, and formatted
shortcuts; All, Customized, and Unassigned filters narrow the list. The command
list uses one Tab stop with Up/Down and Home/End navigation. Selected-command
controls add, edit, remove, remove all, or restore default bindings. Registry
hints and dispatch always read the current effective registry.

Bindings contain an ordered `strokes` array plus `modes` (`list`, `grid`, or an
empty array for both). V1 validates exactly one stroke. Editing retains its
position; adding appends. Defaults remain platform-specific in `ws/commands.rs`
(`build_interactive_commands_for(CommandPlatform)`); the user-guide site
publishes them from the `site/src/data/commands.json` snapshot, which a
`cargo test` keeps current.
The top recorder modal explicitly captures the next supported non-modifier key,
including Tab, Enter, and Escape, consumes its event, and then returns to normal
modal navigation. The capture surface claims Tab through `data-modal-owns-tab`.
Escape after capture cancels. Recording suppresses application shortcuts,
including zoom. Ctrl/Cmd plus, minus, equals, and zero, plus the fixed
ContextMenu / Shift+F10 context-menu aliases, are reserved and rejected
by the backend. Existing modal, text editor, terminal, and viewer ownership rules
continue to take precedence over customized application commands.

Conflicting changes require Override or Abort. Conflicts name every affected
command and overlapping view context. Override removes only overlapping
contexts from other bindings; a Both-views binding can become Grid-only.
Disjoint List/Grid bindings may share a combination. Overlapping duplicates
within one command are invalid. A stale revision rejects even an Override;
users must review and retry with the current registry. No dispatch or label
changes until the complete candidate settings have been saved successfully.

Defaults can change underneath a customization: macOS button-bar keys
switch between 1–0 and F1–F10 (`general.buttonBarKeys`, see
[settings.md](settings.md#button-bar-keys-on-macos)), and later versions may
add defaults. The effective registry therefore drops, from uncustomized
commands only, the view contexts of default bindings that overlap a customized
binding. The explicit choice keeps the key; the affected command stays
`customized: false` with fewer bindings than its defaults, and resetting it is
reviewed as a conflict like any other edit.

Viewer/dialog-local customization, multi-stroke dispatch, profiles, and
import/export remain deferred.

History navigation symbols `[` and `]` retain their logical identity even when
WebKit reports a physical digit code. Other events in dispatch and recording
canonicalize `KeyA`–`KeyZ` and `Digit0`–`Digit9` to physical letters/digits, and
the `Tab` code to `Tab` (WebKitGTK reports Ctrl+Shift+Tab as `Unidentified`). This resolves key/code ambiguity to
one stroke on remapped and non-Latin layouts, including Option-produced keys.
Symbols from other physical codes (for example `Equal`, `Backquote`, or numpad
symbols) use the produced symbol; an unshifted symbol binding also accepts
Shift-produced versions. A symbol on a physical digit is recorded as that digit
plus its modifiers. On layouts placing a default symbol on a letter/digit key,
users can record that physical combination explicitly. This deterministic rule
replaces the previous logical-or-physical matcher, which could dispatch two
different commands from one event depending on registry order. Shared frontend
and Rust conflict fixtures cover the canonical interpretation.

A stale editor never silently advances its revision or applies an old index to
a new array. It shows the current bindings and requires explicit review; edits
follow the original binding identity after reordering. If that original changed
or was removed, the user cancels and reopens the current binding instead.

## Disk Space Explorer

The four unmodified arrows move between neighboring rectangles in the
original layout. The map handles them before listing commands at every
group depth, including at an edge. An arrow never exits a group.
Clicking a row or tile moves the shared backend cursor. Arrow navigation
stays spatial after either click. The viewport zooms only when the name
would disappear at the current panel size. Hiding size details alone leaves
the map in place.

Alt+G focuses the grouping selector. Tab moves to the legend. Shift+Tab
passes through any Flat page controls to the divider, where Up/Down adjust
the split. Alt+PageUp/PageDown on the listing selects the first entry of
the previous/next map page and resets zoom. Plain PageUp/PageDown keep
listing navigation. Enter in the page number field jumps to a valid
one-based page and restores listing focus. Escape returns to the
panel. Enter on a group descends and Backspace restores its parent cursor.
Delete and reveal ignore groups.

Enter opens a directory or reveals a file in the
opposite listing. Backspace goes up. Cmd+Down on macOS or Ctrl+Down elsewhere reveals either
kind in the opposite listing while keeping the explorer focused. This local
shortcut takes precedence over the listing's jump to the last row. Delete
opens the standard confirmation for the cursor item only. The panel
handles these keys below transient overlays and modal layers.

## Geo Grid

The palette command `panel.geo_grid` opens a sibling tab. The file context
menu also offers Show on Map for a single geotagged local file. A metadata
reply preserves the highlighted menu action as the new item appears.

While the listing owns input, Toggle Grid View changes the lower layout.
Grid arrows use the measured column count. Open Filter and View keep
their registry bindings.

Enter centers the cursor file at approximately 5 km radius. Shift+Enter
fits its cluster or isolates a group that cannot split further. Plus and
minus zoom, Alt+Shift+arrows pan, 0 fits all and Pause toggles rotation.
Escape clears the filter before leaving an isolated group or returning to
the previous map view. The normal close-tab command restores the sibling.
