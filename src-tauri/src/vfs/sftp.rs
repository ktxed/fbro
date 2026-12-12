//! Client-side SFTP driver for paired fbro peers.
//!
//! Each instance represents *one source on one peer* — i.e. a `Source` with
//! `kind == "remote"`. The driver owns:
//!  - a dedicated multi-thread tokio runtime that drives all russh I/O,
//!  - a long-lived **session supervisor** task that establishes,
//!    heartbeats, and reconnects the russh + SFTP session,
//!  - a `StatusBroadcaster` used to push `RemoteSourceStatus` events to
//!    the FE as the supervisor transitions between states.
//!
//! VfsDriver methods are synchronous. Each one acquires the session
//! state, clones the live `Arc<SftpSession>` if Ready (otherwise waits
//! briefly for the supervisor to recover or returns an `IOError`), and
//! `block_on`s a small async task on the dedicated runtime. That runtime
//! is separate from the main app runtime, so calling `block_on` from any
//! caller thread (including tokio blocking-pool threads) won't deadlock.
//!
//! v1 is read-only: writes / removes / renames return `NotSupported`.

use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::io::{self, Read, Write};
use std::net::SocketAddr;
use std::sync::{
    atomic::{AtomicU64, AtomicU8, Ordering},
    Arc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use russh::keys::PrivateKeyWithHashAlg;
use russh::ChannelId;
use russh_sftp::client::{Config as SftpClientConfig, SftpSession};
use serde::Deserialize;
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, Mutex, Notify};

use crate::remote::keys::{fingerprint_of, Identity};
use crate::vfs::{
    color_class_for_entry, format_mtime, icon_name_for_entry, DirChild, VfsDriver, VfsEntry,
    VfsError, VfsKind, VfsManifest, VfsManifestEntry, VfsManifestError, VfsManifestOptions,
    VfsManifestProgress, VfsTransferDigest,
};
use crate::ws::protocol::{FilterSpec, SortSpec};

/// Connection parameters baked in at driver construction.
pub struct SftpDriverConfig {
    pub host: String,
    pub port: u16,
    /// Username sent in SSH auth. The server ignores it — auth is by pubkey.
    pub user: String,
    /// Our local identity (signing key). Same key the embedded server
    /// advertises as its host key.
    pub identity: Arc<Identity>,
    /// Expected fingerprint of the remote host's pubkey. The client refuses
    /// the connection if the presented host key doesn't match — equivalent
    /// to a known_hosts pin tied to the paired peer's id.
    pub expected_peer_fp: String,
    /// SFTP path prefix that this driver scopes to. Always starts with `/`
    /// (e.g. `/source_id`). Empty / `/` means the virtual root.
    pub path_prefix: String,
    /// Source id used when emitting `RemoteSourceStatus` events. Empty
    /// string for tests / unattached usage.
    pub source_id: String,
    /// When false, connection setup only uses IPv4 socket addresses.
    pub allow_ipv6: bool,
    /// Negotiated from the remote fbro source metadata. When true this
    /// remote source can provide thumbnails generated on the peer.
    pub supports_thumbnails: bool,
    /// Negotiated from the remote fbro source metadata. When true this
    /// remote source can hash a tree locally on the peer and stream manifest
    /// status back to this client.
    pub supports_manifest: bool,
}

/// Heartbeat cadence: 10s, comfortably under russh's 60s
/// `inactivity_timeout`. Cheap (~20 bytes RTT for `canonicalize(".")`).
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);
/// Heartbeat watchdog: if a ping doesn't return in this much time the
/// session is considered dead.
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(5);
/// While a heartbeat has gone unanswered, probe again this soon instead of
/// waiting a full `HEARTBEAT_INTERVAL`, so a stall resolves quickly either way.
const UNRESPONSIVE_PROBE_INTERVAL: Duration = Duration::from_secs(3);
/// Consecutive unanswered heartbeats that cost us the session. The first one
/// only marks the source unresponsive; the session is kept.
const HEARTBEAT_MAX_MISSES: u32 = 2;
/// Default continuous unreachability (first missed heartbeat or failed connect
/// until a live session again) after which a source nothing is using is
/// declared dead and retired: the grey grace period. Configurable
/// (`general.remoteRetireIdleSeconds`); `None` never retires.
pub const DEFAULT_RETIRE_IDLE: Duration = Duration::from_secs(30);
/// The same, while a job (copy, Sync Bro) is reading from the source: long
/// transfers are worth waiting for, and resume afterwards. Configurable
/// (`general.remoteRetireBusySeconds`); `None` waits indefinitely.
pub const DEFAULT_RETIRE_BUSY: Duration = Duration::from_secs(300);

/// The wait that applies right now. Never retiring while idle means never,
/// whatever the busy wait says; a busy wait is never shorter than the idle one.
pub fn effective_retire_after(
    idle: Option<Duration>,
    busy: Option<Duration>,
    in_use: bool,
) -> Option<Duration> {
    let idle = idle?;
    if in_use {
        busy.map(|busy| busy.max(idle))
    } else {
        Some(idle)
    }
}
/// Upper bound for one connect attempt. Without it a blackholed host holds the
/// attempt for the OS TCP timeout, far past the retire threshold.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Maximum backoff between reconnect attempts. Cap rather than letting
/// it grow unboundedly — once we're at the cap we keep trying every
/// `RECONNECT_MAX_BACKOFF` indefinitely so the source can recover the
/// moment the peer comes back.
const RECONNECT_MAX_BACKOFF: Duration = Duration::from_secs(30);
/// How long a synchronous trait method will wait for the supervisor to
/// transition to Ready before giving up with `IOError("reconnecting")`.
/// Kept short so a navigation click in the UI doesn't hang.
const TRAIT_METHOD_WAIT: Duration = Duration::from_secs(3);
const SSH_CHANNEL_WINDOW_SIZE: u32 = 16 * 1024 * 1024;
const SFTP_CLIENT_MAX_PACKET_LEN: u32 = 1024 * 1024;
const SFTP_READ_CHUNK_SIZE: usize = 256 * 1024;
const SFTP_READ_AHEAD_CHUNKS: usize = 16;
const FBRO_INTEGRITY_ALGORITHM: &str = "blake3";
const REMOTE_MANIFEST_POLL_INTERVAL: Duration = Duration::from_millis(500);
const REMOTE_MANIFEST_STALE_TIMEOUT: Duration = Duration::from_secs(60);

thread_local! {
    static CURRENT_FILE_OP_JOB: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The health of `driver` when it is a mounted remote source that panels must
/// not use right now (not responding, reconnecting, dead). `None` for every
/// other driver and for a source that is connected or still making its first
/// connection.
pub fn unavailable_health(driver: &dyn VfsDriver) -> Option<ConnectionHealth> {
    let health = driver.as_any().downcast_ref::<SftpFsDriver>()?.health();
    (!health.allows_switch()).then_some(health)
}

/// Supervisor timing knobs. Production always uses `Default`; tests shorten them.
#[derive(Clone, Copy, Debug)]
pub struct SupervisorTimings {
    pub heartbeat_interval: Duration,
    pub heartbeat_timeout: Duration,
    pub unresponsive_probe_interval: Duration,
    pub max_missed_heartbeats: u32,
    /// Grace period for an unused source. `None`: never retire.
    pub retire_idle: Option<Duration>,
    /// Grace period while a job is using the source. `None`: wait indefinitely.
    pub retire_busy: Option<Duration>,
    pub connect_timeout: Duration,
}

impl Default for SupervisorTimings {
    fn default() -> Self {
        Self {
            heartbeat_interval: HEARTBEAT_INTERVAL,
            heartbeat_timeout: HEARTBEAT_TIMEOUT,
            unresponsive_probe_interval: UNRESPONSIVE_PROBE_INTERVAL,
            max_missed_heartbeats: HEARTBEAT_MAX_MISSES,
            retire_idle: Some(DEFAULT_RETIRE_IDLE),
            retire_busy: Some(DEFAULT_RETIRE_BUSY),
            connect_timeout: CONNECT_TIMEOUT,
        }
    }
}

/// Outcome of one heartbeat probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeartbeatVerdict {
    Healthy,
    /// First reply after at least one miss.
    Recovered,
    /// A miss, but the session is kept for now.
    Unresponsive,
    /// Too many consecutive misses: drop the session.
    Lost,
}

#[derive(Default)]
struct HeartbeatTracker {
    misses: u32,
}

impl HeartbeatTracker {
    fn record(&mut self, answered: bool, max_misses: u32) -> HeartbeatVerdict {
        if answered {
            let recovered = self.misses > 0;
            self.misses = 0;
            return if recovered { HeartbeatVerdict::Recovered } else { HeartbeatVerdict::Healthy };
        }
        self.misses += 1;
        if self.misses >= max_misses {
            self.misses = 0;
            HeartbeatVerdict::Lost
        } else {
            HeartbeatVerdict::Unresponsive
        }
    }

    fn missing(&self) -> bool {
        self.misses > 0
    }
}

/// How long the source has been continuously unreachable.
#[derive(Default)]
struct Outage {
    since: Option<Instant>,
}

impl Outage {
    fn begin(&mut self, now: Instant) {
        self.since.get_or_insert(now);
    }

    fn end(&mut self) {
        self.since = None;
    }

    /// When the outage turns fatal. `None` while there is no outage, or when
    /// retirement is switched off.
    fn deadline(&self, retire_after: Option<Duration>) -> Option<Instant> {
        self.since.zip(retire_after).map(|(since, after)| since + after)
    }

    fn expired(&self, now: Instant, retire_after: Option<Duration>) -> bool {
        self.deadline(retire_after).is_some_and(|deadline| now >= deadline)
    }
}

pub struct SftpFsDriver {
    /// Boxed in `Option` solely so `Drop` can move it out and call
    /// `shutdown_background()`. The default `Runtime::drop` is a *blocking*
    /// shutdown (it joins worker threads), which panics when the driver is
    /// dropped from inside another tokio runtime.
    runtime: Option<Runtime>,
    config: Arc<SftpDriverConfig>,
    state: Arc<DriverState>,
}

/// Shared state between the supervisor and trait methods.
struct DriverState {
    session: Mutex<SessionState>,
    /// Lock-free mirror of `session`, so synchronous callers (intent
    /// handlers deciding whether a panel may switch to this source) never
    /// wait on the async mutex. Written only through `set_session`.
    health: AtomicU8,
    /// Retire waits in milliseconds; 0 means never. Atomic so a settings
    /// change reaches drivers that are already mounted.
    retire_idle_ms: AtomicU64,
    retire_busy_ms: AtomicU64,
    /// Ids of the jobs currently using this source (`begin_file_op` until
    /// `end_file_op`), paused or not. Decides which retire wait applies.
    active_ops: std::sync::Mutex<std::collections::HashSet<String>>,
    /// Signaled when a job starts or ends, so a waiting supervisor re-evaluates
    /// its retire deadline at once.
    ops_changed: Notify,
    /// Wakes trait callers when the session transitions to Ready.
    on_ready: Notify,
    /// Signaled by trait methods when an operation failed with a
    /// connection-fatal error. The supervisor drops the session and
    /// transitions to Reconnecting.
    broken: Notify,
    /// Signaled by `force_reconnect()` or `ReconnectRemoteSource`
    /// intents to short-circuit the supervisor's backoff sleep.
    force_reconnect: Notify,
    /// Signaled in `Drop` so the supervisor task can exit cleanly. (The
    /// runtime is dropped anyway, but a clean exit means no log noise
    /// from canceled in-flight requests.)
    shutdown: Notify,
    /// Dedicated SFTP sessions for active local file-operation jobs. This
    /// lets the remote fbro see separate outgoing transfer jobs even when
    /// two local copy jobs read from the same mounted remote source.
    job_connections: Mutex<HashMap<String, Arc<Connection>>>,
    /// Stable identities for file operations, independent of their reconnecting sessions.
    transfer_tokens: Mutex<HashMap<String, String>>,
}

