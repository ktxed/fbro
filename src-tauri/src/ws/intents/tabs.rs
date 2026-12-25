use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;

use crate::jobs::scan::run_scan;
use crate::state::{Panel, PanelSlot, PanelStatus, PanelViewMode, TabKind};
use crate::ws::protocol::{now, ServerMessage};
use crate::ws::runtime::IntentContext;

pub(crate) async fn handle(name: &str, _scope: &Value, args: &Value, ctx: &mut IntentContext<'_>) {
    match name {
        "panel.tab.new" => new_tab(args, ctx).await,
        "panel.tab.close" => close_tab(args, ctx).await,
        "ClosePanelTabs" => close_panel_tabs(args, ctx).await,
        "panel.tab.switch" => switch_tab(args, ctx).await,
        "ReorderPanelTab" => reorder_tab(args, ctx).await,
        "panel.terminal.promote" => promote_terminal(args, ctx).await,
        _ => {}
    }
    let state = ctx.state.lock().await;
    state
        .thumb_pool
        .set_visible(crate::state::collect_visible_thumb_paths(&state));
}

/// Move relative to a sibling rather than trusting a frontend index that may
/// have become stale after another client created or closed a tab.
fn apply_tab_reorder(slots: &mut HashMap<String, PanelSlot>, args: &Value) -> Option<PanelSlot> {
    let slot_id = super::arg_str(args, "slotId")?;
    let panel_id = super::arg_str(args, "panelId")?;
    let before_panel_id = match args.get("beforePanelId")? {
        Value::Null => None,
        Value::String(id) => Some(id.as_str()),
        _ => return None,
    };
    let slot = slots.get_mut(slot_id)?;
    let from = slot.tab_panel_ids.iter().position(|id| id == panel_id)?;
    let to = match before_panel_id {
        Some(id) if id == panel_id => return None,
        Some(id) => slot.tab_panel_ids.iter().position(|candidate| candidate == id)?,
        None => slot.tab_panel_ids.len(),
    };
    let to = if to > from { to - 1 } else { to };
    if from == to {
        return None;
    }
    let id = slot.tab_panel_ids.remove(from);
    slot.tab_panel_ids.insert(to, id);
    Some(slot.snapshot_for_patch())
}

async fn reorder_tab(args: &Value, ctx: &mut IntentContext<'_>) {
    let (slot, gui_senders) = {
        let mut state = ctx.state.lock().await;
        let Some(slot) = apply_tab_reorder(&mut state.slots, args) else {
            return;
        };
        (slot, state.gui_senders.clone())
    };
    let patch = ServerMessage::StatePatch {
        timestamp: now(),
        domain: "slots".into(),
        entity_id: Some(slot.slot_id),
        version: slot.version,
        patch: serde_json::json!({
            "tabPanelIds": slot.tab_panel_ids,
            "activePanelId": slot.active_panel_id,
        }),
    };
    let _ = ctx.tx.send(patch.clone()).await;
    for sender in &gui_senders {
        let _ = sender.send(patch.clone()).await;
    }
}

/// The `create` panel patch that lets the FE seed a new tab.
fn panel_create_payload(p: &Panel, supports_thumbs: bool) -> Value {
    serde_json::json!({
        "create": true,
        "slotId": p.slot_id,
        "tabKind": p.tab_kind.as_str(),
        "tabTitle": p.tab_title_override,
        "path": p.path,
        "sourceId": p.source_id,
        "status": p.status.as_str(),
        "sort": p.sort,
        "showHidden": p.show_hidden,
        "viewMode": p.view_mode.as_str(),
        "supportsThumbnails": supports_thumbs,
        "terminalSessionId": p.terminal_session,
        "editor": p.editor.as_ref().map(crate::editor::EditorTab::to_json),
    })
}

/// Allocate a new panel id for a slot. The implementation lives in `state` so
/// that session restore allocates the same way and neither path ever reissues a
/// closed tab's id; see [`crate::state::alloc_panel_id`].
pub(super) fn alloc_panel_id(slot_id: &str, existing: &HashSet<String>) -> String {
    crate::state::alloc_panel_id(slot_id, existing)
}

fn can_clone_active_tab(
    tab_kind: TabKind,
    source_kind: Option<&str>,
    source_mounted: bool,
    source_shadow: bool,
    has_shadow_context: bool,
    driver_is_local: bool,
) -> bool {
    tab_kind == TabKind::Listing
        && source_kind == Some("filesystem")
        && source_mounted
        && !source_shadow
        && !has_shadow_context
        && driver_is_local
}

