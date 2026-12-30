import type { ColorSchemeCatalog } from "../theme/colorSchemes";

// ─── Domain types ────────────────────────────────────────────────────────────

export interface VFSEntry {
  name: string;
  kind: "file" | "directory" | "symlink" | "other";
  /** Resolved type for a local symlink; absent when its target is unavailable. */
  targetKind?: "file" | "directory" | "other";
  /** The backend can mount this file as a navigable archive shadow source. */
  browsableArchive?: boolean;
  size?: number;
  mtime?: string;
  btime?: string; // birth time — file creation; not available on all platforms/filesystems
  permissions?: string;
  iconName?: string;
  /** Color class hint — a short CSS class name (e.g. "cc-dir", "cc-archive"). */
  cc?: string;
  /** Real absolute path when the entry's logical name differs from its filesystem
   *  path (e.g. search-result entries). Absent for all normal entries. */
  sourcePath?: string;
  /** Compact parent-path context for ambiguous names in flat virtual listings. */
  pathHint?: string;
  gitStatus?: string;
  gitDetails?: {
    changedCount: number;
    samplePaths: string[];
  };
}

export interface GitChange {
  path: string;
  oldPath?: string;
  indexStatus: string;
  worktreeStatus: string;
}

export interface GitRemoteBranch {
  name: string;
  refName: string;
}

export interface GitRepoStatus {
  root: string;
  branch: string;
  detached: boolean;
  clean: boolean;
  stagedCount: number;
  modifiedCount: number;
  untrackedCount: number;
  conflictedCount: number;
  upstream?: string;
  aheadCount?: number;
  behindCount?: number;
  branches: string[];
  remoteBranches: GitRemoteBranch[];
  changes: GitChange[];
  /** Untracked files exceeded the backend limit and are left out of `changes`; `untrackedCount` is the total. */
  untrackedOmitted: boolean;
}

/** A ref decoration on a log entry (`git log` %D). */
export interface GitLogRef {
  name: string;
  /** `head` | `branch` | `remote` | `tag` */
  kind: "head" | "branch" | "remote" | "tag" | string;
}

/** One `git log` row for the repository modal Log tab. */
export interface GitLogEntry {
  hash: string;
  shortHash: string;
  subject: string;
  authorName: string;
  authorEmail: string;
  /** ISO-8601 author date. */
  authorDate: string;
  /** Branches / tags / remotes pointing at this commit. */
  refs?: GitLogRef[];
}

export interface Source {
  id: string;
  name: string;
  kind: "filesystem" | "virtual" | "remote";
  supports: string[];
  capabilities: {
    readOnly: boolean;
    supportsStreaming: boolean;
    supportsJobs: boolean;
  };
  rootPath: string;
  mounted: boolean;
  eject?: {
    driveName: string;
    mountedVolumeCount: number;
    canEjectDrive: boolean;
  };
  storageClass?: "internal-ssd" | "rotational" | "removable-external" | "remote" | "virtual" | "unknown";
  /** Missing metadata from older backends disables speculative loading. */
  prefetchEligible?: boolean;
  freeBytes?: number;
  totalBytes?: number;
  shadow?: boolean;
  iconName?: string;
  /** Set on remote sources — peer that owns it. Drives the volume-bar
   *  label suffix and the read-only badge tooltip. */
  peer?: SourcePeer;
}

export interface SourcePeer {
  name: string;
  fingerprint: string;
  os?: string;
}

export interface GlobalSelectionSummary {
  id: string;
  name: string;
  itemCount: number;
  createdAt: string;
}

// ─── Remote-fbro: discovery / pairing / sharing ──────────────────────────────

export interface DiscoveredPeer {
  id: string;
  name: string;
  host: string;
  port: number;
  os?: string;
  pubkeyFp?: string;
  paired: boolean;
  /** Unix millis of last `ServiceResolved`. The FE dims rows whose
   *  lastSeen is older than a short threshold. */
  lastSeen: number;
}

export interface PairedPeer {
  fingerprint: string;
  name: string;
  os?: string;
  pairedAt: number;
  lastSeen?: number;
  lastHost?: string;
  lastSftpPort?: number;
  lastPairPort?: number;
  /** Unix seconds when the last endpoint was learned from mDNS or connect. */
  lastEndpointSeenAt?: number;
}

export interface ShareConfig {
  version?: number;
  enabled: boolean;
  allowIpv6: boolean;
  sharedSourceIds: string[];
  sharedRoots: SharedRoot[];
  shareSuggestions: SharedRoot[];
  pairedPeers: PairedPeer[];
  /** Our own Ed25519 fingerprint. Surfaced so the user can compare it
   *  against what a peer sees during pairing. */
  fingerprint?: string;
}

export interface SharedRoot {
  id: string;
  name: string;
  path: string;
  sourceId: string;
  origin: "source" | "home" | "bookmark" | "folder";
  iconName?: string;
}

export interface PendingPairing {
  handshakeId: string;
  code: string;
  name: string;
  os?: string;
  pubkeyAlgo: string;
  peerFingerprint: string;
  expiresAt: number;
  /** Decision already sent by this frontend; the transport may still be
   * waiting for the other peer. */
  localDecision: boolean | null;
}

export interface ShadowSource {
  parentSourceId: string;
  parentPath: string;
  archivePath: string;
  cursorHint?: string;
}

export type TabKind = "listing" | "terminal" | "editor";

/** Built-in editor tab state carried by `tabKind: "editor"` panels. */
export interface EditorTabInfo {
  /** Frontend cache key for the CodeMirror state; new for every tab. */
  sessionId: number;
  /** Canonical local path of the edited file. */
  filePath: string;
  fileName: string;
  /** Listing tab Escape returns to, when there is one. */
  originPanelId: string | null;
  /** Bumped on every save, reload, and Keep both; quick preview refreshes on it. */
  savedVersion: number;
  /** True for a note created by `CreateNote`. */
  isNote: boolean;
}

