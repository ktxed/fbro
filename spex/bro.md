# fbro — Bro Feature & Bro Protocol v0

This document defines the `Pass to Bro` feature and the current **bro protocol**
used by fbro.

A **bro** is a processor selected by the user to handle one or more filesystem
entries. The name comes from "browser processor" / "brocessor".

In v0, bros support two execution contracts:

* `fnf` for fire-and-forget launchers
* `fp` for file-producing reducer bros that are assimilated into the job system

The bro discovery pipeline also includes an initial **pre-bro** advisory pass
that scores and sorts discovered bros against the resolved file inputs.

---

## 1. User Feature

### 1.1 Entry points

The feature is exposed through:

* `F1` on the focused panel
* the command palette via `Pass to Bro`
* the context menu via `Pass to Bro...`

### 1.2 Input resolution

Input resolution is BE-authoritative.

For panel-scoped invocation (`F1`, command palette):

* if the panel has a non-empty selection, use the selected entries
* otherwise use the entry under the cursor
* the synthetic `..` entry is ignored

For context-menu invocation:

* use the clicked item only
* do not expand to the panel selection

If no valid inputs remain after resolution, the bro lookup fails and the modal
shows an inline error.

### 1.3 Modal behavior

After invocation, FE opens a modal:

* title: `Pass To Bro...`
* shows a compact summary of the resolved target inputs
* requests available bros from BE
* lets the user select one bro and launch it
* renders first-class output fields for `fp` bros
* renders additional bro-declared params for bros that declare them

For built-in archive bros like `tar` and `7z`:

* FE passes the other panel path as a suggested output directory during bro lookup
* BE uses that suggestion to prefill the output archive path
* the user can edit the archive path before launch

Keyboard behavior:

* `Up` / `Down`: move selection
* `Enter`: launch selected bro
* `Esc`: close modal

Mouse behavior:

* clicking a bro with no required launch inputs launches it immediately
* clicking a bro with launch inputs selects it and keeps the modal open

---

## 2. Core Concepts

### 2.1 Bro

A bro is a user-selectable processor with:

* `id`
* `name`
* `version`
* `source`
* optional `detail`
* `protocol`
* `pre`
* optional first-class `output`
* optional bro-declared `params`

### 2.2 Brovider

A **brovider** is a BE-side bro discovery source.

In v0, broviders are internal backend registry entries. There is no user
configuration format yet.

### 2.3 Pre-Bro

A **pre-bro** is the advisory stage that runs after bro discovery and before the
bro list is shown to FE.

It is consultative, not authoritative.

Its current responsibilities are:

* score each discovered bro against the resolved file inputs
* attach a short human-readable fit reason
* sort the bro list before it reaches FE

It does not:

* block launch
* recurse deeply into large selections
* promise that a bro will succeed

### 2.4 Protocol kind

The current protocol kinds are:

* `fnf` = fire-and-forget
* `fp` = file-producing reducer

`fnf` means:

* BE launches the bro directly
* BE does not create a job
* FE does not wait for completion

`fp` means:

* the bro takes `1..N` input entries and produces exactly one output file
* the output file is first-class protocol data
* the bro may additionally declare launch params
* BE creates a first-class job instead of detached launch
* FE observes progress or, at minimum, running and terminal job state

---

## 3. v0 Protocol Envelope

The bro protocol is not a separate transport. It is implemented inside the main
FE ↔ BE websocket protocol as intents plus BE messages.

### 3.1 FE → BE intents

#### `ListBros`

Request bro discovery for a panel and optional explicit target.

```json
{
  "type": "Intent",
  "name": "ListBros",
  "scope": "left",
  "args": {
    "requestId": "req-123",
    "targetPath": "/home/user/file.mp4",
    "suggestedOutputDir": "/home/user/archive-output"
  }
}
```

Notes:

* `scope` identifies the panel whose semantic state should be used
* `targetPath` is optional
* `suggestedOutputDir` is optional
* if `targetPath` is omitted, BE resolves selection-or-cursor for that panel

