# Remote fbro

Two fbro instances can pair over the network so that one browses, copies from,
and validates the other's filesystem. This document describes the remote
transport and the three features built on top of it: **Sync Bro** (integrity
compare), **streaming thumbnails**, and **resumable transfers**.

See also: [spec.md](./spec.md) (overall architecture), [vfs.md](./vfs.md) (the
driver abstraction), [proto.md](./proto.md) (FE↔BE protocol), and
[thumbnails.md](./thumbnails.md) (local thumbnail generation).

---

## 1. Transport

Remote fbro is **SFTP over SSH**, with both ends embedded in the app — there is
no system `sshd` and no external `ssh`/`sftp` binary.

- **Crates:** `russh` (SSH) + `russh-sftp` (SFTP subsystem), both client and
  server. Integrity hashing uses `blake3`.
- **Server:** `FbroServer` / `SftpHandler` in `src-tauri/src/remote/server.rs`
  expose the local sources over SFTP. Default port `DEFAULT_PORT = 7879`.
- **Client:** `SftpFsDriver` in `src-tauri/src/vfs/sftp.rs` is a normal
  `VfsDriver`, so a mounted remote source behaves like any other panel source.
- **Discovery & pairing:** peers are found via mDNS (`_fbro-remote._tcp.local`,
  `src-tauri/src/remote/discovery.rs`). Pairing is an explicit confirm-on-both-
  ends handshake; authentication is **Ed25519 public key** (no passwords).
  The client accepts only the paired raw Ed25519 host key and rejects SSH
  certificates. RSA support is disabled in the embedded SSH library.
  Discovery uses `mdns-sd` 0.22 or newer: Apple P2P interfaces (`awdl`/`llw`)
  and point-to-point interfaces (VPN tunnels) are excluded by default, and
  0.22 stops the endless hostname rename loop caused by the daemon's own
  answers looping back during a probe (seen on macOS: the hostname kept
  incrementing and the probe/announce traffic slowly degraded the network).
  The SRV record points at a per-identity host name,
  `fbro-<fingerprint prefix>.local.`, never one derived from the OS
  hostname, which the system responder (mDNSResponder, Avahi, Windows) owns.
  Peers connect by resolved address, so the host name is never shown or
  dialled. The instance name still carries the human-readable hostname.
- **Read-only by default:** a mounted remote source advertises `readOnly` and
  does not expose write capabilities (`DeleteSelection`, `NewFolder`, …).

### Source menu

Right-clicking a remote source in the source bar, or running `app.source_menu`
(Cmd/Ctrl+Shift+E) while it is the active panel's source, opens the source menu
(`SourceContextMenu`) with:

| Item | Effect |
|---|---|
| Force reconnect | `ReconnectRemoteSource {sourceId}` restarts that source's supervisor session. |
| Sharing settings… | Closes the menu and opens Settings on the Sharing tab. |
| Disconnect `<peer>` | `DisconnectRemotePeer {sourceId}` removes every source and driver of the same peer. |
| Remove source | `RemoveRemoteSource {sourceId}` removes only that source and its driver. |

`RemoveRemoteSource` is session-only and not persisted: the peer's other sources
stay, and a later `ConnectRemotePeer`, `RetryLastPeer` or app restart re-adds
the source because connecting registers everything the peer shares. It replies
with the error `REMOTE_SOURCE_NOT_FOUND` for an unknown id, a non-remote source,
or a source without a driver. It is a journaled command; reconnect and
disconnect are not. Neither removal checks running jobs; a job fails on its next
read. The menu therefore asks for a second activation of Disconnect/Remove while
jobs are queued, running or awaiting a decision (Escape disarms it first, and it
disarms itself after 4 s).

### Connection model

- **Shared session** for browsing/listing/reads: a single persistent SFTP
  session managed by a supervisor task with ~10 s heartbeats and automatic
  reconnect (exponential backoff, capped at 30 s). Each connect attempt is
  bounded to 15 s, so a blackholed host cannot stall the supervisor.