/// Emit the targeted patches needed when a slot's membership (and possibly the
/// set of known panels) changes. Avoids re-serializing every panel's entries
/// like a full snapshot would.
pub(super) async fn broadcast_slot_change(
    ctx: &IntentContext<'_>,
    slot_id: &str,
    new_panel_id: Option<&str>,
    focus_to: Option<&str>,
) {
    let (panel_upsert, slot_patch, layout_patch, focus_patch, gui_senders) = {
        let mut state_guard = ctx.state.lock().await;
        let slot = state_guard.slots.get_mut(slot_id).map(|slot| slot.snapshot_for_patch());
        let gui = state_guard.gui_senders.clone();

        // If a brand-new panel was added, send a "create" upsert so the FE
        // builds its PanelState entry before slot/layout patches reference it.
        let panel_upsert = new_panel_id.and_then(|pid| {
            let p = state_guard.panels.get(pid)?;
            let supports_thumbs = state_guard
                .drivers
                .get(&p.source_id)
                .map(|d| d.supports_thumbnails())
                .unwrap_or(false);
            Some(ServerMessage::StatePatch {
                timestamp: now(),
                domain: "panels".to_string(),
                entity_id: Some(pid.to_string()),
                version: p.version,
                patch: panel_create_payload(p, supports_thumbs),
            })
        });

        let slot_patch = slot.map(|s| ServerMessage::StatePatch {
            timestamp: now(),
            domain: "slots".to_string(),
            entity_id: Some(s.slot_id.clone()),
            version: s.version,
            patch: serde_json::json!({
                "tabPanelIds": s.tab_panel_ids,
                "activePanelId": s.active_panel_id,
            }),
        });

        let active_per_slot: Vec<String> = state_guard
            .layout_slots
            .iter()
            .filter_map(|sid| {
                state_guard
                    .slots
                    .get(sid)
                    .map(|s| s.active_panel_id.clone())
            })
            .collect();
        let layout_patch = ServerMessage::StatePatch {
            timestamp: now(),
            domain: "layout".to_string(),
            entity_id: None,
            version: 0,
            patch: serde_json::json!({
                "panels": active_per_slot,
                "slots": state_guard.layout_slots,
            }),
        };

        let focus_patch = focus_to.map(|fid| ServerMessage::StatePatch {
            timestamp: now(),
            domain: "focus".to_string(),
            entity_id: None,
            version: 0,
            patch: serde_json::json!({ "focus": fid }),
        });

        (panel_upsert, slot_patch, layout_patch, focus_patch, gui)
    };

    // Send panel-upsert FIRST so slot/layout patches reference a known id.
    if let Some(p) = &panel_upsert {
        let _ = ctx.tx.send(p.clone()).await;
        for s in &gui_senders {
            let _ = s.send(p.clone()).await;
        }
    }
    if let Some(p) = &slot_patch {
        let _ = ctx.tx.send(p.clone()).await;
        for s in &gui_senders {
            let _ = s.send(p.clone()).await;
        }
    }
    let _ = ctx.tx.send(layout_patch.clone()).await;
    for s in &gui_senders {
        let _ = s.send(layout_patch.clone()).await;
    }
    if let Some(p) = &focus_patch {
        let _ = ctx.tx.send(p.clone()).await;
        for s in &gui_senders {
            let _ = s.send(p.clone()).await;
        }
    }
}

/// The tab a new tab is seeded from and inserted after.
#[derive(Debug, PartialEq)]
struct NewTabOrigin {
    panel_id: String,
    /// Set for an explicit `panelId`: the new tab must be a copy of it.
    duplicate: bool,
}

/// Resolve the origin tab of `panel.tab.new`: the requested `panelId` when it
/// belongs to the slot, the active tab when none is given. A stale or foreign
/// `panelId` resolves to nothing rather than quietly cloning another tab.
fn new_tab_origin(slot: &PanelSlot, args: &Value) -> Option<NewTabOrigin> {
    match args.get("panelId") {
        None | Some(Value::Null) => Some(NewTabOrigin {
            panel_id: slot.active_panel_id.clone(),
            duplicate: false,
        }),
        Some(Value::String(id)) if slot.tab_panel_ids.iter().any(|tab| tab == id) => {
            Some(NewTabOrigin { panel_id: id.clone(), duplicate: true })
        }
        Some(_) => None,
    }
}

// Both the menu probe and tab launch resolve a current backend entry, never a client path.
pub(super) fn geo_target(panel: &Panel, args: &Value) -> Option<String> {
    if panel.tab_kind != TabKind::Listing
        || panel.shadow_source.is_some()
        || args.get("panelEpoch")?.as_u64()? != panel.panel_epoch
    {
        return None;
    }
    let index = usize::try_from(args.get("index")?.as_u64()?).ok()?;
    let entry = panel.entries.get(index)?;
    let name = super::arg_str(args, "focusName")?;
    (entry.kind == "file" && entry.name == name).then(|| entry.name.clone())
}