#### `ListBroCatalog`

Request the informational catalog used by Settings → Bros. Unlike `ListBros`,
this request has no panel or selection scope. It returns every bro capability
that is built into the running fbro or backed by an application installed on
the current system. Multiple installations of the same capability are folded
into one entry.

```json
{
  "type": "Intent",
  "name": "ListBroCatalog",
  "args": { "requestId": "catalog-uuid" }
}
```

BE responds with `BroCatalogReady`, whose `bros` contain `id`, `name`, and a
user-facing `description`, or `BroCatalogFailed` with the same `requestId` and
an error `message`.

#### `LaunchBro`

Launch the selected bro for a previously resolved bro request.

```json
{
  "type": "Intent",
  "name": "LaunchBro",
  "args": {
    "requestId": "req-123",
    "broId": "native:7z",
    "output": "/home/user/archive-output/file.mp4.7z",
    "params": {
      "compressionLevel": "5",
      "password": "secret"
    }
  }
}
```

### 3.2 BE → FE messages

#### `BroOptionsReady`

Sent when BE successfully resolves inputs and bro options.

```json
{
  "type": "BroOptionsReady",
  "timestamp": 1710000000000,
  "requestId": "req-123",
  "inputs": [
    {
      "path": "/home/user/a.mp4",
      "name": "a.mp4",
      "kind": "file"
    }
  ],
  "bros": [
    {
      "id": "native:mpv",
      "name": "mpv",
      "version": "0.40.0",
      "source": "native",
      "detail": "/usr/bin/mpv",
      "protocol": "fnf",
      "pre": {
        "score": 100,
        "reason": "Strong fit for this media file"
      },
      "params": []
    }
  ]
}
```

#### `BroOptionsFailed`

Sent when input resolution or bro discovery fails.

```json
{
  "type": "BroOptionsFailed",
  "timestamp": 1710000000000,
  "requestId": "req-123",
  "message": "No valid input entries are selected."
}
```

#### `Error` with `BRO_LAUNCH_FAILED`

Sent only when BE fails to start the chosen bro process.

```json
{
  "type": "Error",
  "timestamp": 1710000000000,
  "code": "BRO_LAUNCH_FAILED",
  "message": "No such file or directory",
  "recoverable": true,
  "extra": {
    "requestId": "req-123",
    "broId": "native:mpv"
  }
}
```

For `fp` bros, launch success is represented through the existing job messages:

* `JobStarted`
* `JobEvent`

`fp` bros do not have a separate bro-specific completion channel.

---

## 4. Data Shapes

### 4.1 `BroInputItem`

```json
{
  "path": "/abs/path/to/item",
  "name": "item",
  "kind": "file | directory | symlink | other"
}
```

### 4.2 `BroItem`

```json
{
  "id": "flatpak:org.videolan.VLC",
  "name": "VLC",
  "version": "3.0.21",
  "source": "flatpak",
  "detail": "org.videolan.VLC",
  "protocol": "fnf",
  "pre": {
    "score": 100,
    "reason": "Strong fit for this media file"
  },
  "params": []
}
```

`fp` example:

```json
{
  "id": "native:7z",
  "name": "7z",
  "version": "unknown",
  "source": "native",
  "detail": "/usr/bin/7z",
  "protocol": "fp",
  "pre": {
    "score": 98,
    "reason": "Strong fit for archiving this selection"
  },
  "output": {
    "label": "Archive path",
    "defaultValue": "/home/user/out/source.7z"
  },
  "params": [
    {
      "id": "compressionLevel",
      "label": "Compression level",
      "kind": "int",
      "required": true,
      "defaultValue": "5",
      "minValue": 0,
      "maxValue": 9
    },
    {
      "id": "password",
      "label": "Password",
      "kind": "password",
      "required": false
    }
  ]
}
```

### 4.3 `BroOutput`

```json
{
  "label": "Archive path",
  "defaultValue": "/home/user/archive-output/file.mp4.7z"
}
```

### 4.4 `BroParam`

