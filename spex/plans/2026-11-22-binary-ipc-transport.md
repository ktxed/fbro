# Binary IPC Transport Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

Status: draft, awaiting discussion · 2026-11-22

**Goal:** Fbro's own windows (main, `viewer-*`, `diff-*`) talk to the embedded backend over Tauri IPC with a binary (MessagePack) encoding instead of JSON over `ws://127.0.0.1:7878`. WebSocket remains only as an opt-in automation port.

**Architecture:** First pull the per-connection session loop out of `ws/server.rs` so it no longer depends on tungstenite. It then reads `Inbound` frames from an mpsc and writes `Outbound` frames to a `SessionSink`. After that, add a per-connection codec (JSON or MessagePack, chosen in `Hello.client.supports`) and a second transport: a `tauri::ipc::Channel` for BE→FE and an `invoke` with a raw body for FE→BE. Both transports carry the same tagged binary frames. The WebSocket listener starts only when `FBRO_WS_BIND` is set (smoke observers, showcase, frontend-only windows).

**Tech Stack:** Tauri 2 IPC (`tauri::ipc::Channel`, `tauri::ipc::Request` with `InvokeBody::Raw`), `rmp-serde` (Rust), `@msgpack/msgpack` (TS), `criterion` (benchmarks only).

**Spec:** `spex/proto.md` (§2 Transport & Framing, §5 Handshake) and `spex/spec.md`. Both are updated in Task 7.

## Why, and what "faster" means here

Tauri 2 does have a faster built-in path than a loopback WebSocket. Its IPC runs
over the webview's custom protocol (`ipc://`), with no TCP and no WS framing, and
it can move raw bytes (`ArrayBuffer`) without JSON. Our real costs today are
probably elsewhere, though:

- `FileChunk.data` is **hex-encoded**, so every viewer byte costs 2 bytes plus a JS decode.
- Each message is `JSON.stringify` / `JSON.parse` on both sides.
- The loopback WS hop itself (likely the smallest cost).

V8's `JSON.parse` is very fast, and MessagePack decoding in JS can be *slower*
on string-heavy payloads such as directory listings. So binary encoding is not
an automatic win. **Task 0 measures this first, and its numbers decide how far
we go** (see the memory rule "measure before optimizing": devtools + criterion,
no custom harness).

Free side effect: today any local process can connect to `127.0.0.1:7878` and
send intents (delete, move…) with no authentication. With IPC, the default
app no longer opens that port.

## Decisions (proposed; to be confirmed in discussion)

| # | Decision |
|---|---|
| D1 | The transport for embedded windows is **Tauri IPC**: a `Channel<InvokeResponseBody>` (Raw) for BE→FE and `invoke("fbro_send", Uint8Array, {headers})` for FE→BE. Rejected: Tauri events (JSON-only, broadcast, slower), and custom URI scheme streaming (no server push). |
| D2 | The encoding is **MessagePack**: `rmp_serde::to_vec_named` (keeps field names, so `types.ts` stays as it is) + `@msgpack/msgpack`. Options considered: CBOR (`ciborium` + `cbor-x`), roughly equivalent, rejected only because `rmp-serde` is more mature with internally tagged enums. Protobuf/FlatBuffers/Cap'n Proto need schema + codegen, which clashes with the hand-mirrored types and the `serde_json::Value` patches (a full rewrite). bincode/postcard have no JS decoder. |
| D3 | One framing for both transports: `[tag:u8][…]`. `0x01` terminal out, `0x02` terminal in (as today), **`0x03` = a MessagePack-encoded `ServerMessage`/`ClientMessage`**. A WS client that does not put `"msgpack"` in `supports` still gets JSON text frames (observers, e2e, showcase, `ws` scripts). |
| D4 | Byte fields (`FileChunk.data`) use a `ChunkBytes(Vec<u8>)` type: hex in human-readable formats (JSON, unchanged for observers), `bin` in MessagePack (`Serializer::is_human_readable()`). |
| D5 | The WS listener starts **only if `FBRO_WS_BIND` is set**. Frontend-only mode (`FBRO_FRONTEND_ONLY`) keeps WS with JSON or msgpack. The transport choice comes from the backend: `frontend_config` returns `{ transport: "ipc" }` or `{ transport: "ws", wsUrl }`. |
| D6 | **OPEN:** the CLI forward (`fbro <path>` → running instance) and the single-instance detection both use the default port today. Recommendation: `tauri-plugin-single-instance` on all 3 OSes, with the argv callback → `pending_cli_opens`. Alternative: keep 7878 bound by default (but then the auth problem stays). |
| D7 | Gate after Task 0: if JSON is not in the top of the profile, we do only Tasks 1, 4–7 plus D4 (no hex), and drop full MessagePack. |

