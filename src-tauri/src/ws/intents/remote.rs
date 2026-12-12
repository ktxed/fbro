//! Intent handlers for connecting / disconnecting remote (SFTP) peers.
//!
//! `ConnectRemotePeer` flow:
//!  1. Look up the discovered peer by `peerId`. Must carry a fingerprint
//!     (i.e. `fbro=1` in TXT) and be present in `paired_peers`.
//!  2. Build one `SftpFsDriver` per shared source the peer exposes. In v1
//!     we discover those by listing the SFTP root (`/`) — each directory
//!     there is one shared source on the peer side. (Future: use the
//!     `fbro@anthropic.com/list-sources` extended request for richer
//!     metadata.)
//!  3. Register a `Source { kind: "remote", read_only: true, peer_id, … }`
//!     for each one and push a `sources` patch.
//!
//! `DisconnectRemotePeer` flow: drop the driver(s) + source(s) for that
//! peer and push a patch.

use std::sync::Arc;

use serde_json::Value;

use crate::remote::keys::Identity;
use crate::state::{PairedPeer, Source};
use crate::vfs::sftp::{RemoteSourceInfo, SftpDriverConfig, SftpFsDriver};
use crate::vfs::VfsDriver;
use crate::ws::intents::sharing::ensure_identity;
use crate::ws::protocol::{now, ServerMessage};
use crate::ws::runtime::{build_sources_json, IntentContext};

pub async fn handle(name: &str, args: &Value, ctx: &mut IntentContext<'_>) {
    match name {
        "ConnectRemotePeer" => connect(args, ctx).await,
        "DisconnectRemotePeer" => disconnect(args, ctx).await,
        "ReconnectRemoteSource" => reconnect_source(args, ctx).await,
        "RemoveRemoteSource" => remove_source(args, ctx).await,
        "RetireRemotePeer" => retire_peer(args, ctx).await,
        "RefreshUnreachablePanels" => refresh_unreachable_panels(args, ctx).await,
        "RetryLastPeer" => retry_last_peer(args, ctx).await,
        other => eprintln!("[remote] unknown intent {other}"),
    }
}

async fn reconnect_source(args: &Value, ctx: &mut IntentContext<'_>) {
    let Some(source_id) = args.get("sourceId").and_then(Value::as_str) else {
        send_error(ctx, "remote.reconnect.missing-source", "sourceId required").await;
        return;
    };
    // Grab the driver Arc under the lock, downcast to SftpFsDriver, then
    // fire force_reconnect. The driver itself owns the runtime + supervisor,
    // so we don't need to hold the lock past the downcast.
    let driver = {
        let state = ctx.state.lock().await;
        state.drivers.get(source_id).cloned()
    };
    let Some(driver) = driver else {
        send_error(
            ctx,
            "remote.reconnect.unknown-source",
            "no driver registered for that source",
        )
        .await;
        return;
    };
    match driver
        .as_any()
        .downcast_ref::<crate::vfs::sftp::SftpFsDriver>()
    {
        Some(sftp) => sftp.force_reconnect(),
        None => {
            send_error(
                ctx,
                "remote.reconnect.not-remote",
                "source is not a remote SFTP mount",
            )
            .await;
        }
    }
}

