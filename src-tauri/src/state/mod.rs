pub mod location_settings;
pub mod navigation;
pub mod settings;
pub mod toolbar;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex};

use crate::bookmarks::BookmarkEntry;
use crate::bro::ResolvedBro;
use crate::fileserver::ThumbCache;
use crate::jobs::search::SearchResultStore;
use crate::jobs::JobStore;
use crate::platform::{Platform, ResolvedOpenWithApp};
use crate::thumb_pool::ThumbPool;
use crate::vfs::global_selection::{GlobalSelectionStore, SharedGlobalSelectionStore};
use crate::vfs::VfsDriver;
use crate::ws::protocol::{
    CompareDiffResultSchema, EntrySchema, FilterSpec, ServerMessage, SortSpec,
};

// ─── Source ───────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub supports: Vec<String>,
    pub root_path: String,
    pub mounted: bool,
    pub device_path: Option<String>,
    /// Shadow sources are transient per-panel sources (e.g. browsing inside a zip archive).
    /// They are not volumes and must not appear in the volume/source bar.
    pub shadow: bool,
    /// Optional icon hint for the source bar (FE maps name → component).
    /// When `Some`, the FE renders the icon in place of the textual label.
    pub icon_name: Option<String>,
    /// Order key for the source bar. Lower = earlier. Filesystem volumes use
    /// the default `100`; non-volume virtual sources (e.g. procs) use a lower
    /// value to sort first.
    pub sort_priority: i32,
    /// Source is read-only at the BE level — disables write-capable jobs and
    /// surfaces a lock badge in the FE. Distinct from `shadow`, which is for
    /// transient per-panel overlays. Remote sources set this to `true`.
    pub read_only: bool,
    /// For `kind == "remote"` sources: stable id of the paired peer that
    /// owns this source. `None` for filesystem / virtual sources.
    pub peer_id: Option<String>,
}

// ─── Remote: discovery & pairing ──────────────────────────────────────────────

/// An mDNS-discovered fbro peer (or candidate). Volatile — never persisted.
/// `pubkey_fp` is populated when the TXT record carries `fp=...`; once a peer
/// is paired, its id is `"fbro:<pubkey_fp>"`, otherwise `"mdns:<host>:<port>"`.
#[derive(Clone, Debug)]
pub struct DiscoveredPeer {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub os: Option<String>,
    pub pubkey_fp: Option<String>,
    pub last_seen: std::time::SystemTime,
}

/// A peer we've successfully paired with. Persisted to
/// `~/.config/fbro/peers.json`. The fingerprint is the SHA256 of the peer's
/// Ed25519 public key, base64-encoded — used as the stable key for routing
/// remote sources and revoking trust.
#[derive(Clone, Debug)]
pub struct PairedPeer {
    pub fingerprint: String,
    pub pubkey: Vec<u8>,
    pub name: String,
    pub os: Option<String>,
    pub paired_at: std::time::SystemTime,
    pub last_seen: Option<std::time::SystemTime>,
    /// Last known SFTP endpoint for this peer, learned from mDNS or a
    /// successful connection. Used for manual retry when mDNS is quiet.
    pub last_host: Option<String>,
    pub last_sftp_port: Option<u16>,
    pub last_pair_port: Option<u16>,
    pub last_endpoint_seen_at: Option<std::time::SystemTime>,
}

/// In-process configuration controlling whether this fbro shares any of its
/// sources on the LAN and which peers are trusted. Sharing choices persist in
/// share.json; paired peers persist separately in peers.json.
#[derive(Clone, Debug, Default)]
pub struct ShareConfig {
    pub version: u64,
    pub enabled: bool,
    pub allow_ipv6: bool,
    pub shared_source_ids: HashSet<String>,
    pub shared_roots: Vec<SharedRoot>,
    pub paired_peers: HashMap<String, PairedPeer>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SharedRootOrigin {
    Source,
    Home,
    Bookmark,
    Folder,
}

impl SharedRootOrigin {
    pub fn as_str(&self) -> &'static str {
        match self {
            SharedRootOrigin::Source => "source",
            SharedRootOrigin::Home => "home",
            SharedRootOrigin::Bookmark => "bookmark",
            SharedRootOrigin::Folder => "folder",
        }
    }

    pub fn from_str(value: &str) -> Self {
        match value {
            "home" => SharedRootOrigin::Home,
            "bookmark" => SharedRootOrigin::Bookmark,
            "folder" => SharedRootOrigin::Folder,
            _ => SharedRootOrigin::Source,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedRoot {
    pub id: String,
    pub name: String,
    pub path: String,
    pub source_id: String,
    pub origin: SharedRootOrigin,
    pub icon_name: Option<String>,
}

pub fn share_root_id_for_path(origin: &SharedRootOrigin, path: &str) -> String {
    match origin {
        SharedRootOrigin::Source => path.to_string(),
        SharedRootOrigin::Home => {
            let hash = blake3::hash(format!("{}:{path}", origin.as_str()).as_bytes());
            format!("home-{}", &hash.to_hex()[..10])
        }
        SharedRootOrigin::Bookmark | SharedRootOrigin::Folder => {
            let hash = blake3::hash(format!("{}:{path}", origin.as_str()).as_bytes());
            let label = Path::new(path)
                .file_name()
                .and_then(|name| name.to_str())
                .map(sanitize_share_id_part)
                .filter(|part| !part.is_empty())
                .unwrap_or_else(|| origin.as_str().to_string());
            let hash_length = if matches!(origin, SharedRootOrigin::Folder) { 16 } else { 10 };
            format!("{}-{label}-{}", origin.as_str(), &hash.to_hex()[..hash_length])
        }
    }
}

fn sanitize_share_id_part(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if matches!(ch, '-' | '_' | '.') {
            out.push(ch);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(32).collect()
}

/// Capability flags advertised by mounted local filesystem volumes.
/// `SetPermissions` is Unix-only (Linux, macOS): `LocalFsDriver::set_permissions`
/// rejects the call elsewhere, so Windows never offers the action.
fn local_filesystem_supports() -> Vec<String> {
    let mut supports: Vec<String> = [
        "ListEntries",
        "OpenFolder",
        "CopySelection",
        "MoveSelection",
        "DeleteSelection",
        "InspectItem",
        "Rename",
        "Edit",
        "Touch",
        "NewFolder",
        "OpenShell",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    if cfg!(unix) {
        supports.push("SetPermissions".to_string());
    }
    supports
}

fn source_contains_path(source_root: &str, path: &str) -> bool {
    let source_root = Path::new(source_root);
    let path = Path::new(path);
    path == source_root || path.starts_with(source_root)
}

pub fn source_id_for_local_path(sources: &HashMap<String, Source>, path: &str) -> Option<String> {
    sources
        .values()
        .filter(|src| {
            src.kind == "filesystem"
                && src.mounted
                && !src.shadow
                && source_contains_path(&src.root_path, path)
        })
        .max_by_key(|src| src.root_path.len())
        .map(|src| src.id.clone())
}

fn fallback_source_id_for_home_candidates<'a, I>(candidates: I, home: &str) -> Option<String>
where
    I: IntoIterator<Item = (&'a str, &'a str, &'a str)>,
{
    let candidates: Vec<(&str, &str, &str)> = candidates.into_iter().collect();
    candidates
        .iter()
        .filter(|(_, root_path, _)| source_contains_path(root_path, home))
        .max_by_key(|(_, root_path, _)| root_path.len())
        .map(|(id, _, _)| (*id).to_string())
        .or_else(|| {
            candidates
                .iter()
                .find(|(_, root_path, _)| *root_path == "/")
                .map(|(id, _, _)| (*id).to_string())
        })
        .or_else(|| {
            candidates
                .iter()
                .min_by(|a, b| {
                    a.2.to_lowercase()
                        .cmp(&b.2.to_lowercase())
                        .then_with(|| a.1.cmp(b.1))
                })
                .map(|(id, _, _)| (*id).to_string())
        })
}

pub fn shared_root_for_source(source: &Source) -> SharedRoot {
    SharedRoot {
        id: source.id.clone(),
        name: source.name.clone(),
        path: source.root_path.clone(),
        source_id: source.id.clone(),
        origin: SharedRootOrigin::Source,
        icon_name: source.icon_name.clone(),
    }
}

pub fn shared_root_for_path(
    sources: &HashMap<String, Source>,
    name: String,
    path: String,
    origin: SharedRootOrigin,
) -> Option<SharedRoot> {
    if !Path::new(&path).is_dir() {
        return None;
    }
    let source_id = source_id_for_local_path(sources, &path)?;
    let icon_name = sources.get(&source_id).and_then(|s| s.icon_name.clone());
    Some(SharedRoot {
        id: share_root_id_for_path(&origin, &path),
        name,
        path,
        source_id,
        origin,
        icon_name,
    })
}

pub fn share_suggestions(
    sources: &HashMap<String, Source>,
    bookmarks: &[BookmarkEntry],
    home: &str,
) -> Vec<SharedRoot> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for source in sources
        .values()
        .filter(|src| src.kind == "filesystem" && src.mounted && !src.shadow)
    {
        let root = shared_root_for_source(source);
        seen.insert(root.path.clone());
        out.push(root);
    }
    if let Some(root) = shared_root_for_path(
        sources,
        "Home".to_string(),
        home.to_string(),
        SharedRootOrigin::Home,
    ) {
        if seen.insert(root.path.clone()) {
            out.push(root);
        }
    }
    for bookmark in bookmarks {
        if let Some(root) = shared_root_for_path(
            sources,
            bookmark.name.clone(),
            bookmark.path.clone(),
            SharedRootOrigin::Bookmark,
        ) {
            if seen.insert(root.path.clone()) {
                out.push(root);
            }
        }
    }
    out.sort_by(|a, b| {
        a.origin
            .as_str()
            .cmp(b.origin.as_str())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.path.cmp(&b.path))
    });
    out
}

pub fn migrate_saved_shared_roots(
    sources: &HashMap<String, Source>,
    saved_source_ids: &HashSet<String>,
    saved_roots: Vec<SharedRoot>,
) -> Vec<SharedRoot> {
    if !saved_roots.is_empty() {
        return saved_roots
            .into_iter()
            .filter(|root| matches!(root.origin, SharedRootOrigin::Folder)
                || source_id_for_local_path(sources, &root.path).is_some())
            .collect();
    }
    saved_source_ids
        .iter()
        .filter_map(|id| sources.get(id))
        .filter(|src| src.kind == "filesystem" && src.mounted && !src.shadow)
        .map(shared_root_for_source)
        .collect()
}

// ─── Shadow source ────────────────────────────────────────────────────────────

/// Context stored on a panel while it is browsing inside a shadow filesystem
/// (e.g. a zip archive). Holds everything needed to return to the parent source.
#[derive(Clone, Debug)]
pub struct ShadowSource {
    /// The source_id the panel was using before entering the archive.
    pub parent_source_id: String,
    /// The directory path the panel was in before entering the archive.
    pub parent_path: String,
    /// Absolute path to the archive file on the host filesystem.
    pub archive_path: String,
    /// Name of the archive file (used as cursor hint when exiting).
    pub cursor_hint: Option<String>,
    /// Cursor index to restore when exiting (used instead of cursor_hint when
    /// the parent has duplicate entry names, e.g. search results).
    pub cursor_index: Option<usize>,
    /// When entering a zip from within another shadow source (e.g. search results),
    /// the previous shadow context is stashed here so it can be restored on exit.
    pub parent_shadow: Option<Box<ShadowSource>>,
}

// ─── Panel ────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelViewMode {
    List,
    Grid,
    Disk,
    Geo,
}

impl PanelViewMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            PanelViewMode::List => "list",
            PanelViewMode::Grid => "grid",
            PanelViewMode::Geo => "geo",
            PanelViewMode::Disk => "disk",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "list" => Some(PanelViewMode::List),
            "grid" => Some(PanelViewMode::Grid),
            _ => None,
        }
    }
}