- **Heartbeat verdicts.** A 5 s ping that goes unanswered marks the source
  `unresponsive` (status `unresponsive`, session kept, re-probed every 3 s). A
  second consecutive miss drops the session (`disconnected`, then
  `reconnecting`). An answer after a miss clears it (`connected`).
- **Retirement.** The supervisor times a continuous outage from the first missed
  heartbeat, broken session or failed connect until a live session returns: the
  grey grace period. The wait that ends it depends on use. A source no job is
  using retires after `general.remoteRetireIdleSeconds` (default 30 s, `0` =
  never), so an abandoned peer disappears early. A source a job is reading from
  (`begin_file_op` until `end_file_op`, tracked per driver in `active_ops`,
  paused or not; copies and Sync Bro manifests alike) waits
  `remoteRetireBusySeconds` (default 300 s, never shorter than the idle wait,
  `0` = indefinitely). `effective_retire_after` picks the wait at each decision,
  and a job starting or ending wakes a waiting supervisor so the deadline is
  recomputed at once: when the last job ends, an outage already past the idle
  wait retires immediately. Both values are adjustable live. Past its wait the
  supervisor enters `Dead`, emits `dead` and stops retrying; a manual reconnect
  leaves `Dead` and starts a fresh outage. The status task
  queues the peer's fingerprint in `pending_peer_retirements` and wakes a GUI
  connection, which runs the internal intent `RetireRemotePeer`
  (`ws/intents/remote.rs`). It removes every source of that peer whose driver is
  not `Connected` (a recovered sibling stays), recovers panels showing them to
  home, patches the sources to all GUI clients, and publishes a warning
  notification. Retirement is session-only. A copy still reading from the source
  after the busy wait fails on its next read, and Settings → Sharing warns while
  the busy wait is under 5 minutes; like `RemoveRemoteSource`, Connect or Retry
  last re-adds the sources and the copy can resume.
- **Panels on an unavailable source.** A scan on a source that is
  `Unresponsive`, `Reconnecting` or `Dead` does not sit on the loading throbber
  and does not jump to the home folder. It reports the panel status
  `unreachable` ([proto.md](proto.md)), and the panel shows
  `RemoteUnavailableNotice`: the source, why, and two ways out. **Reconnect now**
  (the same as `ReconnectRemoteSource`) and **Go home** (`NavigateHome`). The
  keyboard has both: Refresh (`R`) also skips the reconnect backoff, and Go Home
  (`~`) leaves a remote panel for the local home folder. When the source
  connects again, the backend queues `RefreshUnreachablePanels` and the panel
  (tabs included) rescans itself. A panel that still lists entries from before
  the source went away shows the same notice as a compact banner above them.
  `NavigateHome` on any remote panel, reachable or not, now switches to the
  local home source instead of asking the peer to list the local home path.
- **Unavailable sources cannot be entered.** The driver mirrors its session
  state into a lock-free `ConnectionHealth` (`SftpFsDriver::health`), written
  only through `DriverState::set_session` so it cannot drift from the session.
  `Connecting` and `Connected` allow a switch (a first connect is waited for by
  the first listing); `Unresponsive`, `Reconnecting` and `Dead` do not. `NavigateToSource` and
  the regular-source branch of `NavigateToHistoryEntry` consult
  `switch_blocker` (`ws/intents/navigation.rs`) before touching the panel, so a
  refused switch changes nothing, not even an open shadow source. The refusal is
  a recoverable `NAVIGATE_FAILED` error (`HISTORY_ENTRY_UNAVAILABLE` for history)
  naming the source and its state. The frontend click on a degraded source
  already sends `ReconnectRemoteSource` instead, and the next/previous source
  commands skip sources that have a status entry. A panel already showing the
  source, including its tabs, stays where it is until the source is retired.
  The source bar dims a source that has a status entry.