/** A source-bar entry that hands off to a real source (e.g. the notes folder). */
export interface PinnedLocation {
  id: string;
  name: string;
  iconName: string;
  /** Intent sent with `{ panelId, requestId }` when activated. */
  action: string;
  /** Rendered right after this source; at the end when absent or missing. */
  afterSourceId?: string;
}

export interface PanelSlot {
  slotId: string;
  tabPanelIds: string[];
  activePanelId: string;
  version: number;
}

export interface DiskGroup {
  name: string;
  count: number;
  size: number;
  mix: Record<string, number>;
}
export interface DiskPage {
  index: number;
  size: number;
  bytes: number;
  entries: VFSEntry[];
}

export interface DiskView {
  mode: "auto" | "type" | "date" | "flat";
  revision: number;
  trail: string[];
  groups: DiskGroup[];
  order: number[];
  count: number;
  total: number;
  mix: Record<string, number>;
}

export interface PanelState {
  diskView?: DiskView;
  panelId: string;
  /** Slot this panel belongs to. Panels sharing a slot are sibling tabs. */
  slotId: string;
  /** Tab kind — "listing" for folder view, "terminal" for promoted PTY tab. */
  tabKind: TabKind;
  /** User-supplied tab title; when absent, derived from path/cwd. */
  tabTitle?: string;
  path: string;
  status: "loading" | "ready" | "error" | "unreachable";
  sourceId: string;
  sort: { by: string; order: "asc" | "desc" };
  filter: null | { mode: string; value: string };
  filterModeActive: boolean;
  showHidden: boolean;
  viewMode: "list" | "grid" | "disk" | "geo";
  geoLayout?: "list" | "grid";
  geoBounds?: number[] | null;
  geoScan?: number;
  geoFocus?: [string, [number, number]] | null;
  geoCount?: number;
  geoGroups?: [number, string, [number, number]][][];
  diskPage?: DiskPage;
  /** True if the underlying source supports OS-native or fbro-managed
   *  thumbnails (host-path-backed: local FS, search results). When false,
   *  grid mode is rejected and the toggle command is a no-op. */
  supportsThumbnails: boolean;
  cursor: number;
  selection: number[];
  selectedEntries: FileOpFile[];
  entries: VFSEntry[];
  version: number;
  panelEpoch: number;
  calculatingSize: string[];
  totalCount?: number;
  totalSize?: number;
  windowStart?: number;
  /** Monotonic counter for window-slice patches. Independent from `version` so
   *  fast scroll-driven RequestWindow responses can't be dropped by the
   *  structural-version guard (see store reducer). */
  windowVersion?: number;
  /** One-shot viewport adjustment emitted by a live listing replacement. */
  viewportAnchor?: { version: number; delta: number };
  /** Alternating-row phase retained across cursor-anchored live prepends. */
  zebraPhase?: number;
  shadowSource?: ShadowSource;
  /** When set, this panel is hosting an embedded terminal split with this PTY session id. */
  terminalSessionId?: number;
  /** Set for `tabKind: "editor"` panels. */
  editor?: EditorTabInfo;
  git?: GitRepoStatus;
}

export interface LayoutDomain {
  /** Active panel id per slot (slot order). Kept for back-compat. */
  panels: string[];
  /** Ordered slot ids — drives the visible layout left-to-right. */
  slots: string[];
  /** Left panel width, percent of the panel area (backend-snapped). */
  splitPercent: number;
}

export interface SearchParams {
  paths: string[];
  depth: string;
  fileMask?: string | null;
  maskMode: string;
  contentQuery?: string | null;
  sizeOp?: "interval" | "gt" | "lt" | "eq";
  sizeValue?: number;
  sizeMax?: number;
  sizeUnit?: "B" | "KiB" | "MiB" | "GiB";
  timeOp?: "interval" | "before" | "after" | "relative";
  timeValue?: string;
  timeTo?: string;
  /** `;`-joined ignore list the search used; null when it ignored nothing. */
  ignorePatterns?: string | null;
}

export interface SearchResult {
  name: string;
  kind: string;
  size?: number;
  mtime?: string;
  parentPath: string;
  fullPath: string;
  sourceId: string;
}

export interface SearchProgress {
  scanned: number;
  matched: number;
  currentPath: string;
  estimatedPercent?: number;
  newResults: SearchResult[];
}

export interface Job {
  jobId: string;
  kind: "file-op" | "fp-bro" | "search" | "outgoing-transfer" | "sync-bro" | "fedup-bro" | "hash-check-bro" | "hash-generate-bro" | "remote-manifest";
  type: string;
  state: "Queued" | "Running" | "AwaitingDecision" | "Completed" | "Cancelled" | "Failed";
  paused: boolean;
  supportsPause: boolean;
  startedAt: number;
  sourcePanel: string;
  sourcePath: string;
  destPanel?: string;
  destPath?: string;
  resultPath?: string;
  resultPanelId?: string;
  files: FileOpFile[];
  progress?: FileOpProgress;
  /** Items the backend could not transfer or delete, in arrival order. */
  skipped?: SkippedItem[];
  decision?: DecisionRequest;
  error?: string;
  // Search-specific fields
  searchSourceId?: string;
  searchParams?: SearchParams;
  searchResults?: SearchResult[];
  searchScanned?: number;
  searchMatched?: number;
  searchCurrentPath?: string;
  searchEstimatedPercent?: number;
  // Sync Bro-specific fields
  syncResult?: SyncBroResult;
  reportSavedPath?: string;
  // Fedup Bro-specific fields
  fedupResult?: FedupBroResult;
  hashCheckResult?: HashCheckBroResult;
  hashGenerateResult?: HashGenerateBroResult;
  hashCheckReportError?: string;
}

export interface JobQueue {
  activeJobId?: string;
  jobIds: string[];
  completedCount: number;
}