## Global Constraints

- Linux is primary; macOS and Windows supported. Every transport behaviour is checked on all three (WebKitGTK, WKWebView, WebView2).
- The backend is authoritative: the frontend does not choose the transport, it reads `frontend_config`.
- `StatePatch` order per domain/entity is preserved: one session = one ordered sink.
- Logging: `eprintln!("[ipc] …")` / `"[fbro] …"`; errors: `Result<_, String>` with context.
- Hand-mirrored protocol: no codegen; serde renames stay identical.
- No commit before the user validates (AGENTS.md › Workflow).

## Review Focus

1. **Webview reload (F5/devtools) or window close mid-stream:** the old IPC session ends, leaves `gui_senders`/`viewer_senders`, and the PTYs rebind to the new session (`pty_manager.rebind_output`). No zombie session keeps scanning. → test in Task 4 (`close_for_webview`).
2. **Flood (terminal `seq 1 5000000`, 100k-entry folder):** `Channel::send` does not await delivery, unlike `ws_tx.send().await`. Webview memory must not grow without bound, and the UI stays responsive. → measured in Task 0, manual check in Task 5. If it fails, terminal output gets coalesced per tick.
3. **Window connects before the backend has finished `setup`:** `fbro_connect` waits on `BackendReady` and does not fail. → test in Task 4.
4. **Same message, two encodings:** a JSON observer and a msgpack GUI receive the same `StatePatch` with identical content. → test in Task 2 (`same_message_json_and_msgpack_decode_equal`).
5. **Unknown or short frames from the frontend:** ignored, no panic, session survives. → test in Task 2.

---

### Task 0: Baseline and Tauri IPC spike (no production code)

**Files:**
- Create: `src-tauri/benches/codec.rs`, `[[bench]]` + `criterion` dev-dep in `src-tauri/Cargo.toml`
- Modify: this plan file (section "Task 0 results")

- [ ] **Step 1:** Benchmark (criterion) `serde_json::to_string` vs `rmp_serde::to_vec_named` on: `EntriesAppended` with 1000 entries, a `StateSnapshot` with 10 tabs, a 64 KiB `FileChunk`.
- [ ] **Step 2:** Devtools Performance profile (WebKit inspector on Linux, Safari on macOS, Edge DevTools on Windows) for: S1 opening a 100k-entry folder (time until `status=ready`, share of `JSON.parse`), S2 scrolling the hex viewer through a 50 MB binary, S3 `seq 1 5000000` in the terminal, S4 reconnect with 10 tabs.
- [ ] **Step 3:** Spike on a throwaway branch: `Channel` Raw 1000×64 KiB and `invoke` with a 64 KiB raw body, on **all 3 OSes**. Record MB/s, latency, and whether on Linux the body arrives as `InvokeBody::Raw` (WebKitGTK may fall back to `postMessage` with the bytes as a JSON number array; if so, D1 changes for FE→BE).
- [ ] **Step 4:** Write the numbers here and apply the D7 gate. **Stop for discussion.**

### Task 1: Transport-agnostic session

**Files:**
- Create: `src-tauri/src/ws/session.rs`
- Modify: `src-tauri/src/ws/server.rs` (keeps only accept + WS adapter), `src-tauri/src/ws/mod.rs`

