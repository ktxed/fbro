use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::mpsc;

use crate::jobs::dirsize::{DirSizeQueue, DirSizeTaskSnapshot};
use crate::jobs::scan::{recover_panel_to_home, run_scan};
use crate::jobs::viewer_prefetch::ViewerPrefetchQueue;
use crate::jobs::{DecisionResponse, JobState, ScanHandle};
use crate::persistence::{PanelSession, SessionState, SlotSession, TabSession};
use crate::state::{AppState, Panel, PanelStatus, SharedState};
use crate::vfs::VfsDriver;
use crate::watcher::WatcherCommand;

use crate::ws::protocol::{
    now, DirSizeQueueSnapshot, DirSizeTaskSchema, FileOpFileSchema, GeneralSettingsSchema,
    JobQueueSchema, LayoutDomain, ModalSizePreferenceSchema, PanelSlotSchema, PanelSnapshot,
    ServerMessage, SettingsSnapshot, ShadowSourceSchema, SourceCapabilities, SourcePeerSchema,
    SourceEjectSchema, SourceSchema, StateDomains,
};

pub(crate) struct IntentContext<'a> {
    pub state: &'a SharedState,
    pub tx: &'a mpsc::Sender<ServerMessage>,
    pub scan_handles: &'a mut HashMap<String, ScanHandle>,
    pub decision_senders: &'a mut HashMap<String, mpsc::Sender<DecisionResponse>>,
    pub app_handle: &'a tauri::AppHandle,
    pub dir_size_queue: &'a Arc<DirSizeQueue>,
    pub viewer_prefetch: &'a Arc<ViewerPrefetchQueue>,
    pub watcher_cmd_tx: &'a mpsc::Sender<WatcherCommand>,
    pub volume_watcher: &'a Arc<dyn crate::platform::VolumeWatcher>,
}

impl IntentContext<'_> {
    /// Publish global feedback once where the semantic reply originates.
    pub async fn send_feedback(&self, message: ServerMessage) -> Result<(), mpsc::error::SendError<ServerMessage>> {
        crate::notifications::send_feedback(self.state, self.tx, message).await
    }
}