export interface SyncBroDiff {
  path: string;
  localSize: number;
  remoteSize: number;
  localHash: string;
  remoteHash: string;
}

export interface SyncBroError {
  path: string;
  message: string;
}

export interface SyncBroResult {
  matched: number;
  differing: SyncBroDiff[];
  localOnly: string[];
  remoteOnly: string[];
  unverified: string[];
  localErrors: SyncBroError[];
  remoteErrors: SyncBroError[];
}

export interface FedupBroFile {
  path: string;
  size: number;
  mtime?: number;
  hash: string;
}

export interface FedupBroGroup {
  hash: string;
  size: number;
  keeper: FedupBroFile;
  duplicates: FedupBroFile[];
}

export interface FedupBroError {
  path: string;
  message: string;
}

export interface FedupBroResult {
  duplicateGroups: number;
  duplicateFiles: number;
  reclaimableBytes: number;
  scannedFiles: number;
  scannedBytes: number;
  groups: FedupBroGroup[];
  errors: FedupBroError[];
  groupOffset: number;
  groupLimit: number;
  groupTotal: number;
  errorOffset: number;
  errorLimit: number;
  errorTotal: number;
}

export interface DirSizeTask {
  taskId: number;
  panelId: string;
  entryName: string;
  fullPath: string;
  enqueuedAt: number;
  startedAt?: number;
  lastProgressAt?: number;
  status: "Queued" | "Running" | "Cancelling";
  dirsScanned: number;
  filesScanned: number;
  bytesScanned: number;
  errors: number;
  currentPath?: string;
  currentAction?: string;
}

export interface SkippedItem {
  path: string;
  reason: string;
  /** "copy" | "move" | "delete", used to phrase notifications. */
  opType: string;
  /** True only for an explicit Skip choice; skip-all/Skip policy are silent. */
  notify?: boolean;
}

export interface FileOpProgress {
  totalFiles: number;
  completedFiles: number;
  skippedFiles: number;
  currentFile?: string;
  statusText?: string;
  currentFileBytesTotal: number;
  currentFileBytesCopied: number;
  totalBytesTotal: number;
  totalBytesCopied: number;
  currentFilePercent?: number;
  overallPercent?: number;
}

export interface DecisionRequest {
  kind?: "conflict" | "error" | "verification" | "bro-output" | string;
  source: string;
  destination: string;
  message?: string;
  options: string[];
  supportsApplyToAll: boolean;
}

export interface FileOpFile {
  name: string;
  size?: number;
  kind: string;
  sourcePath?: string;
  /** Backend-resolved destination name in job metadata. */
  destName?: string;
  /** Backend-resolved source location, independent of later panel navigation. */
  location?: { sourceId: string; path: string; parentPath: string; cursorHint: string };
}

export type DuplicateNamePolicy = "exclude" | "suffix";

export interface KeyStroke {
  key: string;
  shift?: boolean;
  ctrl?: boolean;
  alt?: boolean;
  meta?: boolean;
}

export interface KeyBinding {
  strokes: KeyStroke[];
  /** When non-empty, the binding only matches when the focused panel's
   *  viewMode is in this list. Absent/empty = applies in all modes. */
  modes?: ("list" | "grid")[];
}

export interface InteractiveCommand {
  id: string;
  category: string;
  title: string;
  bindings: KeyBinding[];
  defaultBindings: KeyBinding[];
  customized: boolean;
  intentName?: string;
}

export interface OpenWithAppItem {
  id: string;
  label: string;
  detail?: string;
  isDefault: boolean;
  source: "system" | "supplement";
}

export interface BroInputItem {
  path: string;
  name: string;
  kind: string;
}

export interface BroOutputItem {
  label: string;
  defaultValue?: string;
}

export interface BroParamChoice {
  value: string;
  label: string;
}

export interface BroParamItem {
  id: string;
  label: string;
  kind: "int" | "password" | "bool" | "choice";
  required: boolean;
  defaultValue?: string;
  minValue?: number;
  maxValue?: number;
  /** Present only for `kind: "choice"`, in display order. */
  choices?: BroParamChoice[];
}

export interface BroPreItem {
  score: number;
  reason: string;
}

export interface BroItem {
  id: string;
  name: string;
  version: string;
  source: string;
  detail?: string;
  protocol: "fnf" | "fp";
  pre: BroPreItem;
  output?: BroOutputItem;
  params: BroParamItem[];
}

export interface BroCatalogItem {
  id: string;
  name: string;
  description: string;
}

export interface JobStart {
  jobId: string;
  kind: "file-op" | "fp-bro" | "search" | "outgoing-transfer" | "sync-bro" | "fedup-bro" | "hash-check-bro" | "hash-generate-bro" | "remote-manifest";
  opType: string;
  files: FileOpFile[];
  sourcePanel: string;
  sourcePath: string;
  destPanel?: string;
  destPath?: string;
  initialState: Job["state"];
  totalFiles: number;
  totalBytesTotal: number;
  background: boolean;
  supportsPause: boolean;
  resultPath?: string;
  resultPanelId?: string;
  requestId?: string;
  searchSourceId?: string;
  searchParams?: SearchParams;
}

export type FileOpType = "copy" | "move" | "delete";
export type ConflictPolicy = "ask" | "skip" | "overwrite" | "resume";
export type ErrorPolicy = "ask" | "skip";
export type VerificationPolicy = "fail" | "prompt";

export interface PendingOp {
  opType: FileOpType;
  files: FileOpFile[];
  sourcePanel: string;
  destPanel?: string;
  destPath?: string;
  conflictPolicy: ConflictPolicy;
  /** Virtual VFS driver id (e.g. git-blob clipboard). */
  sourceId?: string;
}

export interface NavigateOkMessage {
  type: "NavigateOk";
  timestamp: number;
  panelId: string;
}