impl Default for PanelViewMode {
    fn default() -> Self {
        PanelViewMode::List
    }
}

// ─── Tabs / Slots ─────────────────────────────────────────────────────────────

/// What kind of content a tab carries. Listing is the default folder view;
/// Terminal is a promoted PTY session; Editor is a built-in editor tab whose
/// listing fields describe the edited file's folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabKind {
    Listing,
    Terminal,
    Editor,
}

impl TabKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            TabKind::Listing => "listing",
            TabKind::Terminal => "terminal",
            TabKind::Editor => "editor",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "listing" => Some(TabKind::Listing),
            "terminal" => Some(TabKind::Terminal),
            "editor" => Some(TabKind::Editor),
            _ => None,
        }
    }
}

impl Default for TabKind {
    fn default() -> Self {
        TabKind::Listing
    }
}

/// A slot in the panel layout. Each slot hosts one or more tabs (panels).
/// A single-tab slot renders identically to a pre-tabs panel — the FE hides
/// the tab bar until `tab_panel_ids.len() > 1`.
#[derive(Clone, Debug)]
pub struct PanelSlot {
    pub slot_id: String,
    pub tab_panel_ids: Vec<String>,
    pub active_panel_id: String,
    /// Version of the most recently emitted slot patch.
    pub version: u64,
}

impl PanelSlot {
    pub fn snapshot_for_patch(&mut self) -> Self {
        self.version += 1;
        self.clone()
    }

    /// Drop one tab from the slot. The slot keeps showing whatever it shows
    /// now: another tab is only chosen when the closed tab *was* the shown one,
    /// picking its left neighbour, or the new first tab when it was leftmost.
    /// Closing a tab that is not shown must not change the tab the user is
    /// looking at — with duplicate folders that reads as the visible tab being
    /// swapped out for a look-alike. Returns the id shown afterwards, or `None`
    /// when this slot never held the tab. Leaves `version` alone; callers bump
    /// it when they emit the slot patch.
    pub fn close_tab_and_reseat(&mut self, panel_id: &str) -> Option<String> {
        let index = self.tab_panel_ids.iter().position(|id| id == panel_id)?;
        let was_active = self.active_panel_id == panel_id;
        self.tab_panel_ids.remove(index);
        if was_active {
            let next = if index == 0 { 0 } else { index - 1 };
            if let Some(next_id) = self.tab_panel_ids.get(next) {
                self.active_panel_id = next_id.clone();
            }
        }
        Some(self.active_panel_id.clone())
    }
}

/// Panel ids are `{slot}-tab-{n}`. The number climbs for the life of the
/// process, so the id of a closed tab is never handed to a later tab: per-panel
/// state on either side of the socket — scan handles, watchers, size jobs, the
/// frontend's React keys and per-panel widget state — cannot be mistaken for a
/// new tab's. The number is opaque: nothing parses it, and a restored session
/// starts from a fresh watermark without ever colliding with a live tab's id.
static PANEL_ID_WATERMARK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A panel id for `slot_id` that no live panel holds and that this process has
/// never handed out before.
pub fn alloc_panel_id(slot_id: &str, live: &HashSet<String>) -> String {
    loop {
        let number = PANEL_ID_WATERMARK.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let candidate = format!("{slot_id}-tab-{number}");
        if !live.contains(&candidate) {
            return candidate;
        }
    }
}

