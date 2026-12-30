# Shared toolbar implementation plan

**Goal** — Let people build one ordered row of shortcuts for both panels. Existing installations open with the toolbar hidden. Keep the classic button bar and the source bar controls independent.

**Architecture** — Rust owns one typed toolbar value in general settings. React renders the confirmed snapshot or patch and holds only unsaved editor fields. Use the existing command registry, Bro discovery and parameter dialog, bookmark navigation and modal focus stack. Use GTK on Linux and rfd on Windows and macOS through Tauri so the desktop can choose executables on Linux, Windows and macOS. The WebSocket protocol carries preferences only. Keep process creation local to the desktop.

**For agentic workers** — Use superpowers:executing-plans to work through the checklist. Follow AGENTS.md and wait for user validation before committing.

## 1. Persist the row
- [x] In src-tauri/src/state/settings.rs and state/toolbar.rs test migration from a file without toolbar settings, ordered round trips, invalid paths, unknown placement and immutable command titles.
- [x] Model hidden, top and bottom with command, bro, bookmark, program and separator entries. Seed disk space, geo grid, ZIP and unzip. Preserve visible text preferences when hiding the row.
- [x] Accept the validated object through SetGeneralOption in ws/intents/settings.rs. Include it in ws/protocol.rs, ws/runtime.rs, src/ws/types.ts and the initial store. Check invalid edits leave the previous row intact.

## 2. Configure buttons
- [x] Add Settings → Toolbar to SettingsModal.tsx. Preview placement, appearance and pin edits in one draft with Apply and Cancel. Add, edit, reorder and remove individual entries. Keep command titles tied to the registry and default them to icons. Allow custom labels and visibility for other actions.
- [x] Pick a bookmark from the saved list and copy its path. Keep the shortcut independent of subsequent bookmark edits. Support typing a program path or browsing to it. Verify cancel, long paths and keyboard navigation.

## 3. Invoke shortcuts
- [x] Mount SharedToolbar in App.tsx above the panels or between jobs and the classic button bar. Preserve listing focus on click. Use theme tokens and horizontal overflow.
- [x] Reuse executeCommand and current bindings. Open a bookmark in the active panel, with Shift targeting the opposite one. Show the full path on hover. Offer the custom actions in the command palette for keyboard users.
- [x] Resolve a pinned Bro against the current ListBros reply. Keep normal parameters and confirmation. An incompatible target cannot fall through to another processor.
- [x] In main.rs and platform implementations check that a program still matches the visible saved button. Start it without arguments or shell expansion and surface failures. Test stale and hidden entries.

## 4. Verify and document
- [x] Extend tests/e2e/smoke/cases and TESTING.md. Exercise both placements, hiding, settings persistence, activation, focus and independence from the classic buttons.
- [x] Update spex/settings.md, proto.md, keyboard.md, platform.md, bro.md and the user guide. Refresh any affected settings scenes from the desktop.
- [x] The four focused Rust tests and frontend build passed on Linux.
- [x] Built the guide and refreshed the Toolbar scene. Checked the real Linux desktop in temporary profiles with Apply and Cancel, the preview, keyboard navigation, a narrow editor, labels-only mode, folder pinning, tooltip, palette navigation and independent F-bar visibility. A test executable with spaces in its path received zero arguments.
- [ ] Verify the native Browse dialog and check macOS and Windows. The updated smoke case has not been rerun. The isolated Linux checks above verified folder navigation and visibility directly.

## Later
Replacing the classic bar, custom groups and preset arguments are outside this iteration.