- **Live view in the Jobs dialog.** The Sources tab lists each mounted remote
  source with its status (a source without a status entry is connected, a
  reconnecting one shows its next-attempt countdown) and a Reconnect now action.
  The Peers tab lists paired peers, merging three kinds of evidence from
  strongest to weakest: our mounted sources (all healthy: Connected; some down:
  Partly down; all down: Reconnecting or Unreachable), then a fresh mDNS entry
  (resolved within 30 s, as in Settings → Sharing) or an incoming session
  (On the network), else Not seen. Each row also shows the address and age,
  how many sources we browse on the peer and how many are down, and how many
  incoming sessions the peer holds on us. Unpaired mDNS peers are listed
  separately. Incoming sessions are counted from `RemoteSessionStarted/Ended`.
- **Per-job connections** for file operations: each copy/transfer job gets its
  own dedicated SFTP connection (`job_sftp` / `drop_job_connection`, scoped by
  `begin_file_op` / `end_file_op` and the `CURRENT_FILE_OP_JOB` thread-local) so
  concurrent jobs don't contend on one channel.
- **Read-ahead streaming:** single-file reads are prefetched by
  `run_read_ahead` using `SFTP_READ_AHEAD_CHUNKS = 16` workers of
  `SFTP_READ_CHUNK_SIZE = 256 KiB`, reordered through a `BTreeMap` and emitted
  in offset order.

### Paired peer endpoint

A paired peer stores its last known host and SFTP port. The side that starts
pairing records the address it dialled. The side that accepts records the
connecting socket's IP (IPv4, or non-link-local IPv6 when allowed) with the
default SFTP port, so reconnecting works where mDNS does not (direct cable).
mDNS resolution overwrites this guess when it finds the peer.

### Control-path convention

The remote peer is not a generic SFTP server. `SftpHandler::open` inspects the
requested path first: if it matches a `/.fbro-*` control path it performs an
operation and returns the result as in-memory bytes (`HandleState::ControlData`)
instead of opening a real file. This keeps everything inside the one SFTP
channel — no extra ports, no exec channel.

| Control path | Purpose |
|---|---|
| `/.fbro-sources.json` | List shared sources + capabilities (readOnly, thumbnails, manifest support) |
| `/.fbro-thumbnail/{size}/{b64 path}` | Generate a PNG thumbnail on the remote (streaming thumbnails) |
| `/.fbro-manifest/start/{b64 path}` | Begin building an integrity manifest on the remote (Sync Bro) |
| `/.fbro-manifest/status/{job_id}` | Poll manifest progress / collect the finished manifest |
| `/.fbro-manifest/cancel/{job_id}` | Cancel a remote manifest job |
| `/.fbro-transfer-context/{token}` | Tag the current read session with a transfer identity |
| `/.fbro-transfer-status/{token}` | Read `{ "cancelled": boolean }` for this peer’s transfer |
| `/.fbro-integrity/result/{token}/{b64 path}` | Read the server's streaming digest for a transfer |
| `/.fbro-integrity/file/{b64 path}` | Read a full-file blake3 digest of a remote file |

Paths are base64-url-no-pad encoded. The digest algorithm is advertised as
`blake3` (`FBRO_INTEGRITY_ALGORITHM`).

---

## 2. Sync Bro — integrity compare

**Goal:** prove that a local directory tree and a remote directory tree hold
byte-identical files — i.e. that a transfer landed correctly. It is the built-in
bro `builtin:sync-bro`, offered when one panel is local and the other remote.

Entry points: `launch_sync_bro` (`src-tauri/src/ws/intents/bro.rs`) →
`run_sync_bro` (`src-tauri/src/jobs/integrity_compare.rs`).

### How it works

1. **Two manifests, built concurrently.** `run_sync_bro` spawns two
   `spawn_blocking` workers — one per side — and builds both manifests in
   parallel. A manifest is a sorted list of `{ path, size, blake3 }` entries.