async fn connect(args: &Value, ctx: &mut IntentContext<'_>) {
    let Some(peer_id) = args.get("peerId").and_then(Value::as_str) else {
        send_error(ctx, "remote.connect.missing-peer-id", "peerId required").await;
        return;
    };

    // Resolve peer endpoint + paired-peer record. Both must be present:
    // we need an mDNS-resolved (host, port) and an entry in paired_peers
    // (which gives us the expected host fingerprint = the peer's pubkey
    // fingerprint, since the same key is host & client identity).
    let (host, port, paired) = {
        let state = ctx.state.lock().await;
        let Some(dp) = state.discovered_peers.get(peer_id) else {
            drop(state);
            send_error(
                ctx,
                "remote.connect.unknown-peer",
                "peer not currently discoverable on the LAN",
            )
            .await;
            return;
        };
        let Some(fp) = dp.pubkey_fp.clone() else {
            drop(state);
            send_error(
                ctx,
                "remote.connect.no-fingerprint",
                "discovered peer does not advertise a fingerprint (likely a non-fbro sshd; not supported in v1)",
            )
            .await;
            return;
        };
        let Some(paired) = state.share_config.paired_peers.get(&fp).cloned() else {
            drop(state);
            send_error(
                ctx,
                "remote.connect.not-paired",
                "peer is not in paired_peers — pair via the Sharing settings first",
            )
            .await;
            return;
        };
        (dp.host.clone(), dp.port, paired)
    };

    match connect_to_endpoint(ctx, host.clone(), port, paired.clone()).await {
        Ok(()) => {
            update_paired_endpoint(ctx, &paired.fingerprint, host, port).await;
            push_share_config_patch(ctx).await;
        }
        Err(e) => {
            let journal = ctx.state.lock().await.remote_journal.clone();
            record_connection_failure(&journal, &paired.fingerprint, &paired.name, &host, port, "remote.connect.failed", &e);
            send_error(ctx, "remote.connect.failed", &e).await;
        }
    }
}

async fn retry_last_peer(args: &Value, ctx: &mut IntentContext<'_>) {
    let Some(fingerprint) = args.get("fingerprint").and_then(Value::as_str) else {
        send_error(
            ctx,
            "remote.retry.missing-fingerprint",
            "fingerprint required",
        )
        .await;
        return;
    };

    let (host, port, paired) = {
        let state = ctx.state.lock().await;
        let Some(paired) = state.share_config.paired_peers.get(fingerprint).cloned() else {
            drop(state);
            send_error(
                ctx,
                "remote.retry.unknown-peer",
                "peer is not in paired_peers",
            )
            .await;
            return;
        };
        let Some(host) = paired.last_host.clone() else {
            drop(state);
            send_error(
                ctx,
                "remote.retry.no-endpoint",
                "paired peer has no last known address yet",
            )
            .await;
            return;
        };
        let Some(port) = paired.last_sftp_port else {
            drop(state);
            send_error(
                ctx,
                "remote.retry.no-endpoint",
                "paired peer has no last known SFTP port yet",
            )
            .await;
            return;
        };
        (host, port, paired)
    };

    match connect_to_endpoint(ctx, host.clone(), port, paired.clone()).await {
        Ok(()) => {
            update_paired_endpoint(ctx, &paired.fingerprint, host, port).await;
            push_share_config_patch(ctx).await;
        }
        Err(e) => {
            let journal = ctx.state.lock().await.remote_journal.clone();
            record_connection_failure(&journal, &paired.fingerprint, &paired.name, &host, port, "remote.retry.failed", &e);
            send_error(ctx, "remote.retry.failed", &e).await;
        }
    }
}

