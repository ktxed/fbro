# Plan: context menu for remote fbro sources

Status: implemented, awaiting validation · 2026-12-06 · branch `development`

## Goal

Right-clicking (or opening via keyboard) a remote fbro source in the panel volume bar shows a
menu with:

1. **Remove source**: drop only this source from the session.
2. **Sharing settings…**: open Settings on the Sharing tab.
3. **Disconnect peer**: drop the peer connection and every source from the same peer.
4. **Force reconnect**: restart the connection for this source.

## Findings (what already exists)

- Transport is embedded `russh`/`russh-sftp`, one `SftpFsDriver` per source (`vfs/sftp.rs`),
  each with its own supervisor. There is no per-peer connection registry. Siblings are found by
  filtering `state.sources` on `peer_id == fingerprint`. The source id is `remote:<fp>:<remote_id>`.
- **Force reconnect**: intent `ReconnectRemoteSource {sourceId}` → `reconnect_source`
  (`ws/intents/remote.rs:39`) → `SftpFsDriver::force_reconnect()`. Already done.
- **Disconnect peer**: intent `DisconnectRemotePeer {sourceId}` → `disconnect`
  (`ws/intents/remote.rs:340`) removes all sources and drivers of that peer and emits notifications
  and a sources patch. Already done. `SettingsSharingTab.tsx` (~265-283) has the confirm-when-jobs-active flow to reuse.
- **Sharing settings**: `dispatch({ type: "OPEN_SETTINGS", tab: "sharing" })`. The reducer doesn't clear
  `pendingSourceMenu`, so the menu must close itself first.
- **Remove source**: missing. No intent removes one remote source, and `DisconnectRemotePeer` always sweeps the peer.
- **Menu UI**: `SourceContextMenu.tsx` only builds items from `source.eject`, and it auto-closes when
  `!source.mounted || !source.eject`. `Panel.tsx` (~484-526) remote branch has no `onContextMenu`.
  Store has `PendingSourceMenu`, `OPEN_SOURCE_MENU` and `CLOSE_SOURCE_MENU`.
- No keyboard path opens the source menu today (`app.eject_source` opens the eject dialog, not the menu).

## Decisions (proposed, to confirm)

| # | Decision |
|---|---|
| D1 | **Remove source** removes only that source and driver for the current session. It is not persisted. A later `ConnectRemotePeer`, `RetryLastPeer` or app restart re-adds it, because `connect_to_endpoint` registers everything the peer shares. Persistent hiding is out of scope. |
| D2 | Add a new intent `RemoveRemoteSource {sourceId}` rather than a `scope` flag on `DisconnectRemotePeer`. Naming follows the VerbNoun convention and the journal allowlist stays explicit. |
| D3 | Menu items are derived on the frontend from `source.kind === "remote"`. Eject items and remote items share one list builder, so the menu is generic. |
| D4 | Keyboard: a new registry command `app.source_menu` opens the menu for the active panel's current source, if that source has any menu items. Default binding is to be chosen (check for conflicts in `commands.rs`). The menu keeps its own arrow, Home/End, Enter and Escape handling. |
| D5 | Disconnect confirms when jobs touch that peer's sources, reusing the two-step confirm from the sharing tab. Remove source confirms the same way for that single source. |

## Implementation

### Backend

1. `ws/intents/remote.rs`: add `remove_source(sourceId)`:
   - validate the id is a `remote:` source with a driver;
   - remove it from `state.sources` and `state.drivers` (dropping the driver stops its supervisor);
   - clear its cached status;
   - call `notifications::remote::source_removed` and `push_sources_patch`;
   - leave the peer's other sources untouched.
   Reply with an error code (`REMOTE_SOURCE_NOT_FOUND`) on an unknown id.
2. `ws/intents/mod.rs`: add a dispatch arm and add `RemoveRemoteSource` to `should_record_command`
   (and its test). Check whether `DisconnectRemotePeer` and `ReconnectRemoteSource` are already in the list.
3. `ws/commands.rs`: register `app.source_menu` with a default binding (`mod_binding` for Cmd/Ctrl if needed).
   Regenerate the site snapshot:
   `FBRO_UPDATE_SITE_DATA=1 cargo test --manifest-path src-tauri/Cargo.toml site_command_data_is_current`.
4. Tests (`remote.rs` inline or sibling `tests.rs`):
   - removing one source leaves siblings and their drivers;
   - an unknown id errors;
   - the active-job guard.
   Use the existing fake-driver patterns.

### Frontend

5. `src/ws/types.ts`: add the `RemoveRemoteSource` intent type if intents are typed there.
6. `SourceContextMenu.tsx`:
   - build items per source: `eject` (existing); for remote sources: Force reconnect, Sharing settings…,
     Disconnect peer, Remove source (destructive items last, with a separator);
   - drop the auto-close condition's dependence on `eject`, and close only when the source is gone;
   - each item closes the menu first, then acts;
   - actions: `ReconnectRemoteSource`; `OPEN_SETTINGS` with tab `sharing`; `DisconnectRemotePeer` and
     `RemoveRemoteSource` through a confirm step when jobs are active;
   - give items `data-testid="source-<action>"`, icons from `@tabler/icons-react`, and
     `aria-keyshortcuts` where relevant.
7. `Panel.tsx`: add `onContextMenu` to the remote branch's `panel__volume-btn`, dispatching
   `OPEN_SOURCE_MENU` with the button's rect (same as the generic branch).
8. `src/commands/interactive.ts` and `commandIcons.ts`: wire `app.source_menu` to open the menu for the
   active source. Make the menu keyboard-reachable.
9. Focus (AGENTS.md rules): capture the opener, return focus to the volume button or active listing on every
   close path (action completes, Escape, backend rejection). Reuse `useFocusReturn`. An opened Settings modal
   takes focus normally.
10. Selecting "Sharing settings…" optionally preselects the peer. Out of scope, since `pendingSettings` has no peer field. Note it as a follow-up.

### Specs and docs

11. Update `spex/proto.md` (new intent), `spex/sources.md` (remove semantics, menu), `spex/remote-fbro.md`
    (menu actions, how they relate to `RevokePairing`), `spex/keyboard.md` (new command and menu ownership).
12. Update the user guide page that covers remote fbro (if one exists) and regenerate any affected screenshot scene.
    Use `<Shortcut id="app.source_menu" />`.
13. `TESTING.md` coverage list: add the new smoke case.

## Verification

- `cargo test --manifest-path src-tauri/Cargo.toml remote` and the site-data test above.
- `npm run build` (tsc).
- New smoke case `tests/e2e/smoke/cases/remote-source-menu.mjs`, or an extension of `remote.mjs` (two instances A and B).
  Open the menu by right-click and by `app.source_menu`, then:
  - force reconnect: status flaps and recovers;
  - remove source: only that source disappears, siblings remain, and focus returns to the panel;
  - disconnect: all peer sources disappear and a "Remote fbro disconnected:" notification is recorded;
  - sharing settings: the Settings modal opens on the Sharing tab;
  - Escape closes the menu and restores focus.
  Per project memory, I won't run smoke tests myself. I'll hand over the command.
- Platforms: Linux only can be checked here. macOS (Cmd binding, WKWebView confirm behaviour) and Windows (WebView2 menu styling) are not verified.

## Risks and open points

- If D1's session-only remove surprises users (the source returns after reconnect), the alternative is to persist a
  per-peer hidden-source list in `peers.json`. This needs a design pass.
- The icon and label for "Disconnect peer" should state that it removes all of the peer's sources, for example
  "Disconnect <peer name> (N sources)".
- Do not commit until the user validates (AGENTS.md workflow).