export interface EjectSourceOkMessage {
  type: "EjectSourceOk";
  timestamp: number;
  requestId: string;
  sourceId: string;
  action: "unmount-volume" | "eject-drive";
}

export interface EjectSourceFailedMessage {
  type: "EjectSourceFailed";
  timestamp: number;
  requestId: string;
  sourceId: string;
  code: string;
  message: string;
}

export interface SyncBroResultMessage {
  type: "SyncBroResult";
  timestamp: number;
  jobId: string;
  result: SyncBroResult;
}

export interface HashGenerateBroFile {
  sourcePath: string;
  hashPath: string;
  algorithm: HashAlgorithm;
  status: "pending" | "hashing" | "created" | "replaced" | "skipped" | "error" | "cancelled";
  hash: string | null;
  error: string | null;
}
export interface HashGenerateBroResult {
  ignoredCount: number;
  items: HashGenerateBroFile[];
}
export interface HashGenerateBroResultMessage {
  type: "HashGenerateBroResult";
  timestamp: number;
  jobId: string;
  result: HashGenerateBroResult;
}
export interface HashGenerateBroFileResultMessage {
  type: "HashGenerateBroFileResult";
  timestamp: number;
  jobId: string;
  item: HashGenerateBroFile;
}

/** Chosen by the backend from the sidecar extension (`.b3`, `.md5`, `.sha256`, …). */
export type HashAlgorithm = "blake3" | "md5" | "sha1" | "sha224" | "sha256" | "sha384" | "sha512";

export interface HashCheckBroFile {
  hashPath: string;
  counterpartPath: string;
  algorithm: HashAlgorithm;
  status: "pending" | "checking" | "matched" | "mismatched" | "error" | "cancelled";
  expectedHash: string | null;
  actualHash: string | null;
  error: string | null;
}

export interface HashCheckBroResult {
  ignoredCount: number;
  items: HashCheckBroFile[];
}

export interface HashCheckBroResultMessage {
  type: "HashCheckBroResult";
  timestamp: number;
  jobId: string;
  result: HashCheckBroResult;
}

export interface HashCheckBroFileResultMessage {
  type: "HashCheckBroFileResult";
  timestamp: number;
  jobId: string;
  item: HashCheckBroFile;
}

export interface HashCheckReportSavedMessage {
  type: "HashCheckReportSaved";
  timestamp: number;
  jobId: string;
  path: string;
}

export interface HashCheckReportFailedMessage {
  type: "HashCheckReportFailed";
  timestamp: number;
  jobId: string;
  message: string;
}

export interface FedupBroResultMessage {
  type: "FedupBroResult";
  timestamp: number;
  jobId: string;
  result: FedupBroResult;
}

export interface FedupBroResultPageMessage {
  type: "FedupBroResultPage";
  timestamp: number;
  jobId: string;
  result: FedupBroResult;
}

export interface FedupReportSavedMessage {
  type: "FedupReportSaved";
  timestamp: number;
  jobId: string;
  path: string;
}

export interface FedupDeleteDryRunReadyMessage {
  type: "FedupDeleteDryRunReady";
  timestamp: number;
  jobId: string;
  scriptPath: string;
  manifestPath: string;
  scriptDir: string;
}

export interface SyncReportSavedMessage {
  type: "SyncReportSaved";
  timestamp: number;
  jobId: string;
  path: string;
}

export interface ExternalClipboardReadyMessage {
  type: "ExternalClipboardReady";
  timestamp: number;
  panelId: string;
  opType: Extract<FileOpType, "copy" | "move">;
  files: FileOpFile[];
  destPath: string;
  /** Virtual VFS driver for internal clipboard paste. */
  sourceId?: string;
}

export interface ExternalClipboardWrittenMessage {
  type: "ExternalClipboardWritten";
  timestamp: number;
  opType: Extract<FileOpType, "copy" | "move">;
  itemCount: number;
}

export interface TextClipboardWrittenMessage {
  type: "TextClipboardWritten";
  timestamp: number;
  /** Lowercase noun for the toast, e.g. "full path" or "3 full paths". */
  what: string;
}

export interface FileClipboardWrittenMessage {
  type: "FileClipboardWritten";
  timestamp: number;
  itemCount: number;
  name: string;
  label?: string;
}

// ─── Client → BE messages ────────────────────────────────────────────────────

export interface HelloMessage {
  type: "Hello";
  timestamp: number;
  protocolVersion: string;
  client: {
    kind: "gui" | "viewer";
    name: string;
    supports: string[];
  };
}

export interface IntentMessage {
  type: "Intent";
  timestamp: number;
  name: string;
  scope?: string | { from?: string; to?: string };
  args?: Record<string, unknown>;
  options?: Record<string, unknown>;
}

// ─── BE → Client messages ────────────────────────────────────────────────────

export interface WelcomeMessage {
  type: "Welcome";
  timestamp: number;
  protocolVersion: string;
  sessionId: string;
  fileServerPort: number;
  fileServerToken: string;
}

export interface BookmarkEntry {
  name: string;
  path: string;
}

export type ToolbarButton =
  | { kind: "command"; id: string; showLabel: boolean }
  | { kind: "bro"; id: string; label: string; showLabel: boolean }
  | { kind: "bookmark"; path: string; label: string; showLabel: boolean }
  | { kind: "program"; path: string; label: string; showLabel: boolean }
  | { kind: "separator" };

export interface ToolbarSettings {
  appearance: "perButton" | "icons" | "labels" | "both";
  placement: "hidden" | "top" | "bottom";
  items: ToolbarButton[];
}