async fn connect_to_endpoint(
    ctx: &mut IntentContext<'_>,
    host: String,
    port: u16,
    paired: PairedPeer,
) -> Result<(), String> {
    let identity = ensure_identity(ctx)
        .await
        .map_err(|e| format!("identity: {e}"))?;
    let (allow_ipv6, retire_limits) = {
        let state = ctx.state.lock().await;
        (state.share_config.allow_ipv6, state.settings.general.remote_retire_limits())
    };

    // First, list the SFTP root with a probe driver to discover the shared
    // source ids. Empty path_prefix points the SFTP path at "/".
    // The probe is a short-lived driver — pass NoopStatusBroadcaster so
    // its connect/disconnect noise doesn't show up in the FE.
    let probe = match build_driver(
        &host,
        port,
        &identity,
        &paired,
        "",
        "probe",
        allow_ipv6,
        false,
        false,
        Arc::new(crate::vfs::sftp::NoopStatusBroadcaster),
        retire_limits,
    ) {
        Ok(d) => d,
        Err(e) => return Err(format!("driver build: {e}")),
    };
    let remote_sources = {
        let probe = probe;
        tokio::task::spawn_blocking(move || match probe.list_fbro_sources() {
            Ok(items) => Ok(items),
            Err(_) => {
                let sort = crate::ws::protocol::SortSpec {
                    by: "name".to_string(),
                    order: "asc".to_string(),
                };
                probe.list("", &sort, None, true).map(|entries| {
                    entries
                        .into_iter()
                        .filter(|e| {
                            matches!(e.kind, crate::vfs::VfsKind::Directory)
                                && !e.name.starts_with('.')
                        })
                        .map(|e| RemoteSourceInfo {
                            id: e.name.clone(),
                            name: e.name,
                            icon: Some("network-server".to_string()),
                            read_only: true,
                            supports_thumbnails: false,
                            supports_manifest: false,
                        })
                        .collect()
                })
            }
        })
        .await
        .map_err(|e| e.to_string())
    };
    let remote_sources = match remote_sources {
        Ok(Ok(entries)) => entries,
        Ok(Err(e)) => return Err(format!("list remote root: {e}")),
        Err(e) => return Err(format!("spawn blocking: {e}")),
    };

    let supports = vec![
        "ListEntries".to_string(),
        "OpenFolder".to_string(),
        "CopySelection".to_string(),
        "InspectItem".to_string(),
    ];

    let mut registered: Vec<String> = Vec::new();
    for remote_source in remote_sources.iter().filter(|s| !s.id.starts_with('.')) {
        let remote_source_id = remote_source.id.clone();
        let local_source_id = format!("remote:{}:{remote_source_id}", paired.fingerprint);
        let notification_generation = crate::notifications::remote::source_registered(ctx.state, &local_source_id).await;
        let status: Arc<dyn crate::vfs::sftp::StatusBroadcaster> =
            Arc::new(crate::remote::server::GuiStatusBroadcaster::new(
                ctx.state.clone(), local_source_id.clone(), notification_generation,
            ));
        let driver = match build_driver(
            &host,
            port,
            &identity,
            &paired,
            &format!("/{remote_source_id}"),
            &local_source_id,
            allow_ipv6,
            remote_source.supports_thumbnails,
            remote_source.supports_manifest,
            status,
            retire_limits,
        ) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("[remote] driver build for {local_source_id} failed: {e}");
                continue;
            }
        };
        let source = Source {
            id: local_source_id.clone(),
            name: format!("{} @ {}", remote_source.name, paired.name),
            kind: "remote".to_string(),
            supports: supports.clone(),
            root_path: String::new(),
            mounted: true,
            device_path: None,
            shadow: false,
            icon_name: remote_source
                .icon
                .clone()
                .or_else(|| Some("network-server".to_string())),
            sort_priority: 200,
            read_only: remote_source.read_only,
            peer_id: Some(paired.fingerprint.clone()),
        };
        let mut state = ctx.state.lock().await;
        state.sources.insert(local_source_id.clone(), source);
        state.drivers.insert(
            local_source_id.clone(),
            Arc::new(driver) as Arc<dyn VfsDriver>,
        );
        registered.push(local_source_id);
    }

    if registered.is_empty() {
        return Err("peer is reachable but exposes no shared sources".to_string());
    }
    push_sources_patch(ctx).await;
    Ok(())
}

fn record_connection_failure(
    journal: &crate::journal::RemoteJournal, fingerprint: &str, name: &str,
    host: &str, port: u16, code: &str, error: &str,
) {
    journal.begin(crate::journal::RemoteKind::Connection, Some(fingerprint), Some(name), "outgoing")
        .record(crate::journal::RemotePhase::Failed, serde_json::json!({
            "host": host, "port": port, "errorCode": code, "error": error,
        }));
}