#[derive(Clone, Debug)]
pub struct Panel {
    pub panel_id: String,
    /// Slot this panel belongs to. Panels (tabs) sharing a slot are siblings.
    pub slot_id: String,
    /// Tab kind (listing or terminal). Default Listing.
    pub tab_kind: TabKind,
    /// User-supplied tab title. When None, the FE derives the title from
    /// the folder name (or pty cwd for terminal tabs).
    pub tab_title_override: Option<String>,
    pub source_id: String,
    pub path: String,
    pub status: PanelStatus,
    pub sort: SortSpec,
    pub filter: Option<FilterSpec>,
    pub filter_mode_active: bool,
    pub show_hidden: bool,
    pub disk: crate::jobs::disk::Disk,
    pub geo: crate::jobs::geo::Geo,
    pub view_mode: PanelViewMode,
    pub cursor: usize,
    pub selection: Vec<usize>,
    pub entries: Vec<EntrySchema>,
    pub version: u64,
    /// Monotonic listing context. Navigation and replacement rescans advance it;
    /// background panel work captures this value when it starts and must not
    /// mutate the panel after it changes.
    pub panel_epoch: u64,
    pub calculating_size: HashSet<String>,
    /// When true, this panel is in windowed mode (Mode B) — FE receives only a
    /// slice of entries rather than the full list.
    pub windowed: bool,
    pub window_start: usize,
    pub window_count: usize,
    /// Actual grid viewport (listing epoch, first entry, entry count), excluding overscan.
    pub thumbnail_viewport: Option<(u64, usize, usize)>,
    /// Monotonic counter for window-slice patches. Decoupled from `version`
    /// so render-slice updates from `send_window` can't be dropped by the FE
    /// version guard when interleaved with structural patches.
    pub window_version: u64,
    /// Last visited path per source — used to restore position when switching back.
    pub source_paths: HashMap<String, String>,
    pub navigation_context: navigation::NavigationContext,
    /// Set when the panel is browsing inside a shadow filesystem (e.g. zip archive).
    pub shadow_source: Option<ShadowSource>,
    /// Set when the panel hosts an embedded terminal split. Holds the PTY session id.
    pub terminal_session: Option<u32>,
    /// Set for `TabKind::Editor` panels.
    pub editor: Option<crate::editor::EditorTab>,
    pub git: Option<crate::git::GitRepoStatus>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PanelStatus {
    Loading,
    Ready,
    Error(String),
    /// The panel's remote source lost its connection. Distinct from `Error`:
    /// the panel offers reconnect and go-home, and refreshes itself when the
    /// source comes back.
    Unreachable,
}

impl PanelStatus {
    pub fn as_str(&self) -> &str {
        match self {
            PanelStatus::Loading => "loading",
            PanelStatus::Ready => "ready",
            PanelStatus::Error(_) => "error",
            PanelStatus::Unreachable => "unreachable",
        }
    }
}

/// App-internal file clipboard (virtual sources such as git blobs).
///
/// Unlike the OS clipboard, paths here are VFS paths resolved through
/// `source_id`'s driver — content is not preloaded into memory.
#[derive(Clone, Debug)]
pub struct FileClipboard {
    pub source_id: String,
    pub files: Vec<crate::ws::protocol::FileOpFileSchema>,
    /// Optional short label for the FE hint (e.g. commit short hash).
    pub label: Option<String>,
}

// ─── AppState ────────────────────────────────────────────────────────────────

pub struct AppState {
    /// Application-lifetime history is independent of GUI connections.
    pub notifications: Arc<crate::notifications::NotificationService>,
    pub remote_notifications: crate::notifications::remote::RemoteNotificationState,
    pub remote_journal: crate::journal::RemoteJournal,
    pub remote_job_journals: crate::journal::jobs::RemoteJobTracker,
    pub panels: HashMap<String, Panel>,
    /// Slots in the panel layout. Each slot owns 1+ panels (tabs).
    pub slots: HashMap<String, PanelSlot>,
    /// Ordered slot ids — drives the visible layout left-to-right.
    pub layout_slots: Vec<String>,
    pub sources: HashMap<String, Source>,
    pub eject_info: HashMap<String, crate::platform::EjectInfo>,
    pub ejecting_drives: HashSet<String>,
    pub drivers: HashMap<String, Arc<dyn VfsDriver>>,
    /// Internal copy buffer for virtual VFS entries (git raw file, …).
    pub file_clipboard: Option<FileClipboard>,
    pub global_selections: SharedGlobalSelectionStore,
    pub focus: String,
    pub platform: Arc<dyn Platform>,
    pub job_store: JobStore,
    /// Cancelled remote transfer identities survive SFTP reconnects and UI removal.
    pub cancelled_remote_transfers: HashSet<(String, String)>,
    pub open_with_requests: HashMap<String, OpenWithRequest>,
    pub bro_requests: HashMap<String, BroRequest>,
    pub compare_sessions: HashMap<String, CompareSession>,
    /// Live search result stores, keyed by source_id ("search:<job_id>").
    pub search_stores: HashMap<String, Arc<Mutex<SearchResultStore>>>,
    /// Senders for all connected GUI clients — used to broadcast state updates
    /// from non-GUI connections (e.g. viewer windows).
    pub gui_senders: Vec<mpsc::Sender<ServerMessage>>,
    /// Senders for connected external viewer clients — used for lightweight
    /// display setting updates without broadcasting full GUI state.
    pub viewer_senders: Vec<mpsc::Sender<ServerMessage>>,
    /// Port of the local HTTP file server used by viewer windows for media streaming.
    pub file_server_port: u16,
    /// Count of currently active viewers (external viewer windows + embedded
    /// viewer panels). Used to gate background prefetch on cursor movement so
    /// plain panel navigation doesn't warm the cache unnecessarily.
    pub active_viewers: usize,
    /// Set to true after the first GUI client connects and completes its
    /// initial scan. Used by the server to skip the clear-and-rescan cycle
    /// on reconnection, keeping existing entries visible during the refresh.
    pub has_gui_connected: bool,
    pub bookmarks: Vec<BookmarkEntry>,
    pub font_size: u8,
    /// Left panel width as a percentage of the panel area (snapped, clamped
    /// by `settings.general.panel_min_width_percent`). Persisted in `session.toml`.
    pub panel_split_percent: u8,
    pub command_revision: u64,
    pub settings_mutation: std::sync::Arc<tokio::sync::Mutex<()>>,
    pub settings: settings::Settings,
    /// Latest OS light/dark preference from the platform appearance watcher;
    /// `None` while unavailable. Not persisted.
    pub system_color_scheme: Option<crate::platform::SystemColorScheme>,
    /// Custom color schemes loaded from `<config_dir>/themes/`. Not persisted
    /// in settings; the files are the source of truth.
    pub color_schemes: crate::themes::ThemeCatalog,
    /// Per-local-directory preferences loaded from the shared SQLite store.
    pub location_settings: location_settings::LocationSettingsMap,
    pub child_processes: HashMap<u32, ChildProcessEntry>,
    pub pty_manager: Arc<crate::terminal::PtyManager>,
    /// Thumbnail generation worker pool. The fileserver uses it directly to
    /// service `/__thumb__/` requests; runtime helpers push the
    /// currently-visible path set to it on entries / window changes so
    /// workers prioritize cards the user is actually looking at.
    pub thumb_pool: Arc<ThumbPool>,
    /// In-memory L1 thumbnail cache. Held here so the settings handler can
    /// invalidate it when the user clicks "Clear cache".
    pub thumb_cache: Arc<ThumbCache>,
    /// mDNS-discovered fbro peers on the LAN, keyed by peer id.
    /// Volatile — never persisted.
    pub discovered_peers: HashMap<String, DiscoveredPeer>,
    /// Sharing toggle, shared sources, and paired-peer trust list.
    pub share_config: ShareConfig,
    /// Lazily initialized Ed25519 identity for the embedded SSH server and
    /// outbound SFTP client. `None` until the first sharing / remote intent
    /// loads it from `~/.config/fbro/id_ed25519`.
    pub identity: Option<Arc<crate::remote::keys::Identity>>,
    /// Tokio handle for the running russh listener, when sharing is enabled.
    pub remote_server_handle: Option<tokio::task::JoinHandle<()>>,
    /// Handle for the running mDNS discovery task. Spawned once at startup;
    /// `None` only on early boot before wiring.
    pub discovery_handle: Option<crate::remote::discovery::DiscoveryHandle>,
    /// Tokio handle for the pairing TCP listener (port 7880). Started by
    /// `EnableSharing` so peers can initiate handshakes against us.
    pub pair_listener_handle: Option<tokio::task::JoinHandle<()>>,
    /// In-flight pairing handshakes, keyed by handshake id. The
    /// oneshot::Sender feeds the user's Confirm/Cancel into the protocol
    /// driver task; the task removes itself when it completes (success,
    /// rejection, or timeout).
    pub active_handshakes: HashMap<String, tokio::sync::oneshot::Sender<bool>>,
    /// Requests from short-lived CLI invocations. They are drained by the
    /// active GUI connection so scans/watchers stay owned by that connection.
    pub pending_cli_opens: Vec<CliOpenRequest>,
    /// Fingerprints of peers whose sources went `dead` and still have to be
    /// retired. Queued by the SFTP status task (which has no connection to run
    /// panel recovery on) and drained by a GUI connection, like CLI opens.
    pub pending_peer_retirements: Vec<String>,
    /// Ids of remote sources that just (re)connected. Drained by a GUI
    /// connection, which refreshes the panels left `Unreachable` on them.
    pub pending_source_recoveries: Vec<String>,
    /// Wakes the GUI connections to drain queued work. Set once the server runs.
    pub background_wakeup: Option<tokio::sync::broadcast::Sender<()>>,
    /// Where notes live. Note intents use only this trait object.
    pub note_store: Arc<dyn crate::notes::NoteStore>,
    /// Source of editor-tab session ids (frontend cache keys).
    pub next_editor_session_id: u64,
    /// Set when quitting asked the frontend to flush editor tabs; a second
    /// quit request shortly after proceeds without asking again.
    pub editor_flush_requested_at: Option<std::time::Instant>,
}

#[derive(Clone, Debug)]
pub struct CliOpenRequest {
    pub path: String,
    pub cwd: String,
    pub create_tab: bool,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct ChildProcessEntry {
    pub pid: u32,
    pub name: String,
    pub label: String,
    pub started_at: u64,
}

#[allow(dead_code)]
pub struct OpenWithRequest {
    pub path: String,
    pub kind: String,
    pub apps: Vec<ResolvedOpenWithApp>,
}

pub struct BroRequest {
    pub source_panel_id: String,
    pub result_panel_id: Option<String>,
    /// Stored so inputs can be re-resolved in full at launch time.
    pub target_path: Option<String>,
    pub resolved_inputs: Option<Vec<crate::bro::BroInputItem>>,
    pub bros: Vec<ResolvedBro>,
    /// Original local source and folder for a hash-check launch.
    pub hash_check_location: Option<(String, String)>,
    pub hash_generate_location: Option<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct CompareSession {
    pub result: Result<CompareDiffResultSchema, String>,
    pub git_navigation: Option<GitCompareNavigation>,
}

#[derive(Clone, Debug)]
pub struct GitCompareNavigation {
    pub panel_id: String,
    pub root: String,
    pub commit_hash: Option<String>,
    pub changes: Vec<crate::git::GitChange>,
    pub current_index: usize,
}

impl AppState {
    /// The color scheme id every client renders right now: a built-in id or a
    /// loaded `custom:<slug>`. A custom manual choice whose file is missing or
    /// invalid renders as `fbro-dark`; the preference itself is untouched, so
    /// restoring the file restores the scheme.
    pub fn active_color_scheme(&self) -> String {
        let general = &self.settings.general;
        let following = general.follow_system_color_scheme && self.system_color_scheme.is_some();
        if !following && self.color_schemes.get(&general.color_scheme).is_some() {
            return general.color_scheme.clone();
        }
        settings::resolve_active_color_scheme(
            general.follow_system_color_scheme,
            &general.color_scheme,
            self.system_color_scheme,
        )
        .to_string()
    }

    pub fn path_on_ejecting_drive(&self, path: &str) -> bool {
        if path.is_empty() { return false; }
        self.sources.iter().any(|(id, source)| {
            source.kind == "filesystem"
                && source.mounted
                && self.eject_info.get(id).is_some_and(|info| self.ejecting_drives.contains(&info.drive_id))
                && Path::new(path).starts_with(&source.root_path)
        })
    }
    /// Apply remembered local-path or Journal preferences. Other virtual
    /// sources keep their existing per-panel behavior.
    pub fn apply_location_settings(&mut self, panel_id: &str, is_local: bool) -> Option<SortSpec> {
        let panel = self.panels.get(panel_id)?;
        if panel.view_mode == PanelViewMode::Disk || !self.settings.general.remember_sort_per_location {
            return Some(panel.sort.clone());
        }
        let Some(key) = location_settings::key_for(&panel.source_id, &panel.path, is_local) else {
            return Some(panel.sort.clone());
        };
        let sort = location_settings::sort_for(&self.location_settings, &key);
        self.panels.get_mut(panel_id)?.sort = sort.clone();
        Some(sort)
    }

    pub fn fallback_source_id_for_home(&self) -> Option<String> {
        let home = self.platform.home_dir();
        fallback_source_id_for_home_candidates(
            self.sources.iter().filter_map(|(id, source)| {
                (source.kind == "filesystem"
                    && source.mounted
                    && !source.shadow
                    && self.drivers.contains_key(id))
                .then_some((id.as_str(), source.root_path.as_str(), source.name.as_str()))
            }),
            &home,
        )
    }