**Interfaces:**
- Produces:
  - `pub enum Inbound { Message(ClientMessage), TerminalInput { session_id: u32, bytes: Vec<u8> } }`
  - `pub enum Outbound { Text(String), Binary(Vec<u8>) }`
  - `pub enum SessionSink { Ws(SplitSink<WebSocketStream<TcpStream>, Message>), #[cfg(test)] Memory(mpsc::UnboundedSender<Outbound>) }` with `async fn send(&mut self, frame: Outbound) -> Result<(), ()>`
  - `pub struct SessionDeps { state, app_handle, quit_notify, dir_size_queue, viewer_prefetch, volume_watcher, cli_open_notify_tx }` (`Clone`)
  - `pub async fn init_backend(state, app_handle, quit_notify, viewer_prefetch) -> SessionDeps`: everything `start()` does before the `accept` loop (volumes, appearance, theme watcher)
  - `pub async fn run_session(hello: ClientInfo, inbound: mpsc::Receiver<Inbound>, sink: SessionSink, encoding: Encoding, deps: SessionDeps)`: the body of today's `handle_connection` after the Hello
  - `pub async fn serve_ws(deps: SessionDeps, addr: String)`

- [ ] **Step 1:** Move the code with no behaviour change. `send_msg` becomes `sink.send(codec::encode(msg, encoding)?)`. In this task `codec::encode` has only `Encoding::Json` (Task 2 extends it).
- [ ] **Step 2:** `cargo test --manifest-path src-tauri/Cargo.toml` → PASS (existing tests in `server.rs` move along with the functions).
- [ ] **Step 3:** E2E smoke (command in AGENTS.md) → PASS. It is the regression test for the WS path.
- [ ] **Step 4:** Commit `refactor(ws): split connection session from WebSocket transport` (after validation).

### Task 2: Codec (JSON | MessagePack) + `ChunkBytes`

**Files:**
- Create: `src-tauri/src/ws/codec.rs` (+ `#[cfg(test)] mod tests`)
- Modify: `src-tauri/src/ws/protocol.rs` (`FileChunk.data: ChunkBytes`), `src-tauri/src/ws/intents/viewer.rs` (stop hex-encoding by hand), `src-tauri/Cargo.toml` (`rmp-serde`)

**Interfaces:**
- Produces:
  - `pub enum Encoding { Json, MsgPack }`, `Encoding::from_supports(&[String]) -> Encoding` (`MsgPack` iff `"msgpack"` is present)
  - `pub const TAG_TERMINAL_OUT: u8 = 0x01; TAG_TERMINAL_IN: u8 = 0x02; TAG_MSGPACK: u8 = 0x03;`
  - `pub fn encode(msg: &ServerMessage, enc: Encoding) -> Result<Outbound, String>`: `TerminalOutput` is always `Binary(0x01…)`
  - `pub fn decode_text(text: &str) -> Result<Inbound, String>`
  - `pub fn decode_binary(bytes: &[u8]) -> Result<Option<Inbound>, String>`: `Ok(None)` for an unknown tag / < 5 bytes (terminal) / empty
  - `pub struct ChunkBytes(pub Vec<u8>)`: hex when `is_human_readable()`, otherwise `serialize_bytes`

- [ ] **Step 1: Tests (fail first):**
  - `client_messages_roundtrip_msgpack`: `Hello` and `Intent` (with `scope` as string, as object, and null; `args` with nested values) → `rmp_serde::to_vec_named` → `decode_binary` gives the same thing back.
  - `same_message_json_and_msgpack_decode_equal`: a `StatePatch` with `patch: json!({"a":1,"b":[null,"x"],"c":{"d":1.5}})`: the JSON value from `Text` == the value decoded from msgpack (via `rmp_serde::from_slice::<serde_json::Value>`).
  - `file_chunk_json_is_hex_msgpack_is_bin`: `data` = `"00ff10"` in JSON; in msgpack the `bin` field holds `[0x00,0xff,0x10]`.
  - `unknown_or_short_frames_are_ignored`: `[]`, `[0x09,1,2]`, `[0x02,1,2]` → `Ok(None)`.
  - `terminal_output_is_raw_in_both_encodings`.
- [ ] **Step 2:** `cargo test … ws::codec` → FAIL. **Step 3:** implement. **Step 4:** → PASS.
- [ ] **Step 5:** `run_session` uses `Encoding::from_supports(&hello.supports)`. The WS adapter maps `Message::Text` → `decode_text`, `Message::Binary` → `decode_binary`.
- [ ] **Step 6:** Commit `feat(ws): negotiate MessagePack frames per connection`.