/// What the rest of the app may assume about a mounted remote source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionHealth {
    /// First connect attempt in flight. Trait calls wait briefly for it.
    Connecting = 0,
    /// Live session.
    Connected = 1,
    /// Session lost; waiting for the next reconnect attempt.
    Reconnecting = 2,
    /// The source stopped answering heartbeats but the session is not yet
    /// given up on. Not a transition of `SessionState`.
    Unresponsive = 4,
    /// Unreachable for the retire threshold; the source is about to be retired.
    Dead = 3,
}

impl ConnectionHealth {
    /// Whether a panel may be switched to this source. A source that is
    /// still making its first connection is allowed: listing waits for it.
    pub fn allows_switch(self) -> bool {
        matches!(self, Self::Connecting | Self::Connected)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Connecting => "connecting",
            Self::Connected => "connected",
            Self::Reconnecting => "reconnecting",
            Self::Unresponsive => "not responding",
            Self::Dead => "unreachable",
        }
    }

    /// The `RemoteSourceStatus.status` string for a state that is not healthy.
    /// A first connect in flight reports `reconnecting`, as the supervisor's
    /// opening event does. `None` for a live session.
    pub fn degraded_status(self) -> Option<&'static str> {
        match self {
            Self::Connected => None,
            Self::Connecting | Self::Reconnecting => Some("reconnecting"),
            Self::Unresponsive => Some("unresponsive"),
            Self::Dead => Some("dead"),
        }
    }

    /// Discriminants are explicit: they are what the lock-free mirror stores.
    fn to_u8(self) -> u8 {
        self as u8
    }

    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Connected,
            2 => Self::Reconnecting,
            3 => Self::Dead,
            4 => Self::Unresponsive,
            _ => Self::Connecting,
        }
    }
}

impl SessionState {
    fn health(&self) -> ConnectionHealth {
        match self {
            SessionState::Idle | SessionState::Connecting => ConnectionHealth::Connecting,
            SessionState::Ready { .. } => ConnectionHealth::Connected,
            SessionState::Reconnecting { .. } => ConnectionHealth::Reconnecting,
            SessionState::Dead { .. } => ConnectionHealth::Dead,
        }
    }
}

impl DriverState {
    fn in_use(&self) -> bool {
        !self.active_ops.lock().expect("active_ops poisoned").is_empty()
    }

    /// The retire wait for the source as it is used right now.
    fn retire_after(&self) -> Option<Duration> {
        let load = |ms: &AtomicU64| match ms.load(Ordering::SeqCst) {
            0 => None,
            ms => Some(Duration::from_millis(ms)),
        };
        effective_retire_after(load(&self.retire_idle_ms), load(&self.retire_busy_ms), self.in_use())
    }

    fn store_retire_after(&self, idle: Option<Duration>, busy: Option<Duration>) {
        let ms = |after: Option<Duration>| after.map_or(0, |after| (after.as_millis() as u64).max(1));
        self.retire_idle_ms.store(ms(idle), Ordering::SeqCst);
        self.retire_busy_ms.store(ms(busy), Ordering::SeqCst);
    }