    pub fn new_default(
        platform: Arc<dyn Platform>,
        initial_paths: HashMap<String, String>,
        file_server_port: u16,
        thumb_pool: Arc<ThumbPool>,
        thumb_cache: Arc<ThumbCache>,
    ) -> Self {
        let home = platform.home_dir();
        let mut loaded_settings = settings::load();
        loaded_settings.general.panel_min_width_percent = settings::normalize_panel_min_width(
            i64::from(loaded_settings.general.panel_min_width_percent),
        );
        let mut location_settings = location_settings::load().unwrap_or_else(|error| {
            eprintln!("[fbro] Failed to load location settings: {error}");
            HashMap::new()
        });
        if !loaded_settings.general.remember_sort_per_location && !location_settings.is_empty() {
            let now_ms = crate::ws::protocol::now();
            let disabled_at_ms = *loaded_settings
                .location_sort_disabled_at_ms
                .get_or_insert(now_ms);
            if location_settings::retention_expired(disabled_at_ms, now_ms) {
                match location_settings::clear_sorts() {
                    Ok(removed_count) => {
                        location_settings.clear();
                        loaded_settings.location_sort_disabled_at_ms = None;
                        crate::journal::record_location_sort_expiry(
                            "completed",
                            removed_count,
                            None,
                        );
                    }
                    Err(error) => {
                        eprintln!("[fbro] Failed to expire location settings: {error}");
                        crate::journal::record_location_sort_expiry(
                            "failed",
                            0,
                            Some(&error),
                        );
                    }
                }
            }
            if let Err(error) = settings::save(&loaded_settings) {
                eprintln!("[fbro] Failed to save location-settings retention: {error}");
            }
        }
        let show_hidden_default = loaded_settings.general.show_hidden_default;

        // Validate a saved path; fall back to home if it is no longer a directory.
        let resolve = |id: &str| -> String {
            initial_paths
                .get(id)
                .filter(|p| Path::new(p.as_str()).is_dir())
                .cloned()
                .unwrap_or_else(|| home.clone())
        };

        let supports = local_filesystem_supports();

        // Detect volumes from platform; fall back to a single root volume if empty.
        let mut vols = platform.list_volumes();
        if vols.is_empty() {
            vols.push(crate::platform::VolumeInfo {
                id: "vol-root".to_string(),
                name: "/".to_string(),
                root_path: "/".to_string(),
                mounted: true,
                device_path: None,
                eject: None,
            });
        }

        // Determine which source to use for the initial panels: pick the volume
        // whose root_path is the longest prefix of home_dir.
        let initial_source_id = vols
            .iter()
            .filter(|v| home.starts_with(&v.root_path))
            .max_by_key(|v| v.root_path.len())
            .map(|v| v.id.clone())
            .unwrap_or_else(|| vols[0].id.clone());

        let left_path = resolve("left");
        let right_path = resolve("right");
        let sort_for = |path: &str| {
            if loaded_settings.general.remember_sort_per_location {
                location_settings::sort_for(&location_settings, path)
            } else {
                location_settings::default_sort()
            }
        };
        let left_sort = sort_for(&left_path);
        let right_sort = sort_for(&right_path);

        let view_for = |id: &str| -> PanelViewMode {
            if loaded_settings.general.save_panel_view_mode {
                loaded_settings
                    .panel_view_modes
                    .get(id)
                    .and_then(|s| PanelViewMode::from_str(s))
                    .unwrap_or_default()
            } else {
                PanelViewMode::default()
            }
        };

        let left = Panel {
            panel_id: "left".to_string(),
            slot_id: "left".to_string(),
            tab_kind: TabKind::Listing,
            tab_title_override: None,
            source_id: initial_source_id.clone(),
            path: left_path,
            status: PanelStatus::Loading,
            sort: left_sort,
            filter: None,
            filter_mode_active: false,
            show_hidden: show_hidden_default,
            disk: Default::default(),
            geo: Default::default(),
            view_mode: view_for("left"),
            cursor: 0,
            selection: vec![],
            entries: vec![],
            version: 0,
            panel_epoch: 0,
            calculating_size: HashSet::new(),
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
        };

        let right = Panel {
            panel_id: "right".to_string(),
            slot_id: "right".to_string(),
            tab_kind: TabKind::Listing,
            tab_title_override: None,
            source_id: initial_source_id.clone(),
            path: right_path,
            status: PanelStatus::Loading,
            sort: right_sort,
            filter: None,
            filter_mode_active: false,
            show_hidden: show_hidden_default,
            disk: Default::default(),
            geo: Default::default(),
            view_mode: view_for("right"),
            cursor: 0,
            selection: vec![],
            entries: vec![],
            version: 0,
            panel_epoch: 0,
            calculating_size: HashSet::new(),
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
        };

        let mut panels = HashMap::new();
        panels.insert("left".to_string(), left);
        panels.insert("right".to_string(), right);

        // Seed one single-tab slot per panel. Slot id mirrors the panel id
        // so existing single-panel sessions round-trip identically.
        let mut slots: HashMap<String, PanelSlot> = HashMap::new();
        slots.insert(
            "left".to_string(),
            PanelSlot {
                slot_id: "left".to_string(),
                tab_panel_ids: vec!["left".to_string()],
                active_panel_id: "left".to_string(),
                version: 0,
            },
        );
        slots.insert(
            "right".to_string(),
            PanelSlot {
                slot_id: "right".to_string(),
                tab_panel_ids: vec!["right".to_string()],
                active_panel_id: "right".to_string(),
                version: 0,
            },
        );
        let layout_slots = vec!["left".to_string(), "right".to_string()];

        // Build sources and drivers from volumes.
        #[cfg(unix)]
        let is_spy = std::env::var("FBRO_SPY").is_ok();
        #[cfg(unix)]
        let sock_path =
            std::env::var("FBRO_SPY_SOCK").unwrap_or_else(|_| "/tmp/fbro-spy.sock".to_string());

        let mut sources = HashMap::new();
        let mut eject_info = HashMap::new();
        let mut drivers: HashMap<String, Arc<dyn VfsDriver>> = HashMap::new();
        let global_selections: SharedGlobalSelectionStore =
            Arc::new(std::sync::Mutex::new(GlobalSelectionStore::default()));

        for vol in vols {
            if let Some(info) = vol.eject.clone() {
                eject_info.insert(vol.id.clone(), info);
            }
            let source = Source {
                id: vol.id.clone(),
                name: vol.name,
                kind: "filesystem".to_string(),
                supports: if vol.mounted {
                    supports.clone()
                } else {
                    vec![]
                },
                root_path: vol.root_path,
                mounted: vol.mounted,
                device_path: vol.device_path,
                shadow: false,
                icon_name: None,
                sort_priority: 100,
                read_only: false,
                peer_id: None,
            };
            if vol.mounted {
                let driver: Arc<dyn VfsDriver> = {
                    #[cfg(unix)]
                    if is_spy {
                        let inner = Arc::new(crate::vfs::local::LocalFsDriver);
                        Arc::new(crate::vfs::spy::SpyFsDriver::new(inner, sock_path.clone()))
                    } else {
                        Arc::new(crate::vfs::local::LocalFsDriver)
                    }
                    #[cfg(not(unix))]
                    Arc::new(crate::vfs::local::LocalFsDriver)
                };
                drivers.insert(vol.id.clone(), driver);
            }
            sources.insert(vol.id.clone(), source);
        }

        sources.insert(
            "procs".to_string(),
            Source {
                id: "procs".to_string(),
                name: "procs".to_string(),
                kind: "virtual".to_string(),
                // In hierarchical mode directory entries are intra-driver tree
                // nodes — advertise InternalNavigation so open_entry does not
                // try to hand off to the local FS driver.
                supports: {
                    let mut caps = vec!["ListEntries".to_string(), "DeleteSelection".to_string()];
                    if loaded_settings.general.proc_tree_mode {
                        caps.push(crate::ws::intents::CAP_INTERNAL_NAV.to_string());
                    }
                    caps
                },
                root_path: String::new(),
                mounted: true,
                device_path: None,
                shadow: false,
                icon_name: Some("activity".to_string()),
                sort_priority: 0,
                read_only: false,
                peer_id: None,
            },
        );
        drivers.insert(
            "procs".to_string(),
            Arc::new(crate::vfs::procs::ProcsDriver {
                hierarchical: loaded_settings.general.proc_tree_mode,
            }),
        );
        sources.insert(
            crate::journal::SOURCE_ID.to_string(),
            Source {
                id: crate::journal::SOURCE_ID.to_string(),
                name: "Journal".to_string(),
                kind: "virtual".to_string(),
                supports: vec!["ListEntries".to_string(), "InspectItem".to_string()],
                root_path: String::new(),
                mounted: true,
                device_path: None,
                shadow: false,
                icon_name: Some("history".to_string()),
                sort_priority: 1,
                read_only: true,
                peer_id: None,
            },
        );
        drivers.insert(
            crate::journal::SOURCE_ID.to_string(),
            Arc::new(crate::journal::JournalDriver),
        );
        drivers.insert(
            crate::vfs::global_selection::SOURCE_ID.to_string(),
            Arc::new(crate::vfs::global_selection::GlobalSelectionDriver::new(
                Arc::clone(&global_selections),
            )),
        );

        let share_config = {
            // Best-effort load from `~/.config/fbro/peers.json`. A missing
            // or malformed file yields an empty map — pairing still works,
            // the user just has nobody trusted yet.
            let paired_peers =
                crate::remote::pairing::load_peers(&crate::remote::pairing::default_peers_path())
                    .unwrap_or_default();
            // Restore the user's last sharing toggle + source picks. Same
            // tolerance: missing/corrupt file → defaults (off, empty set).
            let saved =
                crate::remote::share_state::load(&crate::remote::share_state::default_share_path())
                    .unwrap_or_default();
            let shared_roots =
                migrate_saved_shared_roots(&sources, &saved.shared_source_ids, saved.shared_roots);
            let shared_source_ids = shared_roots
                .iter()
                .filter(|root| matches!(root.origin, SharedRootOrigin::Source))
                .map(|root| root.source_id.clone())
                .collect();
            ShareConfig {
                version: 0,
                enabled: saved.enabled,
                allow_ipv6: saved.allow_ipv6,
                shared_source_ids,
                shared_roots,
                paired_peers,
            }
        };

        crate::remote::shared_folder::sync_drivers(&mut drivers, &share_config.shared_roots);

        let note_store = crate::notes::store_for(&loaded_settings.general.notes_folder);
        AppState {
            notifications: Arc::new(crate::notifications::NotificationService::default()),
            remote_notifications: Default::default(),
            remote_journal: Default::default(),
            remote_job_journals: Default::default(),
            panels,
            slots,
            layout_slots,
            sources,
            eject_info,
            ejecting_drives: HashSet::new(),
            drivers,
            file_clipboard: None,
            global_selections,
            focus: "left".to_string(),
            platform,
            job_store: JobStore::new(),
            open_with_requests: HashMap::new(),
            bro_requests: HashMap::new(),
            compare_sessions: HashMap::new(),
            search_stores: HashMap::new(),
            gui_senders: Vec::new(),
            viewer_senders: Vec::new(),
            file_server_port,
            active_viewers: 0,
            has_gui_connected: false,
            bookmarks: crate::bookmarks::load(),
            font_size: crate::persistence::load().font_size.unwrap_or(13),
            panel_split_percent: settings::snap_panel_split(
                i64::from(
                    crate::persistence::load()
                        .panel_split
                        .unwrap_or(settings::DEFAULT_PANEL_SPLIT_PERCENT),
                ),
                loaded_settings.general.panel_min_width_percent,
            ),
            command_revision: 0,
            settings_mutation: std::sync::Arc::new(tokio::sync::Mutex::new(())),
            settings: loaded_settings,
            system_color_scheme: None,
            color_schemes: crate::themes::load_all(),
            location_settings,
            child_processes: HashMap::new(),
            pty_manager: Arc::new(crate::terminal::PtyManager::new()),
            thumb_pool,
            thumb_cache,
            discovered_peers: HashMap::new(),
            cancelled_remote_transfers: HashSet::new(),
            share_config,
            identity: None,
            remote_server_handle: None,
            discovery_handle: None,
            note_store,
            next_editor_session_id: 1,
            editor_flush_requested_at: None,
            pair_listener_handle: None,
            active_handshakes: HashMap::new(),
            pending_cli_opens: Vec::new(),
            pending_peer_retirements: Vec::new(),
            pending_source_recoveries: Vec::new(),
            background_wakeup: None,
        }
    }