async fn new_tab(args: &Value, ctx: &mut IntentContext<'_>) {
    let geo = args.get("source").and_then(Value::as_str) == Some("geo");
    let disk = args.get("source").and_then(Value::as_str) == Some("disk");
    let slot_id = match args.get("slotId").and_then(Value::as_str) {
        Some(s) => s.to_string(),
        None => return,
    };
    // Clone local filesystem listings. Virtual, remote, and terminal tabs do
    // not carry a safe filesystem context to duplicate, so they seed at Home.
    // An explicit `panelId` duplicates that tab instead of the active one and
    // never falls back to Home: a duplicate that is not a copy is a no-op.
    let (new_panel, driver, sort, filter, show_hidden, version, focus_name) = {
        let mut state_guard = ctx.state.lock().await;

        let Some(slot) = state_guard.slots.get(&slot_id).cloned() else {
            return;
        };
        let Some(origin) = new_tab_origin(&slot, args) else {
            return;
        };
        let Some(source) = state_guard.panels.get(&origin.panel_id).cloned() else {
            return;
        };

        let active_source = state_guard.sources.get(&source.source_id);
        let active_driver = state_guard.drivers.get(&source.source_id);
        let clone_active = can_clone_active_tab(
            source.tab_kind,
            active_source.map(|item| item.kind.as_str()),
            active_source.map(|item| item.mounted).unwrap_or(false),
            active_source.map(|item| item.shadow).unwrap_or(true),
            source.shadow_source.is_some(),
            active_driver.map(|item| item.is_local()).unwrap_or(false),
        );

        if (disk || geo || origin.duplicate) && !clone_active {
            return;
        }

        let focus_name = if geo && args.get("focusName").is_some() {
            let Some(name) = geo_target(&source, args) else { return };
            Some(name)
        } else {
            None
        };
        let mut source_paths = source.source_paths.clone();
        let (new_source_id, new_path, git) = if clone_active {
            (
                source.source_id.clone(),
                source.path.clone(),
                source.git.clone(),
            )
        } else {
            let home = state_guard.platform.home_dir();
            let Some(home_source_id) = state_guard.fallback_source_id_for_home() else {
                return;
            };
            source_paths.insert(home_source_id.clone(), home.clone());
            (home_source_id, home, None)
        };

        let Some(driver) = state_guard.drivers.get(&new_source_id).cloned() else {
            return;
        };

        let panel_ids: HashSet<String> = state_guard.panels.keys().cloned().collect();
        let new_panel_id = alloc_panel_id(&slot_id, &panel_ids);

        let new_panel = Panel {
            panel_id: new_panel_id.clone(),
            slot_id: slot_id.clone(),
            tab_kind: TabKind::Listing,
            tab_title_override: None,
            source_id: new_source_id,
            path: new_path,
            status: PanelStatus::Loading,
            sort: source.sort.clone(),
            filter: None,
            filter_mode_active: false,
            show_hidden: source.show_hidden,
            disk: Default::default(),
            geo: Default::default(),
            view_mode: source.view_mode,
            cursor: 0,
            selection: vec![],
            entries: vec![],
            version: 0,
            panel_epoch: 0,
            calculating_size: Default::default(),
            windowed: false,
            window_start: 0,
            window_count: 0,
            thumbnail_viewport: None,
            window_version: 0,
            source_paths,
            navigation_context: if clone_active {
                source.navigation_context.clone()
            } else {
                Default::default()
            },
            shadow_source: None,
            terminal_session: None,
            editor: None,
            git,
        };

        let supports_thumbs = driver.supports_thumbnails();

        // Adjust view if the cloned source doesn't support thumbnails.
        let mut new_panel = new_panel;
        if geo {
            new_panel.view_mode = PanelViewMode::Geo;
        } else if disk {
            new_panel.view_mode = PanelViewMode::Disk;
            new_panel.show_hidden = true;
            new_panel.sort.by = "size".into();
            new_panel.sort.order = "desc".into();
            if let Some(name) = crate::jobs::scan::disk_folder(&source.entries, &source.selection) {
                new_panel.path = format!("{}/{}", source.path.trim_end_matches('/'), name);
                new_panel.git = None;
            }
        } else if !supports_thumbs || matches!(source.view_mode, PanelViewMode::Disk | PanelViewMode::Geo) {
            new_panel.view_mode = PanelViewMode::List;
        }

        let sort = new_panel.sort.clone();
        let filter = new_panel.filter.clone();
        let show_hidden = new_panel.show_hidden;
        let version = new_panel.version;

        // Insert panel + update slot.
        state_guard
            .panels
            .insert(new_panel_id.clone(), new_panel.clone());
        if let Some(slot) = state_guard.slots.get_mut(&slot_id) {
            let origin_idx = slot
                .tab_panel_ids
                .iter()
                .position(|id| id == &origin.panel_id)
                .unwrap_or(slot.tab_panel_ids.len().saturating_sub(1));
            slot.tab_panel_ids
                .insert(origin_idx + 1, new_panel_id.clone());
            slot.active_panel_id = new_panel_id.clone();
        }
        // Move focus to the newly created tab.
        state_guard.focus = new_panel_id.clone();

        (new_panel, driver, sort, filter, show_hidden, version, focus_name)
    };

    broadcast_slot_change(
        ctx,
        &slot_id,
        Some(&new_panel.panel_id),
        Some(&new_panel.panel_id),
    )
    .await;

    // Kick off the scan for the new tab so its listing populates.
    let handle = tokio::spawn(run_scan(
        new_panel.panel_id.clone(),
        new_panel.source_id.clone(),
        new_panel.panel_epoch,
        new_panel.path.clone(),
        sort,
        filter,
        version,
        ctx.tx.clone(),
        driver,
        focus_name,
        None,
        None,
        Arc::clone(ctx.state),
        Arc::clone(ctx.dir_size_queue),
        false,
        show_hidden,
        ctx.watcher_cmd_tx.clone(),
        true,
    ));
    ctx.scan_handles.insert(
        new_panel.panel_id.clone(),
        crate::jobs::ScanHandle { handle },
    );
}

async fn close_tab(args: &Value, ctx: &mut IntentContext<'_>) {
    let Some(panel_id) = super::arg_str(args, "panelId") else {
        return;
    };
    close_tab_by_id(panel_id.to_string(), ctx).await;
}

/// The siblings of `panelId` that `ClosePanelTabs` closes, in strip order:
/// every other tab (`which: "others"`), or those on its `"left"` / `"right"`.
/// A tab outside the slot or an unknown `which` resolves to nothing.
fn tabs_to_close(slot: &PanelSlot, panel_id: &str, which: &str) -> Option<Vec<String>> {
    let index = slot.tab_panel_ids.iter().position(|id| id == panel_id)?;
    let ids = &slot.tab_panel_ids;
    let closing: Vec<String> = match which {
        "others" => ids.iter().filter(|id| *id != panel_id).cloned().collect(),
        "left" => ids[..index].to_vec(),
        "right" => ids[index + 1..].to_vec(),
        _ => return None,
    };
    Some(closing)
}