async fn disconnect(args: &Value, ctx: &mut IntentContext<'_>) {
    let Some(source_id) = args.get("sourceId").and_then(Value::as_str) else {
        send_error(ctx, "remote.disconnect.missing-source", "sourceId required").await;
        return;
    };
    // If `sourceId` looks like a remote-id, also drop sibling sources from
    // the same peer so the disconnect UX is "tear down everything from this
    // peer" rather than "leave half of them connected". The naming scheme
    // is "remote:<fingerprint>:<remote_id>" so we can recover the fp.
    let peer_fp = source_id
        .strip_prefix("remote:")
        .and_then(|rest| rest.split_once(':').map(|(fp, _)| fp.to_string()));
    let mut state = ctx.state.lock().await;
    let to_remove: Vec<String> = if let Some(fp) = peer_fp.as_deref() {
        state
            .sources
            .iter()
            .filter(|(_, s)| s.peer_id.as_deref() == Some(fp))
            .map(|(id, _)| id.clone())
            .collect()
    } else {
        vec![source_id.to_string()]
    };
    for id in &to_remove {
        state.sources.remove(id);
        state.drivers.remove(id);
    }
    drop(state);
    for id in &to_remove {
        crate::notifications::remote::source_removed(ctx.state, id).await;
    }
    push_sources_patch(ctx).await;
}

/// Remove one remote source and its driver. Returns false (and changes
/// nothing) when `source_id` is not a remote source with a registered driver.
/// Session-only removal (plan D1): nothing is persisted, so a later
/// `ConnectRemotePeer`, `RetryLastPeer` or app restart re-adds the source.
/// Dropping the driver `Arc` stops its supervisor.
fn take_remote_source(
    sources: &mut std::collections::HashMap<String, crate::state::Source>,
    drivers: &mut std::collections::HashMap<String, std::sync::Arc<dyn crate::vfs::VfsDriver>>,
    source_id: &str,
) -> bool {
    let is_remote = sources.get(source_id).is_some_and(|source| source.kind == "remote");
    if !is_remote || !drivers.contains_key(source_id) {
        return false;
    }
    sources.remove(source_id);
    drivers.remove(source_id);
    true
}

async fn remove_source(args: &Value, ctx: &mut IntentContext<'_>) {
    let Some(source_id) = args.get("sourceId").and_then(Value::as_str) else {
        send_error(ctx, "remote.remove.missing-source", "sourceId required").await;
        return;
    };
    // Like `DisconnectRemotePeer`, the backend does not check jobs: a running
    // job fails on its next read. The frontend confirms first when jobs are
    // active (D5). Only this source is removed; the peer's others stay (D1).
    let removed = {
        let mut guard = ctx.state.lock().await;
        let state = &mut *guard;
        take_remote_source(&mut state.sources, &mut state.drivers, source_id)
    };
    if !removed {
        send_error(ctx, "REMOTE_SOURCE_NOT_FOUND", "no remote source registered for that id").await;
        return;
    }
    // Marks the source removed in the peer tracker so late supervisor
    // statuses are rejected, and publishes the removal notification.
    crate::notifications::remote::source_removed(ctx.state, source_id).await;
    push_sources_patch(ctx).await;
}

/// Ids of `peer`'s remote sources that must go: every one whose session is not
/// healthy. A source that is connected again (a manual reconnect, or a sibling
/// that recovered first) stays.
fn retire_candidates(
    sources: &std::collections::HashMap<String, Source>,
    health_of: impl Fn(&str) -> Option<crate::vfs::sftp::ConnectionHealth>,
    peer: &str,
) -> Vec<String> {
    use crate::vfs::sftp::ConnectionHealth;
    let mut ids: Vec<String> = sources
        .iter()
        .filter(|(_, source)| source.kind == "remote" && source.peer_id.as_deref() == Some(peer))
        .filter(|(id, _)| health_of(id).is_some_and(|health| health != ConnectionHealth::Connected))
        .map(|(id, _)| id.clone())
        .collect();
    ids.sort();
    ids
}