export interface GeneralSettings {
  toolbar: ToolbarSettings;
  toolbarDefaults: ToolbarSettings;
  showHiddenDefault: boolean;
  showButtonBar: boolean;
  /** Smallest share of the panel area, in percent, a panel may be dragged to. */
  panelMinWidthPercent: number;
  panelSizeCacheSeconds: number;
  diskExplorerCacheMinutes: number;
  geoMapStyle: string;
  osNotificationsEnabled: boolean;
  /** Seconds an unused remote source may stay unreachable (greyed out) before it is removed; 0 never removes it. */
  remoteRetireIdleSeconds: number;
  /** The same while a job is reading from the source; 0 waits indefinitely. */
  remoteRetireBusySeconds: number;
  /** Built-in editor tabs: wrap long lines. */
  editorWordWrap: boolean;
  /** Built-in editor tabs: line-number gutter. */
  editorLineNumbers: boolean;
  /** Built-in editor tabs: draw tabs, spaces and trailing whitespace. */
  editorShowWhitespace: boolean;
  /** Read-only backend capability; native delivery is introduced per platform. */
  supportsOsNotifications: boolean;
  supportsOsNotificationSettings: boolean;
  /** Read-only host for notification help copy. */
  osNotificationPlatform: "linux" | "macos" | "windows" | "none";
  rememberWindowState: boolean;
  preserveAttributes: boolean;
  autoResumeCopies: boolean;
  ludicrousMode: boolean;
  enableHeic2any: boolean;
  maxImageSizeMb: number;
  savePanelViewMode: boolean;
  rememberSortPerLocation: boolean;
  locationSettingsCount: number;
  /** Backend capability: fbro manages generation settings and the disk cache. */
  iconCacheDir: string;
  iconCacheRevision: number;
  supportsManagedThumbnails: boolean;
  enableVideoThumbnails: boolean;
  thumbnailMaxImageSizeMb: number;
  thumbnailVideoFrameSkip: number;
  streamThumbnails: boolean;
  sessionPath: string;
  bookmarksPath: string;
  /** Empty string on platforms that don't use the fbro-managed thumbnailer. */
  thumbnailCacheDir: string;
  thumbnailCacheItemCount: number;
  thumbnailCacheSizeBytes: number;
  persistPanelTabs: boolean;
  procTreeMode: boolean;
  /** Persisted manual scheme choice; only the Settings UI reads it. */
  colorScheme: string;
  followSystemColorScheme: boolean;
  /** Read-only: the scheme to render, resolved by the backend. */
  activeColorScheme: string;
  /** Read-only: custom schemes loaded from the themes folder. */
  colorSchemes?: ColorSchemeCatalog;
  /** Read-only: OS light/dark preference; null while unavailable. */
  systemColorScheme: "dark" | "light" | null;
  /** "auto" | "custom" | "internal" */
  sevenzipExtractor: string;
  sevenzipCustomPath: string;
  /** Absolute path the backend resolved given the mode + custom path; empty if it'll fall back to the in-process extractor. */
  sevenzipResolvedPath: string;
  /** Newline-separated wildcard names Fedup Bro ignores when default ignores are enabled. */
  fedupDefaultIgnorePatterns: string;
  /** Last ignore list used by a search; the Search dialog's default. */
  searchIgnorePatterns: string;
  /** Read-only built-in ignore list (Search dialog reset). */
  searchIgnorePatternsDefault: string;
  compareMaxFileSizeMb: number;
  /** "internal" | "external" | "auto" */
  compareDifferMode: string;
  diffViewMode: "split" | "unified";
  compareExternalCommand: string;
  /** "nano" | "vim" */
  quickTerminalEditor: string;
  zshEmacsKeymap: boolean;
  /** Configured notes folder; empty means the default `<config>/scratch`. */
  notesFolder: string;
  /** Read-only: the folder notes actually use. */
  notesFolderResolved: string;
  /** macOS only: default keys for the button-bar commands. */
  buttonBarKeys: "numbers" | "function";
  /** macOS only: the one-time offer to switch to function keys was answered. */
  functionKeysOfferAnswered: boolean;
  /** Read-only: macOS "use F1, F2, etc. as standard function keys"; null off macOS. */
  systemFunctionKeysStandard: boolean | null;
}

export interface ModalSizePreference {
  width: number;
  height: number;
}

export interface SettingsState {
  general: GeneralSettings;
  modalSizes: Record<string, ModalSizePreference>;
}

export interface ChildProcess {
  pid: number;
  name: string;
  label: string;
  started_at: number;
}

export type NotificationLevel = "info" | "warning" | "error";
export type NotificationChannel = "toast" | "log" | "os";

export interface NotificationInput {
  message: string;
  level?: NotificationLevel;
  channels?: Exclude<NotificationChannel, "os">[];
}

export interface Notification {
  id: string;
  timestamp: number;
  message: string;
  level: NotificationLevel;
  channels: NotificationChannel[];
}

export interface NotificationsSnapshot {
  version: number;
  entries: Notification[];
}

export type NotificationsPatch =
  | { added: Notification; removedIds: string[] }
  | { clear: true };

export type NotificationReply =
  | { type: "PublishNotificationOk"; timestamp: number; requestId: string; notificationId: string }
  | { type: "PublishNotificationFailed"; timestamp: number; requestId: string; code: string; message: string }
  | { type: "ClearNotificationsOk"; timestamp: number; requestId: string }
  | { type: "ClearNotificationsFailed"; timestamp: number; requestId: string; code: string; message: string };

export interface StateSnapshotMessage {
  type: "StateSnapshot";
  timestamp: number;
  domains: {
    layout?: LayoutDomain;
    panels?: Record<string, PanelState>;
    slots?: Record<string, PanelSlot>;
    sources?: Source[];
    focus?: string;
    jobs?: Job[];
    jobQueue?: JobQueue;
    dirSizeQueue?: { tasks: DirSizeTask[] };
    commands?: InteractiveCommand[];
    commandRevision?: number;
    bookmarks?: BookmarkEntry[];
    fontSize?: number;
    settings?: SettingsState;
    discoveredPeers?: DiscoveredPeer[];
    shareConfig?: ShareConfig;
    globalSelections?: GlobalSelectionSummary[];
    notifications?: NotificationsSnapshot;
    pinnedLocations?: PinnedLocation[];
  };
}