```json
{
  "id": "compressionLevel",
  "label": "Compression level",
  "kind": "int",
  "required": true,
  "defaultValue": "5",
  "minValue": 0,
  "maxValue": 9
}
```

Field meanings:

* `id`: opaque backend-selected identifier
* `name`: display name
* `version`: best-effort version string
* `source`: install/discovery source, e.g. `native`, `flatpak`
* `detail`: secondary display info
* `protocol`: current execution contract
* `pre`: advisory pre-bro score + reason used to sort and explain the bro list
* `output`: first-class output-file declaration for `fp` bros
* `params`: bro-declared launch params; on the wire this field is always present and is `[]` when the bro requires no extra params

`BroParam.kind` is one of:

* `int`: whole number, optionally bounded by `minValue` / `maxValue`
* `password`: free text, redacted in the command journal
* `bool`: checkbox; launch values are the strings `"true"` / `"false"`
* `choice`: exactly one of the listed `choices` (`{ value, label }`, in display
  order); the launch value is the chosen `value`, and the backend rejects any
  other string. The launch form renders it as a radio group with a single Tab
  stop: arrows and Home/End move the selection and Enter launches.

```json
{
  "id": "algorithm",
  "label": "Algorithm",
  "kind": "choice",
  "required": false,
  "defaultValue": "blake3",
  "choices": [
    { "value": "blake3", "label": "BLAKE3" },
    { "value": "sha256", "label": "SHA-256" }
  ]
}
```

---

## 5. Discovery Model

### 5.1 Cross-platform shape

The feature exists on all supported platforms at the UI/protocol level.

That means:

* FE can open the modal everywhere
* FE and BE speak the same bro messages everywhere
* unsupported platforms may legitimately return an empty bro list

### 5.2 v0 built-in discovery

v0 ships built-in bro discovery on Linux, macOS, and Windows. A platform
with no matching binaries may still return a short list (Copy Paths and
other builtins).

Current built-in bros by platform:

Linux:

* native `mpv`
* native `vlc`
* Flatpak `io.mpv.Mpv`
* Flatpak `org.videolan.VLC`
* built-in `Fedup Bro`
* native `7z`
* native `tar`

macOS:

* native `mpv` from `PATH`
* native `mpv` from common CLI dirs (Homebrew, MacPorts `/opt/local/bin`) and discovered `.app` bundles (`/Applications/mpv.app`, `/Applications/MacPorts/mpv.app`, `~/Applications/mpv.app`)
* built-in `Fedup Bro`
* native `7z`
* native `tar`

Windows:

* native `mpv` / `vlc` from `PATH` and common install directories. mpv also checks shinchiro's `MPV Player` directory (`Program Files` and `%LOCALAPPDATA%\Programs`) and the `Applications\mpv.exe` open command written by that installer and by `mpv-install.bat`
* built-in `Fedup Bro`
* native `7z` (`7z.exe` on `PATH` or `Program Files\7-Zip`)
* native `tar` (`tar.exe` from Windows 10+)

Discovery rules:

* native bros are detected from executables in `PATH`
* on Windows, a bare name such as `tar` also matches `tar.exe` / `.cmd` / `.bat`
* Flatpak bros are detected from installed app IDs
* native and Flatpak installs are listed separately if both exist
* version is best-effort and may fall back to `unknown`
* `7z` is an external native dependency, not a bundled tool
* `7z` probes native binaries in `PATH` with fallback order `7z`, `7zz`, `7za`, `7zr`
* `7z` also probes common Homebrew and MacPorts (`/opt/local/bin`) install paths on macOS when GUI PATH resolution is thin
* macOS media discovery is currently specialized only for `mpv`

Operational note:

* on systems where `7z` is expected, it must be installed separately
* on macOS, `brew install sevenzip` is the intended setup path

After discovery, pre-bro scoring sorts the list cheaply from the resolved
selection shape:

* media bros rank high for obvious media selections
* archive bros rank high for multi-file or directory-heavy selections
* Fedup Bro ranks high for global selections with multiple files or folders
* weak fits are still shown with a lower score and an explanatory reason