    /// A session that is still `Ready` stopped answering heartbeats. Only a
    /// live session can become unresponsive.
    fn mark_unresponsive(&self) {
        let _ = self.health.compare_exchange(
            ConnectionHealth::Connected.to_u8(),
            ConnectionHealth::Unresponsive.to_u8(),
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
    }

    fn mark_responsive(&self) {
        let _ = self.health.compare_exchange(
            ConnectionHealth::Unresponsive.to_u8(),
            ConnectionHealth::Connected.to_u8(),
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
    }

    /// The only way to change `session`, so `health` cannot drift from it.
    fn set_session(&self, guard: &mut SessionState, next: SessionState) {
        self.health.store(next.health().to_u8(), Ordering::SeqCst);
        *guard = next;
    }
}

enum SessionState {
    /// First state. The supervisor moves us out of Idle on startup.
    Idle,
    /// A connect attempt is in flight.
    Connecting,
    /// We have a live session.
    Ready { conn: Arc<Connection> },
    /// We had a session (or initial connect failed) and we're waiting
    /// the configured backoff before the next attempt.
    Reconnecting { attempt: u32, next_at: Instant },
    /// Unused in v1 — kept so the state machine has somewhere terminal
    /// to land if a fatal/unrecoverable error is ever introduced (e.g.
    /// peer fingerprint mismatch). For now Reconnecting always retries.
    #[allow(dead_code)]
    Dead { reason: String },
}

struct Connection {
    /// Kept so the russh session stays alive — the SFTP subsystem is a
    /// channel inside it. Drop = clean disconnect.
    _handle: russh::client::Handle<ClientHandler>,
    sftp: Arc<SftpSession>,
}

// ─── Public broadcaster trait ─────────────────────────────────────────────────

/// Hook the caller passes in so the supervisor can push
/// `RemoteSourceStatus` events to the FE without owning the WS plumbing.
pub trait StatusBroadcaster: Send + Sync {
    fn emit(
        &self,
        source_id: &str,
        status: &str,
        message: Option<String>,
        next_retry_at: Option<u64>,
    );
}

/// No-op broadcaster for tests / detached usage.
pub struct NoopStatusBroadcaster;
impl StatusBroadcaster for NoopStatusBroadcaster {
    fn emit(&self, _: &str, _: &str, _: Option<String>, _: Option<u64>) {}
}

#[derive(Deserialize)]
struct RemoteDigestResponse {
    algorithm: String,
    size: u64,
    hash: String,
    complete: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteManifestStartResponse {
    job_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteManifestStatusResponse {
    done: bool,
    #[serde(default)]
    cancelled: bool,
    error: Option<String>,
    #[serde(default)]
    processed: usize,
    #[serde(default)]
    current_path: Option<String>,
    #[serde(default)]
    current_file_bytes_total: u64,
    #[serde(default)]
    current_file_bytes_hashed: u64,
    #[serde(default)]
    updated_at: u64,
    entries: Option<Vec<RemoteManifestEntry>>,
    errors: Option<Vec<RemoteManifestError>>,
}

#[derive(Deserialize)]
struct RemoteManifestEntry {
    path: String,
    size: u64,
    hash: String,
}

#[derive(Deserialize)]
struct RemoteManifestError {
    path: String,
    message: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RemoteSourceInfo {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub supports_thumbnails: bool,
    #[serde(default)]
    pub supports_manifest: bool,
}

// ─── Driver lifecycle ─────────────────────────────────────────────────────────

impl SftpFsDriver {
    pub fn peer_fingerprint(&self) -> &str {
        &self.config.expected_peer_fp
    }

    pub fn new(config: SftpDriverConfig, status: Arc<dyn StatusBroadcaster>) -> io::Result<Self> {
        Self::new_with_timings(config, status, SupervisorTimings::default())
    }

    pub fn new_with_timings(
        config: SftpDriverConfig,
        status: Arc<dyn StatusBroadcaster>,
        timings: SupervisorTimings,
    ) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("fbro-sftp")
            .build()?;
        let config = Arc::new(config);
        let state = Arc::new(DriverState {
            session: Mutex::new(SessionState::Idle),
            health: AtomicU8::new(ConnectionHealth::Connecting.to_u8()),
            retire_idle_ms: AtomicU64::new(0),
            retire_busy_ms: AtomicU64::new(0),
            active_ops: Default::default(),
            ops_changed: Notify::new(),
            on_ready: Notify::new(),
            broken: Notify::new(),
            force_reconnect: Notify::new(),
            shutdown: Notify::new(),
            job_connections: Mutex::new(HashMap::new()),
            transfer_tokens: Mutex::new(HashMap::new()),
        });
        state.store_retire_after(timings.retire_idle, timings.retire_busy);
        // Spawn the supervisor on the dedicated runtime so it stays alive
        // for the driver's lifetime. The runtime's `shutdown_background()`
        // (called from Drop) cancels it.
        {
            let config = config.clone();
            let state = state.clone();
            let status = status.clone();
            runtime.spawn(async move { supervisor(config, state, status, timings).await });
        }
        Ok(Self {
            runtime: Some(runtime),
            config,
            state,
        })
    }

    /// Change how long this source may stay unreachable before it is retired,
    /// when nothing is using it and while a job is (`None`: never / indefinitely).
    /// Takes effect the next time the supervisor decides.
    pub fn set_retire_after(&self, idle: Option<Duration>, busy: Option<Duration>) {
        self.state.store_retire_after(idle, busy);
        self.state.ops_changed.notify_waiters();
    }

    /// Whether a job is using this source right now.
    pub fn in_use(&self) -> bool {
        self.state.in_use()
    }

    /// Current connection health, readable from any thread without blocking.
    pub fn health(&self) -> ConnectionHealth {
        ConnectionHealth::from_u8(self.state.health.load(Ordering::SeqCst))
    }

    /// Force an immediate reconnect attempt, skipping any pending
    /// backoff. Called by `ReconnectRemoteSource` intent.
    pub fn force_reconnect(&self) {
        self.state.force_reconnect.notify_waiters();
    }

    pub fn list_fbro_sources(&self) -> Result<Vec<RemoteSourceInfo>, VfsError> {
        let response = self.block_on(async move {
            self.with_sftp(|sftp| async move {
                use tokio::io::AsyncReadExt;
                let mut file = sftp
                    .open_with_flags("/.fbro-sources.json", russh_sftp::protocol::OpenFlags::READ)
                    .await?;
                let mut data = Vec::new();
                file.read_to_end(&mut data).await?;
                Ok(data)
            })
            .await
        })?;
        serde_json::from_slice(&response)
            .map_err(|e| VfsError::IOError(format!("invalid fbro source metadata: {e}")))
    }

    pub fn remote_thumbnail(&self, path: &str, size: u32) -> Result<Vec<u8>, VfsError> {
        if !self.config.supports_thumbnails {
            return Err(VfsError::NotSupported(
                "remote source does not support thumbnails".to_string(),
            ));
        }
        let abs = self.absolute(path);
        let encoded_path = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(abs.as_bytes());
        let control_path = format!("/.fbro-thumbnail/{}/{encoded_path}", size.clamp(32, 512));
        self.block_on(async move {
            self.with_sftp(|sftp| async move {
                use tokio::io::AsyncReadExt;
                let mut file = sftp
                    .open_with_flags(&control_path, russh_sftp::protocol::OpenFlags::READ)
                    .await?;
                let mut data = Vec::new();
                file.read_to_end(&mut data).await?;
                Ok(data)
            })
            .await
        })
    }

    fn read_control_file(&self, path: String) -> Result<String, VfsError> {
        self.block_on(async move {
            self.with_sftp(|sftp| async move {
                use russh_sftp::protocol::OpenFlags;
                use tokio::io::AsyncReadExt;
                let mut file = sftp.open_with_flags(&path, OpenFlags::READ).await?;
                let mut body = String::new();
                file.read_to_string(&mut body).await?;
                drop(file);
                Ok(body)
            })
            .await
        })
    }

    /// Convert a VfsDriver-facing path into an SFTP absolute path with
    /// the configured prefix applied.
    fn absolute(&self, path: &str) -> String {
        let prefix = self.config.path_prefix.trim_end_matches('/');
        let suffix = path.trim_start_matches('/');
        match (prefix.is_empty(), suffix.is_empty()) {
            (true, true) => "/".to_string(),
            (true, false) => format!("/{suffix}"),
            (false, true) => prefix.to_string(),
            (false, false) => format!("{prefix}/{suffix}"),
        }
    }

    #[inline]
    fn rt(&self) -> &Runtime {
        self.runtime.as_ref().expect("runtime live until Drop")
    }

    fn block_on<F: Future>(&self, future: F) -> F::Output {
        if tokio::runtime::Handle::try_current().is_ok() {
            tokio::task::block_in_place(|| self.rt().block_on(future))
        } else {
            self.rt().block_on(future)
        }
    }

    /// Wait for the session to be Ready (or fail), then invoke `f` with
    /// the SFTP session handle. On a connection-fatal error from `f`,
    /// signal the supervisor and surface as `IOError("disconnected")`.
    async fn with_sftp<F, Fut, T>(&self, f: F) -> Result<T, VfsError>
    where
        F: FnOnce(Arc<SftpSession>) -> Fut,
        Fut: std::future::Future<Output = Result<T, russh_sftp::client::error::Error>>,
    {
        let job_id = current_file_op_job_id();
        let sftp = if let Some(job_id) = job_id.as_deref() {
            self.job_sftp(job_id).await?
        } else {
            self.shared_sftp().await?
        };

        let token = if let Some(job_id) = job_id.as_deref() {
            Some(self.transfer_token(job_id).await)
        } else {
            None
        };
        let result = async {
            if let Some(token) = token.as_deref() {
                if remote_transfer_cancelled(&sftp, token).await? {
                    return Ok(None);
                }
                mark_remote_transfer_context(&sftp, token).await?;
            }
            f(sftp.clone()).await.map(Some)
        }
        .await;
        match result {
            Ok(Some(v)) => Ok(v),
            Ok(None) => Err(VfsError::Cancelled),
            Err(e) => {
                if let Some(token) = token.as_deref() {
                    if remote_transfer_cancelled(&sftp, token)
                        .await
                        .unwrap_or(false)
                    {
                        return Err(VfsError::Cancelled);
                    }
                }
                if is_connection_fatal(&e) {
                    if let Some(job_id) = job_id {
                        self.drop_job_connection(&job_id).await;
                    } else {
                        self.state.broken.notify_waiters();
                    }
                    Err(VfsError::IOError(format!("disconnected: {e}")))
                } else {
                    Err(map_sftp_err(e))
                }
            }
        }
    }

    async fn shared_sftp(&self) -> Result<Arc<SftpSession>, VfsError> {
        let deadline = Instant::now() + TRAIT_METHOD_WAIT;
        Ok(loop {
            let need_kick;
            let immediate;
            {
                let g = self.state.session.lock().await;
                match &*g {
                    SessionState::Ready { conn } => {
                        immediate = Some(conn.sftp.clone());
                        need_kick = false;
                    }
                    SessionState::Idle => {
                        // First request — wake the supervisor to start
                        // connecting. The supervisor moves Idle → Connecting
                        // → Ready / Reconnecting on its own.
                        immediate = None;
                        need_kick = true;
                    }
                    SessionState::Connecting | SessionState::Reconnecting { .. } => {
                        immediate = None;
                        need_kick = false;
                    }
                    SessionState::Dead { reason } => {
                        return Err(VfsError::IOError(format!("dead: {reason}")));
                    }
                }
            }
            if let Some(s) = immediate {
                break s;
            }
            if need_kick {
                self.state.force_reconnect.notify_waiters();
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(VfsError::IOError("reconnecting…".to_string()));
            }
            let wait = deadline - now;
            // notify_waiters only signals tasks already awaiting; we
            // call notified() *before* checking state to avoid a missed
            // wakeup. The supervisor calls notify_waiters() on every
            // transition to Ready.
            let _ = tokio::time::timeout(wait, self.state.on_ready.notified()).await;
        })
    }

    async fn job_sftp(&self, job_id: &str) -> Result<Arc<SftpSession>, VfsError> {
        {
            let guard = self.state.job_connections.lock().await;
            if let Some(conn) = guard.get(job_id) {
                return Ok(conn.sftp.clone());
            }
        }

        let conn = Arc::new(connect(&self.config).await?);
        let mut guard = self.state.job_connections.lock().await;
        let conn = guard
            .entry(job_id.to_string())
            .or_insert_with(|| conn)
            .clone();
        Ok(conn.sftp.clone())
    }

    async fn transfer_token(&self, job_id: &str) -> String {
        self.state
            .transfer_tokens
            .lock()
            .await
            .entry(job_id.to_string())
            .or_insert_with(|| uuid::Uuid::new_v4().to_string())
            .clone()
    }

    async fn drop_job_connection(&self, job_id: &str) {
        let conn = {
            let mut guard = self.state.job_connections.lock().await;
            guard.remove(job_id)
        };
        if let Some(conn) = conn {
            let _ = conn.sftp.close().await;
        }
    }
}

impl Drop for SftpFsDriver {
    fn drop(&mut self) {
        self.state.shutdown.notify_waiters();
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_background();
        }
    }
}

// ─── Supervisor ───────────────────────────────────────────────────────────────

/// One connect attempt, bounded by `limit` so a blackholed peer cannot hold it
/// for the OS TCP timeout.
async fn connect_within(config: &SftpDriverConfig, limit: Duration) -> Result<Connection, VfsError> {
    match tokio::time::timeout(limit, connect(config)).await {
        Ok(result) => result,
        Err(_) => Err(VfsError::IOError(format!(
            "connect timed out after {}s",
            limit.as_secs().max(1)
        ))),
    }
}

/// Declare the source dead: terminal until the user forces a reconnect. The
/// owner of the source list retires it on seeing the `dead` status.
async fn declare_dead(
    config: &SftpDriverConfig,
    state: &DriverState,
    status: &Arc<dyn StatusBroadcaster>,
) {
    let seconds = state.retire_after().map_or(0, |after| after.as_secs());
    let reason = format!("unreachable for {seconds}s");
    let mut g = state.session.lock().await;
    state.set_session(&mut g, SessionState::Dead { reason: reason.clone() });
    drop(g);
    eprintln!("[sftp] {}: {reason}; declaring dead", config.source_id);
    status.emit(&config.source_id, "dead", Some(reason), None);
}

async fn supervisor(
    config: Arc<SftpDriverConfig>,
    state: Arc<DriverState>,
    status: Arc<dyn StatusBroadcaster>,
    timings: SupervisorTimings,
) {
    // Bootstrap: immediately try to connect (transitions through
    // Connecting on the way to Ready or Reconnecting).
    {
        let mut g = state.session.lock().await;
        state.set_session(&mut g, SessionState::Connecting);
    }
    status.emit(&config.source_id, "reconnecting", None, None);

    let mut heartbeat = HeartbeatTracker::default();
    let mut outage = Outage::default();

    loop {
        // Snapshot the current state. We hold the lock only long enough
        // to inspect — none of the actions below need to keep callers
        // waiting on a guard.
        enum Action {
            ConnectNow,
            HeartbeatAndWatch(Arc<SftpSession>),
            BackoffWait { wait: Duration, attempt: u32 },
            WaitForKick,
        }
        let action = {
            let g = state.session.lock().await;
            match &*g {
                SessionState::Idle => Action::WaitForKick,
                SessionState::Connecting => Action::ConnectNow,
                SessionState::Ready { conn } => Action::HeartbeatAndWatch(conn.sftp.clone()),
                SessionState::Reconnecting { attempt, next_at } => {
                    let wait = next_at
                        .checked_duration_since(Instant::now())
                        .unwrap_or(Duration::ZERO);
                    Action::BackoffWait {
                        wait,
                        attempt: *attempt,
                    }
                }
                SessionState::Dead { .. } => Action::WaitForKick,
            }
        };

        match action {
            Action::ConnectNow => {
                eprintln!(
                    "[sftp] {}: connecting to {}:{}",
                    config.source_id, config.host, config.port
                );
                match connect_within(&config, timings.connect_timeout).await {
                    Ok(conn) => {
                        heartbeat = HeartbeatTracker::default();
                        outage.end();
                        let mut g = state.session.lock().await;
                        state.set_session(&mut g, SessionState::Ready {
                            conn: Arc::new(conn),
                        });
                        drop(g);
                        state.on_ready.notify_waiters();
                        status.emit(&config.source_id, "connected", None, None);
                        eprintln!("[sftp] {}: connected", config.source_id);
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        eprintln!("[sftp] {}: initial connect failed: {msg}", config.source_id);
                        outage.begin(Instant::now());
                        if outage.expired(Instant::now(), state.retire_after()) {
                            declare_dead(&config, &state, &status).await;
                            continue;
                        }
                        let attempt = 1u32;
                        let next_at = Instant::now() + backoff_for(attempt);
                        let mut g = state.session.lock().await;
                        state.set_session(&mut g, SessionState::Reconnecting { attempt, next_at });
                        drop(g);
                        status.emit(
                            &config.source_id,
                            "reconnecting",
                            Some(msg),
                            Some(unix_millis_at(next_at)),
                        );
                    }
                }
            }
            Action::HeartbeatAndWatch(sftp) => {
                // After a miss, probe again soon: the stall either clears or
                // costs us the session quickly.
                let wait = if heartbeat.missing() {
                    timings.unresponsive_probe_interval
                } else {
                    timings.heartbeat_interval
                };
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {
                        let probe = tokio::time::timeout(
                            timings.heartbeat_timeout,
                            sftp.canonicalize("."),
                        ).await;
                        let answered = matches!(probe, Ok(Ok(_)));
                        match heartbeat.record(answered, timings.max_missed_heartbeats) {
                            HeartbeatVerdict::Healthy => {}
                            HeartbeatVerdict::Recovered => {
                                eprintln!("[sftp] {}: heartbeat answered again", config.source_id);
                                outage.end();
                                state.mark_responsive();
                                status.emit(&config.source_id, "connected", None, None);
                            }
                            HeartbeatVerdict::Unresponsive => {
                                eprintln!("[sftp] {}: heartbeat unanswered", config.source_id);
                                outage.begin(Instant::now());
                                state.mark_unresponsive();
                                status.emit(
                                    &config.source_id,
                                    "unresponsive",
                                    Some("no heartbeat reply".to_string()),
                                    None,
                                );
                            }
                            HeartbeatVerdict::Lost => {
                                eprintln!("[sftp] {}: heartbeat failed", config.source_id);
                                outage.begin(Instant::now());
                                let mut g = state.session.lock().await;
                                state.set_session(&mut g, SessionState::Reconnecting {
                                    attempt: 0,
                                    next_at: Instant::now(),
                                });
                                drop(g);
                                status.emit(
                                    &config.source_id,
                                    "disconnected",
                                    Some("heartbeat failed".to_string()),
                                    None,
                                );
                            }
                        }
                    }
                    _ = state.broken.notified() => {
                        eprintln!("[sftp] {}: session marked broken", config.source_id);
                        let mut g = state.session.lock().await;
                        if matches!(*g, SessionState::Ready { .. }) {
                            outage.begin(Instant::now());
                            state.set_session(&mut g, SessionState::Reconnecting {
                                attempt: 0,
                                next_at: Instant::now(),
                            });
                            drop(g);
                            status.emit(
                                &config.source_id,
                                "disconnected",
                                Some("session broken".to_string()),
                                None,
                            );
                        }
                    }
                    _ = state.force_reconnect.notified() => {
                        eprintln!(
                            "[sftp] {}: force-reconnect from Ready",
                            config.source_id
                        );
                        let mut g = state.session.lock().await;
                        state.set_session(&mut g, SessionState::Reconnecting {
                            attempt: 0,
                            next_at: Instant::now(),
                        });
                        drop(g);
                        status.emit(
                            &config.source_id,
                            "reconnecting",
                            Some("user requested".to_string()),
                            None,
                        );
                    }
                    _ = state.shutdown.notified() => return,
                }
            }
            Action::BackoffWait { wait, attempt } => {
                // Wake at the backoff, a forced reconnect, shutdown, or the
                // moment the outage reaches the retire threshold: waiting out
                // a 30 s backoff must not postpone retirement.
                let until_retire = outage
                    .deadline(state.retire_after())
                    .map(|deadline| deadline.saturating_duration_since(Instant::now()));
                let sleep_for = until_retire.map_or(wait, |left| left.min(wait));
                let mut recheck_only = false;
                tokio::select! {
                    _ = tokio::time::sleep(sleep_for) => {}
                    _ = state.force_reconnect.notified() => {
                        eprintln!(
                            "[sftp] {}: backoff skipped (user requested)",
                            config.source_id
                        );
                    }
                    // A job started or ended: the applicable wait changed.
                    _ = state.ops_changed.notified() => { recheck_only = true; }
                    _ = state.shutdown.notified() => return,
                }
                if outage.expired(Instant::now(), state.retire_after()) {
                    declare_dead(&config, &state, &status).await;
                    continue;
                }
                if recheck_only {
                    // Not time to reconnect yet; recompute the wait and deadline.
                    continue;
                }
                eprintln!(
                    "[sftp] {}: reconnect attempt {}",
                    config.source_id,
                    attempt + 1
                );
                let limit = outage
                    .deadline(state.retire_after())
                    .map(|deadline| deadline.saturating_duration_since(Instant::now()))
                    .map_or(timings.connect_timeout, |left| {
                        left.min(timings.connect_timeout).max(Duration::from_millis(1))
                    });
                match connect_within(&config, limit).await {
                    Ok(conn) => {
                        heartbeat = HeartbeatTracker::default();
                        outage.end();
                        let mut g = state.session.lock().await;
                        state.set_session(&mut g, SessionState::Ready {
                            conn: Arc::new(conn),
                        });
                        drop(g);
                        state.on_ready.notify_waiters();
                        status.emit(&config.source_id, "connected", None, None);
                        eprintln!("[sftp] {}: reconnected", config.source_id);
                    }
                    Err(e) => {
                        outage.begin(Instant::now());
                        let msg = e.to_string();
                        eprintln!(
                            "[sftp] {}: reconnect failed (attempt {}): {msg}",
                            config.source_id,
                            attempt.saturating_add(1)
                        );
                        if outage.expired(Instant::now(), state.retire_after()) {
                            declare_dead(&config, &state, &status).await;
                            continue;
                        }
                        let next_attempt = attempt.saturating_add(1);
                        let next_at = Instant::now() + backoff_for(next_attempt);
                        let mut g = state.session.lock().await;
                        state.set_session(&mut g, SessionState::Reconnecting {
                            attempt: next_attempt,
                            next_at,
                        });
                        drop(g);
                        status.emit(
                            &config.source_id,
                            "reconnecting",
                            Some(msg),
                            Some(unix_millis_at(next_at)),
                        );
                    }
                }
            }
            Action::WaitForKick => {
                tokio::select! {
                    _ = state.force_reconnect.notified() => {
                        // A manual reconnect from a dead source starts a fresh outage.
                        outage.end();
                        let mut g = state.session.lock().await;
                        state.set_session(&mut g, SessionState::Reconnecting {
                            attempt: 0,
                            next_at: Instant::now(),
                        });
                        drop(g);
                        status.emit(
                            &config.source_id,
                            "reconnecting",
                            Some("user requested".to_string()),
                            None,
                        );
                    }
                    _ = state.shutdown.notified() => return,
                }
            }
        }
    }
}

/// Exponential backoff: 1s, 2s, 4s, 8s, 16s, then capped at
/// `RECONNECT_MAX_BACKOFF` (30s).
fn backoff_for(attempt: u32) -> Duration {
    let secs = match attempt {
        0 | 1 => 1,
        2 => 2,
        3 => 4,
        4 => 8,
        5 => 16,
        _ => RECONNECT_MAX_BACKOFF.as_secs(),
    };
    Duration::from_secs(secs.min(RECONNECT_MAX_BACKOFF.as_secs()))
}

fn unix_millis_at(t: Instant) -> u64 {
    // Instant has no calendar mapping. Anchor against SystemTime::now()
    // by computing the duration to `t` and adding it to the wall clock.
    let now = Instant::now();
    let delta = t.saturating_duration_since(now);
    let wall = SystemTime::now() + delta;
    wall.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ─── Connect path ─────────────────────────────────────────────────────────────

async fn connect(config: &SftpDriverConfig) -> Result<Connection, VfsError> {
    let ssh_config = russh::client::Config {
        inactivity_timeout: Some(Duration::from_secs(60)),
        window_size: SSH_CHANNEL_WINDOW_SIZE,
        nodelay: true,
        ..Default::default()
    };
    let handler = ClientHandler {
        expected_fp: config.expected_peer_fp.clone(),
    };
    let endpoint = resolve_endpoint(&config.host, config.port, config.allow_ipv6).await?;
    let mut handle = russh::client::connect(Arc::new(ssh_config), endpoint, handler)
        .await
        .map_err(|e| VfsError::IOError(format!("ssh connect: {e}")))?;

    let seed = config.identity.signing.to_bytes();
    let private = russh::keys::ssh_key::private::Ed25519PrivateKey::from_bytes(&seed);
    let public = russh::keys::ssh_key::public::Ed25519PublicKey::from(&private);
    let keypair = russh::keys::ssh_key::private::Ed25519Keypair { public, private };
    let priv_key: russh::keys::PrivateKey = keypair.into();

    let auth = handle
        .authenticate_publickey(
            config.user.clone(),
            PrivateKeyWithHashAlg::new(Arc::new(priv_key), None),
        )
        .await
        .map_err(|e| VfsError::IOError(format!("ssh auth: {e}")))?;
    if !auth.success() {
        return Err(VfsError::PermissionDenied(
            "ssh pubkey auth rejected by peer".to_string(),
        ));
    }

    let channel = handle
        .channel_open_session()
        .await
        .map_err(|e| VfsError::IOError(format!("ssh channel: {e}")))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| VfsError::IOError(format!("sftp subsystem: {e}")))?;
    let sftp_config = SftpClientConfig {
        max_packet_len: SFTP_CLIENT_MAX_PACKET_LEN,
        ..Default::default()
    };
    let sftp = SftpSession::new_with_config(channel.into_stream(), sftp_config)
        .await
        .map_err(|e| VfsError::IOError(format!("sftp init: {e}")))?;

    Ok(Connection {
        _handle: handle,
        sftp: Arc::new(sftp),
    })
}

async fn resolve_endpoint(host: &str, port: u16, allow_ipv6: bool) -> Result<SocketAddr, VfsError> {
    let mut addrs = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| VfsError::IOError(format!("resolve {host}:{port}: {e}")))?;
    addrs
        .find(|addr| allow_ipv6 || addr.is_ipv4())
        .ok_or_else(|| {
            if allow_ipv6 {
                VfsError::IOError(format!("no address found for {host}:{port}"))
            } else {
                VfsError::IOError(format!("no IPv4 address found for {host}:{port}"))
            }
        })
}

// ─── client handler ──────────────────────────────────────────────────────────

struct ClientHandler {
    expected_fp: String,
}

impl russh::client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        use russh::keys::ssh_key::public::KeyData;
        // Pairing pins raw Ed25519 keys; SSH certificates are not a trust source.
        let russh::keys::PublicKeyOrCertificate::PublicKey {
            key: server_public_key,
            ..
        } = server_public_key
        else {
            return Ok(false);
        };
        let raw = match server_public_key.key_data() {
            KeyData::Ed25519(ed) => ed.0,
            _ => return Ok(false),
        };
        Ok(fingerprint_of(&raw) == self.expected_fp)
    }

    async fn data(
        &mut self,
        _channel: ChannelId,
        _data: &[u8],
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}