2. **The remote tree is hashed on the remote host.** For the remote side the
   client calls `driver.remote_manifest(...)`, which drives the
   `/.fbro-manifest/start|status|cancel` control paths. The remote walks and
   hashes **its own files** (`build_manifest_on_remote`) and returns only the
   manifest — **file bytes never cross the wire**. The client polls status every
   `REMOTE_MANIFEST_POLL_INTERVAL = 500 ms` (stale guard
   `REMOTE_MANIFEST_STALE_TIMEOUT = 60 s`). If the remote does not advertise
   manifest support the remote side fails fast rather than streaming bytes back
   to hash locally.
3. **Both sides use multi-core hashing.** Real local files (on either host) are
   hashed by `hash_local_file_blake3` (`src-tauri/src/vfs/mod.rs`): the file is
   memory-mapped and hashed in 64 MiB windows with `blake3::Hasher::update_rayon`
   (all cores), checking cancellation and reporting byte progress between
   windows. Drivers without a real local path fall back to a single buffered
   streaming read. This is the main reason large-file syncs are fast.
4. **Compare and classify.** `compare_manifests` produces a `CompareSummary`:
   - `matched` — same size and hash
   - `differing` — present on both sides but size/hash differ (carries both
     sizes and both hashes)
   - `local_only` / `remote_only` — present on one side only
   - `unverified` — a hash error on one side prevented comparison
   - `local_errors` / `remote_errors` — files that could not be hashed

### Results in the modal; report file is optional

The summary is sent to the FE as a dedicated `SyncBroResult` message
(`src-tauri/src/ws/protocol.rs`) just before the job's `Completed` event, and
rendered in the job modal (`OperationModal.tsx`): headline counts plus scrollable
categorized lists. **No report file is written automatically.** A "Save report…"
button round-trips the result through the `SaveSyncReport` intent; the backend
formats it (`format_sync_report_from_schema`, reusing the single `format_report`
formatter) and writes `fbro-sync-report.txt` into the local folder, then confirms
with a `SyncReportSaved` message.

E2E coverage lives in `tests/e2e/smoke/cases/remote.mjs` (launch Sync Bro, assert
the structured result arrives with no auto-written file, then save on demand).

---

## 3. Streaming thumbnails

A remote panel in grid view shows real thumbnails without downloading whole
files. See [thumbnails.md](./thumbnails.md) for how thumbnails are generated
locally; this section covers the remote path.

### Server side

`/.fbro-thumbnail/{size}/{b64 path}` is parsed by `thumbnail_request_from_path`
(size clamped to `[32, 512]`). `thumbnail_bytes` resolves the source driver,
checks `settings.general.stream_thumbnails` and `driver.supports_thumbnails()`,
then calls the platform thumbnailer (`platform.get_thumbnail`, e.g.
`src-tauri/src/platform/linux/thumbnail.rs`) on a blocking task and returns PNG
bytes. The bytes are served from memory via the control-data handle. Remote
thumbnail support is advertised per-source in `/.fbro-sources.json` as
`supports_thumbnails = stream_thumbnails && driver.supports_thumbnails()`.

### Client side

The FE never opens the SFTP control path directly. Instead it points `<img>` at
the **local HTTP fileserver** (`src-tauri/src/fileserver.rs`):

```
http://127.0.0.1:{fileServerPort}/__remote_thumb__/{sourceId}/{size}/{mtime}/{fileSize}/{relPath}
```

`handle_remote_thumb` checks a disk cache (`fbro/remote-thumbnails`, keyed by
`blake3(sourceId + path + mtime + fileSize + size)`, ~7-day TTL); on a miss it
fetches the PNG via `SftpFsDriver::remote_thumbnail` (which opens the
`/.fbro-thumbnail/...` control path) and caches it. `mtime`/`fileSize` are in the
key so edits invalidate the cache. Local thumbnails use the sibling
`/__thumb__/{size}/{path}` route.

The FE uses this only when `panel.viewMode === "grid" && panel.supportsThumbnails`
(see `src/components/Panel.tsx`, grid size `GRID_THUMB_SIZE = 128`).

---