    /// Rebuild sources and drivers from a new volume list.
    /// Returns IDs of sources that were removed.
    pub fn rebuild_sources(&mut self, volumes: Vec<crate::platform::VolumeInfo>) -> Vec<String> {
        let supports = local_filesystem_supports();

        #[cfg(unix)]
        let is_spy = std::env::var("FBRO_SPY").is_ok();
        #[cfg(unix)]
        let sock_path =
            std::env::var("FBRO_SPY_SOCK").unwrap_or_else(|_| "/tmp/fbro-spy.sock".to_string());

        let new_ids: HashSet<String> = volumes.iter().map(|v| v.id.clone()).collect();
        self.eject_info = volumes
            .iter()
            .filter_map(|volume| volume.eject.clone().map(|info| (volume.id.clone(), info)))
            .collect();
        // Only consider filesystem-kind sources for removal. Virtual sources
        // (procs, bookmarks, history, archives, search) have their own
        // lifecycle and are not in the volume watcher's purview — leaving
        // them in `old_ids` would let `rebuild_sources` silently delete them
        // any time volumes change.
        let old_ids: HashSet<String> = self
            .sources
            .iter()
            .filter(|(_, src)| !src.shadow && src.kind == "filesystem")
            .map(|(id, _)| id.clone())
            .collect();

        let removed: Vec<String> = old_ids.difference(&new_ids).cloned().collect();
        for id in &removed {
            self.sources.remove(id);
            self.drivers.remove(id);
        }

        // Add or update sources/drivers
        for vol in volumes {
            let make_driver = || -> Arc<dyn VfsDriver> {
                #[cfg(unix)]
                if is_spy {
                    let inner = Arc::new(crate::vfs::local::LocalFsDriver);
                    return Arc::new(crate::vfs::spy::SpyFsDriver::new(inner, sock_path.clone()));
                }
                Arc::new(crate::vfs::local::LocalFsDriver)
            };

            if let Some(existing) = self.sources.get_mut(&vol.id) {
                existing.device_path = vol.device_path.clone();
                existing.name = vol.name.clone();
                // Update existing source if mount status or path changed
                if existing.mounted != vol.mounted || existing.root_path != vol.root_path {
                    existing.mounted = vol.mounted;
                    existing.root_path = vol.root_path;
                    if vol.mounted {
                        existing.supports = supports.clone();
                        if !self.drivers.contains_key(&existing.id) {
                            self.drivers.insert(existing.id.clone(), make_driver());
                        }
                    } else {
                        existing.supports.clear();
                        self.drivers.remove(&existing.id);
                    }
                }
            } else {
                // New source
                let source = Source {
                    id: vol.id.clone(),
                    name: vol.name,
                    kind: "filesystem".to_string(),
                    supports: if vol.mounted {
                        supports.clone()
                    } else {
                        vec![]
                    },
                    root_path: vol.root_path,
                    mounted: vol.mounted,
                    device_path: vol.device_path,
                    shadow: false,
                    icon_name: None,
                    sort_priority: 100,
                    read_only: false,
                    peer_id: None,
                };
                if vol.mounted {
                    self.drivers.insert(vol.id.clone(), make_driver());
                }
                self.sources.insert(vol.id.clone(), source);
            }
        }

        removed
    }