// ─── Error classification ─────────────────────────────────────────────────────

/// Decide whether an SFTP error means the underlying SSH session is
/// dead. Path-level statuses (`NoSuchFile`, `PermissionDenied`) are NOT
/// fatal — the session is healthy, the operation just failed. Anything
/// transport-level (IO, EOF, decode, timeout) tears down the session.
fn is_connection_fatal(err: &russh_sftp::client::error::Error) -> bool {
    use russh_sftp::client::error::Error as E;
    matches!(
        err,
        E::IO(_) | E::Timeout | E::UnexpectedPacket | E::UnexpectedBehavior(_) | E::Limited(_)
    )
}

fn map_sftp_err(e: russh_sftp::client::error::Error) -> VfsError {
    use russh_sftp::client::error::Error as E;
    match e {
        E::Status(s) => match s.status_code {
            russh_sftp::protocol::StatusCode::NoSuchFile => VfsError::NotFound(s.error_message),
            russh_sftp::protocol::StatusCode::PermissionDenied => {
                VfsError::PermissionDenied(s.error_message)
            }
            russh_sftp::protocol::StatusCode::OpUnsupported => {
                VfsError::NotSupported(s.error_message)
            }
            _ => VfsError::IOError(format!(
                "sftp status {:?}: {}",
                s.status_code, s.error_message
            )),
        },
        other => VfsError::IOError(format!("sftp: {other}")),
    }
}

fn current_file_op_job_id() -> Option<String> {
    CURRENT_FILE_OP_JOB.with(|slot| slot.borrow().clone())
}

async fn mark_remote_transfer_context(
    sftp: &SftpSession,
    token: &str,
) -> Result<(), russh_sftp::client::error::Error> {
    let path = format!("/.fbro-transfer-context/{token}");
    let file = sftp
        .open_with_flags(path, russh_sftp::protocol::OpenFlags::READ)
        .await?;
    drop(file);
    Ok(())
}

/// A missing status path means the peer predates cancellation propagation.
async fn remote_transfer_cancelled(
    sftp: &SftpSession,
    token: &str,
) -> Result<bool, russh_sftp::client::error::Error> {
    use russh_sftp::client::error::Error;
    use russh_sftp::protocol::{OpenFlags, StatusCode};
    use tokio::io::AsyncReadExt;
    let mut file = match sftp
        .open_with_flags(format!("/.fbro-transfer-status/{token}"), OpenFlags::READ)
        .await
    {
        Ok(file) => file,
        Err(Error::Status(status))
            if matches!(
                status.status_code,
                StatusCode::NoSuchFile | StatusCode::OpUnsupported
            ) =>
        {
            return Ok(false)
        }
        Err(error) => return Err(error),
    };
    let mut data = Vec::new();
    file.read_to_end(&mut data).await?;
    #[derive(Deserialize)]
    struct TransferStatus {
        cancelled: bool,
    }
    serde_json::from_slice::<TransferStatus>(&data)
        .map(|status| status.cancelled)
        .map_err(|error| Error::UnexpectedBehavior(format!("invalid transfer status: {error}")))
}