## 3b. Viewer media streaming

Video and audio on a `remote:` source play in the viewer through the local
loopback file server, not the chunked WebSocket path:

- Route: `/__remote_media__/{token}/{sourceId}/{path}`. The token is a
  per-process secret (`fileserver::media_token`) delivered in `Welcome`
  (`fileServerToken`) and the viewer URL (`fstoken`). A wrong token is `403`.
- The handler resolves the driver, uses `file_size` and the `Range` header
  (`200`/`206`/`416`), and streams `open_read_at(path, start)` in 256 KiB
  writes bounded by the range length. Ranges are never buffered whole, so an
  open-ended `bytes=0-` from `<video>` is safe. Dropping the reader on a
  client disconnect or seek stops the SFTP read-ahead.
- Viewer reads carry no file-operation job, so they are not transfer jobs.
- Suffix ranges (`bytes=-N`) are answered `416`; media elements do not use them.
- The frontend picks this path in `canUseDirect` from the `remote:` source
  prefix; remote images and PDFs keep using the WebSocket chunks.
- Formats the embedded viewer cannot decode (Matroska on macOS, where WebKit's
  AVFoundation has no demuxer; AVI, WMV, MPEG and FLV on every platform) show
  a hint above the hex preview. `p` or the button sends
  `OpenInPlayer { path, sourceId }`. For a `remote:` source the backend builds
  the same loopback URL (`fileserver::remote_media_url`) and starts mpv, else
  VLC, with it in the playlist file; local files pass their path. Failures
  reply `Error` code `PLAYER_LAUNCH_FAILED` (no player installed, or a source
  that is neither local nor remote fbro). The token stays valid only for the
  running fbro process.

### Consumption flow

The **client** is the fbro that mounted the remote source and plays the file;
the **host** is the paired peer that owns it. Only the client's loopback file
server is reachable by the player. The host sees plain SFTP reads, and no
media-specific traffic.

Embedded viewer (formats the webview decodes):

```mermaid
sequenceDiagram
    autonumber
    participant V as Viewer (client FE)
    participant B as Client backend
    participant FS as Client file server (127.0.0.1)
    participant D as SftpFsDriver (client)
    participant H as Host fbro (SFTP)

    V->>B: ViewFile / ViewerOpenFile (sourceId remote:…, path)
    B-->>V: viewer URL with fsport + fstoken
    Note over V: canUseDirect → remote source and playable media
    V->>FS: GET /__remote_media__/{token}/{sourceId}/{path}<br/>Range: bytes=0-
    FS->>FS: check token (403 if wrong), resolve driver
    FS->>D: file_size(path)
    D->>H: SFTP stat
    H-->>D: size
    FS->>D: open_read_at(path, start)
    D->>H: SFTP reads, 16 × 256 KiB read-ahead
    FS-->>V: 206 Partial Content + bytes (bounded by range)
    V->>FS: seek: new request, Range: bytes=N-
    Note over FS,D: closing the old connection drops the reader,<br/>which stops its read-ahead
    FS->>D: open_read_at(path, N)
    D->>H: SFTP reads from N
    FS-->>V: 206 Partial Content
```

External player (formats the webview cannot decode):

```mermaid
sequenceDiagram
    autonumber
    participant V as Viewer (client FE)
    participant B as Client backend
    participant P as mpv / VLC
    participant FS as Client file server (127.0.0.1)
    participant D as SftpFsDriver (client)
    participant H as Host fbro (SFTP)

    Note over V: needsExternalPlayer → hint above the hex preview
    V->>B: OpenInPlayer { path, sourceId }
    B->>B: remote_media_url(port, sourceId, path)
    B->>B: launch_media_player: first mpv, else VLC,<br/>URL written to the playlist file
    alt no player, or source neither local nor remote
        B-->>V: Error PLAYER_LAUNCH_FAILED
    else player started
        B->>P: spawn with the playlist file
        P->>FS: GET /__remote_media__/{token}/{sourceId}/{path}
        FS->>D: file_size, open_read_at
        D->>H: SFTP stat and reads
        FS-->>P: 200 / 206 + bytes
        P->>FS: seek: Range: bytes=N-
        FS-->>P: 206 Partial Content
    end
```