---

### Toolbar shortcuts

A shortcut stores the catalog id. It requests the regular `ListBros` for the
active panel and restricts the correlated reply to that id. Media entries
include the available platform variants of the named player. Missing options
show an error. A single match opens its parameter form when applicable.
The user still confirms through Pass to Bro, with normal launch validation.

## 6. Launch Semantics

### 6.1 Input passing

In v0, fbro passes the resolved input paths **raw** unless the selected bro uses
an alternate launch recipe.

This means:

* no media filtering
* no compatibility gating
* directories and mixed selections are passed through unchanged

The selected bro decides what to do with the provided paths.

For `fp` bros:

* the output path is first-class protocol data
* BE prefills it from the other panel path when FE provides `suggestedOutputDir`
* the process is launched from the parent directory of the selected inputs
* selected entries are passed by entry name so archives do not capture absolute input paths

### 6.2 Current launch recipes

Current launch forms:

* native `mpv`: fbro writes the resolved inputs as `file:///` entries in an M3U playlist, then launches `mpv --force-window=yes --playlist=<playlistPath>` so audio-only playback still has a player window
* native `vlc`: fbro writes the resolved inputs as `file:///` entries in an M3U playlist, then launches `vlc <playlistPath>`
* Flatpak `mpv` / `VLC`: fbro writes the same M3U playlist, then passes it to the selected Flatpak application using its player-specific playlist argument; mpv additionally receives `--force-window=yes`
* native `tar`: `tar -cf <outputPath> <entry names...>` with working directory set to the parent directory of the selected inputs
* native `7z`: `7z a -mx<level> [-p<password>] <outputPath> -- <entry names...>` with working directory set to the parent directory of the selected inputs
* built-in `Fedup Bro`: backend job that scans a global selection for exact duplicate files and returns a structured report
* built-in `Copy Paths`: BE writes the resolved input paths, one per line, to the system clipboard, publishes a "Copied <what>" notification, and replies `TextClipboardWritten { what }` ("full path" / "N full paths"); the reply does not produce another toast. A clipboard failure replies `Error` with `BRO_LAUNCH_FAILED` and publishes error feedback through the [notification service](notifications.md).

Viewer "Play in mpv/VLC" (`OpenInPlayer`) reuses these recipes without a bro
request: `bro::launch_media_player` takes the first discovered mpv, else VLC,
and passes one playlist entry. Entries starting with `http://` or `https://`
(remote fbro stream URLs) are written verbatim; all others become `file:///`
URIs. Pass to Bro itself still rejects remote sources.

### 6.3 `fnf` contract

After `fnf` launch:

* fbro does not track process lifetime
* fbro does not capture stdout/stderr as protocol output
* fbro does not create a background job entry
* fbro does not refresh panel state unless some unrelated watcher event occurs

### 6.4 `fp` contract

For `fp` bros:

* BE validates the declared output file path before start
* if the output path already exists, BE requests an overwrite-or-skip decision
* BE creates a job and runs the bro in the dedicated FP bro queue
* only one FP bro runs at a time
* regular copy/move/delete jobs remain separate from the FP bro queue
* progress reporting is optional per bro; completion-only reporting is valid

Result handling:

* an FP bro job carries the output file path as result metadata
* on success, FE can reveal the result file in a panel and copy its path
* the preferred result panel is the opposite panel when available, otherwise the source panel

Current built-in `fp` bro:

* `7z`
* `tar`

---

## 7. Built-In Operation Bros

Some built-in bros are shown in the bro modal but are not simple command
launchers and are not `fp` archive-style reducers. They are backend operation
bros: FE launches them through the same `LaunchBro` intent, then BE creates a
first-class job and sends job/result messages.

In the current wire shape these bros may still advertise `protocol: "fnf"` so
the v0 modal can launch them without first-class output fields. The launch
recipe, not the public protocol string alone, decides whether BE starts a
custom job.

### 7.1 Fedup Bro