fn build_filter_regex(filter: Option<&FilterSpec>) -> Option<regex::Regex> {
    let filter = filter?;
    if filter.mode != "glob" || filter.value.trim().is_empty() {
        return None;
    }
    let regex_str = filter
        .value
        .split('|')
        .map(|part| {
            let part = part.trim();
            if part.contains('*') {
                let escaped: String =
                    part.chars()
                        .map(|ch| match ch {
                            '*' => ".*".to_string(),
                            '.' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$'
                            | '\\' => format!("\\{ch}"),
                            _ => ch.to_string(),
                        })
                        .collect();
                format!("^{escaped}$")
            } else {
                part.chars()
                    .map(|ch| match ch {
                        '.' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' | '|'
                        | '\\' | '*' => format!("\\{ch}"),
                        _ => ch.to_string(),
                    })
                    .collect()
            }
        })
        .collect::<Vec<String>>()
        .join("|");
    regex::RegexBuilder::new(&regex_str)
        .case_insensitive(true)
        .build()
        .ok()
}

fn sort_entries(entries: &mut [VfsEntry], sort: &SortSpec) {
    entries.sort_by(|a, b| {
        let a_dir = a.kind == VfsKind::Directory;
        let b_dir = b.kind == VfsKind::Directory;
        if a_dir != b_dir {
            return b_dir.cmp(&a_dir);
        }
        let ord = match sort.by.as_str() {
            "size" => a.size.unwrap_or(0).cmp(&b.size.unwrap_or(0)),
            "date" => a.mtime.cmp(&b.mtime),
            "kind" => {
                let ext = |e: &VfsEntry| -> String {
                    e.name
                        .rfind('.')
                        .map(|i| e.name[i + 1..].to_lowercase())
                        .unwrap_or_default()
                };
                ext(a).cmp(&ext(b))
            }
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        };
        if sort.order == "desc" {
            ord.reverse()
        } else {
            ord
        }
    });
}

// ─── VfsDriver impl ──────────────────────────────────────────────────────────

impl VfsDriver for SftpFsDriver {
    fn is_local(&self) -> bool {
        false
    }

