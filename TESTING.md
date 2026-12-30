# Testing

Run commands from the repository root. Use unit tests for backend logic and
WebDriver smoke tests for application behavior, keyboard handling, and focus.

## Build and unit tests

Install Node.js 22.19+, current stable Rust, and the Tauri system dependencies
listed in [README.md](README.md#development), then install the locked packages:

```bash
npm ci
```

The standard checks are:

```bash
npm run build
npm run test:build-info
npm run test:notifications
npm run test:selection-mask
npm run test:tabs
npm run test:modal-keyboard
npm run test:keyboard-shortcuts
node --test --test-isolation=none tests/job-progress.test.mjs
node --test tests/check-version.test.mjs
node --test tests/clean.test.mjs
cargo test --manifest-path src-tauri/Cargo.toml --locked
cargo check --manifest-path tools/lfs-spy/Cargo.toml --locked
```

`npm run build` runs TypeScript checking and the production frontend build.
There is no separate frontend lint command. The Node tests cover build metadata,
release-version consistency, the `npm run clean` script, notification
history/toast projection, selection-mask prompt defaults, stale tab-update
rejection, and cyclic keyboard navigation (including empty-bookmark
navigation). Job progress tests check that bytes take precedence over reported
percentages and then file counts, including measured zero, rounding, bounds,
unknown totals and non-finite values. Rust tests cover backend behavior and
adapters. The last command checks the optional local-filesystem spy helper.

For dependency changes, also run `npm audit`. With `cargo-audit` installed,
audit both Rust lockfiles:

```bash
cargo audit --file src-tauri/Cargo.lock
cargo audit --file tools/lfs-spy/Cargo.lock
```

## Linux smoke tests

The smoke runner is [tests/e2e/smoke/index.mjs](tests/e2e/smoke/index.mjs).
It drives native frontend windows with WebDriver and checks backend state over
WebSocket. Two backend app instances, `fbro-a` and `fbro-b`, run in Docker under
Xvfb. Their files and settings live under `artifacts/e2e`.

### Requirements

In addition to the normal build dependencies, the host needs:

- Docker with Compose, accessible by the current user.
- `tauri-driver` and `WebKitWebDriver` in `PATH`.
- A graphical session for the native app windows.
- `git` and `zip` for the Git and archive fixtures.

The commands below use Wayland. On an X11 session, omit `GDK_BACKEND=wayland`.
Run one smoke suite at a time: the default ports and Compose services are shared.
The containers reset their fixture directories and settings at startup.

### Recommended: debug build

```bash
GDK_BACKEND=wayland npm run e2e:smoke:local_debug
```

This builds the app with `tauri build --debug --no-bundle`, then uses
[docker-compose.e2e.host.yml](docker-compose.e2e.host.yml) and
[docker-compose.e2e.debug.yml](docker-compose.e2e.debug.yml). The host frontend
windows and Docker backends use the same debug binary.

Use the Tauri build command for smoke binaries. A plain `cargo build` produces
a development app that expects the Vite server at `http://localhost:5173`.
Finish building before starting the tests; concurrent builds can replace the
frontend assets while Tauri is embedding them.

### Host release build

```bash
npm run tauri -- build --no-bundle
FBRO_APP_BINARY=src-tauri/target/release/fbro \
  FBRO_E2E_COMPOSE_FILES=docker-compose.e2e.host.yml \
  GDK_BACKEND=wayland npm run e2e:smoke:local
```

This builds only the Docker runtime image and mounts the host release binary
into both containers. Setting `FBRO_APP_BINARY` explicitly keeps the frontend
and backend on the intended build.

### Build the backend app in Docker

```bash
npm run tauri -- build --no-bundle
FBRO_APP_BINARY=src-tauri/target/release/fbro GDK_BACKEND=wayland npm run e2e:smoke
```

The default [docker-compose.e2e.yml](docker-compose.e2e.yml) builds the backend
app inside Docker. The first command builds the binary for the native frontend
windows. This mode is slower than the host-runtime modes.

### Run a focused flow

Set one of these flags before the debug command. For example:

```bash
FBRO_E2E_REMOTE_ONLY=1 GDK_BACKEND=wayland npm run e2e:smoke:local_debug
```

| Flag | Runs |
| --- | --- |
| `FBRO_E2E_FOCUS_ONLY=1` | Focus handoffs and modal ownership |
| `FBRO_E2E_EDITOR_ONLY=1` | Built-in editor tabs and notes |
| `FBRO_E2E_TABS_ONLY=1` | Mouse tab reordering with wide labels, edge scrolling, terminal ownership, cancellation, active-tab/focus preservation, tab and breadcrumb context menus, and Disk Space Explorer |
| `FBRO_E2E_TAB_LIST_ONLY=1` | Searchable tab list: overflow count button, registry chord, palette entry, inert panel shortcuts while filtering, arrow/Enter switching, the jumped-to last chip revealed clear of the strip's edge fade, `Right` arming a row's `×` and `Left` or a list arrow handing focus back to the field, Enter and Delete close, which tab stays visible, focus return |
| `FBRO_E2E_TERMINAL_TOOLBAR_ONLY=1` | Embedded terminal action toolbar: reveal, fade, pointer approach, and the maximize/promote chords from inside the terminal |
| `FBRO_E2E_BOOKMARKS_ONLY=1` | Current-folder initial focus, cyclic Up/Down navigation, Home/End, keyboard creation/removal, toolbar pinning and visibility on hover or keyboard focus, list sizing, and scrollbar clearance for the remove button |
| `FBRO_E2E_BUTTON_BAR_ONLY=1` | Persistent button bar visibility, Settings and command palette, hidden-bar shortcuts, focus, both themes, and invalid values |
| `FBRO_E2E_COLOR_SCHEME_ONLY=1` | Color scheme editor (see above) and Match system appearance: keyboard toggle, backend-confirmed state in two clients, disabled manual select, unavailable-detection fallback, read-only key rejection, reload, and restoring the manual scheme |
| `FBRO_E2E_PANEL_SELECTION_ONLY=1` | Space selection, folder sizes, Shift+Space targeting, source bar controls, mask selection, and keyboard ownership in list/grid views |
| `FBRO_E2E_SELECTION_MASK_ONLY=1` | Select/Deselect Files masks, defaults, keyboard/focus ownership, and full windowed-list matching |
| `FBRO_E2E_NOTIFICATIONS_ONLY=1` | Notification publication, FIFO toasts, history, clear, keyboard focus, and reload |
| `FBRO_E2E_FILE_OP_ERRORS_ONLY=1` | Paused background copy, jobs bar progress and resume, file operation errors, skip reporting and focus restoration |
| `FBRO_E2E_INLINE_PREVIEW_ONLY=1` | Repeat keyboard thumbnail navigation ten times, checking re-anchoring and dismissal at a text file |
| `FBRO_E2E_LIVE_ANCHOR_ONLY=1` | Live date-sort prepend after zoom, checking cursor offset, selection and row stripe with normal and deferred animation frames |
| `FBRO_E2E_JOURNAL_SORT_ONLY=1` | Journal sort order, remembered preferences, panels/tabs, reload, root isolation, and reset |
| `FBRO_E2E_THUMBNAILS_ONLY=1` | Thumbnail settings, Jobs queue, and viewport behavior |
| `FBRO_E2E_VIEWER_ONLY=1` | Viewer and preview regressions |
| `FBRO_E2E_DIFF_ONLY=1` | New-file diff Up/Down scrolling in split and unified views, and the saved view mode |
| `FBRO_E2E_GIT_ONLY=1` | Repository initialization and Git operations |
| `FBRO_E2E_HASH_CHECK_ONLY=1` | Check hashes |
| `FBRO_E2E_HASH_GENERATE_ONLY=1` | Generate hashes, followed by Check hashes |
| `FBRO_E2E_SEARCH_ACTIVITY_ONLY=1` | Search progress, background jobs, and cancellation |
| `FBRO_E2E_SEARCH_IGNORE_ONLY=1` | Search ignore list: default skips, persistence, reset, toggle off, Tab order |
| `FBRO_E2E_SEARCH_ACTIONS_ONLY=1` | Search-result actions, duplicate cursor/selection preservation on reconnect, and focus |
| `FBRO_E2E_REMOTE_ONLY=1` | Sharing, pairing, browsing, transfers, and cancellation |

The viewer flow also accepts `--viewer-only`:

```bash
GDK_BACKEND=wayland npm run e2e:smoke:local_debug -- --viewer-only
```

Set `FBRO_HEIC_FIXTURE=/absolute/path/to/image.heic` on a full run to check
successful optional HEIC conversion. Without it, the HEIC conversion flow
checks settings, invalid-file errors, and switching an open viewer back to Hex.

## Smoke coverage

The full suite runs every flow below. Case files are in
[tests/e2e/smoke/cases](tests/e2e/smoke/cases/); those assertions are the detailed
coverage reference.

| Area | Case files | Main checks |
| --- | --- | --- |
| Diff viewer | `diff.mjs` | Up/Down scroll an entirely new file in split and unified views; split panes stay synchronized; find (F) counts, steps, reports no matches and Escape closes find before the window; the chosen split/unified view is saved and a reopened diff window uses it |
| Local files and UI | `local.mjs` | Create (New File refuses an existing file or folder name and leaves it untouched), copy, overwrite, rename, delete, context-menu Set Permissions, sort, filtering, empty-folder suggestions, settings, bookmarks, Bros, clipboard feedback, About (including the User guide button leaving the dialog open), the keyboard cheat sheet (first palette entry, `?` toggle, no button-bar duplicates, inert panel, focus return), grid navigation, and symlink routes |
| File operation errors | `file-op-errors.mjs` (focused with `FBRO_E2E_FILE_OP_ERRORS_ONLY=1`) | A forced read failure opens the error decision with Retry focused; the covered panel ignores keys; `S` skips without creating a destination or removing the source; the terminal lists the skipped path and reason, an explicit-Skip toast is published, and closing restores the originating panel focus. The fixture makes the source unreadable with `chmod 000`; this relies on the e2e backend running as uid 1000, since root ignores file modes. Rust unit tests in `jobs/file_ops.rs` cover real access errors on Unix (`tests::access`: an unreadable source prompts and Skip copies the rest, Retry succeeds once access is restored, a read-only destination folder with the Skip policy records every file; skipped when run as root), plus, with injected driver failures, Retry, explicit Skip, Skip all, the Skip policy, delete with a failing child, move source safety for conflict/progress/error skips and full moves, source-removal failure, and symlink-to-folder deletion. |
| Jobs bar | `file-op-errors.mjs` | A paused background copy has matching 0% fill and accessible value. The file name, destination and Paused label survive panel navigation. Enter on Resume sends one request for that job without opening its dialog. The test checks the copied contents and focus return to the active listing. |
| Folder size cache | `local.mjs` | Change and restore the panel and explorer cache durations independently in General settings. |
| Panel width | `panel-resize.mjs` | Backend-snapped 5% divider steps and minimum clamp shared between clients, rendered width following the split, a larger minimum pulling the divider back, divider drag with the percentage overlay, and palette Move Panel Divider Left / Reset Panel Widths. Source bar controls stay fixed while the narrow or zoomed source strip scrolls, with usable arrows and stable row height. Rust tests cover snapping. Not yet run on macOS/Windows. |
| Shared toolbar | `shared-toolbar.mjs` | Runs with `FBRO_E2E_BUTTON_BAR_ONLY=1`. Right-click Settings on both bars, menu keyboard ownership, dismissal and focus return. Settings placement and label editing, reload, program paths and ordering, ZIP confirmation and unavailable Bro handling, full folder tooltips, matching heights for icon-only and labeled buttons in dark and daylight at default and enlarged text sizes respectively, keyboard navigation and independent visibility. Manually check the native file picker and external launch on each desktop. |
| Bottom button bar | `button-bar.mjs` | Keyboard toggle in Settings → Display, palette recovery while hidden, backend-confirmed state shared between clients, frontend reload with the bar hidden, reclaimed layout space in both themes, file shortcuts and zoom while hidden, modal guards, opener restoration, and invalid-setting rejection. Rust settings tests cover older-file defaults and persistence round-trips. |
| Color scheme editor | `color-scheme-editor.mjs` | Color Scheme tab hidden in a normal Settings session and revealed only by Display → Customize…, built-ins read-only, the bundled schemes listed and refusing edits, Duplicate prompt (Escape restores its opener), backend-written scheme selected and editable, scheme options labelled `(built-in)` (fbro Dark, a bundled scheme) and `(custom)`, Use this scheme restyles the app, debounced token edit changes the app's computed `--bg`, invalid colors are never sent, preview click selects its token, Escape unwinds editor pane before Settings, inline Delete falls back to the base scheme, and the tab is gone after closing Settings. Rust tests in `themes.rs`, `ws/intents/settings.rs` and `ws/runtime.rs` cover validation/injection, slugs and traversal, partial files inheriting from the base, broken files, window background, and live catalog patches. |
| Color scheme / system appearance | `color-scheme.mjs` | Keyboard toggle of **Match system appearance** in Settings → Display with focus kept on the checkbox, backend-confirmed state shared between clients, the manual select disabled and skipped by Tab while following, the unavailable-detection hint and manual fallback (Docker backends have no session bus), rejection of the read-only `activeColorScheme` / `systemColorScheme` keys and non-boolean values, frontend reload, unchecking restores the preserved manual scheme, and opener restoration. Rust tests cover resolution, older-file defaults, persistence, portal/registry/defaults value mapping, and live patches to GUI and viewer clients. |
| File icons | `file-icons.mjs` (called by the local flow) | Exact extension keys, case normalization, and successfully loaded panel icons for HTML, PNG, JPEG, JSON, and TOML. Backend capability gates the cache control; on macOS keyboard clearing increments the icon revision and preserves button focus. Disk reuse, corruption recovery, and clearing are covered by `platform::macos::icon_cache::tests`. Native macOS PNG lookup is also covered by `platform::tests::native_extension_icons_are_png`; visually check both color schemes on macOS. |
| Panel selection and sizes | `panel-selection.mjs` (called by the local flow) | Space selects folders/files in list and grid views, calculates unknown sizes, reuses known/zero sizes, preserves cursor/focus, ignores held-key repeats, and respects modal/input/native controls; Shift+Space sizes selected/all folders without changing selection; Copy targets a selected folder despite a file cursor. Source bar checks cover list/grid, hidden files and size calculations in the inactive panel, one intent per action, keyboard parity, preserved filter focus and disabled controls under a modal |
| Geo Grid | `geo-grid.mjs` | Palette launch, Show on Map visibility and keyboard/mouse launch with file focus, nonrecursive GPS grouping, Null Island exclusion, slideshow drill-down and cursor focus, cluster isolation, labeled icon controls, layout toggle, standard row icons, centering at maximum zoom in both layouts and viewport restoration, expanded long filenames, cursor, filtering and close focus. Run alone with `FBRO_E2E_GEO_ONLY=1`. Add `FBRO_E2E_GEO_ONLINE=1` for the OpenFreeMap render check with synthetic coordinates. |
| Disk Space Explorer | `disk-space.mjs` | Palette launch from current and marked folders, recursive sizes, manual refresh of cached folder totals, canvas colors in both themes, proportional bars, date groups and same-day ranges, spatial arrows and Backspace inside month and file-type groups, group Delete guard, Flat mode with 1,601 entries, map paging by button, keyboard and direct jump, Home/End and final-page deletion, shared cursor, spatial arrows after a row click, automatic zoom and pointer alignment, drill down and back, file and folder reveal in the other panel, cancelling Delete and confirming single-row deletion with map refresh, toolbar close and listing focus restoration. |
| Panel tabs | `tabs.mjs` | Real mouse reordering in both directions and themes, backend authority before drop, inactive-tab and other-panel focus preservation, sub-threshold clicks, Escape/outside/pointer-cancel/blur/modal/concurrent-close cancellation, focused terminal identity/PTY preservation, overflowing edge auto-scroll, frontend reload, close button, middle click and empty-strip double click. Source bar view controls target the displayed non-default listing tab in both themes. Tab context menu: Duplicate inserts a copy of the right-clicked tab right after it on the same path, Close closes it, Close to the left and Close to the right close exactly the fixture tabs on that side, show the right-clicked tab when the shown tab was among them and return focus to its listing, and the edge tab has no entry for its empty side (Close others is left to the Rust tests because it would close the app's own tabs), panel keys stay inert while it is open, and Escape/close return focus to the listing. Breadcrumb context menu: the leaf offers Copy path only (copy feedback recorded), a parent crumb's Navigate to opens that folder. Rust tests cover which tabs `ClosePanelTabs` resolves (each side, edges, foreign tab, unknown side), the duplicate origin (default active tab, explicit tab of the slot, stale/foreign/malformed ids) and invalid/stale/cross-slot/no-op reorder requests, slot versions, and listing session order/active-index serialization with terminal exclusion. |
| Tab list widget | `tab-list.mjs` (focused with `FBRO_E2E_TAB_LIST_ONLY=1`) | Count button only while the strip overflows, labelled with the live tab count, updating after a close and vanishing once the strip fits again; the fixture tabs keep growing until the strip really does overflow, because the window-resize request is not honoured everywhere; opening with the Ctrl/Cmd+Shift+L chord from the listing and no-op on a one-tab slot; rows in strip order with the active row marked and the search field focused; `s`/`j`/`r` typed into the field stay text, leaving the sort selector, Jobs, and the context menu closed; filtering narrows the rows to real tabs with matched characters marked, and the typed letters are checked against the same keep rule the widget uses; because the fixture tabs are navigated over the observer's own connection, the app is reloaded before its rows are read, so the list cannot be graded against stale titles; Home/End/arrows move the highlight; Enter activates the highlighted row's tab and the newly active tab takes focus, and jumping to the strip's last tab leaves that chip fully visible outside the strip's edge fade; Delete closes the highlighted row and keeps the list open; Escape restores the exact opener; a click in the other panel closes the list and keeps that focus; the count button toggles the list and leaves the listing focused; the palette opens it as well; `Right` moves focus onto the highlighted row's `×` and a second `Right` leaves both the `×` and the highlight where they are, Enter closes that tab and hands focus back to the search field, `Left` does the same, and every list arrow (`Down`, `Home`, and the walk to another row) moves the highlight while returning focus to the field, so no `×` follows the cursor. Closing a row that is not the panel's shown tab leaves the shown tab unchanged, and closing the shown row moves the panel to the tab on its left and takes the list with it. `PanelSlot::close_tab_and_reseat` is unit-tested for a background tab, a middle, leftmost, and rightmost shown tab, and an id the slot never held; `alloc_panel_id` is tested for uniqueness and for never reissuing a closed tab's id. A Rust test in `ws/commands.rs` checks the default Tab List chord and that no other command shares it on Linux, macOS, or Windows. |
| Journal sorting | `journal-sort.mjs` (also called by the local flow; focused with `FBRO_E2E_JOURNAL_SORT_ONLY=1`) | Actual name/size/date ordering in both directions and rendered header/row agreement; remembered order after re-entry, keyboard refresh and frontend reload; sharing across panels and listing tabs; filesystem `/` preference isolation; disabled panel-local sorting without cache overwrite; re-enable restoration; reset removes Journal preferences and new audit events keep the current order; ordinary sorting adds no audit events. Rust tests cover millisecond date ordering and backend/session restoration. |
| Focus and modals | `focus-handoff.mjs`, `modal-focus.mjs`, and checks throughout the suite | Initial focus, exact opener restoration, covered layers ignoring keys, one submission per activation, nested Escape, backend rejection/removal, outside clicks, and preserving focus during toasts or toolbar actions |
| Notifications | `notifications.mjs` | Frontend clipboard publication without duplicates, timestamps/severity, FIFO burst delivery, keyboard history navigation, Clear focus handoff, clearing without cancelling delivery, overflow arrivals preserving the browsed row, both schemes, reload without replay, and OS notification capability/keyboard setting controls with backend confirmation, invalid-setting rejection, backend-only OS publication, and opener restoration |
| Thumbnails | `thumbnails.mjs` (also called by the local flow) | Platform capability controls, Jobs tab navigation, queue refresh preserving focus, visible-card loading, off-screen cooldown, viewport promotion, selection fill, and abandoning old requests |
| Viewers | `viewer.mjs` | Photo GPS, copying hidden tags, metadata focus restoration, video metadata expansion and Escape in both viewers, Large and delayed images, J-next/K-previous rapid/reverse navigation, invalid-image recovery, text and binary content, horizontal arrow scrolling in small/large text with find-input cursor ownership, Enter/Shift+Enter find navigation from input/content with wrapping, native buttons, history priority, empty results and focus restoration, PDF, Markdown/HTML images, Mermaid, zoom, audio/video controls, preview keyboard ownership, and opener restoration |
| HEIC conversion | `heic.mjs` | Backend-confirmed opt-in settings, startup settings delivery, errors, optional real-file decoding, and live disabling |
| Built-in editor tabs and notes | `editor-tab.mjs` (focused with `FBRO_E2E_EDITOR_ONLY=1`) | Edit in Editor Tab from the context menu (also from the palette, and for an existing Scratch note, which closing never deletes) opens an editor tab after the origin with editor focus; autosave keeps CRLF; Shift+S and letters type instead of running panel commands; Escape returns to the origin with the cursor on the file and keeps the tab; undo survives a tab switch; Shift+J types, Ctrl+Tab leaves the editor for the next tab after saving, Ctrl+Shift+Tab returns with editor focus, and Ctrl+Shift+P opens the palette with Escape handing focus back to the editor; clean buffers reload external edits; unsaved text plus an external edit pauses autosave, and Ctrl+S → Reload resolves it with focus back in the editor while covered keys are ignored; Ctrl+F3 quick preview shows autosaved text with focus kept in the editor, refreshes in place on a one-letter change, and follows the cursor to the end and back to the top of a long note; Ctrl+Shift+M and the header button toggle full screen, and Escape restores it without leaving the tab; Ctrl+W saves and closes; the Scratch source-bar entry; Ctrl+Shift+F4 creates a note via `CreateNote`, never `TouchFile`; closing an untouched new note deletes it; Edit (F4) on a note in the notes folder opens an editor tab; Settings → General → Notes folder rejects a relative path inline, accepts an absolute folder, and New Note and the Scratch entry then use it. Editor options: Alt+W marks whitespace, Alt+Z and the header button flip wrap and line numbers through the global `editor*` settings (backend state and view agree, pressed state follows), and synthetic macOS Option+Z/N/W events with symbol `key` values (Ω/˜/∑) and physical `code` values toggle the same settings twice back to their original state; F1 and the header button open the editor sheet instead of the app sheet and Escape returns focus to the editor. Syntax highlighting: a `.rs` file colours keywords, strings and comments; a `.py` file's `# comment` is a comment, not a bold Markdown heading; an extension-less `#!/bin/sh` script is highlighted as Shell; Ctrl+Shift+[ / ] fold and unfold the block at the cursor, while Ctrl+Alt+[ (AltGr `[` on Windows) folds nothing; `(` auto-closes and Backspace removes the empty pair. Undo is sent as a synthetic Ctrl+Z because WebDriver maps letters through the host keyboard layout. Rust tests in `editor/tests.rs`, `notes/folder.rs`, `ws/intents/editor.rs`, `ws/intents/notes.rs`, `ws/commands.rs` and `ws/runtime.rs` cover refusals, atomic and in-place saves (permissions, hard links, symlinks), temp-file cleanup, same-size conflict detection, force/missing, conflict copies, encoding round-trips, origin resolution, empty-note discard rules, store independence of the note intents, and session persistence/restore. |
| Quick Edit | `quick-edit.mjs` | Explicit target wins over a different cursor file without modifying it; keyboard invocation sends the displayed directory/filename; edit/save, terminal closure, listing focus restoration, journal entries, and editing a newly created empty file |
| Embedded terminal toolbar | `terminal-toolbar.mjs` (also called by the full run; focused with `FBRO_E2E_TERMINAL_TOOLBAR_ONLY=1`) | Buttons revealed on open, then faded to `opacity: 0`, `visibility: hidden`, `pointer-events: none` after the idle window with the faded × not pointer-interactable; a real `pointerMove` into the corner region re-reveals them without moving focus out of the terminal (a `moveTo`/`click` would reject the faded target, so the reveal is an explicit W3C pointer action); moving inside the terminal but away from the corner fades them again; Ctrl+Shift+M maximizes from the focused terminal and re-reveals the faded toolbar in the window corner; Escape restores and keeps terminal focus; Ctrl+Shift+T promotes the same live `terminalSessionId` into its own tab, whose remount re-arms the reveal; the revealed × then closes that promoted tab and the files tab comes back |
| Global selections | `global-selection.mjs` | Creation, reload persistence, adding through menus and long right-clicks, keyboard selection, focus, and removing references without deleting files |
| Selection masks | `selection-mask.mjs` (also called by the local flow) | +/− dialogs in list/grid views and both themes, Shift/numpad symbols, prefill and overtyping, additive/subtractive file matching, unrelated directory selection, input history including covered-history ownership, single submit, Cancel/Escape, held keys, command-palette handoff, filter typing, font zoom, opener restoration, and full-list matching/prefill in Mode B |
| Git | `git-init.mjs`, `git.mjs` | Initialization, branch tooltip above the selected source bar view, branch creation/filtering/checkout, Local/Remote grouping, tracking checkout/reuse and conflicting-name entry, checkout rejection, validation and busy states, stage/unstage/rollback, jump to file (Ctrl+Down: cursor and listing focus; none for deleted files), changes/log navigation (J down, K up), active-log-row and inline-action Tab/Shift+Tab order without scrolling through inactive rows, expanded messages/files, history pagination with Space, the untracked-files summary above the limit (`FBRO_GIT_MAX_LISTED_UNTRACKED=50` in the e2e compose files), journal entries, modal guards, and focus |
| Fedup | `fedup.mjs` | Global-selection input, default ignores, case-insensitive includes, and custom excludes |
| Hashes | `hash-check.mjs`, `hash-generate.mjs` | Discovery, stale targets, options, matching/malformed sidecars, MD5/SHA extension detection (uppercase, BSD tags, wrong-length errors) with algorithm badges, the generation Algorithm radio group (default BLAKE3, single Tab stop, arrow keys, Enter launches, per-algorithm extensions checked back), skip/overwrite, reports/toasts, progress, background/reopen, cancellation, and preserving existing sidecars |
| Archives | `archive.mjs` | Enter a ZIP, check that Grid is disabled and the calculator sizes an archive folder, then copy a file out and verify its content |
| Search | `search.mjs` | Activity without hits, inspected counts, cancellation, duplicate-name hints and viewer paths, toolbar/shortcut Copy with cursor and selection targets, repeated-filename exclusion/suffixes via inline and bottom actions, background copies, per-dialog defaults, the ignore list (default skips, last list persisted, reset, toggle off, Tab order), both themes, Jump to location, Open With, duplicate cursor/selection preservation on reconnect, stale/deleted targets, modal keys, and date/size filters |
| Remote | `remote.mjs`, `remote-source-menu.mjs`, `job-files.mjs`, `remote-journal.mjs` | Folder suggestions and typed shares, validation/history, unsharing, pairing, read-only browsing, viewer full-image/partial-range outgoing job idle completion and resume while connected, job file keyboard expansion/navigation across pages, Tab/Shift+Tab through active-file Copy and Jump before adjacent jobs, copying real paths, revealing files and focus return in both schemes, copying, thumbnails, integrity, cancellation on both peers, a fresh transfer after cancellation, remote source label expansion and a disabled calculator, the remote source menu (right-click and `app.source_menu` opening, Escape focus return, Sharing settings…, Force reconnect, Disconnect; Remove source is unit-tested only), the Jobs dialog's Sources tab listing the mounted remote source as connected and its Peers tab showing the peer as connected, the unreachable-source panel state is covered by Rust unit tests only (no smoke case: it needs a peer that goes away), the Sharing tab's remove-after controls (30 s idle and 5 min while copying by default, long-copy warning on a short copying wait), incoming/outgoing connection and explicit disconnection notification history, and durable Journal VFS payloads on both peers: correlated pairing/connection/job lifecycles, pairing revocation on both peers, every viewer idle interval under a stable operation UUID, 28-file backend path snapshots, actual bytes, cancellation, Sync Bro and serving manifest outcomes, secret-field exclusion, and retained records after clearing notification history with OS delivery disabled |

Several UI flows check both `fbro-dark` and `daylight`. Modal tests sample common
focus and cancellation paths; they do not cover every operation/conflict state.
Tab dragging uses native WebDriver mouse actions. Its middle-click close check
dispatches `auxclick` directly because WebKitWebDriver on Wayland reports a
middle-button release as button 0 and leaves the middle button held.
Search viewer fixtures are isolated from files created by earlier flows.
Created-time search checks depend on filesystem birth-time support.
Hash progress/cancellation tests use sparse 8 GiB files, so their apparent size
does not require 8 GiB of allocated disk space.

## Focused Rust tests

Notification state projection and toast queue tests: `npm run test:notifications`
(Node.js 22.19 or newer). Backend service, channel routing, retention, intent
validation, and producer ownership: `cargo test --manifest-path src-tauri/Cargo.toml notifications`.

OS notification checks cover the 30-second boundary, execution rather than queue
time, cancellation/failure classification, aggregate hash mismatches, duplicate
lifecycle events, peer/session correlation (including reverse-direction connect
and disconnect while the opposite direction stays open), incoming pairing expiry,
native activity handoffs, and disabled or failed delivery. Fake native delivery keeps
these policy checks independent of an actual desktop notification server.
The frontend projection tests include `os` records without frontend native delivery
or toast/snapshot replay. The Rust settings test
`os_notifications_default_enabled_for_legacy_settings_and_preserve_opt_out`
covers legacy defaults, persistence round-trips, and incorrect JSON value types.

The Linux native adapter has an ignored fixture using a private session bus:

```bash
dbus-run-session -- env FBRO_NOTIFICATION_TEST_BUS=1 cargo test --manifest-path src-tauri/Cargo.toml --locked linux_notifications_private_bus_roundtrip_and_missing_service -- --ignored --nocapture
```

It checks app identity/icon, escaped peer/file text, normal urgency, default
expiry, absence of native actions, and unavailable-service errors. More than 128
notifications without native closure signals verify that bounded handle retention
continues accepting deliveries. This fixture does not contact the user's desktop
notification service. Fake worker tests exercise activity epochs and suppression
of pending deliveries. The worker queue and retained native handles are each
bounded at 128; native service calls have a three-second timeout.

The Linux system-appearance watcher has an ignored fixture with a fake XDG
desktop portal on a private session bus:

```bash
dbus-run-session -- env FBRO_APPEARANCE_TEST_BUS=1 cargo test --manifest-path src-tauri/Cargo.toml --locked linux_appearance_private_bus_reads_and_follows_setting_changed -- --ignored --nocapture
```

It checks the initial `ReadOne` value, a live `SettingChanged` update, that
unrelated keys are ignored, and that a missing portal reports the preference as
unavailable. It never contacts the user's real portal. Live switching on real
desktops (GNOME, KDE, COSMIC), macOS (Light/Dark/Auto), and Windows 10/11 app
mode is validated manually: the main window, an open viewer and diff window,
the terminal, Mermaid previews, and popovers must all switch, and unchecking
must restore the manual scheme.

### Native OS notification validation

Automated policy and Linux fixture tests do not verify real desktop presentation.
Before release, manually validate Linux on Wayland and X11 with a notification
daemon, including an installed package/AppImage identity and icon:

1. Background fbro and finish a copy/search/hash-check job that runs at least 30
   seconds. Confirm one native alert and its retained history entry. Repeat a
   short operation and confirm no native completion alert.
2. Focus the main window, a detached viewer, and a detached diff in turn. Finish
   eligible work in each case and verify no native alert or focus stealing.
   Switch between fbro windows while completion occurs; return from another
   application before a pending send and check it is suppressed.
3. Toggle **Show background OS notifications** using the keyboard. Confirm
   disabling leaves history and in-app feedback intact, survives restart, and
   does not replay old alerts when reenabled.
4. Check incoming pairing, both directions of peer connections, transfers,
   failures, and hash mismatches. Pairing alerts must omit the code and offer no
   approval button. Remote end wording must not imply receiver verification.
5. Exercise Do Not Disturb and an unavailable notification service. Operations
   and history must remain correct; failed native delivery must not recursively
   create another notification.

macOS adapter and policy coverage runs on a native macOS host with the same Rust
`notifications` filter. It verifies packaged identity requirements, plain-text
Unicode payloads, distinct immediate request IDs, informational content, actual
authorization status classification, owned native error conversion, foreground
and enabled permission preparation, and denial/error suppression. Worker tests
hold authorization IPC open while focus or the preference changes and verify
that only a subsequent fresh event reaches native submission.

Build the macOS application with `npm run tauri -- build --debug --bundles app`.
Use `src-tauri/target/debug/bundle/macos/fbro.app` for native acceptance; bare
`tauri dev` and cargo test binaries deliberately expose no native OS delivery
capability. They still expose the macOS notification settings link. In a bare
development run verify the Notifications section remains visible, the delivery
checkbox is disabled with a development-build explanation in the info tooltip, and Tab/Enter reaches
and activates the installed app's system settings button. The
`macos_notifications_development_keeps_settings_available_without_native_delivery`
unit test verifies this capability separation on the bare test executable.
`npm run test:notifications:macos` briefly launches that bundle with an isolated
configuration, verifies the real backend's native capability and disabled
preference, then closes its own process. Before launch it verifies the complete
bundle signature, signing identifier `dev.fbro.app`, and bound Info.plist. A
linker-only executable signature must fail this check. It leaves a temporary log and neither
requests permission nor sends alerts. `FBRO_APP_BINARY` may select another
packaged executable. This check needs a logged-in macOS desktop session.
Run `npm run test:notifications:macos -- --request-permission` to additionally
exercise real authorization with the test app foregrounded. This opt-in mode
waits up to two minutes for Allow/Deny, fails on a native API error, and records
the native completion. The test activates its exact PID through AppKit so an
existing fbro instance cannot leave the test window in the background and skip
the foreground permission hook. A native error accompanied by a saved denied
authorization state is an ordinary denial, not a service failure.
macOS remembers the answer for fbro; it will not prompt
again after a decision. The test never answers or resets system permission.
`npm run test:notifications:macos -- --open-settings` exercises the explicit
backend action and correlated reply, opening the system notification pane for
fbro. It does not change notification permission or the app's delivery preference.

In addition to steps 1–5 above, validate:

1. On first enabled foreground launch, macOS requests alert permission for
   **fbro**. Grant permission and check System Settings → Notifications → fbro.
   Verify bundle identifier `dev.fbro.app`, application name, and bundled icon.
2. Deny permission on a fresh authorization state. History and toast/log feedback
   continue, without native alerts, repeated prompts, or stale delivery after a
   later grant in System Settings. Restart and confirm denial is respected.
3. Start with the app preference disabled. No permission prompt should appear.
   Enable it by keyboard while foregrounded; a first-time authorization request
   should appear. Enabling from a background observer must defer the request
   until a native window gains focus.
   In General → Notifications, Tab to **About OS notifications** and verify the
   tooltip includes the macOS permission notice (and development limitation for
   a bare executable). Check hover and Enter/Space as well. Escape must dismiss
   only the tooltip and retain info-button focus; Tab dismisses it while moving
   to the next enabled control. The help must not occupy section space when closed.
   From the delivery checkbox press Tab to **Open notification settings**, then
   Enter or Space. System Settings should open Notifications → fbro without
   changing either permission or the fbro preference. Return to fbro and verify
   the settings modal and button focus are retained. Repeat in both color schemes;
   rapid activation must send one request, and launch failure must appear inline.
4. Turn macOS notifications off and on in System Settings while the app runs.
   Only newly eligible events deliver. Check banners/Notification Center and
   Focus/Do Not Disturb; no sound, badge, approval action, or foreground banner
   is requested. System settings may retain entries without displaying banners.

Real macOS permission UI and desktop presentation remain manual acceptance
checks; unit payloads and Linux fixtures do not verify them.

Windows adapter coverage runs on a native Windows host with
`cargo test --manifest-path src-tauri/Cargo.toml --locked windows_notifications`.
It verifies installed identity: a matching Start Menu target and `dev.fbro.app`
pass, while `target/debug`, `target/release`, a dependency test executable, a
different link target, a mismatched id, and the PowerShell AppUserModelID fail.
It also checks that `tauri.conf.json` `identifier` equals the adapter constant,
that payloads stay plain, silent, short, and actionless, that the authorization
predicate allows a missing value or `1`, denies an explicit `0`, and errors on
any other number, that the settings URI is exactly `ms-settings:notifications`,
and that shortcut candidates use Tauri's per-user and per-machine Start Menu
layouts (`fbro\fbro.lnk` and `fbro.lnk`). The development capability test
requires the test executable to stay inside Cargo's build tree:
`supports_os_notifications` is false and `supports_os_notification_settings`
stays true, so the test never initializes WinRT. None of these tests post a toast.

`tauri dev` and other build-tree binaries deliberately expose no native OS
delivery. They still expose the Windows notification settings link. In a
development run, verify that the Notifications section remains visible, the
delivery checkbox is disabled, and the info tooltip says the installed fbro
application is required. Tab reaches **Open notification settings**; Enter or
Space opens Settings → System → Notifications and does not change a Windows
toggle or the fbro preference.

Build and install an NSIS or MSI package (`npm run tauri -- build`) before
toast acceptance. The installer stamps `dev.fbro.app` on the Start Menu
shortcut; the adapter does not register one itself. In addition to steps 1–5
above, validate on Windows 10 and Windows 11:

1. Confirm the Start Menu shortcut (`fbro\fbro.lnk` or `fbro.lnk`, per-user or
   per-machine) has `System.AppUserModel.ID` `dev.fbro.app` and targets the
   installed executable. The toast name and icon come from that shortcut.
2. Background the installed app and finish an eligible job. Confirm one silent
   short toast and its retained history entry. A click may focus the app.
   There is no button, protocol argument, or extra action.
3. In General → Notifications, Tab to **About OS notifications** and verify
   the tooltip includes the Windows banner notice. For an unpackaged
   executable it also includes the installed-application limitation. Escape
   dismisses only the tooltip and keeps focus on the info button. Tab to
   **Open notification settings**, then Enter or Space. Windows Settings
   should open the Notifications page without changing a system toggle or the
   fbro preference. Repeat in both color schemes.
4. Turn fbro's banner off and on under Settings → System → Notifications →
   fbro, and turn the global toast toggle off and on, while the app runs.
   Only newly eligible events deliver. A missing per-app value allows
   delivery. An explicit disable discards that event and leaves history intact.
5. Check Focus assist. It may hide banners. fbro does not override it. If the
   toast shows a blank line under the title, record it: `notify-rust` 4.18
   emits an empty subtitle element, and switching the submission path is
   deferred until that is visible on an installed package.

Real Windows toast presentation, the shortcut icon, Focus assist, and installed
MSI/NSIS behavior remain manual acceptance checks. They have not been run for
this adapter. Unit tests do not post a toast.

On the development macOS host, packaged startup/signature and real saved-denial
handling have been verified. Info-tooltip focus opening and Escape dismissal
(retaining the Settings modal and info-button focus) were verified in both
themes. The native notification-settings notice, Tab/Enter
activation, actual Notifications → fbro destination, focus return to the button,
and Escape dismissal were verified in both fbro-dark and daylight using the
native accessibility helper and an isolated app configuration.
Grant/banner/Do Not Disturb acceptance remains
pending. The denial regression test verifies that `UNErrorDomain:1` with actual
denied status does not re-arm permission requests, while the same native error
with undetermined status remains diagnosable and retryable.

Append a filter to the Rust test command:

```bash
cargo test --manifest-path src-tauri/Cargo.toml --locked patch_tests
```

| Filter | Coverage |
| --- | --- |
| `patch_tests` | Delayed scan patches preserving newer cursor/selection/version, queued entries/completion/errors, and independent window updates |
| `live_listing_` | Live cursor/selection and scroll-anchor reconciliation, including exact duplicate search paths and removed results |
| `deletion_recovery` | Delayed deletion events from previous locations, recreated directories, recovery from a genuinely deleted current folder, and newer navigation winning before recovery mutates state |
| `ws::intents::panel::tests` | Cursor/range selection, Space folder selection and size reuse, running-size preservation, full-list size targets beyond render windows, supported drivers, and stale archive completion guards |
| `ws::intents::panel::tests::selection_masks*` | Whole-name wildcard alternatives, literal punctuation, Unicode/case/newlines, extensionless *.*, file and symlink eligibility, selection merge/subtraction, stale epochs, and matches beyond the render window |
| `remote::` | Share validation/persistence, SFTP root resolution, transfer isolation, cancellation, and late lifecycle events |
| `vfs::sftp::tests` | SFTP reads/cancellation and paired Ed25519 host-key pinning, including rejection of mismatched keys and certificates |
| `jobs::file_ops::tests` | File-operation and remote-transfer cleanup/cancellation |
| `jobs::search::tests` | Activity/counts, estimates, roots/depth, ignore list (not returned/traversed, roots exempt, case-insensitive globs), content search excluding directories, large directory backlogs, permission errors, FIFO avoidance, and cancellation |
| `search_navigation_tests` | Exact source/path resolution, result ordering, and missing results |
| `copy_duplicates`, `search_copy_duplicates`, `copy_duplicate_args_tests` | Repeated search filenames, exact source identity, exclusion/suffixes, collisions, folder passthrough, defaults, actual copy contents, and matching dry-run destinations |
| `git::` | Repository operations, target/driver validation, native-path mapping, and replies |
| `jobs::hash` | Known digest vectors for every algorithm, case-insensitive extension mapping without guessing, and BSD tag agreement |
| `jobs::check_hashes` | Parsing of bare/GNU/BSD records per algorithm, mixed-algorithm selections, wrong lengths, conflicting tags, filename mismatches, streaming, I/O errors, report collisions, symlinks, and cancellation at report commit |
| `jobs::generate_hashes` | Selection, filename handling, every algorithm's extension and checker round trip, ignoring existing checksum files, destination races, I/O failures, cleanup, and per-file commit cancellation |
| `terminal::tests` | Nonblocking resize/close, pending resize coalescing, and session registry release |
| `ws::intents::terminal::tests` | Explicit Quick Edit targets independent of cursor/selection/render window, required arguments, changed locations, regular-file restrictions, and spaces/Unicode in paths |
| `storage` | Device classification and prefetch eligibility |
| `viewer_prefetch` | Scheduling, cache limits, storage policy, and cancellation |
| `thumb_pool` | Deduplication, visibility priority, cooldown/wakeup, concurrency, stale epochs, and navigation cleanup |
| `managed_thumbnails_are_linux_only` | Managed-thumbnail capability on the compiled host platform |
| `heic_preview_is_opt_in` | Older settings defaulting to off and enabled-setting serialization |

## User guide screenshots

The guide's screenshots (`site/src/assets/screens/*.webp`) come from the real
app, using the smoke harness's Docker backend and `tauri-driver`. Each scene in
`tests/e2e/docs/scenes.mjs` stages one view on a demo fixture with fixed
timestamps (`tests/e2e/docs/fixture.mjs`) and captures it in the dark scheme.

```bash
npm --prefix site install        # provides sharp for the WebP conversion
npm run tauri -- build --no-bundle
GDK_BACKEND=wayland npm run docs:screens                   # every scene
GDK_BACKEND=wayland npm run docs:screens -- copy-dialog    # selected scenes
```

Regenerate the affected scenes after a visible UI change and review the images
before committing them. Pages show a scene with
`<Screenshot name="copy-dialog" alt="…" />`; the site build fails if the image
is missing. Captures are Linux-only, so key hints read F5, Ctrl+…. The runner
hides the container's bind mounts from the source bar, since a real machine
doesn't have them. The remote scenes (`pairing`, `sharing-settings`,
`remote-browse`, `sync-results`) also start the second instance and pair it with
the first. Whichever remote scene runs first pairs them; only `pairing`
captures that step, so list it first. A failed scene leaves
`artifacts/e2e/screenshots/docs-failure.png`.

## Failure diagnostics

A zero exit code means the smoke run passed. The runner does not produce JUnit
or HTML reports. By default, diagnostics are written under `artifacts/e2e`:

| Artifact | Contains |
| --- | --- |
| `final-tree.txt` | Final fixture filesystem trees for both instances |
| `fbro-a.log`, `fbro-b.log` | Container app stderr/stdout |
| `logs/tauri-driver-a.log`, `logs/tauri-driver-b.log` | Host driver/app logs |
| `transcripts/fbro-a.json`, `transcripts/fbro-b.json` | Backend WebSocket messages observed during the run |
| `screenshots/` | Failure captures and screenshots from individual cases |
| `viewer-timings.json` | Viewer timings and process-memory samples |

Viewer timings include WebDriver and forwarding-server overhead; use them to
investigate regressions rather than as standalone rendering benchmarks.
Backend log prefixes identify viewer navigation, HTTP reads/cache hits, prefetch,
and thumbnail work: `[viewer navigation]`, `[viewer http]`, `[viewer prefetch]`,
and `[thumbnail]`.

Useful overrides:

| Variable | Purpose |
| --- | --- |
| `FBRO_E2E_KEEP_DOCKER=1` | Keep backend containers after the run for inspection |
| `FBRO_E2E_ARTIFACTS` | Change the runner's diagnostic output directory |
| `FBRO_APP_BINARY` | Select the host app binary; the debug script sets it automatically |
| `FBRO_E2E_COMPOSE_FILES` | Select Compose files; separate multiple files with `:` on Linux |
| `FBRO_A_WEBDRIVER_PORT`, `FBRO_B_WEBDRIVER_PORT` | Change host tauri-driver ports (defaults: 4444, 4445) |
| `FBRO_A_NATIVE_WEBDRIVER_PORT`, `FBRO_B_NATIVE_WEBDRIVER_PORT` | Change WebKitWebDriver ports (defaults: 4446, 4447) |

The Compose files mount `artifacts/e2e` explicitly. If changing the artifact
location, adjust the Compose mounts and fixture roots as well. The runner's
configuration is in [config.mjs](tests/e2e/smoke/config.mjs).

The runner stops drivers after each run. It also removes the Compose services
unless `FBRO_E2E_KEEP_DOCKER=1` is set. After an interrupted debug run,
clean up retained containers with:

```bash
docker compose -f docker-compose.e2e.host.yml -f docker-compose.e2e.debug.yml down --remove-orphans
```

## Checks that need native hardware or another OS

The automated smoke environment exercises Linux. Linux fixtures, including
Windows storage-descriptor fixtures, do not validate native macOS or Windows
APIs. Check the affected platforms when changing these areas:

- **Remote discovery:** On macOS, enable remote access alongside Bonjour and
  confirm the local hostname does not acquire numeric suffixes. Verify LAN
  discovery and pairing with a Linux peer, including with VPN and Apple P2P
  interfaces present. Linux backend tests do not verify this native interaction
  or recovery from the reported network outage.
- **Keyboard, focus, and styling:** Cmd/Ctrl shortcuts, modal stacking, exact
  opener restoration, both themes, and WebView controls. The smoke harness checks
  viewer-launch intents but cannot verify the backend's separate native viewer
  window or its OS focus handoff.
- **macOS button-bar keys:** Manual only; Linux reports no
  `systemFunctionKeysStandard`, so smoke never reaches the offer. On a Mac with
  "Use F1, F2, etc. keys as standard function keys" on, the launch offer
  appears with focus on **Use function keys** and returns focus to the panel;
  accepting switches View/Copy/… to F3/F5 and the button bar labels; **Keep
  number keys** is not asked again, Escape asks on the next launch; Settings →
  Shortcuts → Button bar keys switches both ways. With the setting off, no
  offer appears. Rust tests cover the registry defaults and customized-binding
  precedence.
- **Media:** Native audio output and codec support; the MP3 smoke case mocks
  playback. Check HEIC/HEIF decoding in both F3 and embedded preview, including
  macOS native decoding and optional conversion on Linux/Windows.
- **Terminals:** Real editor resize and close on Linux/macOS and Windows ConPTY.
  Quick Edit smoke uses the fake-nano fixture.
- **Files and storage:** Native symlinks, path/ACL behavior, thumbnail providers,
  internal/external SSDs, card readers, network and multi-device volumes. Check
  `storageClass`/`prefetchEligible`, keep unknown devices ineligible, and confirm
  unplug/remount updates without reusing stale viewer cache entries.
- **Eject:** Real removable devices on Linux with UDisks2 and on macOS. Test
  single- and multi-volume drives, active file jobs, and externally busy devices.
  Volume-only unmount must preserve siblings; whole-drive eject must remove them
  and recover open tabs to Home. Docker covers only the picker and its empty state.

## Keeping this guide current

Update the coverage and focused-run tables when adding or changing test flows.
Keep dated run results, test counts, dependency advisories, and platform results
in the relevant PR or implementation plan. The
[dependency refresh record](spex/plans/2026-10-09-dependency-refresh.md) contains
that change's validation results and remaining audit warnings.

## Keyboard shortcut customization

Run the focused Linux native flow against a current Tauri build:

```bash
npm run tauri -- build --debug --no-bundle
FBRO_E2E_KEYBOARD_SHORTCUTS_ONLY=1 FBRO_APP_BINARY=src-tauri/target/debug/fbro FBRO_E2E_COMPOSE_FILES=docker-compose.e2e.host.yml:docker-compose.e2e.debug.yml GDK_BACKEND=wayland npm run e2e:smoke:local
```

The flow covers keyboard-only addition, alternate dispatch, Tab/Enter/Escape
capture, recording ownership and reserved zoom, duplicate rejection,
Override/Abort and partial List/Grid transfer, live toolbar labels, removal,
per-command and global resets, reload persistence, and nested focus restoration.
Recorder/review screenshots cover both themes with large text, including Record
again and control clipping checks. Conflict screenshots cover emphasized command
names, separate List/Grid badges, and restoration to the Save opener. The palette
check verifies the leading About logo, recognizable action icons, aligned titles,
and right-aligned customized shortcuts.
Rust tests cover binding validation, settings-file persistence, explicit
unassignment, conflicts, revision rejection, and storage failures. Frontend
tests cover capture, matching, formatting, view modes, and stale registry patches.
Native macOS/Windows checks are separate from this Linux flow.

For the local directory/file symlink and Back/Forward regression, run the same
current-build smoke command with `FBRO_E2E_SYMLINKS_ONLY=1`. This isolates
navigation through a directory link, nested Up, bracket-key history return,
file-link viewing, and broken-link feedback. A history timeout reports the
actual browser key/code/modifier event to identify layout-specific matching.