### Task 3: Frontend client with interchangeable transports

**Files:**
- Create: `src/ws/codec.ts`, `src/ws/transport.ts`
- Modify: `src/ws/client.ts` (`WsClient` → `BackendClient`), `src/ws/types.ts` (`FileChunk.data: string | Uint8Array` + helper `chunkBytes(data)`), `src/App.tsx`, `src/components/FileViewer.tsx`, `src/components/DiffViewerApp.tsx`, `package.json` (`@msgpack/msgpack`)

**Interfaces:**
- Consumes: tags from Task 2 (`0x01/0x02/0x03`).
- Produces:
  - `codec.ts`: `decodeFrame(data: ArrayBuffer | string): { kind: "terminal"; sessionId: number; bytes: Uint8Array } | { kind: "message"; message: BEMessage } | null`, `encodeMessage(msg: FEMessage | IntentMessage): Uint8Array` (`ignoreUndefined: true`, to match `JSON.stringify`), `encodeTerminalInput(sessionId, bytes): Uint8Array`
  - `transport.ts`: `interface Transport { open(onFrame: (d: ArrayBuffer | string) => void, onClose: (fast: boolean) => void): void; send(frame: Uint8Array): boolean; close(): void; }`, `class WsTransport implements Transport`
  - `resolveTransport(): Promise<Transport>`: reads `frontend_config`, falls back to WS (`DEFAULT_WS_URL`/`fbro.wsUrl`) when there is no Tauri
  - `BackendClient`: same public API as today's `WsClient`. `Hello.supports` gets `"msgpack"`. Reconnect/queue logic moves unchanged out of `WsClient`.

- [ ] **Step 1:** Implement; `npm run build` → PASS (tsc is the only frontend check).
- [ ] **Step 2:** E2E smoke → PASS. The smoke GUI is frontend-only over WS, so it now runs **msgpack**, while the observers stay on JSON. Both encodings are covered.
- [ ] **Step 3:** Commit `feat(ui): binary frames between UI and backend`.

### Task 4: Backend IPC transport

**Files:**
- Create: `src-tauri/src/ws/ipc.rs` (+ tests)
- Modify: `src-tauri/src/main.rs` (`invoke_handler`, `.manage(IpcSessions)`, `on_page_load`, `WindowEvent::Destroyed`; `setup` publishes `SessionDeps` into `BackendReady`)

**Interfaces:**
- Consumes: `run_session`, `SessionDeps`, `decode_binary`, `Encoding`.
- Produces:
  - `SessionSink::Ipc(tauri::ipc::Channel<tauri::ipc::InvokeResponseBody>)`: `Outbound::Binary` → `InvokeResponseBody::Raw`; `Outbound::Text` → `InvokeResponseBody::Json`
  - `pub struct BackendReady(tokio::sync::watch::Receiver<Option<SessionDeps>>)`
  - `pub struct IpcSessions` with `register(label: &str, inbound: mpsc::Sender<Inbound>, task: AbortHandle) -> String /*connectionId*/`, `sender(id: &str) -> Option<mpsc::Sender<Inbound>>`, `close(id: &str)`, `close_for_webview(label: &str) -> usize`
  - `#[tauri::command] async fn fbro_connect(webview: tauri::Webview, hello: ClientInfo, channel: Channel<InvokeResponseBody>, ready: State<BackendReady>, sessions: State<IpcSessions>) -> Result<String, String>`: always `Encoding::MsgPack`
  - `#[tauri::command] async fn fbro_send(request: tauri::ipc::Request<'_>, sessions: State<'_, IpcSessions>) -> Result<(), String>`: header `fbro-connection`; non-Raw body → `Err("BAD_BODY")`; unknown id → `Err("UNKNOWN_CONNECTION")`; `inbound.send().await` (backpressure toward the UI)
  - `#[tauri::command] fn fbro_disconnect(connection_id: String, sessions: State<IpcSessions>)`