/// Close several tabs of one slot around the tab the menu was opened on. When
/// the shown tab is among them, that tab is shown first, so the panel lands on
/// the kept tab instead of walking through neighbours that are about to close.
async fn close_panel_tabs(args: &Value, ctx: &mut IntentContext<'_>) {
    let (Some(panel_id), Some(which)) = (super::arg_str(args, "panelId"), super::arg_str(args, "which")) else {
        return;
    };
    let (slot_id, closing, active_closes) = {
        let state = ctx.state.lock().await;
        let Some(slot_id) = state.panels.get(panel_id).map(|panel| panel.slot_id.clone()) else {
            return;
        };
        let Some(slot) = state.slots.get(&slot_id) else {
            return;
        };
        let Some(closing) = tabs_to_close(slot, panel_id, which) else {
            return;
        };
        let active_closes = closing.contains(&slot.active_panel_id);
        (slot_id, closing, active_closes)
    };
    if closing.is_empty() {
        return;
    }
    if active_closes {
        switch_tab(&serde_json::json!({ "slotId": slot_id, "panelId": panel_id }), ctx).await;
    }
    for id in closing {
        close_tab_by_id(id, ctx).await;
    }
}

async fn close_tab_by_id(panel_id: String, ctx: &mut IntentContext<'_>) {

    // An editor tab finishes any in-flight save before it goes away.
    let editor_lock = {
        let state_guard = ctx.state.lock().await;
        state_guard
            .panels
            .get(&panel_id)
            .and_then(|panel| panel.editor.as_ref())
            .map(|editor| Arc::clone(&editor.io_lock))
    };
    let _editor_guard = match &editor_lock {
        Some(lock) => Some(lock.lock().await),
        None => None,
    };

    // Resolve the slot and check the close is allowed: the slot's last tab is a
    // no-op, except for an editor tab, which converts to a listing instead.
    let (slot_id, terminal_session, closed_editor) = {
        let state_guard = ctx.state.lock().await;
        let Some(panel) = state_guard.panels.get(&panel_id) else {
            return;
        };
        let slot_id = panel.slot_id.clone();
        let Some(slot) = state_guard.slots.get(&slot_id) else {
            return;
        };
        if slot.tab_panel_ids.len() <= 1 {
            if panel.editor.is_some() {
                drop(state_guard);
                // The only tab: show the file's folder instead of closing.
                super::editor::convert_to_listing(ctx, &panel_id).await;
            }
            return; // last tab — no-op
        }
        if !slot.tab_panel_ids.iter().any(|id| id == &panel_id) {
            return;
        }
        (slot_id, panel.terminal_session, panel.editor.clone())
    };

    // If the tab has a PTY, kill it.
    if let Some(sid) = terminal_session {
        let pty_manager = ctx.state.lock().await.pty_manager.clone();
        pty_manager.close(sid);
    }

    // Cancel any in-flight scan for the closing tab.
    if let Some(handle) = ctx.scan_handles.remove(&panel_id) {
        handle.abort();
    }

    let (focus_followed, shown) = {
        let mut state_guard = ctx.state.lock().await;
        let prev_focus = state_guard.focus.clone();
        // Removal decides the shown tab: it only changes when the closed tab
        // was the shown one.
        let shown = state_guard
            .slots
            .get_mut(&slot_id)
            .and_then(|slot| slot.close_tab_and_reseat(&panel_id));
        state_guard.panels.remove(&panel_id);
        if prev_focus == panel_id {
            if let Some(shown) = &shown {
                state_guard.focus = shown.clone();
            }
            (true, shown)
        } else {
            (false, None)
        }
    };

    broadcast_slot_change(
        ctx,
        &slot_id,
        None,
        if focus_followed {
            shown.as_deref()
        } else {
            None
        },
    )
    .await;

    if let Some(editor) = closed_editor {
        super::editor::discard_if_untouched_note(ctx, &editor).await;
    }
}