## 4. Resumable transfers

Copying between hosts must survive interruptions (network drops, cancel) and
prove the result is byte-correct. Two flows exist:

- **Pull copy** — a normal copy job whose source is a remote driver. Driven by
  `copy_file_with_verification` in `src-tauri/src/jobs/file_ops.rs`.
- **Outgoing transfer** — the *remote* peer pushing files to us. Tracked
  server-side as `OutgoingTransfer` (`JobKind::OutgoingTransfer`,
  `src-tauri/src/remote/server.rs`); a transfer is lazily created when the peer
  first opens one of our files and is keyed to a job via the transfer-context
  marker.

Outgoing jobs settle after the last file handle closes and 1.5 seconds pass without
another open or read for that transfer. This includes partial viewer ranges and
handles closed before reading any bytes; byte/file progress remains the actual
amount served. Keeping the shared browsing session connected does not keep the
job running. Later opens invalidate pending completion and resume the same job;
overlapping requests keep it running until all file handles close. Cancellation
stays final.
This serving-side completion describes a settled read request, not proof that
the receiver downloaded or verified the entire file.

### Resume

`resume_candidate` (`file_ops.rs`) decides whether an interrupted copy can
continue: it requires `src.supports_read_at()` and `dst.supports_write_at()` and
a destination that is non-empty but smaller than the source. The resume offset
**rewinds `COPY_RESUME_REWIND_BYTES = 1 MiB`** from the destination size to
re-hash and overwrite any partially written tail, then reads with
`open_read_at(src, offset)` and writes with `open_write_at(dst, offset)`. On the
SFTP client, `open_read_at` spawns the read-ahead workers starting at `offset`.

### Verification (triple digest)

A completed transfer is verified by comparing **three** blake3 digests of the
same bytes (`compare_transfer_digests`):

1. **Remote full-file digest** — read from `/.fbro-integrity/file/{b64 path}`
   (`file_digest`).
2. **Server streaming digest** — computed on the remote *as it serves the bytes*
   and read from `/.fbro-integrity/result/{token}/{b64 path}` (`transfer_digest`).
   The server accumulates this with `OrderedTransferDigest`, which buffers
   out-of-order chunks in a `BTreeMap`, hashes contiguous runs (`drain_contiguous`),
   and finalizes once every byte is covered.
3. **Local destination digest** — hashed from the file just written.

Size and hash must agree across all three. The streaming digest is tied to the
job by the `/.fbro-transfer-context/{token}` marker, which the client opens
(`mark_remote_transfer_context`) before reading so the server knows which
transfer to accumulate.

### Decisions, cancellation, and partial files

- **Conflicts & verification failures** are surfaced to the FE as
  `DecisionRequired` events carrying a `ConflictDecisionSchema`. File conflicts
  offer `resume` (when a resume candidate exists), `overwrite`, `skip`, `cancel`;
  a verification mismatch uses `kind: "verification"` with `retry` / `skip` /
  `abort`. Conflict policy may also be preset (`ask` / `skip` / `overwrite` /
  `resume`).
- **Outgoing cancellation is final on both peers.** Each client operation owns a
  UUID token, stable across retries/reconnects and distinct from its local job id.
  Cancellation records `(authenticated peer fingerprint, client transfer key)`
  in shared backend memory for the app lifetime, including after UI job removal.
  Further opens/reads with that identity return SFTP `PermissionDenied`; a status
  control read reports cancellation without registering or restarting a transfer.
  The client checks status before attempts and after stream errors, preserves a
  typed cancellation through read-ahead, stops its workers, and reports `Cancelled`
  without automatic resume or a verification prompt. Blocking reads and remote
  verification hashing observe cancellation before returning their result.
  Browsing, other transfers, and queued jobs continue; a new copy uses a fresh token.
  Older servers returning `NoSuchFile`/`OpUnsupported` for status retain legacy
  behavior. Both peers must be updated for reliable cancellation propagation.
  This reuses the existing SFTP control mechanism: SFTP v3 has no cancellation
  status, and russh-sftp’s server handler cannot attach a custom status message.