- [ ] **Step 1: Tests (fail first)** for `IpcSessions`: `close_for_webview_closes_only_that_label` (2 sessions on `main`, 1 on `viewer-x` → `close_for_webview("main") == 2`, `viewer-x` survives, the aborted tasks report `is_finished()`); `unknown_connection_has_no_sender`; and `connect_waits_for_backend_ready` (a `watch` that becomes `Some` after 50 ms → the helper waiting on it returns `Ok`, not an error).
- [ ] **Step 2:** FAIL → implement → PASS.
- [ ] **Step 3:** `on_page_load(PageLoadEvent::Started)` and `Destroyed` call `close_for_webview(label)`. When the session ends, it drops its `tx`, and the existing `retain(!is_closed())` cleans up the senders.
- [ ] **Step 4:** Commit `feat(ipc): serve UI sessions over Tauri IPC channels`.

### Task 5: Frontend `IpcTransport` and the switch

**Files:**
- Modify: `src/ws/transport.ts` (`class IpcTransport`), `src-tauri/src/main.rs` (`FrontendConfig { transport: "ipc" | "ws", ws_url }`: `"ws"` only when frontend-only)

**Interfaces:**
- Consumes: `fbro_connect` / `fbro_send` / `fbro_disconnect` from Task 4.
- Produces: `IpcTransport`: `new Channel<ArrayBuffer>()`, `invoke("fbro_connect", { hello, channel })`, `invoke("fbro_send", bytes, { headers: { "fbro-connection": id } })`; an `UNKNOWN_CONNECTION` error → `onClose(true)` (fast reconnect).

- [ ] **Step 1:** `npm run build` → PASS.
- [ ] **Step 2:** Manual check with `npm run tauri dev` on **Linux, macOS, Windows**: listing, F3 viewer (hex + text), diff window, terminal (`seq 1 5000000` and `htop`), F5 in the webview (the terminal redraws, there is no second backend session in the log), closing a viewer while it streams.
- [ ] **Step 3:** Repeat the Task 0 profiles S1–S4 and write the before/after numbers here.
- [ ] **Step 4:** Commit `feat(ui): use Tauri IPC for embedded windows`.

### Task 6: WebSocket opt-in, CLI forward and single-instance

Depends on D6. With the recommended option:

**Files:**
- Modify: `src-tauri/src/main.rs` (`serve_ws` only if `FBRO_WS_BIND`; remove `try_forward_cli_open`), `src-tauri/src/single_instance.rs`, `src-tauri/src/platform/{mod,linux,windows}.rs` (`single_instance_plugin` + argv callback → `pending_cli_opens` + notify)

- [ ] **Step 1: Test:** `cli_open_from_second_instance_argv` (argv `["fbro", "./x"]`, cwd `/tmp` → `CliOpenRequest { path: "./x", cwd: "/tmp", create_tab: true }`), reusing `parse_cli_open_request`.
- [ ] **Step 2:** FAIL → implement → PASS; `only_the_default_instance_is_guarded` stays green. Detecting an old build through the port stays (an old build binds 7878).
- [ ] **Step 3:** Manual check on all 3 OSes: `fbro ~/Downloads` with fbro already running opens a tab in the existing window; `ss -ltn | grep 7878` (Linux) / `lsof -i :7878` (macOS) / `netstat -ano | findstr 7878` (Windows) shows nothing without `FBRO_WS_BIND`.
- [ ] **Step 4:** Commit `feat(platform): drop the default WebSocket port`.

### Task 7: Specs, docs, tests

**Files:**
- Modify: `spex/proto.md` (§2: two transports, tag `0x03`, `supports: ["msgpack"]`, `ChunkBytes`; §5), `spex/spec.md`, `spex/platform.md` (single instance), `TESTING.md` (WS = automation port, IPC not covered by smoke), `AGENTS.md` (intro "talking over WebSocket"; Known debt if anything remains), and `grep -ri websocket site/src` for the guide.

- [ ] **Step 1:** Update; `npm run build` and `cargo test` → PASS.
- [ ] **Step 2:** Commit `docs(spex): document IPC transport and binary framing` (or fold it into each task's commit, per the rule "spec in the same commit").

## Known gaps (to discuss)

- The smoke tests run the GUI in frontend-only mode over WS, so **the IPC path has no automated coverage**. Options: a smoke variant that starts the full app and reaches the GUI only through observers, or accepting the manual check on all 3 OSes.
- `module ws/` keeps its name (now it also holds IPC); a rename is churn with no gain.