    /// Replace the synchronous startup inventory with the canonical watcher
    /// inventory before the first client snapshot. The two Linux providers use
    /// different stable IDs, so preserve panel paths and rebind their sources.
    pub fn reconcile_initial_volumes(&mut self, volumes: Vec<crate::platform::VolumeInfo>) {
        let removed = self.rebuild_sources(volumes);
        if removed.is_empty() {
            return;
        }
        let removed: HashSet<_> = removed.into_iter().collect();
        let fallback = self.fallback_source_id_for_home();
        let rebindings: Vec<_> = self
            .panels
            .iter()
            .filter(|(_, panel)| removed.contains(&panel.source_id))
            .filter_map(|(panel_id, panel)| {
                source_id_for_local_path(&self.sources, &panel.path)
                    .or_else(|| fallback.clone())
                    .map(|source_id| (panel_id.clone(), panel.source_id.clone(), source_id))
            })
            .collect();
        for (panel_id, old_source_id, source_id) in rebindings {
            if let Some(panel) = self.panels.get_mut(&panel_id) {
                eprintln!(
                    "[fbro] initial volume reconciliation panel={panel_id:?} source={old_source_id:?}->{source_id:?} path={:?}",
                    panel.path
                );
                panel.source_id = source_id;
            }
        }
    }
}

/// Add restored tabs (beyond the first, which `new_default` already seeded)
/// to each slot. Drops tabs whose source isn't currently mounted, falling
/// back to home. Newly-added panels go into AppState.panels in Loading state
/// — the WS server's initial-scan loop picks them up on first GUI connect.
pub fn restore_tabs_from_session(
    state: &mut AppState,
    session_slots: &[crate::persistence::SlotSession],
) {
    use crate::persistence::TabSession;

    if session_slots.is_empty() {
        return;
    }

    let home = state.platform.home_dir();
    let show_hidden_default = state.settings.general.show_hidden_default;
    let default_sort = crate::ws::protocol::SortSpec {
        by: "name".to_string(),
        order: "asc".to_string(),
    };

    let pick_source = |source_id: &Option<String>| -> Option<String> {
        if let Some(sid) = source_id {
            if state.sources.contains_key(sid) && state.drivers.contains_key(sid) {
                return Some(sid.clone());
            }
        }
        None
    };

    for slot_session in session_slots {
        // Only act on slots that already exist (left/right) — sessions written
        // by future multi-slot builds shouldn't accidentally clobber state.
        let Some(slot) = state.slots.get(&slot_session.slot_id).cloned() else {
            continue;
        };
        if slot_session.tabs.is_empty() {
            continue;
        }

        // Saved index → restored panel id, for editor origins.
        let mut restored_ids: Vec<(usize, String)> = Vec::new();
        let first_is_editor = matches!(slot_session.tabs.first(), Some(TabSession::Editor { .. }));
        if !first_is_editor {
            restored_ids.push((0, slot.tab_panel_ids[0].clone()));
        }

        // The first tab corresponds to the existing seed panel — set its
        // path/source from the saved tab so the home-fallback case lines up.
        if let Some(first) = slot_session.tabs.first() {
            let seed_panel_id = slot.tab_panel_ids[0].clone();
            if let Some(panel) = state.panels.get_mut(&seed_panel_id) {
                match first {
                    TabSession::Listing { source_id, path } => {
                        let resolved =
                            pick_source(source_id).unwrap_or_else(|| panel.source_id.clone());
                        let resolved_path = if Path::new(path).is_dir() {
                            path.clone()
                        } else {
                            home.clone()
                        };
                        panel.source_id = resolved;
                        panel.path = resolved_path;
                        panel.tab_kind = TabKind::Listing;
                    }
                    TabSession::Terminal { cwd } => {
                        // Terminal tabs don't restore as live PTYs — fall back
                        // to a plain listing at the recorded cwd.
                        let resolved_path = if Path::new(cwd).is_dir() {
                            cwd.clone()
                        } else {
                            home.clone()
                        };
                        panel.path = resolved_path;
                        panel.tab_kind = TabKind::Listing;
                    }
                    TabSession::Editor { source_id, path, .. } => {
                        // The seed stays a listing: show the file's folder.
                        let folder = Path::new(path).parent().map(|p| p.to_string_lossy().to_string());
                        if let Some(folder) = folder.filter(|f| Path::new(f).is_dir()) {
                            panel.source_id = pick_source(source_id).unwrap_or_else(|| panel.source_id.clone());
                            panel.path = folder;
                        }
                        panel.tab_kind = TabKind::Listing;
                    }
                }
            }
        }
        let extra_tabs: Vec<(usize, &TabSession)> = slot_session
            .tabs
            .iter()
            .enumerate()
            .skip(if first_is_editor { 0 } else { 1 })
            .collect();

        // Build the additional tabs (index 1..). Allocate fresh panel ids
        // inside this slot.
        let mut added_ids: Vec<String> = Vec::new();
        for (saved_index, tab) in extra_tabs {
            let mut editor: Option<crate::editor::EditorTab> = None;
            let (path, source_id) = match tab {
                TabSession::Listing { source_id, path } => {
                    let path = if Path::new(path).is_dir() {
                        path.clone()
                    } else {
                        home.clone()
                    };
                    let source_id = pick_source(source_id).unwrap_or_else(|| {
                        // Inherit source from the seed panel as a last resort.
                        state
                            .panels
                            .get(&slot.tab_panel_ids[0])
                            .map(|p| p.source_id.clone())
                            .unwrap_or_default()
                    });
                    (path, source_id)
                }
                TabSession::Terminal { cwd } => {
                    let path = if Path::new(cwd).is_dir() {
                        cwd.clone()
                    } else {
                        home.clone()
                    };
                    let source_id = state
                        .panels
                        .get(&slot.tab_panel_ids[0])
                        .map(|p| p.source_id.clone())
                        .unwrap_or_default();
                    (path, source_id)
                }
                TabSession::Editor { source_id, path: file, note_store_id, note_id, .. } => {
                    let folder = Path::new(file)
                        .parent()
                        .map(|p| p.to_string_lossy().to_string())
                        .filter(|f| Path::new(f).is_dir());
                    let source_id = pick_source(source_id).unwrap_or_else(|| {
                        state
                            .panels
                            .get(&slot.tab_panel_ids[0])
                            .map(|p| p.source_id.clone())
                            .unwrap_or_default()
                    });
                    if Path::new(file).is_file() {
                        let session_id = state.next_editor_session_id;
                        state.next_editor_session_id += 1;
                        let created_note = note_store_id.clone().zip(note_id.clone()).map(|(store_id, note_id)| {
                            crate::editor::CreatedNote { store_id, note_id }
                        });
                        editor = Some(crate::editor::EditorTab::new(session_id, file.clone(), None, created_note));
                    } else {
                        state.notifications.publish(crate::notifications::NotificationInput {
                            message: format!("{file} no longer exists; its editor tab was not restored."),
                            level: Some(crate::notifications::NotificationLevel::Warning),
                            channels: None,
                        });
                    }
                    (folder.unwrap_or_else(|| home.clone()), source_id)
                }
            };

            if source_id.is_empty() {
                continue;
            }

            // Allocate a panel id within the slot.
            let live_ids: HashSet<String> = state.panels.keys().cloned().collect();
            let new_panel_id = alloc_panel_id(&slot.slot_id, &live_ids);

            let new_panel = Panel {
                panel_id: new_panel_id.clone(),
                slot_id: slot.slot_id.clone(),
                tab_kind: if editor.is_some() { TabKind::Editor } else { TabKind::Listing },
                tab_title_override: None,
                source_id,
                path,
                status: PanelStatus::Loading,
                sort: default_sort.clone(),
                filter: None,
                filter_mode_active: false,
                show_hidden: show_hidden_default,
                disk: Default::default(),
                geo: Default::default(),
                view_mode: PanelViewMode::List,
                cursor: 0,
                selection: vec![],
                entries: vec![],
                version: 0,
                panel_epoch: 0,
                calculating_size: HashSet::new(),
                windowed: false,
                window_start: 0,
                window_count: 0,
                thumbnail_viewport: None,
                window_version: 0,
                source_paths: HashMap::new(),
                navigation_context: Default::default(),
                shadow_source: None,
                terminal_session: None,
                editor,
                git: None,
            };
            state.panels.insert(new_panel_id.clone(), new_panel);
            restored_ids.push((saved_index, new_panel_id.clone()));
            added_ids.push(new_panel_id);
        }

        // Point restored editor tabs back at their origin listing tabs.
        for (saved_index, panel_id) in &restored_ids {
            let Some(TabSession::Editor { origin_index: Some(origin), .. }) = slot_session.tabs.get(*saved_index) else {
                continue;
            };
            let origin_id = restored_ids.iter().find(|(index, _)| index == origin).map(|(_, id)| id.clone());
            if let Some(editor) = state.panels.get_mut(panel_id).and_then(|p| p.editor.as_mut()) {
                editor.origin_panel_id = origin_id;
            }
        }

        // Wire the tabs into the slot, preserving active_index.
        if let Some(live_slot) = state.slots.get_mut(&slot_session.slot_id) {
            for id in &added_ids {
                live_slot.tab_panel_ids.push(id.clone());
            }
            let active_index = slot_session
                .active_index
                .min(live_slot.tab_panel_ids.len().saturating_sub(1));
            live_slot.active_panel_id = live_slot.tab_panel_ids[active_index].clone();
        }
    }

    let restored_panel_ids = state.panels.keys().cloned().collect::<Vec<_>>();
    for panel_id in restored_panel_ids {
        let is_local = state
            .panels
            .get(&panel_id)
            .and_then(|panel| state.drivers.get(&panel.source_id))
            .map(|driver| driver.is_local())
            .unwrap_or(false);
        state.apply_location_settings(&panel_id, is_local);
    }
}

pub type SharedState = Arc<Mutex<AppState>>;

/// Walk all panels and collect the set of host file paths currently in any
/// grid-mode panel's visible window. Used to drive thumbnail-generation
/// priority — only entries the user is actually looking at get the high
/// queue. Caller holds the AppState lock.
pub fn collect_visible_thumb_paths(state: &AppState) -> std::collections::HashSet<String> {
    let mut paths = std::collections::HashSet::new();
    for slot_id in &state.layout_slots {
        let Some(panel) = state
            .slots
            .get(slot_id)
            .and_then(|slot| state.panels.get(&slot.active_panel_id))
        else {
            continue;
        };
        if !matches!(panel.view_mode, PanelViewMode::Grid | PanelViewMode::Geo)
            || panel.tab_kind != TabKind::Listing
            || panel.terminal_session.is_some()
        {
            continue;
        }
        let total = panel.entries.len();
        let Some((epoch, start, count)) = panel.thumbnail_viewport else {
            continue;
        };
        if epoch != panel.panel_epoch {
            continue;
        }
        let start = start.min(total);
        let end = start.saturating_add(count).min(total);
        let dir = panel.path.trim_end_matches(|c| c == '/' || c == '\\');
        for entry in &panel.entries[start..end] {
            if entry.kind != "file"
                && !(entry.kind == "symlink" && entry.target_kind.as_deref() == Some("file"))
            {
                continue;
            }
            if let Some(sp) = &entry.source_path {
                paths.insert(sp.clone());
            } else {
                paths.insert(format!("{}/{}", dir, entry.name));
            }
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::{alloc_panel_id, fallback_source_id_for_home_candidates, AppState, PanelSlot};
    use crate::platform::{EjectInfo, Platform, VolumeInfo};
    use std::collections::HashSet;
    use std::sync::Arc;

    fn slot_with_tabs(tabs: &[&str], active: &str) -> PanelSlot {
        PanelSlot {
            slot_id: "left".into(),
            tab_panel_ids: tabs.iter().map(|id| (*id).to_string()).collect(),
            active_panel_id: active.into(),
            version: 0,
        }
    }

    #[test]
    fn closing_a_tab_that_is_not_shown_leaves_the_shown_tab_alone() {
        let mut slot = slot_with_tabs(&["a", "b", "c"], "a");
        assert_eq!(slot.close_tab_and_reseat("c").as_deref(), Some("a"));
        assert_eq!(slot.tab_panel_ids, ["a", "b"]);
        assert_eq!(slot.active_panel_id, "a");
        assert_eq!(slot.close_tab_and_reseat("b").as_deref(), Some("a"));
        assert_eq!(slot.tab_panel_ids, ["a"]);
        assert_eq!(slot.active_panel_id, "a");
    }

    #[test]
    fn closing_the_shown_tab_reseats_to_the_left_neighbour() {
        let mut slot = slot_with_tabs(&["a", "b", "c"], "b");
        assert_eq!(slot.close_tab_and_reseat("b").as_deref(), Some("a"));
        assert_eq!(slot.tab_panel_ids, ["a", "c"]);
        // A leftmost shown tab falls back to the new first tab.
        let mut slot = slot_with_tabs(&["a", "b", "c"], "a");
        assert_eq!(slot.close_tab_and_reseat("a").as_deref(), Some("b"));
        assert_eq!(slot.active_panel_id, "b");
        // A rightmost shown tab still gets a left neighbour.
        let mut slot = slot_with_tabs(&["a", "b", "c"], "c");
        assert_eq!(slot.close_tab_and_reseat("c").as_deref(), Some("b"));
        assert_eq!(slot.active_panel_id, "b");
    }

    #[test]
    fn closing_a_tab_this_slot_never_held_changes_nothing() {
        let mut slot = slot_with_tabs(&["a", "b"], "a");
        assert_eq!(slot.close_tab_and_reseat("zz"), None);
        assert_eq!(slot.tab_panel_ids, ["a", "b"]);
        assert_eq!(slot.active_panel_id, "a");
    }

    #[test]
    fn generated_panel_ids_are_unique_and_never_reused_after_a_close() {
        let mut live: HashSet<String> = HashSet::new();
        let first = alloc_panel_id("left", &live);
        let second = alloc_panel_id("left", &live);
        assert_ne!(first, second, "rapid creates get distinct ids");
        live.insert(first.clone());
        live.insert(second.clone());
        // Closing a tab frees its id; the allocator must still not hand it out.
        live.remove(&first);
        assert_ne!(alloc_panel_id("left", &live), first, "a closed tab's id stays retired");
        // The slot id remains the prefix, so ids read as tab-of-slot pairs.
        assert!(first.starts_with("left-tab-"), "{first}");
        assert!(alloc_panel_id("right", &live).starts_with("right-tab-"));
    }

    #[test]
    fn local_filesystem_advertises_set_permissions_only_on_unix() {
        let supports = super::local_filesystem_supports();
        assert_eq!(
            supports.iter().any(|cap| cap == "SetPermissions"),
            cfg!(unix)
        );
        assert!(supports.iter().any(|cap| cap == "Rename"));
    }

    #[test]
    fn journal_sort_restores_only_when_location_memory_is_enabled_and_does_not_use_root_sort() {
        use super::location_settings::LocationSettings;
        use crate::ws::protocol::SortSpec;
        let platform: Arc<dyn Platform> = Arc::new(TestPlatform { home: "/".into() });
        let mut state = AppState::new_default(platform.clone(), Default::default(), 0,
            crate::thumb_pool::ThumbPool::start(platform, 1),
            Arc::new(crate::fileserver::ThumbCache::new(1)));
        state.location_settings.clear();
        state.settings.general.remember_sort_per_location = true;
        let remembered = SortSpec { by: "date".into(), order: "asc".into() };
        let root_sort = SortSpec { by: "size".into(), order: "desc".into() };
        state.location_settings.insert("source:journal".into(), LocationSettings { sort: Some(remembered.clone()) });
        state.location_settings.insert("/".into(), LocationSettings { sort: Some(root_sort.clone()) });
        let panel = state.panels.get_mut("left").unwrap();
        panel.source_id = crate::journal::SOURCE_ID.into();
        panel.path = String::new();
        panel.sort = super::location_settings::default_sort();
        assert_eq!(state.apply_location_settings("left", false), Some(remembered.clone()));
        state.panels.get_mut("left").unwrap().path = "/".into();
        assert_eq!(state.apply_location_settings("left", false), Some(remembered.clone()));
        state.settings.general.remember_sort_per_location = false;
        state.panels.get_mut("left").unwrap().sort = root_sort.clone();
        assert_eq!(state.apply_location_settings("left", false), Some(root_sort.clone()));
        state.settings.general.remember_sort_per_location = true;
        assert_eq!(state.apply_location_settings("left", false), Some(remembered));
        let panel = state.panels.get_mut("left").unwrap();
        panel.source_id = "fallback-root".into();
        panel.path = "/".into();
        assert_eq!(state.apply_location_settings("left", true), Some(root_sort));
    }

    #[test]
    fn journal_sort_is_applied_to_restored_tabs_independently_of_filesystem_root() {
        use crate::persistence::{SlotSession, TabSession};
        use crate::ws::protocol::SortSpec;
        let platform: Arc<dyn Platform> = Arc::new(TestPlatform { home: "/".into() });
        let mut state = AppState::new_default(platform.clone(), Default::default(), 0,
            crate::thumb_pool::ThumbPool::start(platform, 1),
            Arc::new(crate::fileserver::ThumbCache::new(1)));
        let local_source = state.panels["left"].source_id.clone();
        let journal_sort = SortSpec { by: "date".into(), order: "desc".into() };
        let root_sort = SortSpec { by: "size".into(), order: "asc".into() };
        state.settings.general.remember_sort_per_location = true;
        state.location_settings.clear();
        state.location_settings.insert("source:journal".into(), super::location_settings::LocationSettings { sort: Some(journal_sort.clone()) });
        state.location_settings.insert("/".into(), super::location_settings::LocationSettings { sort: Some(root_sort.clone()) });
        super::restore_tabs_from_session(&mut state, &[SlotSession { slot_id: "left".into(), active_index: 1,
            tabs: vec![
                TabSession::Listing { source_id: Some("journal".into()), path: "".into() },
                TabSession::Listing { source_id: Some("journal".into()), path: "/".into() },
                TabSession::Listing { source_id: Some(local_source.clone()), path: "/".into() },
            ],
        }]);
        let ids = &state.slots["left"].tab_panel_ids;
        assert_eq!(ids.len(), 3);
        for id in &ids[..2] {
            assert_eq!(state.panels[id].source_id, "journal");
            assert_eq!(state.panels[id].sort, journal_sort);
        }
        assert_eq!(state.panels[&ids[2]].source_id, local_source);
        assert_eq!(state.panels[&ids[2]].sort, root_sort);
    }

    #[test]
    fn thumbnail_visibility_uses_actual_viewport_and_only_active_listing_tabs() {
        let platform: Arc<dyn Platform> = Arc::new(TestPlatform { home: "/".into() });
        let mut state = AppState::new_default(
            platform.clone(),
            Default::default(),
            0,
            crate::thumb_pool::ThumbPool::start(platform, 1),
            Arc::new(crate::fileserver::ThumbCache::new(1)),
        );
        let panel = state.panels.get_mut("left").unwrap();
        panel.view_mode = super::PanelViewMode::Grid;
        panel.path = "/images".into();
        panel.panel_epoch = 7;
        panel.entries = (0..10)
            .map(|index| crate::ws::protocol::EntrySchema {
                name: format!("{index}.jpg"),
                kind: "file".into(),
                target_kind: None,
                browsable_archive: false,
                size: None,
                mtime: None,
                btime: None,
                permissions: None,
                icon_name: None,
                cc: None,
                source_path: None,
                path_hint: None,
                git_status: None,
                git_details: None,
            })
            .collect();
        panel.thumbnail_viewport = Some((7, 3, 2));
        let expected =
            std::collections::HashSet::from(["/images/3.jpg".into(), "/images/4.jpg".into()]);
        assert_eq!(super::collect_visible_thumb_paths(&state), expected);
        let panel = state.panels.get_mut("left").unwrap();
        panel.windowed = true;
        panel.window_start = 0;
        panel.window_count = 10;
        assert_eq!(super::collect_visible_thumb_paths(&state), expected);
        state.panels.get_mut("left").unwrap().panel_epoch += 1;
        assert!(super::collect_visible_thumb_paths(&state).is_empty());
        state.panels.get_mut("left").unwrap().panel_epoch = 7;
        state.slots.get_mut("left").unwrap().active_panel_id = "right".into();
        assert!(super::collect_visible_thumb_paths(&state).is_empty());
        state.slots.get_mut("left").unwrap().active_panel_id = "left".into();
        state.panels.get_mut("left").unwrap().terminal_session = Some(1);
        assert!(super::collect_visible_thumb_paths(&state).is_empty());
    }

    struct TestPlatform {
        home: String,
    }

    impl Platform for TestPlatform {
        fn home_dir(&self) -> String {
            self.home.clone()
        }

        fn open_in_editor(&self, _path: &str) -> Result<String, String> {
            unreachable!()
        }

        fn list_volumes(&self) -> Vec<VolumeInfo> {
            vec![VolumeInfo {
                id: "fallback-root".into(),
                name: "/".into(),
                root_path: "/".into(),
                mounted: true,
                device_path: None,
                eject: None,
            }]
        }
    }

    fn notifications_hash_job_state() -> super::SharedState {
        use crate::jobs::{AppJob, FileOpProgress, HashGenerateBroJobMeta, JobKind, JobState};
        use std::sync::atomic::AtomicBool;
        use tokio::sync::{watch, Mutex};
        let platform: Arc<dyn Platform> = Arc::new(TestPlatform { home: "/".into() });
        let mut app = AppState::new_default(
            platform.clone(),
            Default::default(),
            0,
            crate::thumb_pool::ThumbPool::start(platform, 1),
            Arc::new(crate::fileserver::ThumbCache::new(1)),
        );
        let (cancel_tx, _) = watch::channel(false);
        let (pause_tx, _) = watch::channel(false);
        app.job_store.jobs.insert(
            "hash-job".into(),
            AppJob {
                notification: Default::default(),
                job_id: "hash-job".into(),
                kind: JobKind::HashGenerateBro(HashGenerateBroJobMeta {
                    result: None,
                    terminal_feedback_published: false,
                }),
                source_panel: "left".into(),
                dest_panel: None,
                source_path: "/".into(),
                dest_path: None,
                state: JobState::Running,
                progress: FileOpProgress::default(),
                decision: None,
                error: None,
                background: false,
                paused: false,
                handle: None,
                cancel_tx,
                pause_tx,
                skip_current_file: Arc::new(AtomicBool::new(false)),
                keep_partial_files_on_cancel: Arc::new(AtomicBool::new(false)),
            },
        );
        Arc::new(Mutex::new(app))
    }

    #[tokio::test]
    async fn notifications_worker_delivery_never_rewinds_committed_hash_rows_or_loses_summary() {
        use crate::jobs::{JobKind, JobState};
        use crate::notifications::worker_feedback_sender;
        use crate::ws::protocol::{
            HashGenerateBroFileSchema, HashGenerateBroResultSchema, HashGenerateStatus,
            ServerMessage,
        };
        use crate::ws::server::prepare_connection_job_message;
        use tokio::sync::mpsc;

        let state = notifications_hash_job_state();
        let notifications = state.lock().await.notifications.clone();
        let (gui_tx, mut gui_rx) = mpsc::channel(8);
        let worker_tx = worker_feedback_sender(state.clone(), gui_tx);
        let row = |name: &str, status| HashGenerateBroFileSchema {
            source_path: name.into(),
            hash_path: format!("{name}.b3"),
            algorithm: crate::ws::protocol::HashAlgorithm::Blake3,
            status,
            hash: None,
            error: None,
        };
        let result_message = |items| ServerMessage::HashGenerateBroResult {
            timestamp: 1,
            job_id: "hash-job".into(),
            result: HashGenerateBroResultSchema {
                ignored_count: 0,
                items,
            },
        };
        worker_tx
            .send(result_message(vec![
                row("first", HashGenerateStatus::Pending),
                row("second", HashGenerateStatus::Pending),
            ]))
            .await
            .unwrap();
        worker_tx
            .send(ServerMessage::HashGenerateBroFileResult {
                timestamp: 2,
                job_id: "hash-job".into(),
                item: row("first", HashGenerateStatus::Created),
            })
            .await
            .unwrap();
        worker_tx
            .send(result_message(vec![
                row("first", HashGenerateStatus::Created),
                row("second", HashGenerateStatus::Replaced),
            ]))
            .await
            .unwrap();

        // Receipt of the final producer message is a deterministic barrier:
        // authoritative metadata is committed before GUI delivery begins.
        let initial = gui_rx.recv().await.unwrap();
        let intermediate = gui_rx.recv().await.unwrap();
        let final_result = gui_rx.recv().await.unwrap();
        let initial = prepare_connection_job_message(&state, initial)
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(initial).unwrap()["type"],
            "HashGenerateBroResult"
        );
        {
            let guard = state.lock().await;
            let JobKind::HashGenerateBro(meta) = &guard.job_store.jobs["hash-job"].kind else {
                unreachable!()
            };
            assert_eq!(
                meta.result.as_ref().unwrap().items[0].status,
                HashGenerateStatus::Created,
                "late GUI delivery must not restore pending rows"
            );
            assert_eq!(
                meta.result.as_ref().unwrap().items[1].status,
                HashGenerateStatus::Replaced
            );
        }
        worker_tx
            .send(ServerMessage::JobEvent {
                timestamp: 3,
                job_id: "hash-job".into(),
                event: "Completed".into(),
                files: None,
                progress: None,
                search_progress: None,
                decision: None,
                error: None,
                result_path: None,
                result_panel_id: None,
                skipped: None,
            })
            .await
            .unwrap();
        let terminal = gui_rx.recv().await.unwrap();
        for message in [intermediate, final_result, terminal] {
            prepare_connection_job_message(&state, message)
                .await
                .unwrap();
        }
        let history = notifications.snapshot();
        assert_eq!(
            history.entries.len(),
            1,
            "terminal producer owns one accurate summary"
        );
        assert_eq!(history.entries[0].message, "Saved 2 hash files");
        assert_eq!(
            state.lock().await.job_store.jobs["hash-job"].state,
            JobState::Completed
        );
    }

    #[tokio::test]
    async fn notifications_applied_worker_delivery_preserves_later_cancellation() {
        use crate::jobs::JobState;
        use crate::ws::protocol::ServerMessage;
        use crate::ws::server::prepare_connection_job_message;
        use tokio::sync::mpsc;
        let state = notifications_hash_job_state();
        let (gui_tx, mut gui_rx) = mpsc::channel(2);
        let worker_tx = crate::notifications::worker_feedback_sender(state.clone(), gui_tx);
        let event = |event: &str| ServerMessage::JobEvent {
            timestamp: 1,
            job_id: "hash-job".into(),
            event: event.into(),
            files: None,
            progress: None,
            search_progress: None,
            decision: None,
            error: None,
            result_path: None,
            result_panel_id: None,
            skipped: None,
        };
        worker_tx.send(event("Progress")).await.unwrap();
        let delayed_progress = gui_rx.recv().await.unwrap();
        // Cancellation is authoritative after producer application but before
        // its delayed message reaches the GUI delivery boundary.
        state
            .lock()
            .await
            .job_store
            .jobs
            .get_mut("hash-job")
            .unwrap()
            .state = JobState::Cancelled;
        assert!(
            prepare_connection_job_message(&state, delayed_progress)
                .await
                .is_none(),
            "stale progress cannot revive a cancelled GUI job"
        );
        let delayed_terminal = ServerMessage::AppliedWorkerMessage {
            message: Box::new(event("Completed")),
        };
        let terminal = prepare_connection_job_message(&state, delayed_terminal)
            .await
            .unwrap();
        assert!(matches!(terminal, ServerMessage::JobEvent { event, .. } if event == "Cancelled"));
        assert_eq!(
            state.lock().await.job_store.jobs["hash-job"].state,
            JobState::Cancelled
        );
    }

    #[tokio::test]
    async fn notifications_file_worker_spawn_observes_registered_job_before_emitting() {
        use crate::jobs::{FileOpJobMeta, FileOpType, JobKind, JobState};
        use std::sync::atomic::{AtomicBool, Ordering};
        let state = notifications_hash_job_state();
        let mut job = state
            .lock()
            .await
            .job_store
            .jobs
            .remove("hash-job")
            .unwrap();
        job.kind = JobKind::FileOp(FileOpJobMeta {
            op_type: FileOpType::Copy,
            files: vec![],
            conflict_policy: crate::jobs::ConflictPolicy::Ask,
            error_policy: crate::jobs::ErrorPolicy::Ask,
            apply_to_all_decision: None,
            skipped: vec![],
        });
        let observed_registration = Arc::new(AtomicBool::new(false));
        let observed = observed_registration.clone();
        let producer_state = state.clone();
        let (finished_tx, finished_rx) = tokio::sync::oneshot::channel();
        crate::ws::intents::jobs::register_file_op_and_spawn(&state, job, move || {
            observed.store(
                producer_state
                    .try_lock()
                    .unwrap()
                    .job_store
                    .jobs
                    .contains_key("hash-job"),
                Ordering::SeqCst,
            );
            tokio::spawn(async move {
                let mut message = crate::ws::protocol::ServerMessage::JobEvent {
                    timestamp: 1,
                    job_id: "hash-job".into(),
                    event: "Completed".into(),
                    files: None,
                    progress: None,
                    search_progress: None,
                    decision: None,
                    error: None,
                    result_path: None,
                    result_panel_id: None,
                    skipped: None,
                };
                crate::ws::server::apply_job_event_to_state(&producer_state, &mut message).await;
                let _ = finished_tx.send(());
            })
        })
        .await;
        assert!(
            observed_registration.load(Ordering::SeqCst),
            "producer invocation must observe authoritative job metadata"
        );
        finished_rx.await.unwrap();
        assert_eq!(
            state.lock().await.job_store.jobs["hash-job"].state,
            JobState::Completed
        );
    }

    #[test]
    fn fallback_source_prefers_home_owner() {
        let candidates = [
            ("vol-root", "/", "/"),
            ("vol-home", "/home/user", "home"),
            ("vol-media", "/run/media/user/ssd", "ssd"),
        ];

        assert_eq!(
            fallback_source_id_for_home_candidates(candidates, "/home/user/projects").as_deref(),
            Some("vol-home")
        );
    }

    #[tokio::test]
    async fn notifications_copy_completion_commits_without_a_gui_and_never_replays() {
        use crate::jobs::{FileOpJobMeta, FileOpType, JobKind};
        use crate::notifications::{NotificationChannel, worker_feedback_sender};
        use crate::ws::protocol::ServerMessage;
        let state = notifications_hash_job_state();
        let notifications = {
            let mut guard = state.lock().await;
            let job = guard.job_store.jobs.get_mut("hash-job").unwrap();
            job.kind = JobKind::FileOp(FileOpJobMeta {
                op_type: FileOpType::Copy, files: vec![],
                conflict_policy: crate::jobs::ConflictPolicy::Ask,
                error_policy: crate::jobs::ErrorPolicy::Ask,
                apply_to_all_decision: None,
                skipped: vec![],
            });
            job.notification.start_at(std::time::Instant::now() - std::time::Duration::from_secs(30));
            guard.notifications.clone()
        };
        let (_, mut updates) = notifications.subscribe();
        let (gui_tx, gui_rx) = tokio::sync::mpsc::channel(1);
        drop(gui_rx);
        let worker = worker_feedback_sender(state.clone(), gui_tx);
        let completed = || ServerMessage::JobEvent {
            timestamp: 1, job_id: "hash-job".into(), event: "Completed".into(),
            files: None, progress: None, search_progress: None, decision: None,
            error: None, result_path: None, result_panel_id: None,
            skipped: None,
        };
        worker.send(completed()).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(2), updates.recv()).await.unwrap().unwrap();
        let entries = notifications.snapshot().entries;
        assert_eq!(entries.len(), 1);
        assert!(entries[0].message.contains("Copy finished"));
        assert!(entries[0].channels.contains(&NotificationChannel::Os));
        notifications.clear();
        let _ = updates.recv().await;
        let mut duplicate = completed();
        assert!(crate::ws::server::apply_job_event_to_state(&state, &mut duplicate).await);
        assert!(notifications.snapshot().entries.is_empty());
    }

    #[test]
    fn fallback_source_uses_root_when_home_owner_missing() {
        let candidates = [
            ("vol-root", "/", "/"),
            ("vol-media", "/run/media/user/ssd", "ssd"),
        ];

        assert_eq!(
            fallback_source_id_for_home_candidates(candidates, "/home/user").as_deref(),
            Some("vol-root")
        );
    }

    #[test]
    fn fallback_source_uses_stable_first_available_without_home_or_root() {
        let candidates = [("vol-z", "/mnt/z", "zeta"), ("vol-a", "/mnt/a", "alpha")];

        assert_eq!(
            fallback_source_id_for_home_candidates(candidates, "/home/user").as_deref(),
            Some("vol-a")
        );
    }

    #[test]
    fn fallback_source_returns_none_without_candidates() {
        let candidates: [(&str, &str, &str); 0] = [];
        assert_eq!(
            fallback_source_id_for_home_candidates(candidates, "/home/user"),
            None
        );
    }

    #[test]
    fn initial_reconciliation_preserves_paths_and_rebinds_fallback_ids() {
        let home =
            std::env::temp_dir().join(format!("fbro-initial-volumes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&home).unwrap();
        let platform: Arc<dyn Platform> = Arc::new(TestPlatform {
            home: home.to_string_lossy().into_owned(),
        });
        let mut state = AppState::new_default(
            platform.clone(),
            Default::default(),
            0,
            crate::thumb_pool::ThumbPool::start(platform, 1),
            Arc::new(crate::fileserver::ThumbCache::new(1)),
        );
        assert!(state
            .panels
            .values()
            .all(|panel| panel.source_id == "fallback-root"));
        let old_paths: Vec<_> = state
            .panels
            .values()
            .map(|panel| panel.path.clone())
            .collect();

        state.reconcile_initial_volumes(vec![
            VolumeInfo {
                id: "udisks-root".into(),
                name: "/".into(),
                root_path: "/".into(),
                mounted: true,
                device_path: Some("/org/freedesktop/UDisks2/block_devices/root".into()),
                eject: None,
            },
            VolumeInfo {
                id: "removable".into(),
                name: "SD Card".into(),
                root_path: String::new(),
                mounted: false,
                device_path: Some("/org/freedesktop/UDisks2/block_devices/card".into()),
                eject: None,
            },
        ]);

        assert!(!state.sources.contains_key("fallback-root"));
        assert!(state.sources.contains_key("removable"));
        assert!(state
            .panels
            .values()
            .all(|panel| panel.source_id == "udisks-root"));
        assert_eq!(
            state
                .panels
                .values()
                .map(|panel| panel.path.clone())
                .collect::<Vec<_>>(),
            old_paths
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn eject_metadata_and_job_gate_follow_volume_mount_state() {
        let home = std::env::temp_dir().join(format!("fbro-eject-state-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&home).unwrap();
        let platform: Arc<dyn Platform> = Arc::new(TestPlatform { home: home.to_string_lossy().into_owned() });
        let mut state = AppState::new_default(
            platform.clone(), Default::default(), 0,
            crate::thumb_pool::ThumbPool::start(platform, 1),
            Arc::new(crate::fileserver::ThumbCache::new(1)),
        );
        let usb = VolumeInfo {
            id: "usb".into(), name: "USB".into(), root_path: "/media/usb".into(),
            mounted: true, device_path: Some("/org/freedesktop/UDisks2/block_devices/usb".into()),
            eject: Some(EjectInfo { drive_id: "drive-usb".into(), drive_name: "USB".into(), mounted_volume_count: 1, can_eject_drive: true }),
        };
        let root = || VolumeInfo {
            id: "root".into(), name: "/".into(), root_path: "/".into(),
            mounted: true, device_path: None, eject: None,
        };
        state.rebuild_sources(vec![root(), usb]);
        assert!(state.eject_info.contains_key("usb"));
        state.ejecting_drives.insert("drive-usb".into());
        assert!(state.path_on_ejecting_drive("/media/usb/file"));
        assert!(!state.path_on_ejecting_drive("/media/usb-old/file"));
        state.rebuild_sources(vec![root(), VolumeInfo {
            id: "usb".into(), name: "USB".into(), root_path: String::new(),
            mounted: false, device_path: Some("/org/freedesktop/UDisks2/block_devices/usb".into()), eject: None,
        }]);
        assert!(!state.eject_info.contains_key("usb"));
        assert!(!state.path_on_ejecting_drive("/media/usb/file"));
        std::fs::remove_dir_all(home).unwrap();
    }
}