- **Cancel keeps or deletes partials.** A job carries
  `keep_partial_files_on_cancel`. For remote copies the cancel dialog offers
  *Keep Partials* vs *Delete Partials*. Rule: a freshly started copy
  (`resume_offset == 0`) with keep-partials off **deletes** the incomplete
  destination; a resumed copy (`resume_offset > 0`) is **always kept** so it can
  be resumed again.

---

## 5. Relevant settings

### Background notification delivery

Linux can publish remote lifecycle events through the backend notification
service's `os` channel. `general.osNotificationsEnabled` defaults to true;
delivery requires no focused native fbro window, including detached viewers and
diffs. macOS and Windows delivery adapters are deferred to later phases.

Connection notifications cover both outgoing browsing connections and incoming
authenticated peer sessions. State is aggregated per peer and direction and
coalesced over two seconds so per-source connections and unchanged reconnect
attempts do not create duplicate logical connected/disconnected alerts. An open
outgoing mount does not hide incoming connections or disconnections from the same
peer, and incoming sessions do not hide outgoing changes. Messages include the
direction. Discovery and probe-only transport details are not themselves
user-facing connection notifications.

An incoming pairing handshake publishes an informational alert before GUI delivery,
containing the peer name but never the pairing code. The alert expires with the
handshake and offers no approval action; confirmation remains in fbro's existing
pairing dialog. Locally initiated handshakes do not publish incoming-request
alerts.

Transfer starts qualify immediately. Successful or cancelled ends require at
least 30 seconds of execution, including subsequent pauses/decision waits;
operation failures bypass the cutoff. Publication is correlated by stable
operation/transfer identity rather than emitted for every GUI client or reconnect.
The initiating instance combines overlapping copy and transfer terminal feedback
into one summary.

Serving-side “transfer ended” follows the existing job/session lifecycle, whose
1.5-second idle completion heuristic can later resume the same transfer. It does
not promise that the receiver verified the complete copy. No new completion
handshake or remote wire format is introduced in this phase. See
[notifications.md](notifications.md) for delivery, focus, and expiry policy.

### Durable remote activity journal

The backend records remote activity in the existing SQLite `journal_events`
table. The read-only Journal VFS lists these records alongside existing command
events and exposes each record as readable event text followed by a JSON
`Payload:` section. This uses the existing schema and remote wire protocol;
there is no migration or historical backfill.

Journal recording belongs to the operation or peer lifecycle, before notification
delivery. It runs without GUI clients and is independent of notification history,
native focus, OS notification settings, delivery channels, and the 30-second OS
cutoff. Clearing Notifications leaves the Journal intact; notification publication
and history housekeeping remain excluded from command journaling. Journal write
failures are diagnostic and do not change operation results.

| Kind / filename prefix | Phases |
|---|---|
| `remote-transfer_v1_` | `started`, `resumed`, `ended`, `completed`, `cancelled`, `failed` |
| `remote-hash_v1_` | `started`, `completed`, `cancelled`, `failed` |
| `remote-sync_v1_` | `started`, `completed`, `cancelled`, `failed` |
| `remote-connection_v1_` | `connected`, `disconnected` |
| `remote-pairing_v1_` | `requested`, `paired`, `rejected`, `timeout`, `failed`, `revoked` |