export interface StatePatchMessage {
  type: "StatePatch";
  timestamp: number;
  domain: "commands" | "panels" | "layout" | "slots" | "focus" | "selections" | "jobs" | "jobQueue" | "sources" | "dirSizeQueue" | "bookmarks" | "procs" | "settings" | "discoveredPeers" | "shareConfig" | "globalSelections" | "notifications";
  entityId?: string;
  version: number;
  patch: {
    appendEntries?: VFSEntry[];
    status?: PanelState["status"];
    sort?: PanelState["sort"];
    cursor?: number;
    path?: string;
    sourceId?: string;
    entries?: VFSEntry[];
    filter?: PanelState["filter"];
    filterModeActive?: boolean;
    selection?: number[];
    selectedEntries?: FileOpFile[];
    [key: string]: unknown;
  };
}

export interface JobStartedMessage {
  type: "JobStarted";
  timestamp: number;
  job: JobStart;
}

export interface JobEventMessage {
  type: "JobEvent";
  timestamp: number;
  jobId: string;
  event: "Queued" | "Progress" | "DecisionRequired" | "Completed" | "Failed" | "Cancelled" | "Paused" | "Resumed" | "FileSkipped";
  files?: FileOpFile[];
  progress?: FileOpProgress;
  searchProgress?: SearchProgress;
  decision?: DecisionRequest;
  error?: string;
  skipped?: SkippedItem;
  resultPath?: string;
  resultPanelId?: string;
}

export interface ErrorMessage {
  type: "Error";
  timestamp: number;
  code: string;
  message: string;
  recoverable: boolean;
  extra?: Record<string, unknown>;
}

export interface QuitConfirmRequiredMessage {
  type: "QuitConfirmRequired";
  timestamp: number;
  activeJobs: number;
}

export interface FileChunkMessage {
  type: "FileChunk";
  timestamp: number;
  path: string;
  offset: number;
  /** Hex-encoded bytes. */
  data: string;
  eof: boolean;
  fileSize?: number;
}

export interface ViewerFindMatch {
  byteOffset: number;
  byteLength: number;
  lineNumber: number;
}

export interface ViewerMetadataResult {
  type: "ViewerMetadataResult";
  timestamp: number;
  requestId: string;
  entries: { directory: string; name: string; value: string }[];
  gps: [number, number] | null;
  error: string | null;
}

export interface ViewerFindResultsMessage {
  type: "ViewerFindResults";
  timestamp: number;
  requestId: string;
  path: string;
  matches: ViewerFindMatch[];
  done: boolean;
  truncated: boolean;
  error?: string;
}

export interface MarkdownPreviewMessage {
  type: "MarkdownPreview";
  timestamp: number;
  path: string;
  html: string;
  links: Array<{ id: string; path: string }>;
}

export interface RenameOkMessage {
  type: "RenameOk";
  timestamp: number;
  panelId: string;
}

export interface MkdirOkMessage {
  type: "MkdirOk";
  timestamp: number;
  panelId: string;
}

export interface TouchFileOkMessage {
  type: "TouchFileOk";
  timestamp: number;
  panelId: string;
}

// ── Built-in editor tabs (file level) ──
export interface EditorOpenFailedMessage {
  type: "EditorOpenFailed";
  timestamp: number;
  requestId: string;
  code: string;
  message: string;
}

export interface EditorSessionReadyMessage {
  type: "EditorSessionReady";
  timestamp: number;
  requestId: string;
  panelId: string;
  sessionId: number;
  /** Text with "\n" line endings and no BOM. */
  text: string;
  eol: "lf" | "crlf";
  bom: boolean;
  /** Set when Keep both saved the local text as a sibling copy. */
  conflictCopyPath?: string;
}

export interface EditorSessionFailedMessage {
  type: "EditorSessionFailed";
  timestamp: number;
  requestId: string;
  panelId: string;
  code: string;
  message: string;
}

export interface SaveEditorOkMessage {
  type: "SaveEditorOk";
  timestamp: number;
  requestId: string;
  panelId: string;
  revision: number;
}

export interface SaveEditorFailedMessage {
  type: "SaveEditorFailed";
  timestamp: number;
  requestId: string;
  panelId: string;
  revision: number;
  /** STALE, MISSING, IO, TOO_LARGE, NOT_LOCAL, … */
  code: string;
  message: string;
}

export interface EditorFileChangedMessage {
  type: "EditorFileChanged";
  timestamp: number;
  panelId: string;
  sessionId: number;
  state: "modified" | "missing";
}

export interface EditorFlushRequestedMessage {
  type: "EditorFlushRequested";
  timestamp: number;
  requestId: string;
}

// ── Notes ──
export interface NoteCreatedMessage {
  type: "NoteCreated";
  timestamp: number;
  requestId: string;
  panelId: string;
  storeId: string;
  noteId: string;
  editorPanelId: string;
}

export interface NoteCreateFailedMessage {
  type: "NoteCreateFailed";
  timestamp: number;
  requestId: string;
  code: string;
  message: string;
}

export interface OpenNotesFailedMessage {
  type: "OpenNotesFailed";
  timestamp: number;
  requestId: string;
  code: string;
  message: string;
}

export interface SetPermissionsOkMessage {
  type: "SetPermissionsOk";
  timestamp: number;
  panelId: string;
}

export interface ViewerFile {
  panelId: string;
  path: string;
  sourceId: string;
  filename: string;
  fileSize: number | null;
  isLocal: boolean;
  initialFindQuery: string | null;
}

export type ViewerTarget =
  | { kind: "file"; file: ViewerFile }
  | { kind: "directory"; name: string }
  | { kind: "empty" }
  | { kind: "error"; message: string };

export interface ViewerFileReadyMessage {
  type: "ViewerFileReady";
  timestamp: number;
  requestId: string;
  target: ViewerTarget;
}