    fn supports_thumbnails(&self) -> bool {
        self.config.supports_thumbnails
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn begin_file_op(&self, job_id: &str) {
        CURRENT_FILE_OP_JOB.with(|slot| {
            *slot.borrow_mut() = Some(job_id.to_string());
        });
        self.state
            .active_ops
            .lock()
            .expect("active_ops poisoned")
            .insert(job_id.to_string());
        self.state.ops_changed.notify_waiters();
    }

    fn end_file_op(&self, job_id: &str) {
        CURRENT_FILE_OP_JOB.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.as_deref() == Some(job_id) {
                *slot = None;
            }
        });
        self.block_on(async {
            self.drop_job_connection(job_id).await;
            self.state.transfer_tokens.lock().await.remove(job_id);
        });
        self.state
            .active_ops
            .lock()
            .expect("active_ops poisoned")
            .remove(job_id);
        // A source that just became unused may already be past its (shorter) idle wait.
        self.state.ops_changed.notify_waiters();
    }

    fn list(
        &self,
        path: &str,
        sort: &SortSpec,
        filter: Option<&FilterSpec>,
        show_hidden: bool,
    ) -> Result<Vec<VfsEntry>, VfsError> {
        let abs = self.absolute(path);
        let sort = sort.clone();
        let filter = filter.cloned();
        self.block_on(async move {
            self.with_sftp(|sftp| async move {
                let dir = sftp.read_dir(&abs).await?;
                let mut out: Vec<VfsEntry> = Vec::new();
                let filter_re = build_filter_regex(filter.as_ref());
                for entry in dir {
                    let name = entry.file_name();
                    if !show_hidden && name.starts_with('.') && name != ".." {
                        continue;
                    }
                    if let Some(re) = filter_re.as_ref() {
                        if !re.is_match(&name) {
                            continue;
                        }
                    }
                    let meta = entry.metadata();
                    let kind = if meta.is_dir() {
                        VfsKind::Directory
                    } else if meta.is_symlink() {
                        VfsKind::Symlink
                    } else {
                        VfsKind::File
                    };
                    let icon = icon_name_for_entry(&name, &kind);
                    let cc = color_class_for_entry(&name, &kind);
                    let mtime = meta.mtime.and_then(|secs| {
                        format_mtime(std::time::UNIX_EPOCH + Duration::from_secs(secs as u64))
                    });
                    out.push(VfsEntry {
                        name,
                        kind,
                        target_kind: None,
                        path_hint: None,
                        size: Some(meta.len()),
                        mtime,
                        btime: None,
                        // Intentionally None: SFTP exposes Unix mode bits
                        // (`0o100644` etc.) which don't match the
                        // `rwxrwxrwx` text format `file_ops::apply_file_attrs`
                        // parses. Returning the raw octal made copies of
                        // remote files land with `mode = 0` (unreadable).
                        // Leaving permissions unset lets the destination
                        // inherit the current process's umask — same
                        // behavior as `touch` (Shift+F4).
                        permissions: None,
                        icon_name: icon,
                        cc,
                        source_path: None,
                    });
                }
                sort_entries(&mut out, &sort);
                Ok(out)
            })
            .await
        })
    }

    fn resolve_child(&self, base: &str, name: &str) -> String {
        if base.is_empty() || base == "/" {
            return name.to_string();
        }
        if base.ends_with('/') {
            format!("{base}{name}")
        } else {
            format!("{base}/{name}")
        }
    }

    fn parent_path(&self, path: &str) -> Option<String> {
        let trimmed = path.trim_end_matches('/');
        if trimmed.is_empty() {
            return None;
        }
        let Some(idx) = trimmed.rfind('/') else {
            return Some(String::new());
        };
        Some(trimmed[..idx].to_string())
    }

    fn open_read(&self, path: &str) -> Result<Box<dyn Read + Send>, VfsError> {
        self.open_read_at(path, 0)
    }

    fn supports_read_at(&self) -> bool {
        true
    }

    fn open_read_at(&self, path: &str, offset: u64) -> Result<Box<dyn Read + Send>, VfsError> {
        let abs = self.absolute(path);
        let job_id = current_file_op_job_id();
        let transfer_token = job_id
            .as_deref()
            .map(|id| self.block_on(self.transfer_token(id)));
        let probe_abs = abs.clone();
        let (sftp, file_size) = self.block_on(async move {
            self.with_sftp(|sftp| async move {
                use russh_sftp::protocol::OpenFlags;
                let file = sftp.open_with_flags(&probe_abs, OpenFlags::READ).await?;
                let size = file.metadata().await?.len();
                drop(file);
                Ok((sftp, size))
            })
            .await
        })?;
        let (tx, rx) = mpsc::channel(SFTP_READ_AHEAD_CHUNKS * 2);
        self.rt().spawn(run_read_ahead(
            sftp,
            abs,
            offset,
            file_size,
            tx,
            transfer_token,
        ));
        Ok(Box::new(SftpReadStream {
            driver: SftpFsDriverRef(self as *const SftpFsDriver),
            rx,
            current: Vec::new(),
            current_pos: 0,
            done: false,
            job_id,
        }))
    }

    fn open_write(&self, _path: &str) -> Result<Box<dyn Write + Send>, VfsError> {
        Err(VfsError::NotSupported(
            "remote sources are read-only in v1".to_string(),
        ))
    }

    fn create_dir_all(&self, _path: &str) -> Result<(), VfsError> {
        Err(VfsError::NotSupported(String::new()))
    }
    fn remove_file(&self, _path: &str) -> Result<(), VfsError> {
        Err(VfsError::NotSupported(String::new()))
    }
    fn remove_dir_all(&self, _path: &str) -> Result<(), VfsError> {
        Err(VfsError::NotSupported(String::new()))
    }

    fn exists(&self, path: &str) -> bool {
        let abs = self.absolute(path);
        self.block_on(async move {
            self.with_sftp(|sftp| async move {
                Ok::<bool, russh_sftp::client::error::Error>(sftp.metadata(&abs).await.is_ok())
            })
            .await
        })
        .unwrap_or(false)
    }

    fn file_size(&self, path: &str) -> Option<u64> {
        let abs = self.absolute(path);
        self.block_on(async move {
            self.with_sftp(|sftp| async move {
                let meta = sftp.metadata(&abs).await?;
                Ok(meta.len())
            })
            .await
        })
        .ok()
    }

    fn read_dir_entries(&self, path: &str) -> Result<Vec<DirChild>, VfsError> {
        let abs = self.absolute(path);
        self.block_on(async move {
            self.with_sftp(|sftp| async move {
                let dir = sftp.read_dir(&abs).await?;
                Ok(dir
                    .into_iter()
                    .map(|e| {
                        let meta = e.metadata();
                        DirChild {
                            name: e.file_name(),
                            is_dir: meta.is_dir(),
                            is_symlink: false,
                            size: meta.len(),
                            mtime: meta.mtime.map(|s| s as u64),
                            // See `list()` — leave permissions unset on
                            // remote sources so copies inherit the local
                            // umask rather than getting chmod'd to 0.
                            permissions: None,
                        }
                    })
                    .collect())
            })
            .await
        })
    }

    fn read_chunk(&self, path: &str, offset: u64, size: usize) -> Result<Vec<u8>, VfsError> {
        let abs = self.absolute(path);
        self.block_on(async move {
            self.with_sftp(|sftp| async move {
                use russh_sftp::protocol::OpenFlags;
                use tokio::io::{AsyncReadExt, AsyncSeekExt};
                let mut file = sftp.open_with_flags(&abs, OpenFlags::READ).await?;
                file.seek(std::io::SeekFrom::Start(offset)).await?;
                let mut buf = vec![0u8; size];
                let mut filled = 0;
                while filled < size {
                    let n = file.read(&mut buf[filled..]).await?;
                    if n == 0 {
                        break;
                    }
                    filled += n;
                }
                buf.truncate(filled);
                drop(file);
                Ok(buf)
            })
            .await
        })
    }

    fn transfer_digest(
        &self,
        job_id: &str,
        path: &str,
    ) -> Result<Option<VfsTransferDigest>, VfsError> {
        if !job_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
        {
            return Err(VfsError::IOError("invalid job id".to_string()));
        }
        let abs = self.absolute(path);
        let encoded_path = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(abs.as_bytes());
        let token = self.block_on(self.transfer_token(job_id));
        let control_path = format!("/.fbro-integrity/result/{token}/{encoded_path}");
        let response = self.block_on(async move {
            self.with_sftp(|sftp| async move {
                use russh_sftp::protocol::OpenFlags;
                use tokio::io::AsyncReadExt;
                let mut file = sftp.open_with_flags(&control_path, OpenFlags::READ).await?;
                let mut body = String::new();
                file.read_to_string(&mut body).await?;
                drop(file);
                Ok(body)
            })
            .await
        })?;
        let parsed: RemoteDigestResponse =
            serde_json::from_str(&response).map_err(|e| VfsError::IOError(e.to_string()))?;
        if !parsed.complete {
            return Err(VfsError::IOError(format!(
                "remote {FBRO_INTEGRITY_ALGORITHM} digest is incomplete"
            )));
        }
        if parsed.algorithm != FBRO_INTEGRITY_ALGORITHM {
            return Err(VfsError::IOError(format!(
                "unsupported remote digest algorithm {}",
                parsed.algorithm
            )));
        }
        Ok(Some(VfsTransferDigest {
            algorithm: parsed.algorithm,
            size: parsed.size,
            hash: parsed.hash,
        }))
    }

    fn file_digest(&self, path: &str) -> Result<Option<VfsTransferDigest>, VfsError> {
        let abs = self.absolute(path);
        let encoded_path = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(abs.as_bytes());
        let control_path = format!("/.fbro-integrity/file/{encoded_path}");
        let response = self.block_on(async move {
            self.with_sftp(|sftp| async move {
                use russh_sftp::protocol::OpenFlags;
                use tokio::io::AsyncReadExt;
                let mut file = sftp.open_with_flags(&control_path, OpenFlags::READ).await?;
                let mut body = String::new();
                file.read_to_string(&mut body).await?;
                drop(file);
                Ok(body)
            })
            .await
        })?;
        let parsed: RemoteDigestResponse =
            serde_json::from_str(&response).map_err(|e| VfsError::IOError(e.to_string()))?;
        if !parsed.complete {
            return Err(VfsError::IOError(format!(
                "remote {FBRO_INTEGRITY_ALGORITHM} digest is incomplete"
            )));
        }
        if parsed.algorithm != FBRO_INTEGRITY_ALGORITHM {
            return Err(VfsError::IOError(format!(
                "unsupported remote digest algorithm {}",
                parsed.algorithm
            )));
        }
        Ok(Some(VfsTransferDigest {
            algorithm: parsed.algorithm,
            size: parsed.size,
            hash: parsed.hash,
        }))
    }

    fn remote_manifest(
        &self,
        path: &str,
        options: &VfsManifestOptions<'_>,
    ) -> Result<Option<VfsManifest>, VfsError> {
        if !self.config.supports_manifest {
            return Ok(None);
        }
        let abs = self.absolute(path);
        let encoded_path = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(abs.as_bytes());
        let start_path = format!("/.fbro-manifest/start/{encoded_path}");
        if let Some(progress) = options.progress {
            progress(VfsManifestProgress {
                processed: 0,
                current_path: None,
                current_file_bytes_total: 0,
                current_file_bytes_hashed: 0,
                remote: true,
            });
        }
        let response = match self.read_control_file(start_path) {
            Ok(response) => response,
            Err(VfsError::NotFound(_) | VfsError::NotSupported(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let started: RemoteManifestStartResponse =
            serde_json::from_str(&response).map_err(|e| VfsError::IOError(e.to_string()))?;
        if !started
            .job_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
        {
            return Err(VfsError::IOError(
                "remote manifest returned invalid job id".to_string(),
            ));
        }

        let mut first_poll = true;
        let mut last_status_change = Instant::now();
        let mut last_updated_at = 0u64;
        let mut last_processed = 0usize;
        let mut last_current_path: Option<String> = None;
        let mut last_current_file_bytes_total = 0u64;
        let mut last_current_file_bytes_hashed = 0u64;
        loop {
            if first_poll {
                first_poll = false;
            } else if sleep_with_cancel(options.cancel, REMOTE_MANIFEST_POLL_INTERVAL) {
                let cancel_path = format!("/.fbro-manifest/cancel/{}", started.job_id);
                let _ = self.read_control_file(cancel_path);
                return Err(VfsError::IOError("Cancelled".to_string()));
            }
            if options.cancel.load(Ordering::SeqCst) {
                let cancel_path = format!("/.fbro-manifest/cancel/{}", started.job_id);
                let _ = self.read_control_file(cancel_path);
                return Err(VfsError::IOError("Cancelled".to_string()));
            }
            let status_path = format!("/.fbro-manifest/status/{}", started.job_id);
            let response = self.read_control_file(status_path)?;
            let status: RemoteManifestStatusResponse =
                serde_json::from_str(&response).map_err(|e| VfsError::IOError(e.to_string()))?;
            if status.cancelled {
                return Err(VfsError::IOError("Cancelled".to_string()));
            }
            if status.updated_at != last_updated_at
                || status.processed != last_processed
                || status.current_path != last_current_path
                || status.current_file_bytes_total != last_current_file_bytes_total
                || status.current_file_bytes_hashed != last_current_file_bytes_hashed
            {
                last_status_change = Instant::now();
                last_updated_at = status.updated_at;
                last_processed = status.processed;
                last_current_path = status.current_path.clone();
                last_current_file_bytes_total = status.current_file_bytes_total;
                last_current_file_bytes_hashed = status.current_file_bytes_hashed;
            } else if !status.done && last_status_change.elapsed() >= REMOTE_MANIFEST_STALE_TIMEOUT
            {
                let cancel_path = format!("/.fbro-manifest/cancel/{}", started.job_id);
                let _ = self.read_control_file(cancel_path);
                return Err(VfsError::IOError(format!(
                    "remote manifest stale for {}s",
                    REMOTE_MANIFEST_STALE_TIMEOUT.as_secs()
                )));
            }
            if let Some(progress) = options.progress {
                progress(VfsManifestProgress {
                    processed: status.processed,
                    current_path: status.current_path.clone(),
                    current_file_bytes_total: status.current_file_bytes_total,
                    current_file_bytes_hashed: status.current_file_bytes_hashed,
                    remote: true,
                });
            }
            if !status.done {
                continue;
            }
            if let Some(error) = status.error {
                return Err(VfsError::IOError(error));
            }
            let mut entries = status
                .entries
                .unwrap_or_default()
                .into_iter()
                .map(|entry| VfsManifestEntry {
                    path: entry.path,
                    size: entry.size,
                    hash: entry.hash,
                })
                .collect::<Vec<_>>();
            let mut errors = status
                .errors
                .unwrap_or_default()
                .into_iter()
                .map(|error| VfsManifestError {
                    path: error.path,
                    message: error.message,
                })
                .collect::<Vec<_>>();
            entries.sort_by(|a, b| a.path.cmp(&b.path));
            errors.sort_by(|a, b| a.path.cmp(&b.path));
            return Ok(Some(VfsManifest { entries, errors }));
        }
    }
}

fn sleep_with_cancel(cancel: &std::sync::atomic::AtomicBool, duration: Duration) -> bool {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        if cancel.load(Ordering::SeqCst) {
            return true;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(remaining.min(Duration::from_millis(100)));
    }
    cancel.load(Ordering::SeqCst)
}

// ─── Streaming Read adapter ──────────────────────────────────────────────────

/// Raw pointer back to the driver so `open_read` can return a sync `Read`
/// adapter without an awkward Arc-self lifetime. The driver lives in
/// `state.drivers` as `Arc<dyn VfsDriver>` for the entire mount lifetime;
/// `Box<dyn Read>` instances returned by `open_read` are consumed by a
/// single copy job and dropped well before the source is unmounted.
#[derive(Copy, Clone)]
struct SftpFsDriverRef(*const SftpFsDriver);
unsafe impl Send for SftpFsDriverRef {}

struct SftpReadStream {
    driver: SftpFsDriverRef,
    rx: mpsc::Receiver<Result<Vec<u8>, VfsError>>,
    current: Vec<u8>,
    current_pos: usize,
    done: bool,
    job_id: Option<String>,
}

impl SftpReadStream {
    fn mark_broken(&self) {
        // SAFETY: see SftpFsDriverRef doc — driver outlives the reader.
        let driver: &SftpFsDriver = unsafe { &*self.driver.0 };
        if let Some(job_id) = self.job_id.as_deref() {
            driver.block_on(driver.drop_job_connection(job_id));
        } else {
            driver.state.broken.notify_waiters();
        }
    }
}

impl Read for SftpReadStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }

        if self.current_pos >= self.current.len() {
            self.current.clear();
            self.current_pos = 0;
            // SAFETY: see SftpFsDriverRef doc — driver outlives the reader.
            let driver: &SftpFsDriver = unsafe { &*self.driver.0 };
            match driver.block_on(self.rx.recv()) {
                Some(Ok(chunk)) if !chunk.is_empty() => {
                    self.current = chunk;
                }
                Some(Ok(_)) | None => {
                    self.done = true;
                    return Ok(0);
                }
                Some(Err(e)) => {
                    self.done = true;
                    if !matches!(e, VfsError::Cancelled) {
                        self.mark_broken();
                    }
                    return Err(io::Error::new(io::ErrorKind::Other, e));
                }
            }
        }

        let available = self.current.len().saturating_sub(self.current_pos);
        let n = available.min(buf.len());
        buf[..n].copy_from_slice(&self.current[self.current_pos..self.current_pos + n]);
        self.current_pos += n;
        Ok(n)
    }
}

struct ReadWork {
    seq: u64,
    offset: u64,
    len: usize,
}

enum ReadAheadResult {
    Chunk {
        worker_idx: usize,
        seq: u64,
        data: Vec<u8>,
    },
    Error(String),
}

async fn run_read_ahead(
    sftp: Arc<SftpSession>,
    abs: String,
    start_offset: u64,
    file_size: u64,
    out_tx: mpsc::Sender<Result<Vec<u8>, VfsError>>,
    transfer_token: Option<String>,
) {
    if file_size == 0 || start_offset >= file_size {
        return;
    }

    let remaining = file_size - start_offset;
    let total_chunks = (remaining + SFTP_READ_CHUNK_SIZE as u64 - 1) / SFTP_READ_CHUNK_SIZE as u64;
    let worker_count = SFTP_READ_AHEAD_CHUNKS.min(total_chunks as usize).max(1);
    let (result_tx, mut result_rx) = mpsc::channel::<ReadAheadResult>(worker_count * 2);
    let mut work_txs = Vec::with_capacity(worker_count);

    let mut workers = tokio::task::JoinSet::new();
    for worker_idx in 0..worker_count {
        let (work_tx, work_rx) = mpsc::channel::<ReadWork>(1);
        work_txs.push(work_tx);
        let worker_sftp = sftp.clone();
        let worker_abs = abs.clone();
        let worker_result_tx = result_tx.clone();
        workers.spawn(async move {
            read_ahead_worker(
                worker_idx,
                worker_sftp,
                worker_abs,
                work_rx,
                worker_result_tx,
            )
            .await;
        });
    }
    drop(result_tx);

    let mut next_dispatch_seq = 0u64;
    let mut next_emit_seq = 0u64;
    let mut pending = BTreeMap::<u64, Vec<u8>>::new();

    for worker_idx in 0..worker_count {
        if next_dispatch_seq >= total_chunks {
            break;
        }
        if !dispatch_read_work(
            &work_txs[worker_idx],
            next_dispatch_seq,
            start_offset,
            file_size,
            &mut next_dispatch_seq,
        )
        .await
        {
            let _ = out_tx
                .send(Err(VfsError::IOError(
                    "read-ahead worker closed before dispatch".to_string(),
                )))
                .await;
            return;
        }
    }

    while next_emit_seq < total_chunks {
        let result = tokio::select! {
            _ = out_tx.closed() => return,
            result = result_rx.recv() => result,
        };
        let Some(result) = result else {
            let _ = out_tx
                .send(Err(VfsError::IOError(
                    "read-ahead workers stopped before transfer completed".to_string(),
                )))
                .await;
            return;
        };
        match result {
            ReadAheadResult::Chunk {
                worker_idx,
                seq,
                data,
            } => {
                pending.insert(seq, data);
                if next_dispatch_seq < total_chunks {
                    if !dispatch_read_work(
                        &work_txs[worker_idx],
                        next_dispatch_seq,
                        start_offset,
                        file_size,
                        &mut next_dispatch_seq,
                    )
                    .await
                    {
                        let _ = out_tx
                            .send(Err(VfsError::IOError(
                                "read-ahead worker closed before dispatch".to_string(),
                            )))
                            .await;
                        return;
                    }
                }
            }
            ReadAheadResult::Error(e) => {
                let cancelled = if let Some(token) = transfer_token.as_deref() {
                    remote_transfer_cancelled(&sftp, token)
                        .await
                        .unwrap_or(false)
                } else {
                    false
                };
                workers.abort_all();
                while workers.join_next().await.is_some() {}
                let error = if cancelled {
                    VfsError::Cancelled
                } else {
                    VfsError::IOError(e)
                };
                let _ = out_tx.send(Err(error)).await;
                return;
            }
        }

        while let Some(data) = pending.remove(&next_emit_seq) {
            if out_tx.send(Ok(data)).await.is_err() {
                return;
            }
            next_emit_seq += 1;
        }
    }
}