Filenames append the phase and unique event UUID, for example
`remote-transfer_v1_ended_<event-uuid>.log`. Each payload contains a stable UUID
`operationId`, increasing `sequence`, UTC `timestampMs`, `kind`, `phase`,
`peerFingerprint`, `peerName`, `direction`, and operation-specific `details`.
Peer identity is populated when known; credentials, pairing codes, nonces, and
raw key material are never recorded. Both pairing initiators and receivers record
requests and their terminal outcomes, unlike the incoming-only OS request alert.
Connection records follow per-peer, per-direction transitions rather than
individual SFTP channels or GUI subscriptions. Failed explicit Connect/Retry
attempts record one failure with the known peer and endpoint, without inventing
a connected/disconnected interval; unchanged automatic retry noise is excluded.
Revocation records the local
removal of a paired peer.

Job details include `jobId`, backend-owned file-list snapshots, known source and
destination roots/locations, actual progress, and terminal errors or comparison
summaries when available. File details retain names and known paths so a summary
can be inspected after the live job disappears. Serving records omit destinations
unknown to that instance. Progress reports actual bytes served or processed;
an idle viewer read does not imply that the complete file was downloaded or
verified. Sync Bro records the initiating compare and the serving manifest/hash
work in their respective instances.

Every serving transfer idle interval records `ended`. Later reads record
`resumed` and another `ended` under the same `operationId`, retaining the job's
file snapshot and progress. Cancellation and failure are final and cannot resume.
Tagged transfers retain their known file set across replacement SFTP sessions.
Each record's `progress` describes its current job; `operationTotals.bytesServed`
retains the sum of bytes actually served across those jobs, including retry reads.
It does not invent unique-file completeness across resumed ranges. Hash failures
retain the bytes already observed before the error.
Lifecycle claims deduplicate repeated GUI delivery and completion races without
suppressing later idle intervals. Records are queued in order to a dedicated
writer; SQLite work does not run under the shared application-state lock.

### Shared folders

Settings → Sharing retains the source/Home/bookmark checkboxes and adds a
Search-style path input, suggestions select, and Add button. Current folder is
offered from the active local filesystem listing; source/Home/bookmark
suggestions come from the backend. Selecting a suggestion fills the input.
Enter or Add submits once, shows “Adding…”, and waits for backend confirmation.
Failures retain the entered path and show an inline error. Input history uses
the existing Alt+Down interaction; Escape dismisses history before Settings.
Folder configuration remains available while remote access is off.

`AddSharedFolder` validates an existing, enumerable local directory with the
running user's actual permissions on a blocking worker. `~` expands to Home;
relative paths resolve against the supplied local panel, otherwise Home.
Canonical-equivalent existing shares are reused. New roots have stable hashed
IDs, basename labels, and `origin: "folder"`. Their local VFS drivers are
internal registry entries, independent of mounted volume Sources. Peers receive
the same read-only SFTP capabilities as existing shares, including thumbnails,
integrity manifests, and transfers. Normal filesystem permissions apply to
each child read; validation does not recursively preflight the tree.

Added folders form a separate checkbox group. Unchecking removes the root and
its internal driver. Version-2 share.json persists folder roots alongside older
source/Home/bookmark roots; startup recreates the drivers even if a saved folder
is temporarily unavailable. Such folders remain removable in Settings, and
remote access fails normally until their paths become accessible again.

Sharing patches broadcast to GUI/observer connections with increasing versions;
clients discard older sharing patches. New roots appear on the peer's next
Connect/Retry last; existing remote mounts do not automatically discover shares.

- `settings.general.stream_thumbnails` — gates remote (and local) thumbnail
  generation; when off, peers advertise no thumbnail support.
- Sharing toggles (`EnableSharing`, `SetSharedTargets`, `SetSharedSources`,
  IPv6) control which local sources are exposed to paired peers.
- Conflict policy and verification policy are passed when a copy job is started.

---

## 6. Troubleshooting: mDNS discovery

If a peer (e.g. a Mac) cannot see a Linux instance, the usual cause is the
firewall blocking mDNS re-announcements. Allow UDP 5353:

```sh
# UFW
sudo ufw allow 5353/udp comment 'mDNS'

# or, if firewalld is in play
sudo firewall-cmd --permanent --add-service=mdns
sudo firewall-cmd --reload
```