Fedup Bro is the built-in duplicate finder. It is intentionally the most
stateful built-in bro because it scans trees, hashes files, aggregates
structured results, and exposes reviewable follow-up actions.

#### Discovery and invocation

Fedup Bro is exposed only from the global selections source in v1.

Expected workflow:

* user adds one or more folders/files to a global selection
* user invokes `Pass to Bro` from the global selections root
* BE resolves exactly one selected global selection to its referenced paths
* Fedup Bro appears as `builtin:fedup`
* FE shows Fedup-specific launch options for ignore/include/exclude patterns
* launching it starts a `fedup-bro` job

The restriction to global selections is deliberate. It matches the target
workflow and avoids implying that the first implementation is fully VFS-aware
for arbitrary panel sources.

#### Scan semantics

Fedup Bro report mode:

* recursively walks local directory inputs
* accepts local file inputs
* ignores non-file entries
* ignores zero-byte files
* records unreadable paths as per-path errors instead of failing the whole job
* can skip default ignore patterns configured in General settings
* can skip custom exclude patterns matched against file and directory names
* can include only custom file-name patterns, while still traversing
  non-excluded directories
* buckets files by byte size
* hashes only size buckets containing more than one file
* uses full-file BLAKE3 hashes, not sample hashes
* groups files with identical size and identical BLAKE3 hash
* chooses one keeper per group using oldest modification time, with path order
  as deterministic tie-break

The full-file hash is the safety boundary for any future mutation action.
Approximate/sample hashing may be added later only as an explicit fast mode,
and destructive actions must still verify exact content.

Fedup launch params:

```json
{
  "useDefaultIgnores": "true",
  "includePatterns": "",
  "excludePatterns": "*.tmp, node_modules"
}
```

Pattern params are comma/newline separated wildcard name or relative-path
patterns. Matching is case-insensitive and supports `*` and `?`. Include and
exclude params are mutually exclusive for custom patterns. Default ignores are
independent and may be enabled together with an include filter so known
metadata/build folders and files are still pruned before scanning.

#### Job and progress

Launching Fedup Bro sends a normal `JobStarted` message:

```json
{
  "kind": "fedup-bro",
  "opType": "Fedup Bro",
  "initialState": "Running",
  "supportsPause": false
}
```

Progress is sent through normal `JobEvent { event: "Progress" }` messages.
During scanning, progress is coarse. During hashing, progress includes the
current file and byte-level progress for that file when available.

Cancellation uses the regular `CancelJob` intent and terminates the job with a
normal `JobEvent { event: "Cancelled" }`.

#### Result shape

Fedup Bro keeps the complete structured result in backend job state and sends
only a paged result view to FE before terminal completion. The first page uses
`groupOffset: 0`, `groupLimit: 20`, `errorOffset: 0`, and `errorLimit: 20`.

```json
{
  "type": "FedupBroResult",
  "jobId": "job-12",
  "result": {
    "duplicateGroups": 1,
    "duplicateFiles": 2,
    "reclaimableBytes": 1048576,
    "scannedFiles": 24,
    "scannedBytes": 93218422,
    "groupOffset": 0,
    "groupLimit": 20,
    "groupTotal": 1,
    "errorOffset": 0,
    "errorLimit": 20,
    "errorTotal": 1,
    "groups": [
      {
        "hash": "b23f...",
        "size": 524288,
        "keeper": {
          "path": "/home/user/Documents/a.txt",
          "size": 524288,
          "mtime": 1710000000,
          "hash": "b23f..."
        },
        "duplicates": [
          {
            "path": "/home/user/Documents/copy/a.txt",
            "size": 524288,
            "mtime": 1710000300,
            "hash": "b23f..."
          }
        ]
      }
    ],
    "errors": [
      {
        "path": "/home/user/Documents/private",
        "message": "Cannot read directory: Permission denied"
      }
    ]
  }
}
```

FE stores the current result page on the job and renders a report view with:

* duplicate group count
* duplicate file count
* reclaimable bytes
* scanned file count
* total scan/hash errors
* keeper and duplicate paths for the current page

To fetch another page, FE sends:

```json
{
  "type": "Intent",
  "name": "GetFedupResultPage",
  "args": {
    "jobId": "job-12",
    "groupOffset": 20,
    "groupLimit": 20,
    "errorOffset": 0,
    "errorLimit": 20
  }
}
```

BE responds with `FedupBroResultPage`, using the same `result` shape as
`FedupBroResult`. Requested page limits are clamped to a backend maximum.

#### Saving reports

Fedup Bro does not write a report automatically on completion. The completed
job modal offers `Save report...`, which sends:

```json
{
  "type": "Intent",
  "name": "SaveFedupReport",
  "args": {
    "jobId": "job-12"
  }
}
```

BE formats the backend-owned full result as text and writes
`fbro-fedup-report.txt`.

Default destination:

* if the first resolved input is a directory, save inside that directory
* otherwise save beside the first resolved file

Examples:

* first input `/home/user/Documents` -> `/home/user/Documents/fbro-fedup-report.txt`
* first input `/home/user/Documents/a.txt` -> `/home/user/Documents/fbro-fedup-report.txt`

On success BE sends:

```json
{
  "type": "FedupReportSaved",
  "jobId": "job-12",
  "path": "/home/user/Documents/fbro-fedup-report.txt"
}
```

FE stores the saved path on the job and shows the normal transient save hint.

#### Delete dry-run

When a completed Fedup Bro job has duplicate files, FE offers
`Generate delete dry-run`. This action does not delete files. It asks BE to
materialize a reviewable shell script plus a manifest from the structured
backend-owned Fedup result:

```json
{
  "type": "Intent",
  "name": "GenerateFedupDeleteDryRun",
  "args": {
    "jobId": "job-12"
  }
}
```

BE validates that the job is a Fedup Bro job and writes both files beside the
Fedup report destination:

* `fbro-fedup-delete-dry-run.sh`
* `fbro-fedup-delete-manifest.txt`

The script contains one quoted `delete_candidate <path>` call per duplicate
candidate and comment context for the duplicate group, hash, size, and keeper.
Running the script without arguments prints the candidate `rm -f -- <path>`
commands and does not delete anything. Running it with `--apply` executes those
commands. Keeper files are never emitted as delete candidates. On Unix, BE
marks the script executable.

The manifest is plain text review material containing summary counts,
reclaimable bytes, group hashes, keeper paths, duplicate paths, sizes, mtimes,
and hashes. It is intended to be inspected before anyone runs or edits the
script.

On success BE sends:

```json
{
  "type": "FedupDeleteDryRunReady",
  "jobId": "job-12",
  "scriptPath": "/home/user/Documents/fbro-fedup-delete-dry-run.sh",
  "manifestPath": "/home/user/Documents/fbro-fedup-delete-manifest.txt",
  "scriptDir": "/home/user/Documents"
}
```

FE opens the dry-run modal and lets the user reveal or copy both generated
paths.

#### Current limits

Fedup Bro currently supports reporting and delete dry-run generation.

Not implemented yet:

* moving duplicates to a destination folder
* deleting duplicates directly from fbro
* user-selectable keeper policy
* directory picker for Fedup actions
* remote/archive/global-VFS mutation support
* automatic report writing

Any future direct mutation mode must be implemented as an explicit action, not
as a side effect of report mode.

---

### 7.2 Check hashes

`builtin:check-hashes` is available on local filesystem panels on Linux, macOS,
and Windows. It is offered first whenever the full backend-resolved selection
(or explicit context-menu target) contains a regular file with a recognised
checksum extension.

The extension alone selects the algorithm (`jobs::hash::sidecar_algorithm`,
shared by discovery and the job). Matching is case-insensitive; there is no
fallback guessing from digest length:

| Extensions | Algorithm | Hex digits |
|---|---|---|
| `.b3`, `.blake3` | BLAKE3 | 64 |
| `.md5`, `.md5sum` | MD5 | 32 |
| `.sha1`, `.sha1sum` | SHA-1 | 40 |
| `.sha224`, `.sha224sum` | SHA-224 | 56 |
| `.sha256`, `.sha256sum` | SHA-256 | 64 |
| `.sha384`, `.sha384sum` | SHA-384 | 96 |
| `.sha512`, `.sha512sum` | SHA-512 | 128 |