export interface ViewerFileChangedMessage {
  type: "ViewerFileChanged";
  timestamp: number;
  path: string;
  filename: string;
  sourceId: string;
  panelId: string;
  fileSize?: number;
  isLocal?: boolean;
  isBinary?: boolean;
}

export interface DryRunReadyMessage {
  type: "DryRunReady";
  timestamp: number;
  scriptPath: string;
  scriptDir: string;
}

export interface OpenWithOptionsReadyMessage {
  type: "OpenWithOptionsReady";
  timestamp: number;
  requestId: string;
  apps: OpenWithAppItem[];
}

export interface OpenWithOptionsFailedMessage {
  type: "OpenWithOptionsFailed";
  timestamp: number;
  requestId: string;
  message: string;
}

export interface BroOptionsReadyMessage {
  type: "BroOptionsReady";
  timestamp: number;
  requestId: string;
  inputs: BroInputItem[];
  bros: BroItem[];
}

export interface BroOptionsFailedMessage {
  type: "BroOptionsFailed";
  timestamp: number;
  requestId: string;
  message: string;
}

export interface BroCatalogReadyMessage {
  type: "BroCatalogReady";
  timestamp: number;
  requestId: string;
  bros: BroCatalogItem[];
}

export interface BroCatalogFailedMessage {
  type: "BroCatalogFailed";
  timestamp: number;
  requestId: string;
  message: string;
}

export interface GitLogReadyMessage {
  type: "GitLogReady";
  timestamp: number;
  panelId: string;
  requestId: string;
  commits: GitLogEntry[];
  hasMore: boolean;
}

export interface GitCommitShowReadyMessage {
  type: "GitCommitShowReady";
  timestamp: number;
  panelId: string;
  requestId: string;
  hash: string;
  message: string;
  changes: GitChange[];
}

export interface GitActionFinishedMessage {
  type: "GitActionFinished";
  timestamp: number;
  panelId: string;
  action: string;
  activityId?: string;
  success: boolean;
  message?: string;
  suggestedUrl?: string;
  code?: string;
  suggestedBranchName?: string;
}

export interface InitGitRepositoryOkMessage {
  type: "InitGitRepositoryOk";
  timestamp: number;
  panelId: string;
  requestId: string;
  path: string;
  branch: string;
}

export interface InitGitRepositoryFailedMessage {
  type: "InitGitRepositoryFailed";
  timestamp: number;
  panelId: string;
  requestId: string;
  code: string;
  message: string;
}

export interface InputRequiredMessage {
  type: "InputRequired";
  timestamp: number;
  panelId: string;
  requestId: string;
  kind: "password" | "text";
  prompt: string;
}

export interface PrefetchCacheStatus {
  entryCount: number;
  totalBytes: number;
  maxEntries: number;
}

export interface ClearIconCacheOkMessage {
  type: "ClearIconCacheOk";
  timestamp: number;
  requestId: string;
}
export interface OpenOsNotificationSettingsOkMessage {
  type: "OpenOsNotificationSettingsOk";
  timestamp: number;
  requestId: string;
}
export interface OpenOsNotificationSettingsFailedMessage {
  type: "OpenOsNotificationSettingsFailed";
  timestamp: number;
  requestId: string;
  code: string;
  message: string;
}
export interface ColorSchemeSavedMessage {
  type: "ColorSchemeSaved";
  timestamp: number;
  requestId: string;
  /** `custom:<slug>` */
  id: string;
}
export interface ColorSchemeFailedMessage {
  type: "ColorSchemeFailed";
  timestamp: number;
  requestId: string;
  /** BAD_COLOR_SCHEME | THEME_IO */
  code: string;
  message: string;
}
export interface ClearIconCacheFailedMessage {
  type: "ClearIconCacheFailed";
  timestamp: number;
  requestId: string;
  code: string;
  message: string;
}

export interface CacheStatusReadyMessage {
  type: "CacheStatusReady";
  timestamp: number;
  prefetchCache: PrefetchCacheStatus;
}

export interface ThumbnailQueue {
  running: number;
  queued: number;
  maxConcurrent: number;
  backgroundWaitMs: number;
  tasks: Array<{
    path: string;
    size: number;
    status: "Running" | "Queued" | "Cancelling";
    priority: "foreground" | "visible" | "background";
    speculative: boolean;
  }>;
}

export interface ThumbnailQueueReadyMessage {
  type: "ThumbnailQueueReady";
  timestamp: number;
  requestId: string;
  queue: ThumbnailQueue;
}

export interface TerminalSessionOpenedMessage {
  type: "TerminalSessionOpened";
  timestamp: number;
  panelId: string;
  sessionId: number;
}

export interface TerminalClosedMessage {
  type: "TerminalClosed";
  timestamp: number;
  panelId: string;
  sessionId: number;
}

// ─── Remote / pairing events ─────────────────────────────────────────────────

export interface PairingRequestedMessage {
  type: "PairingRequested";
  timestamp: number;
  handshakeId: string;
  /** Zero-padded 6-digit string. */
  code: string;
  /** Self-reported machine name of the other side. */
  name: string;
  os?: string;
  pubkeyAlgo: string;
  /** Fingerprint derived from the public key exchanged during this handshake. */
  peerFingerprint: string;
  /** Unix millis when the handshake auto-aborts. */
  expiresAt: number;
}

export interface PairingResolvedMessage {
  type: "PairingResolved";
  timestamp: number;
  handshakeId: string;
  outcome: "paired" | "rejected" | "timeout";
  fingerprint?: string;
}

export interface RemoteSessionStartedMessage {
  type: "RemoteSessionStarted";
  timestamp: number;
  fingerprint: string;
  sourceId: string;
}

export interface RemoteSessionEndedMessage {
  type: "RemoteSessionEnded";
  timestamp: number;
  fingerprint: string;
  sourceId: string;
}

