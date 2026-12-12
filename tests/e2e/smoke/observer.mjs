import fs from "node:fs";
import path from "node:path";
import WebSocket from "ws";
import { artifactsDir } from "./config.mjs";
import { waitFor } from "./wait.mjs";

export class FbroObserver {
  constructor(name, url) {
    this.name = name;
    this.url = url;
    this.ws = null;
    this.messages = [];
    this.state = {
      commands: {},
      commandRevision: 0,
      panels: {},
      slots: {},
      sources: {},
      jobs: {},
      shareConfig: { enabled: false, allowIpv6: false, sharedSourceIds: [], sharedRoots: [], shareSuggestions: [], pairedPeers: [] },
      discoveredPeers: [],
      settings: { general: { colorScheme: "fbro-dark", followSystemColorScheme: false, activeColorScheme: "fbro-dark", systemColorScheme: null } },
      bookmarks: [],
      globalSelections: [],
      notifications: { version: -1, entries: [] },
      layout: { panels: [], slots: [], splitPercent: 50 },
      focus: "",
      fileServerPort: 0,
      fileServerToken: "",
    };
    this.pairingRequests = new Map();
  }

  async connect() {
    await waitFor(() => new Promise((resolve) => {
      const ws = new WebSocket(this.url);
      const timer = setTimeout(() => {
        ws.terminate();
        resolve(false);
      }, 800);
      ws.once("open", () => {
        clearTimeout(timer);
        this.ws = ws;
        ws.on("message", (data) => this.#onMessage(String(data)));
        ws.send(JSON.stringify({
          type: "Hello",
          timestamp: Date.now(),
          protocolVersion: "0",
          client: { kind: "observer", name: `fbro-e2e-${this.name}`, supports: ["jobs", "decisions"] },
        }));
        resolve(true);
      });
      ws.once("error", () => {
        clearTimeout(timer);
        resolve(false);
      });
    }), { timeout: 30_000, interval: 250, label: `${this.name} observer websocket` });

    await this.waitForPanelReady("left", 45_000);
    await this.waitForPanelReady("right", 45_000);
  }

  close() {
    this.ws?.close();
    fs.writeFileSync(
      path.join(artifactsDir, "transcripts", `${this.name}.json`),
      JSON.stringify(this.messages, null, 2),
    );
  }

  sendIntent(name, scope, args = {}, options = {}) {
    this.ws.send(JSON.stringify({
      type: "Intent",
      timestamp: Date.now(),
      name,
      scope,
      args,
      options,
    }));
  }

  sourceIdForPath(targetPath) {
    return Object.values(this.state.sources)
      .filter((source) =>
        source.kind === "filesystem"
        && source.mounted
        && !source.shadow
        && !source.id.startsWith("search:")
        && source.id !== "global-selections"
        && source.rootPath
        && (targetPath === source.rootPath || targetPath.startsWith(`${source.rootPath}/`))
      )
      .sort((a, b) => b.rootPath.length - a.rootPath.length)[0]?.id;
  }

  navigatePanelToPath(panelId, targetPath, cursorHint) {
    const sourceId = this.sourceIdForPath(targetPath);
    if (sourceId) {
      this.sendIntent("NavigateToHistoryEntry", undefined, { panelId, path: targetPath, sourceId });
      return;
    }
    this.sendIntent("NavigatePanelTo", undefined, { panelId, path: targetPath, cursorHint });
  }

  waitForPanelReady(panelId, timeout = 15_000) {
    let lastSnapshotRequest = 0;
    return waitFor(() => {
      const panel = this.state.panels[panelId];
      if (panel?.status === "ready") return panel;
      const now = Date.now();
      if (now - lastSnapshotRequest > 500) {
        lastSnapshotRequest = now;
        this.sendIntent("RequestStateSnapshot");
      }
      return false;
    }, { timeout, label: `${this.name} panel ${panelId} ready` });
  }

  waitForEntry(panelId, entryName, kind, timeout = 15_000) {
    let lastSnapshotRequest = 0;
    return waitFor(() => {
      const panel = this.state.panels[panelId];
      const entry = panel?.entries?.find((candidate) => candidate.name === entryName);
      if (entry && (!kind || entry.kind === kind)) return entry;
      const now = Date.now();
      if (now - lastSnapshotRequest > 500) {
        lastSnapshotRequest = now;
        this.sendIntent("RequestStateSnapshot");
      }
      return false;
    }, { timeout, label: `${this.name} ${panelId} entry ${entryName}` });
  }

  async waitForAllEntries(panelId, names, timeout = 15_000) {
    for (const name of names) {
      await this.waitForEntry(panelId, name, undefined, timeout);
    }
  }

  waitForSort(panelId, expectedBy, expectedOrder, timeout = 15_000) {
    let lastSnapshotRequest = 0;
    return waitFor(() => {
      const panel = this.state.panels[panelId];
      if (panel?.sort?.by === expectedBy && panel?.sort?.order === expectedOrder) return panel;
      const now = Date.now();
      if (now - lastSnapshotRequest > 500) {
        lastSnapshotRequest = now;
        this.sendIntent("RequestStateSnapshot");
      }
      return false;
    }, { timeout, label: `${this.name} ${panelId} sort ${expectedBy} ${expectedOrder}` });
  }

  assertFileEntryOrder(panelId, expectedNames) {
    const panel = this.state.panels[panelId];
    if (!panel?.entries) throw new Error(`panel ${panelId} has no entries`);
    const fileNames = panel.entries
      .filter((e) => e.kind !== "directory")
      .map((e) => e.name);
    if (fileNames.length !== expectedNames.length) {
      throw new Error(
        `panel ${panelId}: expected ${expectedNames.length} file entries but got ${fileNames.length} (${fileNames.join(", ")})`,
      );
    }
    for (let i = 0; i < expectedNames.length; i++) {
      if (fileNames[i] !== expectedNames[i]) {
        throw new Error(
          `panel ${panelId}: at position ${i} expected "${expectedNames[i]}" but got "${fileNames[i]}" (got [${fileNames.join(", ")}])`,
        );
      }
    }
  }

  waitForNoEntry(panelId, entryName, timeout = 15_000) {
    let lastSnapshotRequest = 0;
    return waitFor(() => {
      const panel = this.state.panels[panelId];
      if (panel && !panel.entries?.some((candidate) => candidate.name === entryName)) return panel;
      const now = Date.now();
      if (now - lastSnapshotRequest > 500) {
        lastSnapshotRequest = now;
        this.sendIntent("RequestStateSnapshot");
      }
      return false;
    }, { timeout, label: `${this.name} ${panelId} no entry ${entryName}` });
  }

  waitForPanelPath(panelId, expectedPath, timeout = 15_000) {
    let lastSnapshotRequest = 0;
    return waitFor(() => {
      const panel = this.state.panels[panelId];
      if (panel?.path === expectedPath) return panel;
      const now = Date.now();
      if (now - lastSnapshotRequest > 500) {
        lastSnapshotRequest = now;
        this.sendIntent("RequestStateSnapshot");
      }
      return false;
    }, { timeout, label: `${this.name} ${panelId} path ${expectedPath}` });
  }

  waitForPanelShadow(panelId, timeout = 20_000) {
    let lastSnapshotRequest = 0;
    return waitFor(() => {
      const panel = this.state.panels[panelId];
      if (panel?.shadowSource) return panel.shadowSource;
      const now = Date.now();
      if (now - lastSnapshotRequest > 500) {
        lastSnapshotRequest = now;
        this.sendIntent("RequestStateSnapshot");
      }
      return false;
    }, { timeout, label: `${this.name} ${panelId} shadow source` });
  }

  waitForPanelNotShadow(panelId, timeout = 15_000) {
    let lastSnapshotRequest = 0;
    return waitFor(() => {
      const panel = this.state.panels[panelId];
      if (panel && !panel.shadowSource) return panel;
      const now = Date.now();
      if (now - lastSnapshotRequest > 500) {
        lastSnapshotRequest = now;
        this.sendIntent("RequestStateSnapshot");
      }
      return false;
    }, { timeout, label: `${this.name} ${panelId} non-shadow source` });
  }

  waitForJobIdle(timeout = 30_000) {
    return waitFor(() => {
      const active = Object.values(this.state.jobs).filter((job) =>
        job.state === "Queued" || job.state === "Running" || job.state === "AwaitingDecision"
      );
      return active.length === 0;
    }, { timeout, label: `${this.name} jobs idle` });
  }

  waitForBroOptions(requestId, timeout = 15_000) {
    return waitFor(() => {
      return this.messages.find((msg) =>
        msg.type === "BroOptionsReady" && msg.requestId === requestId
      ) ?? false;
    }, { timeout, label: `${this.name} bro options ${requestId}` });
  }

  waitForJob(kind, state, timeout = 30_000) {
    return waitFor(() => {
      return Object.values(this.state.jobs).find((job) =>
        job.kind === kind && (!state || job.state === state)
      ) ?? false;
    }, { timeout, label: `${this.name} ${kind} job ${state ?? "any"}` });
  }

  waitForSearchResultsMounted(panelId, timeout = 10_000) {
    let lastSnapshotRequest = 0;
    return waitFor(() => {
      const panel = this.state.panels[panelId];
      if (panel?.sourceId?.startsWith("search:")) return panel;
      const now = Date.now();
      if (now - lastSnapshotRequest > 500) {
        lastSnapshotRequest = now;
        this.sendIntent("RequestStateSnapshot");
      }
      return false;
    }, { timeout, label: `${this.name} search results mounted` });
  }

  waitForSource(sourceId, timeout = 15_000) {
    let lastSnapshotRequest = 0;
    return waitFor(() => {
      const source = this.state.sources[sourceId];
      if (source) return source;
      const now = Date.now();
      if (now - lastSnapshotRequest > 500) {
        lastSnapshotRequest = now;
        this.sendIntent("RequestStateSnapshot");
      }
      return false;
    }, { timeout, label: `${this.name} source ${sourceId}` });
  }

  waitForGlobalSelection(name, itemCount, timeout = 15_000) {
    let lastSnapshotRequest = 0;
    return waitFor(() => {
      const selection = this.state.globalSelections.find((candidate) => candidate.name === name);
      if (selection && (itemCount === undefined || selection.itemCount === itemCount)) return selection;
      const now = Date.now();
      if (now - lastSnapshotRequest > 500) {
        lastSnapshotRequest = now;
        this.sendIntent("RequestStateSnapshot");
      }
      return false;
    }, {
      timeout,
      label: `${this.name} global selection ${name}${itemCount === undefined ? "" : ` count ${itemCount}`}`,
    });
  }

  async confirmPairingRequests() {
    await waitFor(() => this.pairingRequests.size > 0, {
      timeout: 20_000,
      label: `${this.name} pairing request`,
    });
    for (const handshakeId of this.pairingRequests.keys()) {
      this.sendIntent("ConfirmPairing", undefined, { handshakeId, accept: true });
    }
  }

  #onMessage(raw) {
    let msg;
    try {
      msg = JSON.parse(raw);
    } catch {
      return;
    }
    this.messages.push(msg);
    if (msg.type === "Welcome") this.state.fileServerPort = msg.fileServerPort;
    if (msg.type === "StateSnapshot") this.#applySnapshot(msg.domains);
    if (msg.type === "StatePatch") this.#applyPatch(msg);
    if (msg.type === "JobStarted") {
      this.state.jobs[msg.job.jobId] = {
        ...msg.job,
        state: msg.job.initialState,
        searchResults: msg.job.kind === "search" ? [] : undefined,
        searchScanned: msg.job.kind === "search" ? 0 : undefined,
        searchMatched: msg.job.kind === "search" ? 0 : undefined,
      };
    }
    if (msg.type === "JobEvent") this.#applyJobEvent(msg);
    if (msg.type === "SyncBroResult") {
      const job = this.state.jobs[msg.jobId];
      if (job) job.syncResult = msg.result;
    }
    if (msg.type === "HashGenerateBroResult") {
      const job = this.state.jobs[msg.jobId];
      if (job) job.hashGenerateResult = msg.result;
    }
    if (msg.type === "HashGenerateBroFileResult") {
      const result = this.state.jobs[msg.jobId]?.hashGenerateResult;
      if (result) result.items = result.items.map((item) => item.hashPath === msg.item.hashPath ? msg.item : item);
    }
    if (msg.type === "HashCheckBroResult") {
      const job = this.state.jobs[msg.jobId];
      if (job) job.hashCheckResult = msg.result;
    }
    if (msg.type === "HashCheckBroFileResult") {
      const result = this.state.jobs[msg.jobId]?.hashCheckResult;
      if (result) result.items = result.items.map((item) => item.hashPath === msg.item.hashPath ? msg.item : item);
    }
    if (msg.type === "HashCheckReportSaved") {
      const job = this.state.jobs[msg.jobId];
      if (job) job.reportSavedPath = msg.path;
    }
    if (msg.type === "HashCheckReportFailed") {
      const job = this.state.jobs[msg.jobId];
      if (job) job.hashCheckReportError = msg.message;
    }
    if (msg.type === "FedupBroResult" || msg.type === "FedupBroResultPage") {
      const job = this.state.jobs[msg.jobId];
      if (job) job.fedupResult = msg.result;
    }
    if (msg.type === "FedupReportSaved") {
      const job = this.state.jobs[msg.jobId];
      if (job) job.fedupReportSavedPath = msg.path;
    }
    if (msg.type === "FedupDeleteDryRunReady") {
      const job = this.state.jobs[msg.jobId];
      if (job) job.fedupDeleteDryRun = msg;
    }
    if (msg.type === "SyncReportSaved") {
      const job = this.state.jobs[msg.jobId];
      if (job) job.reportSavedPath = msg.path;
    }
    if (msg.type === "PairingRequested") this.pairingRequests.set(msg.handshakeId, msg);
    if (msg.type === "PairingResolved") this.pairingRequests.delete(msg.handshakeId);
    if (msg.type === "RemoteSourceStatus" && msg.status !== "connected") {
      this.state.remoteSourceStatus ??= {};
      this.state.remoteSourceStatus[msg.sourceId] = msg;
    }
    if (msg.type === "RemoteSourceStatus" && msg.status === "connected") {
      delete this.state.remoteSourceStatus?.[msg.sourceId];
    }
  }