/// A remote source is connected again: rescan every panel (tabs included) that
/// was left `Unreachable` on it, so it leaves that state by itself.
async fn refresh_unreachable_panels(args: &Value, ctx: &mut IntentContext<'_>) {
    let Some(source_id) = args.get("sourceId").and_then(Value::as_str) else {
        return;
    };
    let panels = {
        let guard = ctx.state.lock().await;
        unreachable_panels_on(
            guard.panels.iter().map(|(id, panel)| (id.as_str(), panel.source_id.as_str(), &panel.status)),
            source_id,
        )
    };
    for panel_id in panels {
        crate::ws::runtime::rescan_panel(
            &panel_id,
            ctx.state,
            ctx.tx,
            ctx.scan_handles,
            None,
            None,
            ctx.dir_size_queue,
            ctx.watcher_cmd_tx,
        )
        .await;
    }
}

/// Ids of the panels showing `source_id` whose status is `Unreachable`.
fn unreachable_panels_on<'a>(
    panels: impl Iterator<Item = (&'a str, &'a str, &'a crate::state::PanelStatus)>,
    source_id: &str,
) -> Vec<String> {
    let mut ids: Vec<String> = panels
        .filter(|(_, panel_source, status)| {
            *panel_source == source_id && matches!(status, crate::state::PanelStatus::Unreachable)
        })
        .map(|(id, _, _)| id.to_string())
        .collect();
    ids.sort();
    ids
}

/// Retire a peer's unreachable sources. Triggered when a source's supervisor
/// declares it `dead` (unreachable for a minute), and queued through
/// `pending_peer_retirements` so it runs on a GUI connection: panels showing a
/// retired source fall back to home like they do when a driver disappears.
/// Session-only, like `RemoveRemoteSource`: Connect or Retry last re-adds them.
async fn retire_peer(args: &Value, ctx: &mut IntentContext<'_>) {
    let Some(fingerprint) = args.get("fingerprint").and_then(Value::as_str) else {
        return;
    };
    let (retired, peer_name, panels) = {
        let mut guard = ctx.state.lock().await;
        let state = &mut *guard;
        let retired = retire_candidates(
            &state.sources,
            |id| {
                state
                    .drivers
                    .get(id)?
                    .as_any()
                    .downcast_ref::<SftpFsDriver>()
                    .map(SftpFsDriver::health)
            },
            fingerprint,
        );
        for id in &retired {
            state.sources.remove(id);
            state.drivers.remove(id);
        }
        let peer_name = state
            .share_config
            .paired_peers
            .get(fingerprint)
            .map(|peer| peer.name.clone())
            .unwrap_or_else(|| "remote fbro".to_string());
        let panels: Vec<String> = state
            .panels
            .iter()
            .filter(|(_, panel)| {
                retired.contains(&panel.source_id)
                    || panel
                        .shadow_source
                        .as_ref()
                        .is_some_and(|shadow| retired.contains(&shadow.parent_source_id))
            })
            .map(|(id, _)| id.clone())
            .collect();
        (retired, peer_name, panels)
    };
    if retired.is_empty() {
        return;
    }
    eprintln!("[remote] retiring {} unreachable source(s) of {peer_name}", retired.len());
    for id in &retired {
        crate::notifications::remote::source_removed(ctx.state, id).await;
    }
    // Every GUI client, not just the draining connection, must drop the sources.
    let (patch, senders, notifications) = {
        let state = ctx.state.lock().await;
        (
            ServerMessage::StatePatch {
                timestamp: now(),
                domain: "sources".to_string(),
                entity_id: None,
                version: 0,
                patch: serde_json::json!({ "sources": build_sources_json(&state) }),
            },
            state.gui_senders.clone(),
            state.notifications.clone(),
        )
    };
    let _ = ctx.tx.send(patch.clone()).await;
    for sender in senders {
        let _ = sender.try_send(patch.clone());
    }
    for panel_id in panels {
        if let Some(handle) = crate::jobs::scan::recover_panel_to_home(
            &panel_id,
            format!("{peer_name} is unreachable; its sources were removed."),
            ctx.tx,
            ctx.state,
            ctx.dir_size_queue,
            ctx.watcher_cmd_tx,
        )
        .await
        {
            ctx.scan_handles.insert(panel_id, handle);
        }
    }
    notifications.publish(crate::notifications::NotificationInput {
        message: format!(
            "{peer_name} stopped responding: its {} source{} removed. Any copy that was reading from it stopped and can be resumed after you connect again (Settings → Sharing, where you can also change how long fbro waits).",
            retired.len(),
            if retired.len() == 1 { " was" } else { "s were" },
        ),
        level: Some(crate::notifications::NotificationLevel::Warning),
        channels: None,
    });
}