export type RemoteSourceStatusValue =
  | "connected"
  | "unresponsive"
  | "reconnecting"
  | "disconnected"
  | "dead";

export interface RemoteSourceStatusMessage {
  type: "RemoteSourceStatus";
  timestamp: number;
  sourceId: string;
  status: RemoteSourceStatusValue;
  message?: string;
  /** Unix millis of the next scheduled reconnect attempt. */
  nextRetryAt?: number;
}

/** Per-source status as stored in the FE state, indexed by sourceId. */
export interface RemoteSourceStatus {
  status: RemoteSourceStatusValue;
  message?: string;
  nextRetryAt?: number;
}

export interface CompareTarget {
  panelId: string;
  sourceId: string;
  path: string;
  name: string;
  size?: number;
}

export interface CompareDiffRow {
  kind: "equal" | "delete" | "insert";
  leftLine?: number;
  rightLine?: number;
  leftText?: string;
  rightText?: string;
}

export interface CompareDiffResult {
  left: CompareTarget;
  right: CompareTarget;
  rows: CompareDiffRow[];
  unified: string;
  identical: boolean;
  navigation?: {
    currentIndex: number;
    total: number;
  };
}

export interface CompareDiffReadyMessage {
  type: "CompareDiffReady";
  timestamp: number;
  requestId: string;
  result: CompareDiffResult;
}

export interface CompareDiffFailedMessage {
  type: "CompareDiffFailed";
  timestamp: number;
  requestId: string;
  message: string;
}

// ─── Union types ─────────────────────────────────────────────────────────────

export interface AddSharedFolderOkMessage {
  type: "AddSharedFolderOk";
  timestamp: number;
  requestId: string;
  targetId: string;
  path: string;
}

export interface AddSharedFolderFailedMessage {
  type: "AddSharedFolderFailed";
  timestamp: number;
  requestId: string;
  code: string;
  message: string;
}

export interface CommandBindingConflict { commandId: string; title: string; modes: ("list" | "grid")[] }
export type CommandBindingsReply =
  | { type: "CommandBindingsOk"; timestamp: number; requestId: string; revision: number }
  | { type: "CommandBindingsConflict"; timestamp: number; requestId: string; revision: number; conflicts: CommandBindingConflict[] }
  | { type: "CommandBindingsFailed"; timestamp: number; requestId: string; revision: number; code: string; message: string };

export type CommandBindingsIntent =
  | { name: "SetCommandBindings"; args: { requestId: string; commandId: string; bindings: KeyBinding[]; revision: number; override: boolean } }
  | { name: "ResetCommandBindings"; args: { requestId: string; commandId: string; revision: number; override: boolean } }
  | { name: "ResetAllCommandBindings"; args: { requestId: string; revision: number } };

export type BEMessage =
  | CommandBindingsReply
  | NotificationReply
  | AddSharedFolderOkMessage
  | AddSharedFolderFailedMessage
  | WelcomeMessage
  | StateSnapshotMessage
  | StatePatchMessage
  | JobStartedMessage
  | JobEventMessage
  | ErrorMessage
  | QuitConfirmRequiredMessage
  | FileChunkMessage
  | ViewerMetadataResult
  | ViewerFindResultsMessage
  | MarkdownPreviewMessage
  | RenameOkMessage
  | MkdirOkMessage
  | TouchFileOkMessage
  | EditorOpenFailedMessage
  | EditorSessionReadyMessage
  | EditorSessionFailedMessage
  | SaveEditorOkMessage
  | SaveEditorFailedMessage
  | EditorFileChangedMessage
  | EditorFlushRequestedMessage
  | NoteCreatedMessage
  | NoteCreateFailedMessage
  | OpenNotesFailedMessage
  | SetPermissionsOkMessage
  | NavigateOkMessage
  | EjectSourceOkMessage
  | EjectSourceFailedMessage
  | SyncBroResultMessage
  | HashGenerateBroResultMessage
  | HashGenerateBroFileResultMessage
  | HashCheckBroResultMessage
  | HashCheckBroFileResultMessage
  | HashCheckReportSavedMessage
  | HashCheckReportFailedMessage
  | FedupBroResultMessage
  | FedupBroResultPageMessage
  | FedupReportSavedMessage
  | FedupDeleteDryRunReadyMessage
  | SyncReportSavedMessage
  | ExternalClipboardReadyMessage
  | ExternalClipboardWrittenMessage
  | FileClipboardWrittenMessage
  | TextClipboardWrittenMessage
  | ViewerFileChangedMessage
  | ViewerFileReadyMessage
  | DryRunReadyMessage
  | OpenWithOptionsReadyMessage
  | OpenWithOptionsFailedMessage
  | BroOptionsReadyMessage
  | BroOptionsFailedMessage
  | BroCatalogReadyMessage
  | BroCatalogFailedMessage
  | GitLogReadyMessage
  | GitCommitShowReadyMessage
  | GitActionFinishedMessage
  | InitGitRepositoryOkMessage
  | InitGitRepositoryFailedMessage
  | InputRequiredMessage
  | ClearIconCacheOkMessage
  | ClearIconCacheFailedMessage
  | OpenOsNotificationSettingsOkMessage
  | ColorSchemeSavedMessage
  | ColorSchemeFailedMessage
  | OpenOsNotificationSettingsFailedMessage
  | CacheStatusReadyMessage
  | { type: "GeoLocationReady"; timestamp: number; requestId: string; available: boolean }
  | ThumbnailQueueReadyMessage
  | TerminalSessionOpenedMessage
  | TerminalClosedMessage
  | PairingRequestedMessage
  | PairingResolvedMessage
  | RemoteSessionStartedMessage
  | RemoteSessionEndedMessage
  | RemoteSourceStatusMessage
  | CompareDiffReadyMessage
  | CompareDiffFailedMessage;

export type FEMessage = HelloMessage | IntentMessage;