  #applySnapshot(domains) {
    if (domains.commands) { this.state.commands = Object.fromEntries(domains.commands.map(command => [command.id, command])); this.state.commandRevision = domains.commandRevision; }
    if (domains.panels) this.state.panels = domains.panels;
    if (domains.slots) this.state.slots = domains.slots;
    if (domains.sources) {
      this.state.sources = Object.fromEntries(domains.sources.map((source) => [source.id, source]));
    }
    if (domains.jobs) this.state.jobs = Object.fromEntries(domains.jobs.map((job) => [job.jobId, job]));
    if (domains.layout) this.state.layout = { ...this.state.layout, ...domains.layout };
    if (domains.focus !== undefined) this.state.focus = domains.focus;
    if (domains.shareConfig) this.state.shareConfig = domains.shareConfig;
    if (domains.discoveredPeers) this.state.discoveredPeers = domains.discoveredPeers;
    if (domains.settings) this.state.settings = domains.settings;
    if (domains.bookmarks) this.state.bookmarks = domains.bookmarks;
    if (domains.globalSelections) this.state.globalSelections = domains.globalSelections;
    if (domains.notifications && domains.notifications.version >= this.state.notifications.version) this.state.notifications = domains.notifications;
  }

  #applyPatch(msg) {
    const patch = msg.patch ?? {};
    if (msg.domain === "commands" && msg.version > this.state.commandRevision) {
      this.state.commands = Object.fromEntries(patch.commands.map(command => [command.id, command]));
      this.state.commandRevision = msg.version;
    }
    if (msg.domain === "slots" && msg.entityId) {
      if (patch.remove) delete this.state.slots[msg.entityId];
      else this.state.slots[msg.entityId] = { ...this.state.slots[msg.entityId], ...patch };
    }
    if (msg.domain === "notifications" && msg.version > this.state.notifications.version) {
      this.state.notifications = {
        version: msg.version,
        entries: patch.clear ? [] : [patch.added, ...this.state.notifications.entries.filter((entry) => !patch.removedIds.includes(entry.id))],
      };
    }
    if (msg.domain === "panels" && msg.entityId) {
      const current = this.state.panels[msg.entityId] ?? {};
      const next = { ...current, ...patch };
      if (patch.appendEntries) next.entries = [...(current.entries ?? []), ...patch.appendEntries];
      if (patch.windowEntries) next.entries = patch.windowEntries;
      if (patch.shadowSource === null) delete next.shadowSource;
      this.state.panels[msg.entityId] = next;
    }
    if (msg.domain === "sources" && Array.isArray(patch.sources)) {
      this.state.sources = Object.fromEntries(patch.sources.map((source) => [source.id, source]));
    }
    if (msg.domain === "layout") this.state.layout = { ...this.state.layout, ...patch };
    if (msg.domain === "focus") this.state.focus = patch.focus;
    if (msg.domain === "shareConfig") {
      this.state.shareConfig = { ...this.state.shareConfig, ...patch };
    }
    if (msg.domain === "settings" && patch.general) {
      this.state.settings = {
        ...this.state.settings,
        general: { ...this.state.settings.general, ...patch.general },
      };
    }
    if (msg.domain === "discoveredPeers") this.state.discoveredPeers = patch.peers ?? [];
    if (msg.domain === "bookmarks") this.state.bookmarks = patch.bookmarks ?? [];
    if (msg.domain === "jobs" && patch.removeJobId) delete this.state.jobs[patch.removeJobId];
    if (msg.domain === "globalSelections") this.state.globalSelections = patch.globalSelections ?? [];
  }

  #applyJobEvent(msg) {
    const job = this.state.jobs[msg.jobId];
    if (!job) return;
    if (msg.files) job.files = msg.files;
    if (msg.event === "Queued") job.state = "Queued";
    if (msg.event === "Progress") job.state = "Running";
    if (msg.event === "DecisionRequired") job.state = "AwaitingDecision";
    if (msg.event === "Completed") job.state = "Completed";
    if (msg.event === "Cancelled") job.state = "Cancelled";
    if (msg.event === "Failed") job.state = "Failed";
    if (msg.progress) job.progress = msg.progress;
    if (msg.searchProgress) {
      job.searchResults = [...(job.searchResults ?? []), ...(msg.searchProgress.newResults ?? [])];
      job.searchScanned = msg.searchProgress.scanned;
      job.searchMatched = msg.searchProgress.matched;
      job.searchCurrentPath = msg.searchProgress.currentPath;
      job.searchEstimatedPercent = msg.searchProgress.estimatedPercent;
    }
    if (msg.decision) job.decision = msg.decision;
    if (msg.error) job.error = msg.error;
    if (msg.resultPath) job.resultPath = msg.resultPath;
    if (msg.resultPanelId) job.resultPanelId = msg.resultPanelId;
  }
}