async fn promote_terminal(args: &Value, ctx: &mut IntentContext<'_>) {
    let source_panel_id = match args.get("panelId").and_then(Value::as_str) {
        Some(s) => s.to_string(),
        None => return,
    };

    // Snapshot what we need from the source panel, decide on the new tab id,
    // and mutate the AppState atomically.
    let pty_rebind: Option<(u32, String)> = {
        let mut state_guard = ctx.state.lock().await;
        let Some(source) = state_guard.panels.get(&source_panel_id).cloned() else {
            eprintln!("[fbro] promote_terminal: source panel {source_panel_id} not found");
            return;
        };
        let Some(sid) = source.terminal_session else {
            eprintln!("[fbro] promote_terminal: source panel {source_panel_id} has no terminal session");
            return;
        };
        let slot_id = source.slot_id.clone();
        let Some(slot_snapshot) = state_guard.slots.get(&slot_id).cloned() else {
            eprintln!("[fbro] promote_terminal: slot {slot_id} not found");
            return;
        };

        let panel_ids: HashSet<String> = state_guard.panels.keys().cloned().collect();
        let new_panel_id = alloc_panel_id(&slot_id, &panel_ids);

        // Build a terminal-kind tab that carries the PTY session. Listing fields
        // stay empty — the FE doesn't render the listing for terminal tabs.
        let new_panel = Panel {
            panel_id: new_panel_id.clone(),
            slot_id: slot_id.clone(),
            tab_kind: TabKind::Terminal,
            tab_title_override: None,
            source_id: source.source_id.clone(),
            path: source.path.clone(),
            status: PanelStatus::Ready,
            sort: source.sort.clone(),
            filter: None,
            filter_mode_active: false,
            show_hidden: source.show_hidden,
            disk: Default::default(),
            geo: Default::default(),
            view_mode: PanelViewMode::List,
            cursor: 0,
            selection: vec![],
            entries: vec![],
            version: 0,
            panel_epoch: 0,
            calculating_size: Default::default(),
            windowed: false,
            window_start: 0,
            window_count: 0,
            thumbnail_viewport: None,
            window_version: 0,
            source_paths: source.source_paths.clone(),
            navigation_context: Default::default(),
            shadow_source: None,
            terminal_session: Some(sid),
            editor: None,
            git: source.git.clone(),
        };

        // Detach the PTY from the source panel.
        if let Some(src_mut) = state_guard.panels.get_mut(&source_panel_id) {
            src_mut.terminal_session = None;
            src_mut.version += 1;
        }

        // Insert the new terminal tab into the slot after the source tab.
        state_guard.panels.insert(new_panel_id.clone(), new_panel);
        if let Some(slot) = state_guard.slots.get_mut(&slot_id) {
            let idx = slot
                .tab_panel_ids
                .iter()
                .position(|id| id == &source_panel_id)
                .unwrap_or(slot_snapshot.tab_panel_ids.len().saturating_sub(1));
            slot.tab_panel_ids.insert(idx + 1, new_panel_id.clone());
            slot.active_panel_id = new_panel_id.clone();
        }
        state_guard.focus = new_panel_id.clone();

        eprintln!("[fbro] promote_terminal: promoted {source_panel_id} → {new_panel_id} with session {sid}");
        Some((sid, new_panel_id))
    };

    if let Some((sid, new_panel_id)) = &pty_rebind {
        let pty_manager = ctx.state.lock().await.pty_manager.clone();
        pty_manager.rebind_panel(*sid, new_panel_id.clone());
    }

    let Some((_, new_panel_id)) = pty_rebind else {
        return;
    };

    // Broadcast: source panel cleared + new panel created + slot updated. Send these patches
    // atomically to avoid frontend race conditions where both terminals briefly appear.
    let slot_id = {
        let state_guard = ctx.state.lock().await;
        state_guard
            .panels
            .get(&new_panel_id)
            .map(|p| p.slot_id.clone())
            .unwrap_or_default()
    };

    let (panel_upsert, src_patch, slot_patch, layout_patch, focus_patch, gui_senders) = {
        let mut state_guard = ctx.state.lock().await;
        let slot = state_guard.slots.get_mut(&slot_id).map(|slot| slot.snapshot_for_patch());
        let gui = state_guard.gui_senders.clone();

        // Source panel patch: clear terminal
        let src_version = state_guard
            .panels
            .get(&source_panel_id)
            .map(|p| p.version)
            .unwrap_or(0);
        let src_patch = ServerMessage::StatePatch {
            timestamp: now(),
            domain: "panels".to_string(),
            entity_id: Some(source_panel_id.clone()),
            version: src_version,
            patch: serde_json::json!({ "terminalSessionId": null }),
        };

        // New panel upsert
        let panel_upsert = state_guard.panels.get(&new_panel_id).map(|p| {
            let supports_thumbs = state_guard
                .drivers
                .get(&p.source_id)
                .map(|d| d.supports_thumbnails())
                .unwrap_or(false);
            ServerMessage::StatePatch {
                timestamp: now(),
                domain: "panels".to_string(),
                entity_id: Some(new_panel_id.clone()),
                version: p.version,
                patch: panel_create_payload(p, supports_thumbs),
            }
        });

        let slot_patch = slot.map(|s| ServerMessage::StatePatch {
            timestamp: now(),
            domain: "slots".to_string(),
            entity_id: Some(s.slot_id.clone()),
            version: s.version,
            patch: serde_json::json!({
                "tabPanelIds": s.tab_panel_ids,
                "activePanelId": s.active_panel_id,
            }),
        });

        let active_per_slot: Vec<String> = state_guard
            .layout_slots
            .iter()
            .filter_map(|sid| {
                state_guard
                    .slots
                    .get(sid)
                    .map(|s| s.active_panel_id.clone())
            })
            .collect();
        let layout_patch = ServerMessage::StatePatch {
            timestamp: now(),
            domain: "layout".to_string(),
            entity_id: None,
            version: 0,
            patch: serde_json::json!({
                "panels": active_per_slot,
                "slots": state_guard.layout_slots.clone(),
            }),
        };

        let focus_patch = ServerMessage::StatePatch {
            timestamp: now(),
            domain: "focus".to_string(),
            entity_id: None,
            version: 0,
            patch: serde_json::json!({ "focus": new_panel_id }),
        };

        (panel_upsert, src_patch, slot_patch, layout_patch, focus_patch, gui)
    };

    eprintln!("[fbro] promote_terminal: sending atomic patches for {source_panel_id} → {new_panel_id}");

    // Send in order: source cleared, new created, slot updated, layout updated, focus
    let _ = ctx.tx.send(src_patch.clone()).await;
    for s in &gui_senders {
        let _ = s.send(src_patch.clone()).await;
    }

    if let Some(p) = &panel_upsert {
        let _ = ctx.tx.send(p.clone()).await;
        for s in &gui_senders {
            let _ = s.send(p.clone()).await;
        }
    }

    if let Some(p) = &slot_patch {
        let _ = ctx.tx.send(p.clone()).await;
        for s in &gui_senders {
            let _ = s.send(p.clone()).await;
        }
    }

    let _ = ctx.tx.send(layout_patch.clone()).await;
    for s in &gui_senders {
        let _ = s.send(layout_patch.clone()).await;
    }

    let _ = ctx.tx.send(focus_patch.clone()).await;
    for s in &gui_senders {
        let _ = s.send(focus_patch.clone()).await;
    }
}