#[cfg(target_os = "linux")]
fn thumbnail_cache_dir_string() -> String {
    crate::platform::linux::thumbnail::cache_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

#[cfg(not(target_os = "linux"))]
fn thumbnail_cache_dir_string() -> String {
    String::new()
}

#[cfg(target_os = "linux")]
fn thumbnail_cache_stats() -> (u64, u64) {
    let (count, bytes) = crate::platform::linux::thumbnail::cache_stats();
    (count as u64, bytes)
}

#[cfg(not(target_os = "linux"))]
fn thumbnail_cache_stats() -> (u64, u64) {
    (0, 0)
}

pub(crate) fn build_state_snapshot(
    state: &AppState,
    dir_size_tasks: Vec<DirSizeTaskSnapshot>,
) -> ServerMessage {
    let panels = state
        .panels
        .iter()
        .map(|(id, panel)| {
            let supports_thumbs = state
                .drivers
                .get(&panel.source_id)
                .map(|d| d.supports_thumbnails())
                .unwrap_or(false);
            (id.clone(), build_panel_snapshot(panel, supports_thumbs))
        })
        .collect();

    // Layout.panels = active-tab panel id per slot, in slot order
    // (back-compat shape until FE reads slots directly).
    let active_panel_ids: Vec<String> = state
        .layout_slots
        .iter()
        .filter_map(|sid| state.slots.get(sid).map(|s| s.active_panel_id.clone()))
        .collect();

    let slots: HashMap<String, PanelSlotSchema> = state
        .slots
        .iter()
        .map(|(id, slot)| {
            (
                id.clone(),
                PanelSlotSchema {
                    slot_id: slot.slot_id.clone(),
                    tab_panel_ids: slot.tab_panel_ids.clone(),
                    active_panel_id: slot.active_panel_id.clone(),
                    version: slot.version,
                },
            )
        })
        .collect();

    ServerMessage::StateSnapshot {
        timestamp: now(),
        domains: StateDomains {
            notifications: state.notifications.snapshot(),
            layout: LayoutDomain {
                panels: active_panel_ids,
                slots: state.layout_slots.clone(),
                split_percent: state.panel_split_percent,
            },
            panels,
            slots,
            sources: build_sources(state),
            focus: state.focus.clone(),
            jobs: vec![],
            job_queue: build_job_queue(state),
            dir_size_queue: DirSizeQueueSnapshot {
                tasks: dir_size_tasks
                    .into_iter()
                    .map(|task| DirSizeTaskSchema {
                        task_id: task.task_id,
                        panel_id: task.panel_id,
                        entry_name: task.entry_name,
                        full_path: task.full_path,
                        enqueued_at: task.enqueued_at,
                        started_at: task.started_at,
                        last_progress_at: task.last_progress_at,
                        status: task.status,
                        dirs_scanned: task.dirs_scanned,
                        files_scanned: task.files_scanned,
                        bytes_scanned: task.bytes_scanned,
                        errors: task.errors,
                        current_path: task.current_path,
                        current_action: task.current_action,
                    })
                    .collect(),
            },
            commands: crate::ws::command_bindings::effective_commands(&state.settings),
            command_revision: state.command_revision,
            bookmarks: state.bookmarks.clone(),
            font_size: state.font_size,
            settings: SettingsSnapshot {
                general: GeneralSettingsSchema {
                    show_hidden_default: state.settings.general.show_hidden_default,
                    show_button_bar: state.settings.general.show_button_bar,
                    toolbar: state.settings.general.toolbar.clone(),
                    toolbar_defaults: Default::default(),
                    panel_min_width_percent: state.settings.general.panel_min_width_percent,
                    panel_size_cache_seconds: state.settings.general.panel_size_cache_seconds,
                    geo_map_style: state.settings.general.geo_map_style.clone(),
                    disk_explorer_cache_minutes: state.settings.general.disk_explorer_cache_minutes,
                    os_notifications_enabled: state.settings.general.os_notifications_enabled,
                    remote_retire_idle_seconds: state.settings.general.remote_retire_idle_seconds,
                    remote_retire_busy_seconds: state.settings.general.remote_retire_busy_seconds,
                    editor_word_wrap: state.settings.general.editor_word_wrap,
                    editor_line_numbers: state.settings.general.editor_line_numbers,
                    editor_show_whitespace: state.settings.general.editor_show_whitespace,
                    supports_os_notifications: state.platform.supports_os_notifications(),
                    supports_os_notification_settings: state.platform.supports_os_notification_settings(),
                    os_notification_platform: state.platform.os_notification_platform().to_string(),
                    remember_window_state: state.settings.general.remember_window_state,
                    preserve_attributes: state.settings.general.preserve_attributes,
                    auto_resume_copies: state.settings.general.auto_resume_copies,
                    ludicrous_mode: state.settings.general.ludicrous_mode,
                    enable_heic2any: state.settings.general.enable_heic2any,
                    max_image_size_mb: state.settings.general.max_image_size_mb,
                    save_panel_view_mode: state.settings.general.save_panel_view_mode,
                    remember_sort_per_location: state
                        .settings
                        .general
                        .remember_sort_per_location,
                    location_settings_count: state.location_settings.len(),
                    icon_cache_dir: state.platform.icon_cache_dir().map(|path| path.to_string_lossy().into_owned()).unwrap_or_default(),
                    icon_cache_revision: state.platform.icon_cache_revision(),
                    supports_managed_thumbnails: state.platform.supports_managed_thumbnails(),
                    enable_video_thumbnails: state.settings.general.enable_video_thumbnails,
                    thumbnail_max_image_size_mb: state.settings.general.thumbnail_max_image_size_mb,
                    thumbnail_video_frame_skip: state.settings.general.thumbnail_video_frame_skip,
                    stream_thumbnails: state.settings.general.stream_thumbnails,
                    session_path: crate::persistence::session_path()
                        .to_string_lossy()
                        .to_string(),
                    bookmarks_path: crate::bookmarks::bookmarks_path()
                        .to_string_lossy()
                        .to_string(),
                    thumbnail_cache_dir: thumbnail_cache_dir_string(),
                    thumbnail_cache_item_count: thumbnail_cache_stats().0,
                    thumbnail_cache_size_bytes: thumbnail_cache_stats().1,
                    persist_panel_tabs: state.settings.general.persist_panel_tabs,
                    proc_tree_mode: state.settings.general.proc_tree_mode,
                    color_scheme: state.settings.general.color_scheme.clone(),
                    follow_system_color_scheme: state.settings.general.follow_system_color_scheme,
                    active_color_scheme: state.active_color_scheme(),
                    color_schemes: state
                        .color_schemes
                        .to_wire(&crate::themes::themes_dir()),
                    system_color_scheme: state
                        .system_color_scheme
                        .map(|scheme| scheme.as_str().to_string()),
                    sevenzip_extractor: state
                        .settings
                        .general
                        .sevenzip_extractor
                        .as_str()
                        .to_string(),
                    sevenzip_custom_path: state.settings.general.sevenzip_custom_path.clone(),
                    sevenzip_resolved_path: crate::jobs::extract_archive::resolve_sevenzip_binary(
                        state.settings.general.sevenzip_extractor,
                        &state.settings.general.sevenzip_custom_path,
                    )
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default(),
                    fedup_default_ignore_patterns: state
                        .settings
                        .general
                        .fedup_default_ignore_patterns
                        .clone(),
                    search_ignore_patterns: state.settings.general.search_ignore_patterns.clone(),
                    search_ignore_patterns_default:
                        crate::state::settings::default_search_ignore_patterns(),
                    compare_max_file_size_mb: state.settings.general.compare_max_file_size_mb,
                    compare_differ_mode: state
                        .settings
                        .general
                        .compare_differ_mode
                        .as_str()
                        .to_string(),
                    diff_view_mode: state.settings.general.diff_view_mode.as_str().to_string(),
                    compare_external_command: state
                        .settings
                        .general
                        .compare_external_command
                        .clone(),
                    quick_terminal_editor: state
                        .settings
                        .general
                        .quick_terminal_editor
                        .program()
                        .to_string(),
                    zsh_emacs_keymap: state.settings.general.zsh_emacs_keymap,
                    notes_folder: state.settings.general.notes_folder.clone(),
                    notes_folder_resolved: crate::vfs::local::normalize_path(
                        crate::notes::resolve_notes_folder(&state.settings.general.notes_folder),
                    ),
                    button_bar_keys: state.settings.general.button_bar_keys.as_str().to_string(),
                    function_keys_offer_answered: state.settings.general.function_keys_offer_answered,
                    system_function_keys_standard: state.platform.function_keys_standard(),
                },
                modal_sizes: state
                    .settings
                    .modal_sizes
                    .iter()
                    .map(|(id, size)| {
                        (
                            id.clone(),
                            ModalSizePreferenceSchema {
                                width: size.width,
                                height: size.height,
                            },
                        )
                    })
                    .collect(),
            },
            discovered_peers: build_discovered_peers(state),
            share_config: build_share_config(state),
            global_selections: build_global_selection_summaries(state),
            pinned_locations: vec![crate::ws::protocol::PinnedLocationSchema {
                id: state.note_store.id().to_string(),
                name: state.note_store.display_name().to_string(),
                icon_name: "notes".to_string(),
                action: "OpenNotes".to_string(),
                after_source_id: Some(crate::journal::SOURCE_ID.to_string()),
            }],
        },
    }
}

pub(crate) fn build_job_queue(state: &AppState) -> JobQueueSchema {
    JobQueueSchema {
        active_job_id: state.job_store.file_queue_running.clone(),
        job_ids: state.job_store.file_queue.iter().cloned().collect(),
        completed_count: state.job_store.file_queue_completed,
    }
}

fn build_discovered_peers(state: &AppState) -> Vec<crate::remote::discovery::DiscoveredPeerSchema> {
    let paired_fps: std::collections::HashSet<&str> = state
        .share_config
        .paired_peers
        .values()
        .map(|p| p.fingerprint.as_str())
        .collect();
    let mut out: Vec<crate::remote::discovery::DiscoveredPeerSchema> = state
        .discovered_peers
        .values()
        .map(|p| crate::remote::discovery::DiscoveredPeerSchema {
            id: p.id.clone(),
            name: p.name.clone(),
            host: p.host.clone(),
            port: p.port,
            os: p.os.clone(),
            pubkey_fp: p.pubkey_fp.clone(),
            paired: p
                .pubkey_fp
                .as_deref()
                .map(|fp| paired_fps.contains(fp))
                .unwrap_or(false),
            last_seen: p
                .last_seen
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

pub(crate) fn build_share_config_patch(state: &mut AppState) -> ServerMessage {
    state.share_config.version += 1;
    ServerMessage::StatePatch {
        timestamp: now(), domain: "shareConfig".into(), entity_id: None,
        version: state.share_config.version, patch: build_share_config(state),
    }
}

pub(crate) fn build_share_config(state: &AppState) -> serde_json::Value {
    let paired: Vec<serde_json::Value> = state
        .share_config
        .paired_peers
        .values()
        .map(|p| {
            serde_json::json!({
                "fingerprint": p.fingerprint,
                "name": p.name,
                "os": p.os,
                "pairedAt": p
                    .paired_at
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
                "lastSeen": p
                    .last_seen
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs()),
                "lastHost": p.last_host.clone(),
                "lastSftpPort": p.last_sftp_port,
                "lastPairPort": p.last_pair_port,
                "lastEndpointSeenAt": p
                    .last_endpoint_seen_at
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs()),
            })
        })
        .collect();
    let roots: Vec<serde_json::Value> = state
        .share_config
        .shared_roots
        .iter()
        .map(shared_root_json)
        .collect();
    let suggestions: Vec<serde_json::Value> = crate::state::share_suggestions(
        &state.sources,
        &state.bookmarks,
        &state.platform.home_dir(),
    )
    .iter()
    .map(shared_root_json)
    .collect();
    serde_json::json!({
        "enabled": state.share_config.enabled,
        "allowIpv6": state.share_config.allow_ipv6,
        "sharedSourceIds": state
            .share_config
            .shared_source_ids
            .iter()
            .collect::<Vec<_>>(),
        "sharedRoots": roots,
        "version": state.share_config.version,
        "shareSuggestions": suggestions,
        "pairedPeers": paired,
        "fingerprint": state.identity.as_ref().map(|i| i.fingerprint.clone()),
    })
}

fn shared_root_json(root: &crate::state::SharedRoot) -> serde_json::Value {
    serde_json::json!({
        "id": root.id,
        "name": root.name,
        "path": root.path,
        "sourceId": root.source_id,
        "origin": root.origin.as_str(),
        "iconName": root.icon_name,
    })
}

pub(crate) fn build_sources(state: &AppState) -> Vec<SourceSchema> {
    let mut sources: Vec<&crate::state::Source> = state.sources.values().collect();
    sources.sort_by(|a, b| {
        a.sort_priority
            .cmp(&b.sort_priority)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    sources
        .into_iter()
        .map(|src| {
            let space = if src.mounted && !src.shadow {
                state.platform.disk_space(&src.root_path)
            } else {
                None
            };
            let peer = src.peer_id.as_ref().and_then(|pid| {
                state
                    .share_config
                    .paired_peers
                    .get(pid)
                    .map(|p| SourcePeerSchema {
                        name: p.name.clone(),
                        fingerprint: p.fingerprint.clone(),
                        os: p.os.clone(),
                    })
            });
            let storage_class = crate::storage::registry()
                .source_class(&src.kind, src.mounted, &src.root_path);
            SourceSchema {
                id: src.id.clone(),
                name: src.name.clone(),
                kind: src.kind.clone(),
                supports: src.supports.clone(),
                capabilities: SourceCapabilities {
                    read_only: src.shadow || src.read_only,
                    supports_streaming: true,
                    supports_jobs: !src.shadow && !src.read_only,
                },
                root_path: src.root_path.clone(),
                mounted: src.mounted,
                eject: state.eject_info.get(&src.id).filter(|_| src.mounted).map(|info| SourceEjectSchema {
                    drive_name: info.drive_name.clone(),
                    mounted_volume_count: info.mounted_volume_count,
                    can_eject_drive: info.can_eject_drive,
                }),
                storage_class,
                prefetch_eligible: storage_class.eligible(),
                free_bytes: space.map(|(free, _)| free),
                total_bytes: space.map(|(_, total)| total),
                shadow: src.shadow,
                icon_name: src.icon_name.clone(),
                peer,
            }
        })
        .collect()
}

pub(crate) fn build_sources_json(state: &AppState) -> Vec<serde_json::Value> {
    build_sources(state)
        .into_iter()
        .map(|source| serde_json::to_value(source).unwrap_or(serde_json::Value::Null))
        .collect()
}

pub(crate) fn build_global_selection_summaries(
    state: &AppState,
) -> Vec<crate::vfs::global_selection::GlobalSelectionSummary> {
    state
        .global_selections
        .lock()
        .map(|store| store.summaries())
        .unwrap_or_default()
}

pub(crate) fn ensure_global_selection_source(state: &mut AppState) {
    let has_any = state
        .global_selections
        .lock()
        .map(|store| !store.is_empty())
        .unwrap_or(false);
    if !has_any {
        state
            .sources
            .remove(crate::vfs::global_selection::SOURCE_ID);
        return;
    }
    state
        .sources
        .entry(crate::vfs::global_selection::SOURCE_ID.to_string())
        .or_insert_with(|| crate::state::Source {
            id: crate::vfs::global_selection::SOURCE_ID.to_string(),
            name: "Selections".to_string(),
            kind: "virtual".to_string(),
            supports: vec![
                "ListEntries".to_string(),
                "OpenFolder".to_string(),
                crate::ws::intents::CAP_INTERNAL_NAV.to_string(),
                "DeleteSelection".to_string(),
                "Rename".to_string(),
            ],
            root_path: String::new(),
            mounted: true,
            device_path: None,
            shadow: false,
            icon_name: Some("list-check".to_string()),
            sort_priority: 1,
            read_only: false,
            peer_id: None,
        });
}

pub(crate) fn build_global_selection_patch(state: &AppState) -> ServerMessage {
    ServerMessage::StatePatch {
        timestamp: now(),
        domain: "globalSelections".to_string(),
        entity_id: None,
        version: 0,
        patch: serde_json::json!({
            "globalSelections": build_global_selection_summaries(state),
        }),
    }
}

pub(crate) fn selected_names_for(state_guard: &AppState, panel_id: &str) -> Option<Vec<String>> {
    state_guard.panels.get(panel_id).map(|panel| {
        panel
            .selection
            .iter()
            .filter_map(|&index| panel.entries.get(index).map(|entry| entry.name.clone()))
            .collect()
    })
}

pub(crate) fn selected_entries_for_panel(panel: &Panel) -> Vec<FileOpFileSchema> {
    panel
        .selection
        .iter()
        .filter_map(|&index| {
            panel.entries.get(index).map(|entry| FileOpFileSchema {
                name: entry.name.clone(),
                size: entry.size,
                kind: entry.kind.clone(),
                source_path: entry.source_path.clone(),
                dest_name: None,
                location: None,
            })
        })
        .collect()
}

pub(crate) async fn resolve_panel_id(scope: &serde_json::Value, state: &SharedState) -> String {
    if scope == "focused-panel" || scope.as_str() == Some("focused-panel") {
        state.lock().await.focus.clone()
    } else if let Some(id) = scope.as_str() {
        id.to_string()
    } else {
        state.lock().await.focus.clone()
    }
}

pub(crate) async fn navigate_to(
    panel_id: &str,
    new_path: &str,
    cursor_hint: Option<String>,
    cursor_index: Option<usize>,
    state: &SharedState,
    tx: &mpsc::Sender<ServerMessage>,
    scan_handles: &mut HashMap<String, ScanHandle>,
    dir_size_queue: &Arc<DirSizeQueue>,
    watcher_cmd_tx: &mpsc::Sender<WatcherCommand>,
) {
    navigate_to_if_current(
        panel_id,
        new_path,
        cursor_hint,
        cursor_index,
        state,
        tx,
        scan_handles,
        dir_size_queue,
        watcher_cmd_tx,
        None,
    )
    .await;
}

async fn navigate_to_if_current(
    panel_id: &str,
    new_path: &str,
    cursor_hint: Option<String>,
    cursor_index: Option<usize>,
    state: &SharedState,
    tx: &mpsc::Sender<ServerMessage>,
    scan_handles: &mut HashMap<String, ScanHandle>,
    dir_size_queue: &Arc<DirSizeQueue>,
    watcher_cmd_tx: &mpsc::Sender<WatcherCommand>,
    expected_location: Option<(&str, u64, &std::path::Path)>,
) {
    let (
        sort,
        filter,
        show_hidden,
        version,
        panel_epoch,
        driver,
        shadow_source_schema,
        source_id,
        supports_thumbs,
        view_mode,
    ) = {
        let mut state_guard = state.lock().await;
        // Recovery must validate and mutate atomically: another connection can
        // navigate while the filesystem check is running or this lock is queued.
        if let Some((source_id, epoch, path)) = expected_location {
            if !state_guard.panels.get(panel_id).is_some_and(|panel| {
                panel.source_id == source_id
                    && panel.panel_epoch == epoch
                    && std::path::Path::new(&panel.path) == path
            }) {
                return;
            }
        }
        if let Some(handle) = scan_handles.remove(panel_id) {
            handle.abort();
        }
        let (source_id, current_sort, filter, show_hidden, version, panel_epoch, shadow_schema) =
            if let Some(panel) = state_guard.panels.get_mut(panel_id) {
                let source_id = panel.source_id.clone();
                panel.navigation_context.navigate(
                    &source_id,
                    new_path,
                    panel.shadow_source.is_some(),
                );
                panel.path = new_path.to_string();
                panel.entries.clear();
                panel.cursor = 0;
                panel.selection.clear();
                panel.calculating_size.clear();
                panel.status = PanelStatus::Loading;
                panel.windowed = false;
                panel.window_start = 0;
                panel.window_count = 0;
                panel.filter = None;
                panel.filter_mode_active = false;
                panel.version += 1;
                panel.panel_epoch += 1;
                let shadow_schema = panel.shadow_source.as_ref().map(|ss| ShadowSourceSchema {
                    parent_source_id: ss.parent_source_id.clone(),
                    parent_path: ss.parent_path.clone(),
                    archive_path: ss.archive_path.clone(),
                    cursor_hint: ss.cursor_hint.clone(),
                });
                (
                    source_id,
                    panel.sort.clone(),
                    panel.filter.clone(),
                    panel.show_hidden,
                    panel.version,
                    panel.panel_epoch,
                    shadow_schema,
                )
            } else {
                return;
            };
        refresh_thumb_visibility(&state_guard);
        let Some(driver) = state_guard.drivers.get(&source_id).cloned() else {
            drop(state_guard);
            if let Some(handle) = recover_panel_to_home(
                panel_id,
                "The source driver disappeared before navigation.",
                tx,
                state,
                dir_size_queue,
                watcher_cmd_tx,
            )
            .await
            {
                scan_handles.insert(panel_id.to_string(), handle);
            }
            return;
        };
        let sort = state_guard
            .apply_location_settings(panel_id, driver.is_local())
            .unwrap_or(current_sort);
        let supports_thumbs = driver.supports_thumbnails();
        // Auto-fall-back: if grid is active but new source doesn't support
        // thumbnails, drop back to list mode.
        if let Some(panel) = state_guard.panels.get_mut(panel_id) {
            if (matches!(panel.view_mode, crate::state::PanelViewMode::Disk | crate::state::PanelViewMode::Geo) && !driver.is_local())
                || (panel.view_mode == crate::state::PanelViewMode::Grid && !supports_thumbs)
            {
                panel.view_mode = crate::state::PanelViewMode::List;
            }
        }
        let view_mode = state_guard
            .panels
            .get(panel_id)
            .map(|p| p.view_mode.as_str().to_string())
            .unwrap_or_else(|| "list".to_string());
        (
            sort,
            filter,
            show_hidden,
            version,
            panel_epoch,
            driver,
            shadow_schema,
            source_id,
            supports_thumbs,
            view_mode,
        )
    };

    let _ = tx
        .send(ServerMessage::StatePatch {
            timestamp: now(),
            domain: "panels".to_string(),
            entity_id: Some(panel_id.to_string()),
            version,
            patch: serde_json::json!({
                "path": new_path,
                "sourceId": source_id,
                "showHidden": show_hidden,
                "panelEpoch": panel_epoch,
                "entries": [],
                "cursor": 0,
                "selection": [],
                "selectedEntries": [],
                "status": "loading",
                "sort": { "by": sort.by, "order": sort.order },
                "filter": null,
                "filterModeActive": false,
                "totalCount": null,
                "totalSize": null,
                "windowStart": null,
                "shadowSource": shadow_source_schema,
                "supportsThumbnails": supports_thumbs,
                "viewMode": view_mode,
            }),
        })
        .await;

    // Only watch real local filesystem paths; virtual/archive drivers don't
    // have paths the OS watcher can monitor.
    if driver.is_local() {
        let _ = watcher_cmd_tx
            .send(WatcherCommand::Watch {
                panel_id: panel_id.to_string(),
                path: PathBuf::from(new_path),
            })
            .await;
    } else {
        // Entering a virtual/archive source — stop watching any previous real path.
        let _ = watcher_cmd_tx
            .send(WatcherCommand::Unwatch {
                panel_id: panel_id.to_string(),
            })
            .await;
    }

    let handle = spawn_scan(
        panel_id.to_string(),
        source_id,
        panel_epoch,
        new_path.to_string(),
        sort,
        filter,
        version,
        tx.clone(),
        driver,
        cursor_hint,
        cursor_index,
        None,
        Arc::clone(state),
        Arc::clone(dir_size_queue),
        show_hidden,
        watcher_cmd_tx.clone(),
        true,
    );
    scan_handles.insert(panel_id.to_string(), handle);
}

pub(crate) async fn rescan_panel(
    panel_id: &str,
    state: &SharedState,
    tx: &mpsc::Sender<ServerMessage>,
    scan_handles: &mut HashMap<String, ScanHandle>,
    cursor_hint: Option<String>,
    selection_names: Option<Vec<String>>,
    dir_size_queue: &Arc<DirSizeQueue>,
    watcher_cmd_tx: &mpsc::Sender<WatcherCommand>,
) {
    if let Some(handle) = scan_handles.remove(panel_id) {
        handle.abort();
    }

    let (
        path,
        sort,
        filter,
        filter_mode_active,
        show_hidden,
        version,
        panel_epoch,
        driver,
        source_id,
        shadow_source_schema,
        supports_thumbs,
        view_mode,
    ) = {
        let mut state_guard = state.lock().await;
        let (
            source_id,
            path,
            current_sort,
            filter,
            filter_mode_active,
            show_hidden,
            version,
            panel_epoch,
            shadow_schema,
        ) = if let Some(panel) = state_guard.panels.get_mut(panel_id) {
            let source_id = panel.source_id.clone();
            if panel.view_mode == crate::state::PanelViewMode::Disk && !panel.entries.is_empty() {
                panel.disk.refresh_cursor = Some(panel.cursor);
            }
            panel.entries.clear();
            panel.selection.clear();
            panel.status = PanelStatus::Loading;
            panel.windowed = false;
            panel.window_start = 0;
            panel.window_count = 0;
            panel.version += 1;
            // A rescan can be superseded while its streamed entry patches are
            // already queued for delivery (filter typing followed by Escape is
            // a common example). Versions alone cannot distinguish those
            // patches: the old scan's next batch can have the same version as
            // this reset. Give every replacement scan a fresh epoch so both
            // the backend and frontend reject all queued patches from the
            // superseded listing.
            panel.panel_epoch += 1;
            let shadow_schema = panel.shadow_source.as_ref().map(|ss| ShadowSourceSchema {
                parent_source_id: ss.parent_source_id.clone(),
                parent_path: ss.parent_path.clone(),
                archive_path: ss.archive_path.clone(),
                cursor_hint: ss.cursor_hint.clone(),
            });
            (
                source_id,
                panel.path.clone(),
                panel.sort.clone(),
                panel.filter.clone(),
                panel.filter_mode_active,
                panel.show_hidden,
                panel.version,
                panel.panel_epoch,
                shadow_schema,
            )
        } else {
            return;
        };
        let Some(driver) = state_guard.drivers.get(&source_id).cloned() else {
            drop(state_guard);
            if let Some(handle) = recover_panel_to_home(
                panel_id,
                "The source driver disappeared before refresh.",
                tx,
                state,
                dir_size_queue,
                watcher_cmd_tx,
            )
            .await
            {
                scan_handles.insert(panel_id.to_string(), handle);
            }
            return;
        };
        let sort = state_guard
            .apply_location_settings(panel_id, driver.is_local())
            .unwrap_or(current_sort);
        let supports_thumbs = driver.supports_thumbnails();
        if let Some(panel) = state_guard.panels.get_mut(panel_id) {
            if (matches!(panel.view_mode, crate::state::PanelViewMode::Disk | crate::state::PanelViewMode::Geo) && !driver.is_local())
                || (panel.view_mode == crate::state::PanelViewMode::Grid && !supports_thumbs)
            {
                panel.view_mode = crate::state::PanelViewMode::List;
            }
        }
        let view_mode = state_guard
            .panels
            .get(panel_id)
            .map(|p| p.view_mode.as_str().to_string())
            .unwrap_or_else(|| "list".to_string());
        (
            path,
            sort,
            filter,
            filter_mode_active,
            show_hidden,
            version,
            panel_epoch,
            driver,
            source_id,
            shadow_schema,
            supports_thumbs,
            view_mode,
        )
    };

    let _ = tx
        .send(ServerMessage::StatePatch {
            timestamp: now(),
            domain: "panels".to_string(),
            entity_id: Some(panel_id.to_string()),
            version,
            patch: serde_json::json!({
                "path": path,
                "sourceId": source_id,
                "panelEpoch": panel_epoch,
                "entries": [],
                "cursor": 0,
                "selection": [],
                "selectedEntries": [],
                "status": "loading",
                "sort": { "by": sort.by, "order": sort.order },
                "filter": filter,
                "filterModeActive": filter_mode_active,
                "showHidden": show_hidden,
                "totalCount": null,
                "windowStart": null,
                "shadowSource": shadow_source_schema,
                "supportsThumbnails": supports_thumbs,
                "viewMode": view_mode,
            }),
        })
        .await;

    if driver.is_local() {
        let _ = watcher_cmd_tx.send(WatcherCommand::Watch {
            panel_id: panel_id.to_string(),
            path: PathBuf::from(&path),
        }).await;
    }

    // Commit replacement rescans in one versioned patch. Streaming batches
    // can collide with an immediately following panel intent (notably
    // SetFilterMode(false) after Escape), causing the first 50-entry batch to
    // be rejected as an equal-version patch.
    let handle = spawn_scan_atomic(
        panel_id.to_string(),
        source_id,
        panel_epoch,
        path,
        sort,
        filter,
        version,
        tx.clone(),
        driver,
        cursor_hint,
        selection_names,
        Arc::clone(state),
        Arc::clone(dir_size_queue),
        show_hidden,
        watcher_cmd_tx.clone(),
    );
    scan_handles.insert(panel_id.to_string(), handle);
}

pub(crate) async fn quiet_rescan_panel(
    panel_id: &str,
    state: &SharedState,
    tx: &mpsc::Sender<ServerMessage>,
    scan_handles: &mut HashMap<String, ScanHandle>,
    selection_names: Option<Vec<String>>,
    dir_size_queue: &Arc<DirSizeQueue>,
    watcher_cmd_tx: &mpsc::Sender<WatcherCommand>,
) {
    {
        let state_guard = state.lock().await;
        if state_guard
            .panels
            .get(panel_id)
            .map(|panel| matches!(panel.status, PanelStatus::Loading))
            .unwrap_or(false)
        {
            eprintln!("[scan] quiet rescan skipped: panel={panel_id} already_loading");
            return;
        }
    }

    if let Some(handle) = scan_handles.remove(panel_id) {
        eprintln!("[scan] quiet rescan aborting active scan: panel={panel_id}");
        handle.abort();
    }

    let (source_id, panel_epoch, path, sort, filter, show_hidden, version, driver) = {
        let mut state_guard = state.lock().await;
        let (source_id, panel_epoch, path, current_sort, filter, show_hidden, version) =
            if let Some(panel) = state_guard.panels.get(panel_id) {
                (
                    panel.source_id.clone(),
                    panel.panel_epoch,
                    panel.path.clone(),
                    panel.sort.clone(),
                    panel.filter.clone(),
                    panel.show_hidden,
                    panel.version,
                )
            } else {
                return;
            };
        let Some(driver) = state_guard.drivers.get(&source_id).cloned() else {
            drop(state_guard);
            if let Some(handle) = recover_panel_to_home(
                panel_id,
                "The source driver disappeared before refresh.",
                tx,
                state,
                dir_size_queue,
                watcher_cmd_tx,
            )
            .await
            {
                scan_handles.insert(panel_id.to_string(), handle);
            }
            return;
        };
        let sort = state_guard
            .apply_location_settings(panel_id, driver.is_local())
            .unwrap_or(current_sort);
        (
            source_id,
            panel_epoch,
            path,
            sort,
            filter,
            show_hidden,
            version,
            driver,
        )
    };

    let cursor_hint = {
        let state_guard = state.lock().await;
        state_guard.panels.get(panel_id).and_then(|panel| {
            panel
                .entries
                .get(panel.cursor)
                .map(|entry| entry.name.clone())
        })
    };

    if driver.is_local() {
        let _ = watcher_cmd_tx.send(WatcherCommand::Watch {
            panel_id: panel_id.to_string(),
            path: PathBuf::from(&path),
        }).await;
    }

    let handle = spawn_scan_atomic(
        panel_id.to_string(),
        source_id,
        panel_epoch,
        path,
        sort,
        filter,
        version,
        tx.clone(),
        driver,
        cursor_hint,
        selection_names,
        Arc::clone(state),
        Arc::clone(dir_size_queue),
        show_hidden,
        watcher_cmd_tx.clone(),
    );
    scan_handles.insert(panel_id.to_string(), handle);
}

pub(crate) async fn navigate_up_safe(
    panel_id: &str,
    deleted_path: &std::path::Path,
    state: &SharedState,
    tx: &mpsc::Sender<ServerMessage>,
    scan_handles: &mut HashMap<String, ScanHandle>,
    watcher_cmd_tx: &mpsc::Sender<WatcherCommand>,
    dir_size_queue: &Arc<DirSizeQueue>,
) {
    let (source_id, panel_epoch, home) = {
        let state_guard = state.lock().await;
        let Some(panel) = state_guard.panels.get(panel_id) else {
            return;
        };
        // A debounced deletion may belong to the folder the panel just left.
        if std::path::Path::new(&panel.path) != deleted_path
            || !state_guard
                .drivers
                .get(&panel.source_id)
                .is_some_and(|driver| driver.is_local())
        {
            return;
        }
        (
            panel.source_id.clone(),
            panel.panel_epoch,
            state_guard.platform.home_dir(),
        )
    };

    let deleted_path = deleted_path.to_path_buf();
    let path_to_check = deleted_path.clone();
    let recovery = tokio::task::spawn_blocking(move || {
        // The same directory may have been recreated before delivery.
        if path_to_check.is_dir() {
            return None;
        }
        let mut target = path_to_check;
        loop {
            match target.parent() {
                Some(parent) if parent != target => {
                    if parent.is_dir() {
                        let dir_name = target
                            .file_name()
                            .and_then(|name| name.to_str())
                            .map(String::from);
                        return Some((parent.to_string_lossy().into_owned(), dir_name));
                    }
                    target = parent.to_path_buf();
                }
                _ => return Some((home, None)),
            }
        }
    })
    .await;
    let Ok(Some((target, cursor_hint))) = recovery else {
        return;
    };
    navigate_to_if_current(
        panel_id,
        &target,
        cursor_hint,
        None,
        state,
        tx,
        scan_handles,
        dir_size_queue,
        watcher_cmd_tx,
        Some((&source_id, panel_epoch, &deleted_path)),
    )
    .await;
}

pub(crate) async fn handle_volumes_changed(
    volumes: Vec<crate::platform::VolumeInfo>,
    state: &SharedState,
    tx: &mpsc::Sender<ServerMessage>,
    scan_handles: &mut HashMap<String, ScanHandle>,
    watcher_cmd_tx: &mpsc::Sender<WatcherCommand>,
    dir_size_queue: &Arc<DirSizeQueue>,
) {
    let (removed, sources_json, panels_to_migrate) = {
        let mut state_guard = state.lock().await;
        let removed = state_guard.rebuild_sources(volumes);

        let panels_to_migrate: Vec<String> = state_guard
            .panels
            .iter()
            .filter(|(_, panel)| {
                removed.contains(&panel.source_id)
                    || state_guard.sources.get(&panel.source_id).is_some_and(|source| !source.mounted && source.kind == "filesystem")
            })
            .map(|(panel_id, _)| panel_id.clone())
            .collect();

        let sources_json = build_sources_json(&state_guard);
        (removed, sources_json, panels_to_migrate)
    };

    let _ = tx
        .send(ServerMessage::StatePatch {
            timestamp: now(),
            domain: "sources".to_string(),
            entity_id: None,
            version: 0,
            patch: serde_json::json!({ "sources": sources_json }),
        })
        .await;

    for panel_id in panels_to_migrate {
        if let Some(handle) = recover_panel_to_home(
            panel_id.as_str(),
            "The previous source was removed.",
            tx,
            state,
            dir_size_queue,
            watcher_cmd_tx,
        )
        .await
        {
            scan_handles.insert(panel_id, handle);
        }
    }

    if !removed.is_empty() {
        eprintln!("[fbro] Volumes changed: removed {:?}", removed);
    }
}

pub(crate) async fn send_window(
    panel_id: &str,
    requested_start: usize,
    count: usize,
    state: &SharedState,
    tx: &mpsc::Sender<ServerMessage>,
) {
    let (window_entries, window_start, total, version, window_version, panel_epoch) = {
        let mut state_guard = state.lock().await;
        let result = {
            let panel = match state_guard.panels.get_mut(panel_id) {
                Some(panel) if panel.windowed => panel,
                _ => return,
            };
            let total = panel.entries.len();
            let start = requested_start.min(total.saturating_sub(1));
            let end = (start + count).min(total);
            let entries: Vec<&crate::ws::protocol::EntrySchema> =
                panel.entries[start..end].iter().collect();
            let window_entries = serde_json::json!(entries);
            panel.window_start = start;
            panel.window_count = end - start;
            // window_version is independent from `version` so a fast scroll
            // cannot be dropped by the FE structural-version guard.
            panel.window_version += 1;
            (
                window_entries,
                start,
                total,
                panel.version,
                panel.window_version,
                panel.panel_epoch,
            )
        };
        // Window slice changed → refresh thumb-pool visibility while still
        // holding the lock.
        refresh_thumb_visibility(&state_guard);
        result
    };

    let _ = tx
        .send(ServerMessage::StatePatch {
            timestamp: now(),
            domain: "panels".to_string(),
            entity_id: Some(panel_id.to_string()),
            version,
            patch: serde_json::json!({
                "totalCount": total,
                "panelEpoch": panel_epoch,
                "windowStart": window_start,
                "windowEntries": window_entries,
                "windowVersion": window_version,
            }),
        })
        .await;
}

fn session_for_slot(
    slot: &crate::state::PanelSlot,
    panels: &HashMap<String, Panel>,
    persist_tabs: bool,
) -> Option<SlotSession> {
    let ids: Vec<&String> = if persist_tabs {
        slot.tab_panel_ids.iter().collect()
    } else {
        vec![&slot.active_panel_id]
    };
    // Build the kept (listing-only) tab list and remember each kept
    // tab's original panel id so we can find the saved active index
    // after terminal tabs are dropped.
    let mut tabs: Vec<TabSession> = Vec::with_capacity(ids.len());
    let mut kept_ids: Vec<&String> = Vec::with_capacity(ids.len());
    for pid in &ids {
        let Some(panel) = panels.get(*pid) else {
            continue;
        };
        // Terminal tabs are intentionally dropped — the PTY can't
        // survive a process restart and the user shouldn't see
        // resurrected stand-ins for it.
        if panel.tab_kind == crate::state::TabKind::Terminal {
            continue;
        }
        tabs.push(match panel.editor.as_ref() {
            Some(editor) => TabSession::Editor {
                source_id: Some(panel.source_id.clone()),
                path: editor.file_path.clone(),
                origin_index: None, // filled in below, once all kept ids are known
                note_store_id: editor.created_note.as_ref().map(|note| note.store_id.clone()),
                note_id: editor.created_note.as_ref().map(|note| note.note_id.clone()),
            },
            None => TabSession::Listing {
                source_id: Some(panel.source_id.clone()),
                path: panel.path.clone(),
            },
        });
        kept_ids.push(*pid);
    }
    if tabs.is_empty() {
        return None;
    }
    for (tab, pid) in tabs.iter_mut().zip(&kept_ids) {
        if let TabSession::Editor { origin_index, .. } = tab {
            let origin = panels
                .get(*pid)
                .and_then(|panel| panel.editor.as_ref())
                .and_then(|editor| editor.origin_panel_id.as_ref());
            *origin_index = origin.and_then(|origin| kept_ids.iter().position(|id| *id == origin));
        }
    }
    // Map the live active panel id onto an index in the kept list.
    // If the active tab was a terminal (and thus dropped), fall back
    // to the nearest surviving sibling.
    let active_index = kept_ids
        .iter()
        .position(|id| *id == &slot.active_panel_id)
        .or_else(|| {
            let active_idx = slot
                .tab_panel_ids
                .iter()
                .position(|id| id == &slot.active_panel_id)?;
            // Walk left, then right, for the nearest kept panel id.
            for i in (0..active_idx).rev() {
                let id = &slot.tab_panel_ids[i];
                if let Some(p) = kept_ids.iter().position(|k| *k == id) {
                    return Some(p);
                }
            }
            for i in (active_idx + 1)..slot.tab_panel_ids.len() {
                let id = &slot.tab_panel_ids[i];
                if let Some(p) = kept_ids.iter().position(|k| *k == id) {
                    return Some(p);
                }
            }
            Some(0)
        })
        .unwrap_or(0);
    Some(SlotSession {
        slot_id: slot.slot_id.clone(),
        active_index,
        tabs,
    })
}

pub(crate) async fn save_session(state: &SharedState, app_handle: &tauri::AppHandle) {
    use tauri::Manager;
    let state_guard = state.lock().await;
    let persist_tabs = state_guard.settings.general.persist_panel_tabs;

    // Always emit the legacy `panels` map for back-compat with older
    // builds: one entry per slot holding a listing path. If the live
    // active tab is a terminal (not persisted), fall back to any
    // surviving listing tab in the same slot.
    let panels = state_guard
        .layout_slots
        .iter()
        .filter_map(|sid| {
            let slot = state_guard.slots.get(sid)?;
            let active = state_guard.panels.get(&slot.active_panel_id);
            let panel = match active {
                Some(p) if p.tab_kind != crate::state::TabKind::Terminal => Some(p),
                _ => slot
                    .tab_panel_ids
                    .iter()
                    .filter_map(|pid| state_guard.panels.get(pid))
                    .find(|p| p.tab_kind != crate::state::TabKind::Terminal),
            }?;
            Some((
                slot.slot_id.clone(),
                PanelSession {
                    path: panel.path.clone(),
                },
            ))
        })
        .collect::<std::collections::HashMap<_, _>>();

    let slots: Vec<SlotSession> = state_guard
        .layout_slots
        .iter()
        .filter_map(|sid| {
            let slot = state_guard.slots.get(sid)?;
            session_for_slot(slot, &state_guard.panels, persist_tabs)
        })
        .collect();

    let window_session = if state_guard.settings.general.remember_window_state {
        app_handle.get_webview_window("main").and_then(|w| {
            let maximized = w.is_maximized().unwrap_or(false);
            let pos = w.outer_position().ok()?;
            let size = w.outer_size().ok()?;
            Some(crate::persistence::WindowSession {
                x: pos.x,
                y: pos.y,
                width: size.width,
                height: size.height,
                maximized,
            })
        })
    } else {
        None
    };

    crate::persistence::save(&SessionState {
        panels,
        slots,
        font_size: Some(state_guard.font_size),
        panel_split: Some(state_guard.panel_split_percent),
        window: window_session,
    });
}

pub(crate) async fn active_job_count(state: &SharedState) -> usize {
    let state_guard = state.lock().await;
    state_guard
        .job_store
        .jobs
        .values()
        .filter(|job| {
            job.state == JobState::Queued
                || job.state == JobState::Running
                || job.state == JobState::AwaitingDecision
        })
        .count()
}

pub(crate) fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' | b'~' | b':' => {
                out.push(byte as char)
            }
            b' ' => out.push_str("%20"),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

pub(crate) async fn update_panel_from_patch(
    state: &SharedState,
    panel_id: &str,
    patch: &serde_json::Value,
    version: u64,
) {
    // Viewer navigation has already moved the shared cursor before broadcasting
    // this version-zero notification. GUI/observer delivery can lag behind later
    // navigation intents; replaying it here would move the shared cursor backwards.
    if version == 0
        && patch.as_object().is_some_and(|fields| fields.len() == 1)
        && patch.get("cursor").and_then(serde_json::Value::as_u64).is_some()
    {
        return;
    }
    let mut state_guard = state.lock().await;
    if let Some(panel) = state_guard.panels.get_mut(panel_id) {
        if let Some(panel_epoch) = patch.get("panelEpoch").and_then(|value| value.as_u64()) {
            if panel_epoch != panel.panel_epoch {
                eprintln!(
                    "[panel] stale patch skipped: panel={panel_id} patch_epoch={panel_epoch} current_epoch={} version={version}",
                    panel.panel_epoch
                );
                return;
            }
        }
        // Treat null-valued fields (sent by rescan/navigate to *clear* state) as
        // "not present" — those patches are structural resets, not window slices.
        let has_total = patch.get("totalCount").is_some_and(|v| !v.is_null());
        let has_window_entries = patch.get("windowEntries").is_some_and(|v| !v.is_null());
        let is_window_patch = has_total || has_window_entries;
        // A "window-only" patch (the kind send_window emits) has no structural
        // fields — its sole purpose is to update the visible slice and must not
        // bump the structural version, otherwise it can race with concurrent
        // structural patches and leave the FE with mismatched windowStart/entries.
        let is_window_only = has_window_entries
            && patch.get("status").is_none()
            && patch.get("cursor").is_none()
            && patch.get("selection").is_none()
            && patch.get("entries").is_none()
            && patch.get("appendEntries").is_none();

        // Intent handlers and atomic scans commit state before broadcasting.
        // Their delivery can lag behind a newer interaction; replay must not
        // restore an older selection or roll the structural version backwards.
        // Streamed scans commit batches and completion here rather than before
        // sending. Preserve those entries/status even after a newer interaction,
        // but do not replay their scan-start cursor/selection or older version.
        let is_stale = !is_window_only && version < panel.version;
        let is_pending_scan = patch.get("appendEntries").is_some()
            || patch.get("status").and_then(|v| v.as_str()) == Some("error")
            || (patch.get("status").and_then(|v| v.as_str()) == Some("ready")
                && patch.get("total").is_some()
                && patch.get("entries").is_none()
                && !is_window_patch);
        if is_stale && !is_pending_scan {
            return;
        }

        if !is_window_patch {
            if let Some(entries) = patch
                .get("appendEntries")
                .and_then(|value| value.as_array())
            {
                for entry in entries {
                    panel.entries.push(crate::ws::protocol::EntrySchema {
                        name: entry["name"].as_str().unwrap_or("").to_string(),
                        kind: entry["kind"].as_str().unwrap_or("file").to_string(),
                        target_kind: entry["targetKind"].as_str().map(String::from),
                        browsable_archive: entry["browsableArchive"].as_bool().unwrap_or(false),
                        size: entry["size"].as_u64(),
                        mtime: entry["mtime"].as_str().map(String::from),
                        btime: entry["btime"].as_str().map(String::from),
                        permissions: entry["permissions"].as_str().map(String::from),
                        icon_name: entry["iconName"].as_str().map(String::from),
                        cc: entry["cc"].as_str().map(String::from),
                        source_path: entry["sourcePath"].as_str().map(String::from),
                        path_hint: entry["pathHint"].as_str().map(String::from),
                        git_status: entry["gitStatus"].as_str().map(String::from),
                        git_details: entry.get("gitDetails").and_then(|value| serde_json::from_value(value.clone()).ok()),
                    });
                }
            }
        }

        if let Some(status) = patch.get("status").and_then(|value| value.as_str()) {
            panel.status = match status {
                "ready" => PanelStatus::Ready,
                "error" => PanelStatus::Error(String::new()),
                "unreachable" => PanelStatus::Unreachable,
                _ => PanelStatus::Loading,
            };
        }
        if let Some(cursor) = patch.get("cursor")
            .and_then(|value| value.as_u64())
            .filter(|_| !is_stale)
        {
            panel.cursor = cursor as usize;
        }
        if let Some(selection) = patch.get("selection")
            .and_then(|value| value.as_array())
            .filter(|_| !is_stale)
        {
            panel.selection = selection
                .iter()
                .filter_map(|value| value.as_u64().map(|index| index as usize))
                .collect();
        }
        if let Some(filter) = patch.get("filter") {
            panel.filter = serde_json::from_value(filter.clone()).ok().flatten();
        }
        if let Some(filter_mode_active) = patch
            .get("filterModeActive")
            .and_then(|value| value.as_bool())
        {
            panel.filter_mode_active = filter_mode_active;
        }
        if let Some(show_hidden) = patch.get("showHidden").and_then(|value| value.as_bool()) {
            panel.show_hidden = show_hidden;
        }
        if let Some(window_start) = patch.get("windowStart").and_then(|value| value.as_u64()) {
            panel.window_start = window_start as usize;
        }
        if let Some(window_version) = patch.get("windowVersion").and_then(|value| value.as_u64()) {
            panel.window_version = window_version;
        }
        if !is_window_only {
            panel.version = panel.version.max(version);
        }
    }
    // Visibility set may have changed (new entries, new window slice, mode
    // change) — let the thumb pool re-prioritize.
    refresh_thumb_visibility(&state_guard);
}

pub(crate) fn refresh_thumb_visibility(state: &crate::state::AppState) {
    let contexts = state
        .layout_slots
        .iter()
        .filter_map(|slot_id| {
            let slot = state.slots.get(slot_id)?;
            let panel = state.panels.get(&slot.active_panel_id)?;
            if panel.tab_kind != crate::state::TabKind::Listing
                || panel.terminal_session.is_some()
                || !state.drivers.get(&panel.source_id)?.supports_thumbnails()
            {
                return None;
            }
            Some((
                panel.panel_id.clone(),
                panel.source_id.clone(),
                panel.path.clone(),
                panel.panel_epoch,
            ))
        })
        .collect();
    state.thumb_pool.sync_contexts(contexts);
    let paths = crate::state::collect_visible_thumb_paths(state);
    state.thumb_pool.set_visible(paths);
}

#[cfg(test)]
mod patch_tests {
    use super::*;
    use crate::platform::{Platform, VolumeInfo};
    use serde_json::json;

    struct TestPlatform;

    impl Platform for TestPlatform {
        fn home_dir(&self) -> String {
            "/".into()
        }

        fn open_in_editor(&self, _path: &str) -> Result<String, String> {
            unreachable!()
        }

        fn list_volumes(&self) -> Vec<VolumeInfo> {
            vec![]
        }
    }

    fn test_state() -> SharedState {
        let platform: Arc<dyn Platform> = Arc::new(TestPlatform);
        Arc::new(tokio::sync::Mutex::new(AppState::new_default(
            platform.clone(),
            HashMap::new(),
            0,
            crate::thumb_pool::ThumbPool::start(platform, 1),
            Arc::new(crate::fileserver::ThumbCache::new(1)),
        )))
    }

    #[tokio::test]
    async fn tab_session_preserves_reordered_listings_and_active_identity() {
        let state = test_state();
        let mut state = state.lock().await;
        let mut third = state.panels["left"].clone();
        third.panel_id = "third".into();
        third.path = "/third".into();
        state.panels.insert("third".into(), third);
        let mut terminal = state.panels["left"].clone();
        terminal.panel_id = "terminal".into();
        terminal.tab_kind = crate::state::TabKind::Terminal;
        state.panels.insert("terminal".into(), terminal);
        state.panels.get_mut("left").unwrap().path = "/first".into();
        state.panels.get_mut("right").unwrap().path = "/second".into();
        let slot = crate::state::PanelSlot {
            slot_id: "left".into(),
            tab_panel_ids: ["third", "terminal", "left", "right"].map(str::to_string).to_vec(),
            active_panel_id: "left".into(),
            version: 0,
        };
        let saved = session_for_slot(&slot, &state.panels, true).unwrap();
        let session = SessionState { slots: vec![saved], ..Default::default() };
        let restored: SessionState = toml::from_str(&toml::to_string(&session).unwrap()).unwrap();
        let saved = &restored.slots[0];
        assert_eq!(saved.active_index, 1);
        let paths: Vec<_> = saved.tabs.iter().map(|tab| match tab {
            TabSession::Listing { path, .. } => path.as_str(),
            TabSession::Terminal { .. } => panic!("terminal must not persist"),
            TabSession::Editor { .. } => panic!("no editor tab in this slot"),
        }).collect();
        assert_eq!(paths, ["/third", "/first", "/second"]);
        let active_only = session_for_slot(&slot, &state.panels, false).unwrap();
        assert_eq!(active_only.tabs.len(), 1);
        assert_eq!(active_only.active_index, 0);
        assert!(matches!(&active_only.tabs[0], TabSession::Listing { path, .. } if path == "/first"));
        let mut terminal_active = slot.clone();
        terminal_active.active_panel_id = "terminal".into();
        assert_eq!(session_for_slot(&terminal_active, &state.panels, true).unwrap().active_index, 0);
    }

    #[tokio::test]
    async fn editor_tabs_persist_with_their_origin_and_note_marker_and_restore() {
        struct TempDir(PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = TempDir(std::env::temp_dir().join(format!("fbro-editor-session-{}", uuid::Uuid::new_v4())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let note = dir.0.join("note.md");
        std::fs::write(&note, "x").unwrap();
        let folder = dir.0.to_string_lossy().to_string();
        let note = note.to_string_lossy().to_string();

        let state = test_state();
        let mut state = state.lock().await;
        state.panels.get_mut("left").unwrap().path = folder.clone();
        let mut editor = state.panels["left"].clone();
        editor.panel_id = "ed".into();
        editor.tab_kind = crate::state::TabKind::Editor;
        editor.editor = Some(crate::editor::EditorTab::new(
            7,
            note.clone(),
            Some("left".into()),
            Some(crate::editor::CreatedNote { store_id: "scratch".into(), note_id: "note.md".into() }),
        ));
        state.panels.insert("ed".into(), editor);
        let slot = crate::state::PanelSlot {
            slot_id: "left".into(),
            tab_panel_ids: vec!["left".into(), "ed".into()],
            active_panel_id: "ed".into(),
            version: 0,
        };
        let saved = session_for_slot(&slot, &state.panels, true).unwrap();
        let session = SessionState { slots: vec![saved], ..Default::default() };
        let saved: SessionState = toml::from_str(&toml::to_string(&session).unwrap()).unwrap();
        assert_eq!(saved.slots[0].active_index, 1);
        assert!(matches!(
            &saved.slots[0].tabs[1],
            TabSession::Editor { path, origin_index: Some(0), note_id: Some(id), .. } if path == &note && id == "note.md"
        ));

        // Restore into a fresh state: the editor tab comes back after its origin.
        state.panels.remove("ed");
        crate::state::restore_tabs_from_session(&mut state, &saved.slots);
        let tabs = state.slots["left"].tab_panel_ids.clone();
        assert_eq!(tabs.len(), 2);
        let restored = &state.panels[&tabs[1]];
        assert_eq!(restored.tab_kind, crate::state::TabKind::Editor);
        assert_eq!(restored.path, folder);
        let restored_editor = restored.editor.as_ref().unwrap();
        assert_eq!(restored_editor.file_path, note);
        assert_eq!(restored_editor.origin_panel_id.as_deref(), Some(tabs[0].as_str()));
        assert_eq!(restored_editor.created_note.as_ref().unwrap().note_id, "note.md");
        assert!(restored_editor.disk.is_none(), "restore must not read the file");
        assert_eq!(state.slots["left"].active_panel_id, tabs[1]);

        // A file that disappeared restores as a listing of its folder.
        std::fs::remove_file(&note).unwrap();
        let right_before = state.slots["right"].tab_panel_ids.len();
        let mut missing = saved.slots[0].clone();
        missing.slot_id = "right".into();
        crate::state::restore_tabs_from_session(&mut state, &[missing]);
        let right = &state.slots["right"].tab_panel_ids;
        assert_eq!(right.len(), right_before + 1);
        let fallback = &state.panels[right.last().unwrap()];
        assert_eq!(fallback.tab_kind, crate::state::TabKind::Listing);
        assert!(fallback.editor.is_none());
        assert_eq!(fallback.path, folder);
    }

    #[tokio::test]
    async fn directory_deletion_recovery_ignores_stale_events() {
        struct TempDir(PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        // Both the old and new location can be gone; path identity must still
        // reject the old event instead of recovering the new location early.
        for (label, watched_name, current_exists, expected_name) in [
            ("previous folder deleted", "old", false, "current"),
            ("current folder recreated", "current", true, "current"),
            ("current folder deleted", "current", false, ""),
        ] {
            let dir =
                TempDir(std::env::temp_dir().join(format!("fbro-watch-{}", uuid::Uuid::new_v4())));
            std::fs::create_dir_all(&dir.0).unwrap();
            let current = dir.0.join("current");
            if current_exists {
                std::fs::create_dir(&current).unwrap();
            }
            let state = test_state();
            {
                let mut guard = state.lock().await;
                guard.drivers.insert(
                    "local-test".into(),
                    Arc::new(crate::vfs::local::LocalFsDriver),
                );
                let panel = guard.panels.get_mut("left").unwrap();
                panel.source_id = "local-test".into();
                panel.path = current.to_string_lossy().into_owned();
            }
            let (tx, mut rx) = mpsc::channel(64);
            let (watch_tx, _watch_rx) = mpsc::channel(64);
            let mut handles = HashMap::new();
            navigate_up_safe(
                "left",
                &dir.0.join(watched_name),
                &state,
                &tx,
                &mut handles,
                &watch_tx,
                &Arc::new(DirSizeQueue::new()),
            )
            .await;
            for handle in handles.values() {
                handle.abort();
            }
            let expected = if expected_name.is_empty() {
                dir.0.clone()
            } else {
                dir.0.join(expected_name)
            };
            assert_eq!(
                state.lock().await.panels["left"].path,
                expected.to_string_lossy(),
                "{label}"
            );
            if expected_name == "current" {
                assert!(
                    rx.try_recv().is_err(),
                    "{label}: stale deletion must not publish navigation"
                );
                assert!(
                    handles.is_empty(),
                    "{label}: stale deletion must not start a scan"
                );
            } else {
                let ServerMessage::StatePatch { patch, .. } = rx.try_recv().unwrap() else {
                    panic!("{label}: recovery must publish navigation");
                };
                assert_eq!(patch["path"], expected.to_string_lossy().as_ref());
            }
        }
    }

    #[tokio::test]
    async fn deletion_recovery_cannot_overwrite_a_newer_navigation() {
        for (source, epoch, path) in [
            ("local-test", 1, "/new-location"),
            ("local-test", 2, "/old-location"),
            ("replacement-source", 1, "/old-location"),
        ] {
            let state = test_state();
            {
                let mut guard = state.lock().await;
                guard
                    .drivers
                    .insert(source.into(), Arc::new(crate::vfs::local::LocalFsDriver));
                let panel = guard.panels.get_mut("left").unwrap();
                panel.source_id = source.into();
                panel.panel_epoch = epoch;
                panel.path = path.into();
            }
            let (tx, mut rx) = mpsc::channel(64);
            let (watch_tx, _watch_rx) = mpsc::channel(64);
            let mut handles = HashMap::new();
            // The filesystem check began at this location, but another
            // connection changed it before recovery acquired the mutation lock.
            navigate_to_if_current(
                "left",
                "/",
                None,
                None,
                &state,
                &tx,
                &mut handles,
                &Arc::new(DirSizeQueue::new()),
                &watch_tx,
                Some(("local-test", 1, std::path::Path::new("/old-location"))),
            )
            .await;
            for handle in handles.values() {
                handle.abort();
            }
            let guard = state.lock().await;
            let panel = &guard.panels["left"];
            assert_eq!(panel.path, path);
            assert_eq!(panel.source_id, source);
            assert_eq!(panel.panel_epoch, epoch);
            assert!(rx.try_recv().is_err());
            assert!(handles.is_empty());
        }
    }

    #[tokio::test]
    async fn delayed_scan_patch_preserves_newer_selection_and_version() {
        let state = test_state();
        {
            let mut guard = state.lock().await;
            let panel = guard.panels.get_mut("left").unwrap();
            panel.version = 3;
            panel.selection = vec![2];
        }
        update_panel_from_patch(
            &state,
            "left",
            &json!({"selection": [], "status": "ready"}),
            2,
        )
        .await;
        let guard = state.lock().await;
        let panel = &guard.panels["left"];
        assert_eq!(panel.selection, vec![2]);
        assert_eq!(panel.version, 3);
    }

    #[tokio::test]
    async fn current_patch_and_independently_versioned_window_still_apply() {
        let state = test_state();
        state.lock().await.panels.get_mut("left").unwrap().version = 3;
        update_panel_from_patch(&state, "left", &json!({"selection": [2]}), 3).await;
        update_panel_from_patch(
            &state,
            "left",
            &json!({"windowEntries": [], "windowStart": 7, "windowVersion": 4}),
            2,
        )
        .await;
        let guard = state.lock().await;
        let panel = &guard.panels["left"];
        assert_eq!(panel.selection, vec![2]);
        assert_eq!(panel.version, 3);
        assert_eq!(panel.window_start, 7);
        assert_eq!(panel.window_version, 4);
    }

    #[tokio::test]
    async fn queued_streamed_scan_keeps_entries_and_completion_after_newer_selection() {
        let state = test_state();
        {
            let mut guard = state.lock().await;
            let panel = guard.panels.get_mut("left").unwrap();
            panel.version = 5;
            panel.cursor = 2;
            panel.selection = vec![2];
            panel.entries.clear();
            panel.status = PanelStatus::Loading;
        }
        update_panel_from_patch(
            &state,
            "left",
            &json!({"appendEntries": [{"name": "queued.txt", "kind": "file"}]}),
            3,
        )
        .await;
        update_panel_from_patch(
            &state,
            "left",
            &json!({"status": "ready", "total": 1, "cursor": 0, "selection": []}),
            4,
        )
        .await;
        let guard = state.lock().await;
        let panel = &guard.panels["left"];
        assert_eq!(panel.entries[0].name, "queued.txt");
        assert!(matches!(panel.status, PanelStatus::Ready));
        assert_eq!(panel.cursor, 2);
        assert_eq!(panel.selection, vec![2]);
        assert_eq!(panel.version, 5);
    }

    #[tokio::test]
    async fn queued_scan_error_finishes_loading_without_reverting_selection() {
        let state = test_state();
        {
            let mut guard = state.lock().await;
            let panel = guard.panels.get_mut("left").unwrap();
            panel.version = 5;
            panel.selection = vec![2];
            panel.status = PanelStatus::Loading;
        }
        update_panel_from_patch(
            &state,
            "left",
            &json!({"status": "error", "error": "list failed"}),
            3,
        )
        .await;
        let guard = state.lock().await;
        let panel = &guard.panels["left"];
        assert!(matches!(panel.status, PanelStatus::Error(_)));
        assert_eq!(panel.selection, vec![2]);
        assert_eq!(panel.version, 5);
    }

    fn general_patch(message: ServerMessage) -> serde_json::Value {
        let ServerMessage::StatePatch { domain, patch, .. } = message else {
            panic!("expected StatePatch");
        };
        assert_eq!(domain, "settings");
        patch["general"].clone()
    }

    #[tokio::test]
    async fn system_color_scheme_change_broadcasts_active_scheme_to_gui_and_viewers() {
        use crate::platform::SystemColorScheme;
        let state = test_state();
        let (gui_tx, mut gui_rx) = mpsc::channel(8);
        let (viewer_tx, mut viewer_rx) = mpsc::channel(8);
        {
            let mut guard = state.lock().await;
            guard.settings.general.follow_system_color_scheme = true;
            guard.settings.general.color_scheme = "fbro-dark".into();
            guard.system_color_scheme = None;
            guard.gui_senders.push(gui_tx);
            guard.viewer_senders.push(viewer_tx);
        }

        crate::ws::appearance::apply_system_color_scheme(&state, Some(SystemColorScheme::Light)).await;
        for rx in [&mut gui_rx, &mut viewer_rx] {
            let general = general_patch(rx.try_recv().unwrap());
            assert_eq!(general["systemColorScheme"], "light");
            assert_eq!(general["activeColorScheme"], "daylight");
        }

        // An unchanged preference publishes nothing.
        crate::ws::appearance::apply_system_color_scheme(&state, Some(SystemColorScheme::Light)).await;
        assert!(gui_rx.try_recv().is_err());
        assert!(viewer_rx.try_recv().is_err());

        // Losing detection falls back to the manual scheme.
        crate::ws::appearance::apply_system_color_scheme(&state, None).await;
        let general = general_patch(gui_rx.try_recv().unwrap());
        assert!(general["systemColorScheme"].is_null());
        assert_eq!(general["activeColorScheme"], "fbro-dark");
    }

    #[tokio::test]
    async fn custom_scheme_is_active_while_loaded_and_falls_back_when_removed() {
        use crate::themes::{Theme, ThemeCatalog, ThemeEntry, TerminalColors};
        let state = test_state();
        let (gui_tx, mut gui_rx) = mpsc::channel(8);
        let (viewer_tx, mut viewer_rx) = mpsc::channel(8);
        let catalog = ThemeCatalog {
            items: vec![ThemeEntry {
                slug: "mine".into(),
                theme: Theme {
                    version: 1,
                    name: "Mine".into(),
                    description: String::new(),
                    mode: "dark".into(),
                    base: "fbro-dark".into(),
                    colors: Default::default(),
                    terminal: TerminalColors::default(),
                },
            bundled: false,
            }],
            errors: vec![],
        };
        {
            let mut guard = state.lock().await;
            guard.settings.general.follow_system_color_scheme = false;
            guard.settings.general.color_scheme = "custom:mine".into();
            guard.gui_senders.push(gui_tx);
            guard.viewer_senders.push(viewer_tx);
            // Preference set but the file is not loaded yet: dark.
            assert_eq!(guard.active_color_scheme(), "fbro-dark");
        }

        crate::ws::appearance::publish_color_schemes(&state, catalog.clone()).await;
        for rx in [&mut gui_rx, &mut viewer_rx] {
            let general = general_patch(rx.try_recv().unwrap());
            assert_eq!(general["activeColorScheme"], "custom:mine");
            assert_eq!(general["colorSchemes"]["items"][0]["id"], "custom:mine");
        }

        // An identical catalog publishes nothing (our own writes re-trigger the watcher).
        crate::ws::appearance::publish_color_schemes(&state, catalog).await;
        assert!(gui_rx.try_recv().is_err());

        // The file disappears: render the fallback, keep the preference.
        crate::ws::appearance::publish_color_schemes(&state, ThemeCatalog::default()).await;
        let general = general_patch(gui_rx.try_recv().unwrap());
        assert_eq!(general["activeColorScheme"], "fbro-dark");
        assert_eq!(state.lock().await.settings.general.color_scheme, "custom:mine");

        // Following the system ignores a custom manual choice.
        {
            let mut guard = state.lock().await;
            guard.color_schemes = ThemeCatalog {
                items: vec![ThemeEntry {
                    slug: "mine".into(),
                    theme: Theme { version: 1, name: "Mine".into(), description: String::new(), mode: "dark".into(), base: "fbro-dark".into(), colors: Default::default(), terminal: TerminalColors::default() },
                    bundled: false,
                }],
                errors: vec![],
            };
            guard.settings.general.follow_system_color_scheme = true;
            guard.system_color_scheme = Some(crate::platform::SystemColorScheme::Light);
            assert_eq!(guard.active_color_scheme(), "daylight");
        }
    }

    #[tokio::test]
    async fn system_color_scheme_is_ignored_while_not_following() {
        use crate::platform::SystemColorScheme;
        let state = test_state();
        let (gui_tx, mut gui_rx) = mpsc::channel(8);
        {
            let mut guard = state.lock().await;
            guard.settings.general.follow_system_color_scheme = false;
            guard.settings.general.color_scheme = "daylight".into();
            guard.system_color_scheme = None;
            guard.gui_senders.push(gui_tx);
        }
        crate::ws::appearance::apply_system_color_scheme(&state, Some(SystemColorScheme::Dark)).await;
        let general = general_patch(gui_rx.try_recv().unwrap());
        assert_eq!(general["systemColorScheme"], "dark");
        assert_eq!(general["activeColorScheme"], "daylight");
    }


    #[tokio::test]
    async fn snapshot_projects_color_scheme_fields() {
        use crate::platform::SystemColorScheme;
        let state = test_state();
        let mut guard = state.lock().await;
        guard.settings.general.follow_system_color_scheme = true;
        guard.settings.general.color_scheme = "daylight".into();
        guard.system_color_scheme = Some(SystemColorScheme::Dark);
        let ServerMessage::StateSnapshot { domains, .. } = build_state_snapshot(&guard, vec![]) else {
            panic!("expected StateSnapshot");
        };
        let general = serde_json::to_value(domains).unwrap()["settings"]["general"].clone();
        assert_eq!(general["colorScheme"], "daylight");
        assert_eq!(general["followSystemColorScheme"], true);
        assert_eq!(general["activeColorScheme"], "fbro-dark");
        assert_eq!(general["systemColorScheme"], "dark");

        guard.system_color_scheme = None;
        let ServerMessage::StateSnapshot { domains, .. } = build_state_snapshot(&guard, vec![]) else {
            panic!("expected StateSnapshot");
        };
        let general = serde_json::to_value(domains).unwrap()["settings"]["general"].clone();
        assert!(general["systemColorScheme"].is_null());
        assert_eq!(general["activeColorScheme"], "daylight");
    }
}

fn build_panel_snapshot(panel: &Panel, supports_thumbnails: bool) -> PanelSnapshot {
    let mut calculating_size: Vec<String> = panel.calculating_size.iter().cloned().collect();
    calculating_size.sort();
    PanelSnapshot {
        panel_id: panel.panel_id.clone(),
        slot_id: panel.slot_id.clone(),
        tab_kind: panel.tab_kind.as_str().to_string(),
        tab_title: panel.tab_title_override.clone(),
        path: panel.path.clone(),
        status: panel.status.as_str().to_string(),
        source_id: panel.source_id.clone(),
        sort: panel.sort.clone(),
        filter: panel.filter.clone(),
        filter_mode_active: panel.filter_mode_active,
        show_hidden: panel.show_hidden,
        disk_page: (panel.view_mode == crate::state::PanelViewMode::Disk)
            .then(|| panel.disk.view.page(&panel.entries, panel.cursor)).flatten(),
        disk_view: (panel.view_mode == crate::state::PanelViewMode::Disk).then(|| panel.disk.view.clone()),
        geo_layout: panel.geo.layout().into(),
        geo_bounds: panel.geo.bounds,
        view_mode: panel.view_mode.as_str().to_string(),
        supports_thumbnails,
        cursor: panel.cursor,
        selection: panel.selection.clone(),
        selected_entries: selected_entries_for_panel(panel),
        entries: panel.entries.clone(),
        version: panel.version,
        panel_epoch: panel.panel_epoch,
        calculating_size,
        total_count: None,
        window_start: None,
        shadow_source: panel.shadow_source.as_ref().map(|ss| ShadowSourceSchema {
            parent_source_id: ss.parent_source_id.clone(),
            parent_path: ss.parent_path.clone(),
            archive_path: ss.archive_path.clone(),
            cursor_hint: ss.cursor_hint.clone(),
        }),
        terminal_session_id: panel.terminal_session,
        editor: panel.editor.as_ref().map(crate::editor::EditorTab::to_json),
        git: panel.git.clone(),
    }
}

fn spawn_scan(
    panel_id: String,
    source_id: String,
    panel_epoch: u64,
    path: String,
    sort: crate::ws::protocol::SortSpec,
    filter: Option<crate::ws::protocol::FilterSpec>,
    version_base: u64,
    tx: mpsc::Sender<ServerMessage>,
    driver: Arc<dyn VfsDriver>,
    cursor_hint: Option<String>,
    cursor_index: Option<usize>,
    selection_names: Option<Vec<String>>,
    state: SharedState,
    dir_size_queue: Arc<DirSizeQueue>,
    show_hidden: bool,
    watcher_cmd_tx: mpsc::Sender<WatcherCommand>,
    allow_recovery: bool,
) -> ScanHandle {
    let handle = tokio::spawn(run_scan(
        panel_id,
        source_id,
        panel_epoch,
        path,
        sort,
        filter,
        version_base,
        tx,
        driver,
        cursor_hint,
        cursor_index,
        selection_names,
        state,
        dir_size_queue,
        false,
        show_hidden,
        watcher_cmd_tx,
        allow_recovery,
    ));
    ScanHandle { handle }
}

fn spawn_scan_atomic(
    panel_id: String,
    source_id: String,
    panel_epoch: u64,
    path: String,
    sort: crate::ws::protocol::SortSpec,
    filter: Option<crate::ws::protocol::FilterSpec>,
    version_base: u64,
    tx: mpsc::Sender<ServerMessage>,
    driver: Arc<dyn VfsDriver>,
    cursor_hint: Option<String>,
    selection_names: Option<Vec<String>>,
    state: SharedState,
    dir_size_queue: Arc<DirSizeQueue>,
    show_hidden: bool,
    watcher_cmd_tx: mpsc::Sender<WatcherCommand>,
) -> ScanHandle {
    let handle = tokio::spawn(run_scan(
        panel_id,
        source_id,
        panel_epoch,
        path,
        sort,
        filter,
        version_base,
        tx,
        driver,
        cursor_hint,
        None,
        selection_names,
        state,
        dir_size_queue,
        true,
        show_hidden,
        watcher_cmd_tx,
        true,
    ));
    ScanHandle { handle }
}