One selection may mix algorithms.
Presence detection examines the entire selection, independently of advisory
ranking samples, and does not inspect sidecar contents or counterparts during
discovery. Orphan sidecars therefore still offer this Bro.

Selecting it opens a launch form with a boolean `saveResult` parameter, labelled
**Save result**, defaulting to `"false"`. The generic Bro parameter kind `bool`
is rendered as a checkbox and uses string `"true"` / `"false"` launch values.

Launch re-resolves the complete selection in the backend and rejects a changed
source/folder. The `hash-check-bro` job captures its driver and invocation folder.
It validates pairs against a fresh VFS directory listing: a selected regular
`a.y.b3` (or `a.y.SHA256`, …) corresponds to the regular sibling `a.y`. Directories, symlinks,
unrelated entries, and orphan sidecars are ignored and counted. No recursion,
remote/archive panels, search results, or global selections are supported in v1.

Accepted sidecars contain exactly one record, in one of these forms:

* a bare hexadecimal digest;
* a GNU text or binary line, `<digest>  <name>` or `<digest> *<name>`
  (`md5sum`, `sha256sum`, `b3sum`);
* a BSD tagged line, `TAG (<name>) = <digest>` (`--tag`, macOS `md5`/`shasum`),
  also in OpenSSL's `TAG(<name>)= <digest>` spelling. The tag must name the
  extension's algorithm (`SHA256`, `SHA-256`, or `SHA2-256` for `.sha256`);
  a conflicting tag is an error.

The digest must have the algorithm's exact length. Hexadecimal is
case-insensitive; LF/CRLF endings are supported. Filename-bearing records must
name the counterpart exactly; they cannot redirect checking to another path.
Wrong digest lengths, conflicting tags, filename mismatches, malformed or
multiline records, oversized sidecars (over 64 KiB), and unreadable files
produce per-pair errors. Empty counterparts are checked against the
empty-input digest.

Deferred: multi-file manifests (`SHA256SUMS`), generic `.sha`/`.hash`
extensions, GNU backslash-escaped or NUL-terminated records, and other
algorithm families (SHA-3, BLAKE2, CRC). Detached signatures (`.sig`, `.asc`)
are out of scope.

The job streams files sequentially through VFS in bounded 1 MiB buffers, using
the bundled `blake3`, `md5`, `sha1`, and `sha2` crates; no platform commands
are involved. Result rows, progress messages (“Checking SHA-256 hash”), and
saved reports name each pair's algorithm. Normal throttled job progress carries current-file
and overall byte counts; reliable result messages carry per-pair transitions.
Statuses are `pending`, `checking`, `matched`, `mismatched`, `error`, and
`cancelled`. Mismatches and individual errors do not stop subsequent checks.
An orphan-only selection completes with “No matching file pairs.”

The resizable results modal shows pair rows, current-file and overall progress,
and a summary of matches, mismatches, errors, and ignored entries. Its only
action is **Close**. Close/Enter/Escape dismiss the view; running checks continue
in the background. Results remain available through Jobs, where cancellation
is also available. Completion does not close the modal or move focus.

When `saveResult` is true, normal completion automatically writes a plain-text
report in the captured folder, including empty results, mismatches, and errors.
Cancelled jobs do not automatically save. Report creation is the completion
commit boundary: a later cancellation does not relabel an already committed
report as cancelled. Reports use
`fbro-hash-check-<UTC Unix milliseconds>.txt`, adding a numeric suffix on
collision. VFS exclusive creation prevents overwriting files or symlinks.
Reports contain the time, summary counts, paths, digests, and error details.
The backend publishes a “Saved hash check report to <path>” notification and
replies `HashCheckReportSaved` only after successful flush. A save failure preserves the check results and displays
an error without a success toast.

---