/// Start the listing scan for a freshly inserted panel (which also registers
/// its folder watcher).
pub(super) async fn spawn_panel_scan(ctx: &mut IntentContext<'_>, panel_id: &str, cursor_hint: Option<String>) {
    let (source_id, epoch, path, sort, filter, version, show_hidden, driver) = {
        let state = ctx.state.lock().await;
        let Some(panel) = state.panels.get(panel_id) else { return };
        let Some(driver) = state.drivers.get(&panel.source_id).cloned() else { return };
        (
            panel.source_id.clone(),
            panel.panel_epoch,
            panel.path.clone(),
            panel.sort.clone(),
            panel.filter.clone(),
            panel.version,
            panel.show_hidden,
            driver,
        )
    };
    // run_scan lists but does not watch; navigation registers watches itself.
    if driver.is_local() {
        let _ = ctx
            .watcher_cmd_tx
            .send(crate::watcher::WatcherCommand::Watch {
                panel_id: panel_id.to_string(),
                path: std::path::PathBuf::from(&path),
            })
            .await;
    }
    let handle = tokio::spawn(run_scan(
        panel_id.to_string(),
        source_id,
        epoch,
        path,
        sort,
        filter,
        version,
        ctx.tx.clone(),
        driver,
        cursor_hint,
        None,
        None,
        Arc::clone(ctx.state),
        Arc::clone(ctx.dir_size_queue),
        false,
        show_hidden,
        ctx.watcher_cmd_tx.clone(),
        true,
    ));
    ctx.scan_handles.insert(panel_id.to_string(), crate::jobs::ScanHandle { handle });
}

/// A blank panel record for a new tab in `slot_id`.
pub(super) fn blank_panel(
    panel_id: &str,
    slot_id: &str,
    tab_kind: TabKind,
    source_id: &str,
    path: &str,
    template: Option<&Panel>,
    show_hidden_default: bool,
) -> Panel {
    Panel {
        panel_id: panel_id.to_string(),
        slot_id: slot_id.to_string(),
        tab_kind,
        tab_title_override: None,
        source_id: source_id.to_string(),
        path: path.to_string(),
        status: PanelStatus::Loading,
        sort: template.map(|p| p.sort.clone()).unwrap_or(crate::ws::protocol::SortSpec {
            by: "name".into(),
            order: "asc".into(),
        }),
        filter: None,
        filter_mode_active: false,
        show_hidden: template.map(|p| p.show_hidden).unwrap_or(show_hidden_default),
        disk: Default::default(),
        geo: Default::default(),
        view_mode: PanelViewMode::List,
        cursor: 0,
        selection: vec![],
        entries: vec![],
        version: 0,
        panel_epoch: 0,
        calculating_size: Default::default(),
        windowed: false,
        window_start: 0,
        window_count: 0,
        thumbnail_viewport: None,
        window_version: 0,
        source_paths: HashMap::new(),
        navigation_context: Default::default(),
        shadow_source: None,
        terminal_session: None,
        editor: None,
        git: None,
    }
}

/// Insert `panel` right after `after_panel_id` in its slot, activate it, focus
/// it, and broadcast the change. Returns false when the slot is gone.
pub(super) async fn insert_tab_after(ctx: &mut IntentContext<'_>, panel: Panel, after_panel_id: &str) -> bool {
    let slot_id = panel.slot_id.clone();
    let panel_id = panel.panel_id.clone();
    {
        let mut state = ctx.state.lock().await;
        let Some(slot) = state.slots.get_mut(&slot_id) else { return false };
        let index = slot
            .tab_panel_ids
            .iter()
            .position(|id| id == after_panel_id)
            .map(|i| i + 1)
            .unwrap_or(slot.tab_panel_ids.len());
        slot.tab_panel_ids.insert(index, panel_id.clone());
        slot.active_panel_id = panel_id.clone();
        state.panels.insert(panel_id.clone(), panel);
        state.focus = panel_id.clone();
    }
    broadcast_slot_change(ctx, &slot_id, Some(&panel_id), Some(&panel_id)).await;
    true
}

/// Open a listing tab of `path` after `after_panel_id`, with the cursor on
/// `cursor_hint` when given.
pub(super) async fn open_listing_tab_after(
    ctx: &mut IntentContext<'_>,
    slot_id: &str,
    after_panel_id: &str,
    source_id: &str,
    path: &str,
    cursor_hint: Option<String>,
) -> Option<String> {
    let panel = {
        let state = ctx.state.lock().await;
        let ids: HashSet<String> = state.panels.keys().cloned().collect();
        let id = alloc_panel_id(slot_id, &ids);
        blank_panel(&id, slot_id, TabKind::Listing, source_id, path, None, state.settings.general.show_hidden_default)
    };
    let panel_id = panel.panel_id.clone();
    if !insert_tab_after(ctx, panel, after_panel_id).await {
        return None;
    }
    spawn_panel_scan(ctx, &panel_id, cursor_hint).await;
    Some(panel_id)
}

/// Activate `panel_id` in `slot_id` and move focus to it.
pub(super) async fn activate_tab(ctx: &mut IntentContext<'_>, slot_id: &str, panel_id: &str) {
    {
        let mut state = ctx.state.lock().await;
        let Some(slot) = state.slots.get_mut(slot_id) else { return };
        if !slot.tab_panel_ids.iter().any(|id| id == panel_id) {
            return;
        }
        slot.active_panel_id = panel_id.to_string();
        state.focus = panel_id.to_string();
    }
    broadcast_slot_change(ctx, slot_id, None, Some(panel_id)).await;
}