fn build_driver(
    host: &str,
    port: u16,
    identity: &Arc<Identity>,
    paired: &PairedPeer,
    path_prefix: &str,
    source_id: &str,
    allow_ipv6: bool,
    supports_thumbnails: bool,
    supports_manifest: bool,
    status: Arc<dyn crate::vfs::sftp::StatusBroadcaster>,
    retire_limits: (Option<std::time::Duration>, Option<std::time::Duration>),
) -> Result<SftpFsDriver, String> {
    SftpFsDriver::new_with_timings(
        SftpDriverConfig {
            host: host.to_string(),
            port,
            user: "fbro".to_string(),
            identity: identity.clone(),
            expected_peer_fp: paired.fingerprint.clone(),
            path_prefix: path_prefix.to_string(),
            source_id: source_id.to_string(),
            allow_ipv6,
            supports_thumbnails,
            supports_manifest,
        },
        status,
        crate::vfs::sftp::SupervisorTimings {
            retire_idle: retire_limits.0,
            retire_busy: retire_limits.1,
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())
}

async fn update_paired_endpoint(
    ctx: &mut IntentContext<'_>,
    fingerprint: &str,
    host: String,
    sftp_port: u16,
) {
    let peers = {
        let mut state = ctx.state.lock().await;
        let Some(peer) = state.share_config.paired_peers.get_mut(fingerprint) else {
            return;
        };
        peer.last_host = Some(host);
        peer.last_sftp_port = Some(sftp_port);
        peer.last_pair_port = Some(crate::remote::pair_transport::PAIR_PORT);
        peer.last_endpoint_seen_at = Some(std::time::SystemTime::now());
        state.share_config.paired_peers.clone()
    };
    if let Err(e) =
        crate::remote::pairing::save_peers(&crate::remote::pairing::default_peers_path(), &peers)
    {
        eprintln!("[remote] failed to persist last endpoint: {e}");
    }
}

async fn push_sources_patch(ctx: &mut IntentContext<'_>) {
    let payload = {
        let state = ctx.state.lock().await;
        serde_json::json!({ "sources": build_sources_json(&state) })
    };
    let _ = ctx
        .tx
        .send(ServerMessage::StatePatch {
            timestamp: now(),
            domain: "sources".to_string(),
            entity_id: None,
            version: 0,
            patch: payload,
        })
        .await;
}

async fn push_share_config_patch(ctx: &mut IntentContext<'_>) {
    let message = {
        let mut state = ctx.state.lock().await;
        crate::ws::runtime::build_share_config_patch(&mut state)
    };
    let _ = ctx.tx.send(message).await;
}

async fn send_error(ctx: &mut IntentContext<'_>, code: &str, message: &str) {
    let _ = ctx.send_feedback(ServerMessage::Error {
            timestamp: now(),
            code: code.to_string(),
            message: message.to_string(),
            recoverable: true,
            extra: None,
        })
        .await;
}

#[cfg(test)]
mod remote_journal_tests {
    #[tokio::test]
    async fn connection_execution_failure_is_journaled_without_a_false_connected_event() {
        struct TempDir(std::path::PathBuf);
        impl Drop for TempDir { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
        let root = TempDir(std::env::temp_dir().join(format!("fbro-connect-audit-{}", uuid::Uuid::new_v4())));
        let path = root.0.join("journal.sqlite3");
        let journal = crate::journal::RemoteJournal::new(path.clone());
        super::record_connection_failure(&journal, "peer", "Laptop", "127.0.0.1", 7879,
            "remote.connect.failed", "connection refused");
        journal.flush().await;
        let conn = rusqlite::Connection::open(path).unwrap();
        let payload: String = conn.query_row("SELECT payload_json FROM journal_events", [], |row| row.get(0)).unwrap();
        let event: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(event["kind"], "remote-connection");
        assert_eq!(event["phase"], "failed");
        assert_eq!(event["peerFingerprint"], "peer");
        assert_eq!(event["details"]["error"], "connection refused");
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM journal_events", [], |row| row.get::<_, i64>(0)).unwrap(), 1);
    }
}

#[cfg(test)]
mod remote_remove_tests {
    use super::take_remote_source;
    use crate::state::Source;
    use crate::vfs::{DirChild, VfsDriver, VfsEntry, VfsError};
    use crate::ws::protocol::{FilterSpec, SortSpec};
    use std::collections::HashMap;
    use std::sync::Arc;

    /// Minimal fake driver — remote sources never expose local paths.
    struct FakeRemoteDriver;
    impl VfsDriver for FakeRemoteDriver {
        fn as_any(&self) -> &dyn std::any::Any { self }
        fn list(&self, _path: &str, _sort: &SortSpec, _filter: Option<&FilterSpec>, _show_hidden: bool) -> Result<Vec<VfsEntry>, VfsError> { Ok(vec![]) }
        fn resolve_child(&self, _base: &str, _name: &str) -> String { String::new() }
        fn parent_path(&self, _path: &str) -> Option<String> { None }
        fn open_read(&self, _path: &str) -> Result<Box<dyn std::io::Read + Send>, VfsError> { Err(VfsError::NotSupported("fake".into())) }
        fn open_write(&self, _path: &str) -> Result<Box<dyn std::io::Write + Send>, VfsError> { Err(VfsError::NotSupported("fake".into())) }
        fn create_dir_all(&self, _path: &str) -> Result<(), VfsError> { Err(VfsError::NotSupported("fake".into())) }
        fn remove_file(&self, _path: &str) -> Result<(), VfsError> { Err(VfsError::NotSupported("fake".into())) }
        fn remove_dir_all(&self, _path: &str) -> Result<(), VfsError> { Err(VfsError::NotSupported("fake".into())) }
        fn exists(&self, _path: &str) -> bool { false }
        fn file_size(&self, _path: &str) -> Option<u64> { None }
        fn read_dir_entries(&self, _path: &str) -> Result<Vec<DirChild>, VfsError> { Err(VfsError::NotSupported("fake".into())) }
        fn read_chunk(&self, _path: &str, _offset: u64, _size: usize) -> Result<Vec<u8>, VfsError> { Err(VfsError::NotSupported("fake".into())) }
    }

    fn remote_source(id: &str, peer: &str) -> Source {
        Source {
            id: id.to_string(),
            name: format!("{id} @ {peer}"),
            kind: "remote".to_string(),
            supports: vec!["ListEntries".to_string()],
            root_path: String::new(),
            mounted: true,
            device_path: None,
            shadow: false,
            icon_name: Some("network-server".to_string()),
            sort_priority: 200,
            read_only: true,
            peer_id: Some(peer.to_string()),
        }
    }

    #[test]
    fn removing_one_source_leaves_siblings_and_their_drivers() {
        let mut sources = HashMap::new();
        let mut drivers = HashMap::new();
        for id in ["remote:fp:alpha", "remote:fp:beta", "remote:fp:gamma"] {
            sources.insert(id.to_string(), remote_source(id, "fp"));
            drivers.insert(id.to_string(), Arc::new(FakeRemoteDriver) as Arc<dyn VfsDriver>);
        }
        assert!(take_remote_source(&mut sources, &mut drivers, "remote:fp:alpha"));
        assert!(!sources.contains_key("remote:fp:alpha"));
        assert!(!drivers.contains_key("remote:fp:alpha"));
        assert_eq!(sources.len(), 2);
        assert_eq!(drivers.len(), 2);
        assert!(sources.contains_key("remote:fp:beta") && drivers.contains_key("remote:fp:beta"));
        assert!(sources.contains_key("remote:fp:gamma") && drivers.contains_key("remote:fp:gamma"));
    }

    #[test]
    fn unknown_or_non_remote_ids_are_rejected_without_changes() {
        let mut sources = HashMap::new();
        let mut drivers = HashMap::new();
        sources.insert("remote:fp:alpha".to_string(), remote_source("remote:fp:alpha", "fp"));
        drivers.insert("remote:fp:alpha".to_string(), Arc::new(FakeRemoteDriver) as Arc<dyn VfsDriver>);
        let mut local = remote_source("filesystem:/home", "fp");
        local.kind = "filesystem".to_string();
        sources.insert("filesystem:/home".to_string(), local);
        drivers.insert("filesystem:/home".to_string(), Arc::new(FakeRemoteDriver) as Arc<dyn VfsDriver>);

        assert!(!take_remote_source(&mut sources, &mut drivers, "remote:fp:missing"));
        assert!(!take_remote_source(&mut sources, &mut drivers, "filesystem:/home"));
        assert_eq!(sources.len(), 2);
        assert_eq!(drivers.len(), 2);

        // A remote source without a registered driver is rejected and kept.
        drivers.remove("remote:fp:alpha");
        assert!(!take_remote_source(&mut sources, &mut drivers, "remote:fp:alpha"));
        assert!(sources.contains_key("remote:fp:alpha"));
    }
}

#[cfg(test)]
mod remote_retire_tests {
    use super::{retire_candidates, unreachable_panels_on};
    use crate::state::{PanelStatus, Source};
    use crate::vfs::sftp::ConnectionHealth;
    use std::collections::HashMap;

    fn remote(id: &str, peer: &str) -> (String, Source) {
        (id.to_string(), Source {
            id: id.to_string(),
            name: id.to_string(),
            kind: "remote".to_string(),
            supports: vec![],
            root_path: String::new(),
            mounted: true,
            device_path: None,
            shadow: false,
            icon_name: None,
            sort_priority: 200,
            read_only: true,
            peer_id: Some(peer.to_string()),
        })
    }

    #[test]
    fn only_unhealthy_sources_of_that_peer_are_retired() {
        let sources: HashMap<String, Source> = [
            remote("remote:a:docs", "a"),
            remote("remote:a:media", "a"),
            remote("remote:a:photos", "a"),
            remote("remote:b:docs", "b"),
        ].into_iter().collect();
        let health = |id: &str| match id {
            "remote:a:docs" => Some(ConnectionHealth::Dead),
            "remote:a:media" => Some(ConnectionHealth::Reconnecting),
            "remote:a:photos" => Some(ConnectionHealth::Connected), // recovered meanwhile
            "remote:b:docs" => Some(ConnectionHealth::Dead),         // another peer
            _ => None,
        };
        assert_eq!(
            retire_candidates(&sources, health, "a"),
            vec!["remote:a:docs".to_string(), "remote:a:media".to_string()],
        );
    }

    #[test]
    fn sources_without_a_remote_driver_are_never_retired() {
        let sources: HashMap<String, Source> = [remote("remote:a:docs", "a")].into_iter().collect();
        assert!(retire_candidates(&sources, |_| None, "a").is_empty());
    }

    #[test]
    fn only_unreachable_panels_on_the_recovered_source_are_refreshed() {
        let panels = [
            ("left", "remote:a:docs", PanelStatus::Unreachable),
            ("left-tab-2", "remote:a:docs", PanelStatus::Unreachable),
            ("right", "remote:a:docs", PanelStatus::Ready),
            ("other", "remote:a:media", PanelStatus::Unreachable),
            ("loading", "remote:a:docs", PanelStatus::Loading),
        ];
        let found = unreachable_panels_on(
            panels.iter().map(|(id, source, status)| (*id, *source, status)),
            "remote:a:docs",
        );
        assert_eq!(found, vec!["left".to_string(), "left-tab-2".to_string()]);
    }
}