## 8. Backend Responsibilities

For bro requests, BE is responsible for:

* resolving semantic inputs from panel state
* excluding invalid synthetic entries like `..`
* discovering bros from registered broviders
* caching request data by `requestId`
* validating the selected `broId` against the cached request
* validating first-class output for `fp` bros
* validating bro-declared params for bros that declare them
* dispatching `fnf` bros to direct launch
* dispatching `fp` bros into the FP bro queue and job flow
* dispatching built-in operation bros such as Fedup Bro into their custom job
  flow
* preserving BE-authoritative input resolution for global selections

FE must not reimplement selection semantics or derive its own input set.

---

## 9. Future Extensions

The v0 design intentionally leaves room for richer bro protocols later.

Examples:

* bros that require more than one launch input before launch
* bros that return a result synchronously
* progress-aware FP bros with richer reporting than coarse running/completed state
* bros that mutate files and need structured result reporting

Possible future protocol kinds could include:

* blocking request/response
* interactive multi-step bro sessions

Those are explicitly out of scope for v0.

### 7.3 Generate hashes

`builtin:generate-hashes` is offered on local filesystem panels whenever the
full backend selection (or, with no selection, the cursor file or explicit
context-menu target) includes a regular file that is not itself a checksum
file (see the §7.2 extension table). Discovery does not rely
on ranking samples. Its pre-bro score is 96; Check hashes remains first, and
strong media/archive/duplicate fits retain their existing priority.

The launch form first exposes `algorithm`, labelled **Algorithm**, as a
`choice` parameter defaulting to `"blake3"`. It offers, in order, BLAKE3,
SHA-256, SHA-512, SHA-384, SHA-224, SHA-1, and MD5; the default is not
remembered between launches. It then exposes `overwriteExisting`, labelled
**Overwrite existing**, as a boolean checkbox with the default `"false"`. Launch re-resolves the full
selection and rejects a changed source or invocation folder. The tracked
`hash-generate-bro` job revalidates regular files using a fresh VFS listing;
folders, symlinks, and checksum files of any recognised extension are ignored
and counted. There is no recursion
or remote/archive/search/global-selection support in v1.

Files are streamed sequentially through the shared bounded-memory hashing
worker using the chosen algorithm. Each `a.y` produces its sibling
`a.y.<ext>`, where `<ext>` is `b3`, `md5`, `sha1`, `sha224`, `sha256`, `sha384`,
or `sha512`, containing `<lowercase digest>  <exact basename>\n` (the
`b3sum`/`sha256sum` layout). Names containing CR/LF use a bare digest line,
which Check hashes also accepts. Overwrite and skip decisions apply to the
chosen extension only; sidecars of other algorithms are left alone.
Copy verification's own `.b3` sidecar is unrelated and stays BLAKE3. No separate summary report
is written.

Existing destinations are skipped without reading the source unless overwrite
is enabled. Exclusive creation also skips a destination created concurrently.
Overwriting writes and flushes an exclusive temporary file in the captured
folder, closes it, then commits it with the local VFS rename operation. Failed
writes/renames or cancellation before commit clean up owned outputs and preserve
the previous sidecar. Directory/symlink destinations seen during validation are
errors in overwrite mode, and are skipped otherwise; writes never follow them.
Completed sidecars are retained when a later file is cancelled. Each committed
sidecar is recorded as a `hash-generate` journal mutation.

Reliable result messages expose `pending`, `hashing`, `created`, `replaced`,
`skipped`, `error`, and `cancelled` rows, each naming its algorithm; progress
reads “Generating SHA-256 hash”. Individual errors do not stop later
files. The resizable results modal shows current-file and overall byte progress,
per-file outcomes, and counts. **Close** is its only action; Close/Enter/Escape
background a running job without cancelling. Jobs supports reopening and
cancellation, and completion preserves focus. A single backend terminal notification confirms
the number of successfully saved sidecars, including partial success on
cancellation/failure; zero saved files produce no success toast. Terminal job
handling refreshes the source panel through the existing backend scan path.