async fn switch_tab(args: &Value, ctx: &mut IntentContext<'_>) {
    let slot_id = match args.get("slotId").and_then(Value::as_str) {
        Some(s) => s.to_string(),
        None => return,
    };
    let panel_id = match args.get("panelId").and_then(Value::as_str) {
        Some(s) => s.to_string(),
        None => return,
    };

    // Mutate slot + focus, then emit small targeted patches. Avoid a full
    // snapshot — those re-serialize every panel's entries and stall when any
    // tab is sitting on a big directory.
    let (focus_follow, slot_snapshot, layout_panels, layout_slots, gui_senders) = {
        let mut state_guard = ctx.state.lock().await;
        let Some(slot) = state_guard.slots.get_mut(&slot_id) else {
            return;
        };
        if !slot.tab_panel_ids.contains(&panel_id) {
            return;
        }
        let prev_active = slot.active_panel_id.clone();
        slot.active_panel_id = panel_id.clone();
        let snapshot = slot.snapshot_for_patch();
        let focus_follow = state_guard.focus == prev_active;
        if focus_follow {
            state_guard.focus = panel_id.clone();
        }
        let panels_active: Vec<String> = state_guard
            .layout_slots
            .iter()
            .filter_map(|sid| {
                state_guard
                    .slots
                    .get(sid)
                    .map(|s| s.active_panel_id.clone())
            })
            .collect();
        (
            focus_follow,
            snapshot,
            panels_active,
            state_guard.layout_slots.clone(),
            state_guard.gui_senders.clone(),
        )
    };

    // slot.activate patch
    let slot_patch = ServerMessage::StatePatch {
        timestamp: now(),
        domain: "slots".to_string(),
        entity_id: Some(slot_snapshot.slot_id.clone()),
        version: slot_snapshot.version,
        patch: serde_json::json!({
            "tabPanelIds": slot_snapshot.tab_panel_ids,
            "activePanelId": slot_snapshot.active_panel_id,
        }),
    };
    let _ = ctx.tx.send(slot_patch.clone()).await;
    for sender in &gui_senders {
        let _ = sender.send(slot_patch.clone()).await;
    }

    // layout.panels patch — keeps Layout.tsx rendering the correct active tab.
    let layout_patch = ServerMessage::StatePatch {
        timestamp: now(),
        domain: "layout".to_string(),
        entity_id: None,
        version: 0,
        patch: serde_json::json!({
            "panels": layout_panels,
            "slots": layout_slots,
        }),
    };
    let _ = ctx.tx.send(layout_patch.clone()).await;
    for sender in &gui_senders {
        let _ = sender.send(layout_patch.clone()).await;
    }

    if focus_follow {
        let focus_patch = ServerMessage::StatePatch {
            timestamp: now(),
            domain: "focus".to_string(),
            entity_id: None,
            version: 0,
            patch: serde_json::json!({ "focus": panel_id }),
        };
        let _ = ctx.tx.send(focus_patch.clone()).await;
        for sender in &gui_senders {
            let _ = sender.send(focus_patch.clone()).await;
        }
    }

    crate::ws::intents::git::refresh_panel_git_status(&panel_id, ctx).await;
}

#[cfg(test)]
mod tests {
    use super::{blank_panel, can_clone_active_tab, geo_target};
    use crate::state::{PanelSlot, TabKind};
    use serde_json::json;
    use std::collections::HashMap;

    #[test]
    fn geo_menu_target_requires_the_same_file_and_epoch() {
        let mut panel = blank_panel("left", "left", TabKind::Listing, "local", "/", None, false);
        panel.entries.push(crate::ws::protocol::EntrySchema {
            kind: "file".into(),
            name: "photo.jpg".into(),
            ..Default::default()
        });
        let args = json!({"panelEpoch": 0, "index": 0, "focusName": "photo.jpg"});
        assert_eq!(geo_target(&panel, &args).as_deref(), Some("photo.jpg"));
        panel.panel_epoch += 1;
        assert!(geo_target(&panel, &args).is_none());
        panel.panel_epoch = 0;
        panel.entries[0].kind = "directory".into();
        assert!(geo_target(&panel, &args).is_none());
        panel.entries[0].kind = "file".into();
        panel.entries[0].name = "other.jpg".into();
        assert!(geo_target(&panel, &args).is_none());
    }

    fn slots() -> HashMap<String, PanelSlot> {
        [("left", vec!["a", "b", "c", "d"], "b"), ("right", vec!["other"], "other")]
            .into_iter()
            .map(|(id, tabs, active)| (id.into(), PanelSlot {
                slot_id: id.into(),
                tab_panel_ids: tabs.into_iter().map(str::to_string).collect(),
                active_panel_id: active.into(),
                version: 0,
            }))
            .collect()
    }

    #[test]
    fn tabs_to_close_resolves_siblings_by_side() {
        let slots = slots();
        let left = &slots["left"];
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(super::tabs_to_close(left, "b", "others"), Some(ids(&["a", "c", "d"])));
        assert_eq!(super::tabs_to_close(left, "b", "left"), Some(ids(&["a"])));
        assert_eq!(super::tabs_to_close(left, "b", "right"), Some(ids(&["c", "d"])));
        assert_eq!(super::tabs_to_close(left, "a", "left"), Some(vec![]));
        assert_eq!(super::tabs_to_close(left, "d", "right"), Some(vec![]));
        assert_eq!(super::tabs_to_close(&slots["right"], "other", "others"), Some(vec![]));
        assert_eq!(super::tabs_to_close(left, "other", "others"), None, "tab of another slot");
        assert_eq!(super::tabs_to_close(left, "b", "middle"), None, "unknown side");
    }