async fn dispatch_read_work(
    work_tx: &mpsc::Sender<ReadWork>,
    seq: u64,
    start_offset: u64,
    file_size: u64,
    next_dispatch_seq: &mut u64,
) -> bool {
    let offset = start_offset + seq * SFTP_READ_CHUNK_SIZE as u64;
    let remaining = file_size.saturating_sub(offset);
    let len = remaining.min(SFTP_READ_CHUNK_SIZE as u64) as usize;
    if work_tx.send(ReadWork { seq, offset, len }).await.is_err() {
        return false;
    }
    *next_dispatch_seq += 1;
    true
}

async fn read_ahead_worker(
    worker_idx: usize,
    sftp: Arc<SftpSession>,
    abs: String,
    mut work_rx: mpsc::Receiver<ReadWork>,
    result_tx: mpsc::Sender<ReadAheadResult>,
) {
    use russh_sftp::protocol::OpenFlags;
    use tokio::io::{AsyncReadExt, AsyncSeekExt};

    let mut file = match sftp.open_with_flags(&abs, OpenFlags::READ).await {
        Ok(file) => file,
        Err(e) => {
            let _ = result_tx
                .send(ReadAheadResult::Error(format!("open {abs}: {e}")))
                .await;
            return;
        }
    };

    while let Some(work) = work_rx.recv().await {
        if let Err(e) = file.seek(std::io::SeekFrom::Start(work.offset)).await {
            let _ = result_tx
                .send(ReadAheadResult::Error(format!("seek {abs}: {e}")))
                .await;
            return;
        }

        let mut data = vec![0u8; work.len];
        let mut filled = 0usize;
        while filled < work.len {
            match file.read(&mut data[filled..]).await {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) => {
                    let _ = result_tx
                        .send(ReadAheadResult::Error(format!("read {abs}: {e}")))
                        .await;
                    return;
                }
            }
        }
        if filled < work.len {
            let _ = result_tx
                .send(ReadAheadResult::Error(format!(
                    "read {abs}: unexpected EOF at offset {}",
                    work.offset + filled as u64
                )))
                .await;
            return;
        }
        if result_tx
            .send(ReadAheadResult::Chunk {
                worker_idx,
                seq: work.seq,
                data,
            })
            .await
            .is_err()
        {
            return;
        }
    }
}