    #[test]
    fn tab_reorder_moves_relative_to_current_siblings_without_activating() {
        for (panel_id, before, expected) in [
            ("d", Some("a"), vec!["d", "a", "b", "c"]),
            ("a", Some("d"), vec!["b", "c", "a", "d"]),
            ("b", None, vec!["a", "c", "d", "b"]),
            ("c", Some("b"), vec!["a", "c", "b", "d"]),
        ] {
            let mut slots = slots();
            let patch = super::apply_tab_reorder(&mut slots, &json!({
                "slotId": "left", "panelId": panel_id, "beforePanelId": before,
            })).expect("order changes");
            assert_eq!(patch.tab_panel_ids, expected);
            assert_eq!(patch.version, 1);
            assert_eq!(slots["left"].tab_panel_ids, expected);
            assert_eq!(slots["left"].active_panel_id, "b");
            assert_eq!(slots["right"].tab_panel_ids, ["other"]);
            assert_eq!(slots["right"].version, 0);
            assert_eq!(slots["right"].active_panel_id, "other");
        }
    }

    #[test]
    fn tab_reorder_ignores_stale_cross_slot_malformed_and_unchanged_requests() {
        for args in [
            json!({"slotId":"missing", "panelId":"a", "beforePanelId":null}),
            json!({"slotId":"left", "panelId":"gone", "beforePanelId":null}),
            json!({"slotId":"left", "panelId":"other", "beforePanelId":"a"}),
            json!({"slotId":"left", "panelId":"a", "beforePanelId":"other"}),
            json!({"slotId":"left", "panelId":"a", "beforePanelId":"gone"}),
            json!({"slotId":"left", "panelId":"a", "beforePanelId":"a"}),
            json!({"slotId":"left", "panelId":"a", "beforePanelId":"b"}),
            json!({"slotId":"left", "panelId":"d", "beforePanelId":null}),
            json!({"slotId":"right", "panelId":"other", "beforePanelId":null}),
            json!({"slotId":"left", "panelId":"a"}),
            json!({"slotId":"left", "panelId":"a", "beforePanelId":1}),
            json!({"slotId":null, "panelId":"a", "beforePanelId":null}),
            json!({"slotId":"left", "panelId":null, "beforePanelId":null}),
        ] {
            let mut slots = slots();
            assert!(super::apply_tab_reorder(&mut slots, &args).is_none(), "{args}");
            assert_eq!(slots["left"].tab_panel_ids, ["a", "b", "c", "d"]);
            assert_eq!(slots["left"].active_panel_id, "b");
            assert_eq!(slots["right"].tab_panel_ids, ["other"]);
        }
    }

    #[test]
    fn new_tab_origin_defaults_to_active_and_honours_a_tab_of_the_slot() {
        let slots = slots();
        let left = &slots["left"];
        for args in [json!({"slotId":"left"}), json!({"slotId":"left", "panelId":null})] {
            assert_eq!(
                super::new_tab_origin(left, &args),
                Some(super::NewTabOrigin { panel_id: "b".into(), duplicate: false }),
            );
        }
        for id in ["a", "b", "d"] {
            assert_eq!(
                super::new_tab_origin(left, &json!({"slotId":"left", "panelId":id})),
                Some(super::NewTabOrigin { panel_id: id.into(), duplicate: true }),
            );
        }
    }

    #[test]
    fn new_tab_origin_rejects_stale_foreign_and_malformed_tabs() {
        let slots = slots();
        for args in [
            json!({"slotId":"left", "panelId":"gone"}),
            json!({"slotId":"left", "panelId":"other"}),
            json!({"slotId":"left", "panelId":1}),
        ] {
            assert_eq!(super::new_tab_origin(&slots["left"], &args), None, "{args}");
        }
    }

    #[test]
    fn local_filesystem_listing_is_cloneable() {
        assert!(can_clone_active_tab(
            TabKind::Listing,
            Some("filesystem"),
            true,
            false,
            false,
            true,
        ));
    }

    #[test]
    fn non_physical_tabs_fall_back_to_home() {
        for (tab_kind, source_kind, source_shadow, has_shadow_context, driver_is_local) in [
            (TabKind::Listing, Some("virtual"), true, true, false),
            (TabKind::Listing, Some("remote"), false, false, false),
            (TabKind::Terminal, Some("filesystem"), false, false, true),
            (TabKind::Listing, Some("filesystem"), false, true, true),
        ] {
            assert!(!can_clone_active_tab(
                tab_kind,
                source_kind,
                true,
                source_shadow,
                has_shadow_context,
                driver_is_local,
            ));
        }
    }

    #[test]
    fn unavailable_or_non_local_filesystem_falls_back_to_home() {
        assert!(!can_clone_active_tab(
            TabKind::Listing,
            Some("filesystem"),
            false,
            false,
            false,
            true,
        ));
        assert!(!can_clone_active_tab(
            TabKind::Listing,
            Some("filesystem"),
            true,
            false,
            false,
            false,
        ));
        assert!(!can_clone_active_tab(
            TabKind::Listing,
            None,
            true,
            false,
            false,
            true,
        ));
    }
}