impl Drop for SftpReadStream {
    fn drop(&mut self) {
        self.rx.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host_private_key(seed: [u8; 32]) -> russh::keys::PrivateKey {
        use russh::keys::ssh_key::private::{Ed25519Keypair, Ed25519PrivateKey};
        let private = Ed25519PrivateKey::from_bytes(&seed);
        Ed25519Keypair {
            public: (&private).into(),
            private,
        }
        .into()
    }

    fn bare_driver_state() -> DriverState {
        DriverState {
            session: Mutex::new(SessionState::Idle),
            health: AtomicU8::new(ConnectionHealth::Connecting.to_u8()),
            retire_idle_ms: AtomicU64::new(0),
            retire_busy_ms: AtomicU64::new(0),
            active_ops: Default::default(),
            ops_changed: Notify::new(),
            on_ready: Notify::new(),
            broken: Notify::new(),
            force_reconnect: Notify::new(),
            shutdown: Notify::new(),
            job_connections: Mutex::new(HashMap::new()),
            transfer_tokens: Mutex::new(HashMap::new()),
        }
    }

    #[tokio::test]
    async fn health_mirror_follows_every_session_transition() {
        let state = bare_driver_state();
        let health = || ConnectionHealth::from_u8(state.health.load(Ordering::SeqCst));
        let mut guard = state.session.lock().await;
        assert_eq!(health(), ConnectionHealth::Connecting);

        let lost = SessionState::Reconnecting { attempt: 1, next_at: Instant::now() };
        state.set_session(&mut guard, lost);
        assert_eq!(health(), ConnectionHealth::Reconnecting);
        assert!(matches!(*guard, SessionState::Reconnecting { .. }));

        state.set_session(&mut guard, SessionState::Connecting);
        assert_eq!(health(), ConnectionHealth::Connecting);

        state.set_session(&mut guard, SessionState::Dead { reason: "x".into() });
        assert_eq!(health(), ConnectionHealth::Dead);
    }

    #[test]
    fn first_missed_heartbeat_is_unresponsive_and_the_second_loses_the_session() {
        let mut tracker = HeartbeatTracker::default();
        assert_eq!(tracker.record(true, 2), HeartbeatVerdict::Healthy);
        assert_eq!(tracker.record(false, 2), HeartbeatVerdict::Unresponsive);
        assert!(tracker.missing());
        assert_eq!(tracker.record(false, 2), HeartbeatVerdict::Lost);
        assert!(!tracker.missing(), "a lost session starts the next one clean");
    }

    #[test]
    fn an_answered_heartbeat_after_a_miss_recovers_once() {
        let mut tracker = HeartbeatTracker::default();
        assert_eq!(tracker.record(false, 2), HeartbeatVerdict::Unresponsive);
        assert_eq!(tracker.record(true, 2), HeartbeatVerdict::Recovered);
        assert_eq!(tracker.record(true, 2), HeartbeatVerdict::Healthy);
        // The miss counter restarted: one more miss is only unresponsive again.
        assert_eq!(tracker.record(false, 2), HeartbeatVerdict::Unresponsive);
    }

    #[test]
    fn outage_clock_starts_once_and_expires_at_the_threshold() {
        let after = Some(Duration::from_secs(60));
        let start = Instant::now();
        let mut outage = Outage::default();
        assert!(!outage.expired(start + Duration::from_secs(120), after), "no outage, nothing to expire");
        outage.begin(start);
        outage.begin(start + Duration::from_secs(30)); // later failures keep the first start
        assert_eq!(outage.deadline(after), Some(start + Duration::from_secs(60)));
        assert!(!outage.expired(start + Duration::from_secs(59), after));
        assert!(outage.expired(start + Duration::from_secs(60), after));
        assert!(
            !outage.expired(start + Duration::from_secs(86_400), None),
            "with retirement off an outage never expires"
        );
        assert_eq!(outage.deadline(None), None);
        outage.end();
        assert!(!outage.expired(start + Duration::from_secs(120), after));
    }

    #[tokio::test]
    async fn unresponsive_applies_only_to_a_live_session_and_clears_when_it_answers() {
        let state = bare_driver_state();
        let health = || ConnectionHealth::from_u8(state.health.load(Ordering::SeqCst));
        state.mark_unresponsive();
        assert_eq!(health(), ConnectionHealth::Connecting, "a source still connecting is not unresponsive");

        let mut guard = state.session.lock().await;
        let conn_less = SessionState::Reconnecting { attempt: 1, next_at: Instant::now() };
        state.set_session(&mut guard, conn_less);
        state.mark_unresponsive();
        assert_eq!(health(), ConnectionHealth::Reconnecting);
        drop(guard);

        state.health.store(ConnectionHealth::Connected.to_u8(), Ordering::SeqCst);
        state.mark_unresponsive();
        assert_eq!(health(), ConnectionHealth::Unresponsive);
        assert!(!health().allows_switch());
        assert_eq!(health().degraded_status(), Some("unresponsive"));
        state.mark_responsive();
        assert_eq!(health(), ConnectionHealth::Connected);
    }

    #[derive(Default)]
    struct RecordingBroadcaster(std::sync::Mutex<Vec<String>>);
    impl StatusBroadcaster for RecordingBroadcaster {
        fn emit(&self, _: &str, status: &str, _: Option<String>, _: Option<u64>) {
            self.0.lock().unwrap().push(status.to_string());
        }
    }

    fn unreachable_driver(
        status: Arc<RecordingBroadcaster>,
        idle: Option<Duration>,
        busy: Option<Duration>,
    ) -> SftpFsDriver {
        let identity = Arc::new(Identity {
            signing: ed25519_dalek::SigningKey::from_bytes(&[0u8; 32]),
            fingerprint: "fp".to_string(),
        });
        SftpFsDriver::new_with_timings(
            SftpDriverConfig {
                host: "127.0.0.1".to_string(),
                port: 1, // loopback refuses immediately
                user: "fbro".to_string(),
                identity,
                expected_peer_fp: "abc".to_string(),
                path_prefix: "/src".to_string(),
                source_id: "remote:abc:src".to_string(),
                allow_ipv6: false,
                supports_thumbnails: false,
                supports_manifest: false,
            },
            status,
            SupervisorTimings { retire_idle: idle, retire_busy: busy, ..SupervisorTimings::default() },
        )
        .expect("driver")
    }

    async fn wait_for_health(driver: &SftpFsDriver, wanted: ConnectionHealth) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while driver.health() != wanted {
            assert!(Instant::now() < deadline, "never reached {wanted:?}, stuck at {:?}", driver.health());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn the_retire_waits_can_change_after_the_driver_is_mounted() {
        let status = Arc::new(RecordingBroadcaster::default());
        let hour = Some(Duration::from_secs(3600));
        // Starts with waits far beyond the test, so it cannot retire yet.
        let driver = unreachable_driver(status.clone(), hour, hour);
        wait_for_health(&driver, ConnectionHealth::Reconnecting).await;
        assert!(!status.0.lock().unwrap().iter().any(|s| s == "dead"));

        driver.set_retire_after(Some(Duration::from_millis(50)), hour);
        wait_for_health(&driver, ConnectionHealth::Dead).await;

        // `None` turns retirement off: after a kick it keeps reconnecting.
        driver.set_retire_after(None, None);
        driver.force_reconnect();
        wait_for_health(&driver, ConnectionHealth::Reconnecting).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_ne!(driver.health(), ConnectionHealth::Dead);
    }

    #[tokio::test]
    async fn only_a_remote_source_that_is_down_is_reported_unavailable() {
        use crate::vfs::local::LocalFsDriver;
        assert!(unavailable_health(&LocalFsDriver).is_none(), "local drivers are never unavailable");

        let status = Arc::new(RecordingBroadcaster::default());
        let hour = Some(Duration::from_secs(3600));
        let driver = unreachable_driver(status, hour, hour);
        wait_for_health(&driver, ConnectionHealth::Reconnecting).await;
        assert_eq!(unavailable_health(&driver), Some(ConnectionHealth::Reconnecting));
    }

    #[test]
    fn the_applicable_retire_wait_depends_on_use_and_never_undercuts_the_idle_wait() {
        let s = |n| Some(Duration::from_secs(n));
        assert_eq!(effective_retire_after(s(30), s(300), false), s(30));
        assert_eq!(effective_retire_after(s(30), s(300), true), s(300));
        assert_eq!(effective_retire_after(s(30), None, true), None, "never while busy");
        assert_eq!(effective_retire_after(s(30), None, false), s(30));
        assert_eq!(effective_retire_after(s(120), s(30), true), s(120), "busy is at least idle");
        assert_eq!(effective_retire_after(None, s(300), true), None, "idle never means never");
        assert_eq!(effective_retire_after(None, s(300), false), None);
    }

    #[test]
    fn a_source_a_job_is_using_waits_for_the_busy_limit_and_retires_once_unused() {
        let status = Arc::new(RecordingBroadcaster::default());
        let driver = unreachable_driver(
            status.clone(),
            Some(Duration::from_millis(200)),
            Some(Duration::from_secs(3600)),
        );
        // A copy starts reading from the source before it becomes unreachable.
        driver.begin_file_op("job-1");
        assert!(driver.in_use());
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        rt.block_on(async {
            wait_for_health(&driver, ConnectionHealth::Reconnecting).await;
            // Well past the idle wait: a busy source must still be here.
            tokio::time::sleep(Duration::from_millis(900)).await;
            assert_eq!(driver.health(), ConnectionHealth::Reconnecting, "{:?}", status.0.lock().unwrap());
        });
        // The job ends: the source is unused and already past its idle wait.
        driver.end_file_op("job-1");
        assert!(!driver.in_use());
        rt.block_on(wait_for_health(&driver, ConnectionHealth::Dead));
    }

    #[tokio::test]
    async fn a_source_unreachable_past_the_threshold_is_declared_dead_and_a_kick_restarts_the_outage() {
        let status = Arc::new(RecordingBroadcaster::default());
        let driver = unreachable_driver(status.clone(), Some(Duration::from_millis(300)), Some(Duration::from_secs(3600)));

        wait_for_health(&driver, ConnectionHealth::Dead).await;
        let seen = status.0.lock().unwrap().clone();
        assert_eq!(seen.last().map(String::as_str), Some("dead"), "{seen:?}");
        assert_eq!(seen.iter().filter(|s| *s == "dead").count(), 1, "{seen:?}");

        // A manual reconnect leaves Dead, and the fresh outage retires it again.
        driver.force_reconnect();
        wait_for_health(&driver, ConnectionHealth::Reconnecting).await;
        wait_for_health(&driver, ConnectionHealth::Dead).await;
        let seen = status.0.lock().unwrap().clone();
        assert_eq!(seen.iter().filter(|s| *s == "dead").count(), 2, "{seen:?}");
    }

    #[test]
    fn only_a_live_session_is_not_degraded() {
        assert_eq!(ConnectionHealth::Connected.degraded_status(), None);
        assert_eq!(ConnectionHealth::Connecting.degraded_status(), Some("reconnecting"));
        assert_eq!(ConnectionHealth::Reconnecting.degraded_status(), Some("reconnecting"));
        assert_eq!(ConnectionHealth::Dead.degraded_status(), Some("dead"));
    }

    #[test]
    fn only_connecting_and_connected_sources_allow_a_switch() {
        assert!(ConnectionHealth::Connecting.allows_switch());
        assert!(ConnectionHealth::Connected.allows_switch());
        assert!(!ConnectionHealth::Reconnecting.allows_switch());
        assert!(!ConnectionHealth::Unresponsive.allows_switch());
        assert!(!ConnectionHealth::Dead.allows_switch());
        for health in [
            ConnectionHealth::Connecting,
            ConnectionHealth::Connected,
            ConnectionHealth::Reconnecting,
            ConnectionHealth::Unresponsive,
            ConnectionHealth::Dead,
        ] {
            assert_eq!(ConnectionHealth::from_u8(health.to_u8()), health);
        }
    }

    #[tokio::test]
    async fn host_key_pinning_accepts_only_the_paired_raw_key() {
        use russh::client::Handler;
        let seed = [1; 32];
        let public = host_private_key(seed).public_key().clone();
        let raw = ed25519_dalek::SigningKey::from_bytes(&seed)
            .verifying_key()
            .to_bytes();
        let mut handler = ClientHandler {
            expected_fp: fingerprint_of(&raw),
        };
        assert!(handler.check_server_key(&public.into()).await.unwrap());
        let other = host_private_key([2; 32]).public_key().clone();
        assert!(!handler.check_server_key(&other.into()).await.unwrap());
    }

    #[tokio::test]
    async fn host_key_pinning_rejects_certificates_for_the_paired_key() {
        use russh::client::Handler;
        use russh::keys::ssh_key::certificate::{Builder, CertType};
        let seed = [1; 32];
        let key = host_private_key(seed);
        let mut builder = Builder::new(
            vec![0; 16],
            key.public_key().key_data().clone(),
            0,
            u64::MAX,
        )
        .unwrap();
        builder.cert_type(CertType::Host).unwrap();
        builder.valid_principal("fbro").unwrap();
        let certificate = builder.sign(&key).unwrap();
        let raw = ed25519_dalek::SigningKey::from_bytes(&seed)
            .verifying_key()
            .to_bytes();
        let mut handler = ClientHandler {
            expected_fp: fingerprint_of(&raw),
        };
        assert!(!handler.check_server_key(&certificate.into()).await.unwrap());
    }

    #[test]
    fn transfer_tokens_survive_reconnects_and_are_released_at_job_end() {
        let driver = dummy_driver();
        driver.begin_file_op("job-1");
        let first = driver.block_on(driver.transfer_token("job-1"));
        driver.block_on(driver.drop_job_connection("job-1"));
        assert_eq!(first, driver.block_on(driver.transfer_token("job-1")));
        assert_ne!(first, driver.block_on(driver.transfer_token("job-2")));
        driver.end_file_op("job-1");
        assert!(!driver.block_on(async {
            driver
                .state
                .transfer_tokens
                .lock()
                .await
                .contains_key("job-1")
        }));
        assert_ne!(first, driver.block_on(driver.transfer_token("job-1")));
    }

    #[test]
    fn read_stream_preserves_typed_cancellation() {
        let driver = dummy_driver();
        let (tx, rx) = mpsc::channel(1);
        tx.try_send(Err(VfsError::Cancelled)).unwrap();
        let mut reader = SftpReadStream {
            driver: SftpFsDriverRef(&driver as *const _),
            rx,
            current: Vec::new(),
            current_pos: 0,
            done: false,
            job_id: Some("job-1".into()),
        };
        let error = reader.read(&mut [0; 8]).unwrap_err();
        assert!(matches!(
            error.get_ref().unwrap().downcast_ref::<VfsError>(),
            Some(VfsError::Cancelled)
        ));
        assert!(reader.done);
    }

    fn dummy_driver() -> SftpFsDriver {
        let id = Arc::new(Identity {
            signing: ed25519_dalek::SigningKey::from_bytes(&[0u8; 32]),
            fingerprint: "fp".to_string(),
        });
        SftpFsDriver::new(
            SftpDriverConfig {
                host: "127.0.0.1".to_string(),
                port: 7879,
                user: "fbro".to_string(),
                identity: id,
                expected_peer_fp: "abc".to_string(),
                path_prefix: "/src1".to_string(),
                source_id: "test".to_string(),
                allow_ipv6: false,
                supports_thumbnails: false,
                supports_manifest: false,
            },
            Arc::new(NoopStatusBroadcaster),
        )
        .expect("driver")
    }

    #[test]
    fn absolute_combines_prefix_and_path() {
        let driver = dummy_driver();
        assert_eq!(driver.absolute(""), "/src1");
        assert_eq!(driver.absolute("/"), "/src1");
        assert_eq!(driver.absolute("foo"), "/src1/foo");
        assert_eq!(driver.absolute("/foo/bar"), "/src1/foo/bar");
    }

    #[test]
    fn parent_path_returns_remote_root_for_single_segment() {
        let driver = dummy_driver();
        assert_eq!(driver.parent_path("Downloads").as_deref(), Some(""));
        assert_eq!(
            driver.parent_path("Downloads/photos").as_deref(),
            Some("Downloads")
        );
        assert_eq!(driver.parent_path("").as_deref(), None);
    }

    #[test]
    fn backoff_schedule_is_bounded() {
        assert_eq!(backoff_for(0).as_secs(), 1);
        assert_eq!(backoff_for(1).as_secs(), 1);
        assert_eq!(backoff_for(2).as_secs(), 2);
        assert_eq!(backoff_for(5).as_secs(), 16);
        assert_eq!(backoff_for(6).as_secs(), RECONNECT_MAX_BACKOFF.as_secs());
        assert_eq!(backoff_for(100).as_secs(), RECONNECT_MAX_BACKOFF.as_secs());
    }

    #[test]
    fn is_connection_fatal_only_for_transport_errors() {
        use russh_sftp::client::error::Error as E;
        use russh_sftp::protocol::StatusCode;
        let status = E::Status(russh_sftp::protocol::Status {
            id: 0,
            status_code: StatusCode::NoSuchFile,
            error_message: "x".to_string(),
            language_tag: "en-US".to_string(),
        });
        assert!(!is_connection_fatal(&status));
        let io = E::IO("broken pipe".to_string());
        assert!(is_connection_fatal(&io));
        assert!(is_connection_fatal(&E::Timeout));
    }

    #[test]
    fn sort_entries_matches_panel_sorting() {
        let mut entries = vec![
            test_entry("b.txt", VfsKind::File, Some(20), Some("2")),
            test_entry("dir", VfsKind::Directory, None, Some("1")),
            test_entry("a.txt", VfsKind::File, Some(10), Some("3")),
        ];
        sort_entries(
            &mut entries,
            &SortSpec {
                by: "name".to_string(),
                order: "asc".to_string(),
            },
        );
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["dir", "a.txt", "b.txt"]
        );

        sort_entries(
            &mut entries,
            &SortSpec {
                by: "size".to_string(),
                order: "desc".to_string(),
            },
        );
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["dir", "b.txt", "a.txt"]
        );
    }

    #[test]
    fn build_filter_regex_supports_globs_and_substrings() {
        let filter = FilterSpec {
            mode: "glob".to_string(),
            value: "*.jpg|notes".to_string(),
        };
        let re = build_filter_regex(Some(&filter)).expect("regex");
        assert!(re.is_match("PHOTO.JPG"));
        assert!(re.is_match("meeting-notes.txt"));
        assert!(!re.is_match("archive.zip"));
    }

    fn test_entry(name: &str, kind: VfsKind, size: Option<u64>, mtime: Option<&str>) -> VfsEntry {
        VfsEntry {
            name: name.to_string(),
            kind,
            target_kind: None,
            path_hint: None,
            size,
            mtime: mtime.map(str::to_string),
            btime: None,
            permissions: None,
            icon_name: None,
            cc: None,
            source_path: None,
        }
    }
}
