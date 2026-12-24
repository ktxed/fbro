import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { IconInfoCircle } from "@tabler/icons-react";
import { Tooltip, type TooltipRefProps } from "react-tooltip";
import type { GeneralSettings } from "../ws/types";
import type { WsClient } from "../ws/client";

import { stepNumberInputOnWheel } from "../utils/numberInputWheel";
import { isMac } from "../utils/platform";
import { ModalLayer } from "./ModalStack";
import { ModalDialog } from "./ModalDialog";
import { useAppState } from "../store";

interface SettingsGeneralTabProps {
  general: GeneralSettings;
  client: WsClient;
}

function FolderSizeCacheInput({ label, setting, value, max, client }: {
  label: string;
  setting: "panelSizeCacheSeconds" | "diskExplorerCacheMinutes";
  value: number;
  max: number;
  client: WsClient;
}) {
  const [draft, setDraft] = useState<string>();
  return (
    <label className="settings-tab__option">
      <span>{label}</span>
      <input
        type="number" min={0} max={max} step={1}
        data-testid={setting} aria-describedby="folder-size-cache-hint"
        value={draft ?? value}
        onChange={({ currentTarget: input }) => {
          // Keep partial edits intact while earlier settings patches arrive.
          if (input === document.activeElement) setDraft(input.value);
          if (input.value !== "" && input.validity.valid) {
            client.sendIntent("SetGeneralOption", undefined, { key: setting, value: input.valueAsNumber });
          }
        }}
        onBlur={() => setDraft(undefined)}
        onWheel={stepNumberInputOnWheel}
        style={{ width: 90 }}
      />
    </label>
  );
}

interface ShellCommandStatus {
  command: string;
  path: string | null;
  installed: boolean;
  managed: boolean;
}

export function SettingsGeneralTab({ general, client }: SettingsGeneralTabProps) {
  const { connected } = useAppState();
  const notificationHelpRef = useRef<TooltipRefProps>(null);
  const [notificationHelpOpen, setNotificationHelpOpen] = useState(false);
  const notificationSettingsRequest = useRef<string | null>(null);
  const [openingNotificationSettings, setOpeningNotificationSettings] = useState(false);
  const [notificationSettingsError, setNotificationSettingsError] = useState<string>();
  useEffect(() => client.subscribeMessages((message) => {
    if ((message.type !== "OpenOsNotificationSettingsOk" && message.type !== "OpenOsNotificationSettingsFailed")
      || message.requestId !== notificationSettingsRequest.current) return;
    notificationSettingsRequest.current = null;
    setOpeningNotificationSettings(false);
    setNotificationSettingsError(message.type === "OpenOsNotificationSettingsFailed" ? message.message : undefined);
  }), [client]);
  useEffect(() => {
    if (!connected && notificationSettingsRequest.current) {
      notificationSettingsRequest.current = null;
      setOpeningNotificationSettings(false);
      setNotificationSettingsError("Connection lost. Reconnect to try again.");
    }
  }, [connected]);
  const openNotificationSettings = () => {
    if (!connected || notificationSettingsRequest.current) return;
    const requestId = crypto.randomUUID();
    notificationSettingsRequest.current = requestId;
    setOpeningNotificationSettings(true);
    setNotificationSettingsError(undefined);
    client.sendIntent("OpenOsNotificationSettings", undefined, { requestId });
  };
  const send = (key: string, value: boolean | number | string) => {
    client.sendIntent("SetGeneralOption", undefined, { key, value });
  };

  const [maxImageDraft, setMaxImageDraft] = useState(general.maxImageSizeMb);
  const [shellCommand, setShellCommand] = useState<ShellCommandStatus | null>(null);
  const [commandStatus, setCommandStatus] = useState<string | null>(null);
  const [commandBusy, setCommandBusy] = useState(false);
  const [commandProbing, setCommandProbing] = useState(true);
  const [confirmLocationReset, setConfirmLocationReset] = useState(false);
  const locationResetCancelRef = useRef<HTMLButtonElement>(null);
  const [sevenzipPathDraft, setSevenzipPathDraft] = useState(general.sevenzipCustomPath);
  const [notesFolderDraft, setNotesFolderDraft] = useState(general.notesFolder);
  const [notesFolderError, setNotesFolderError] = useState<string | null>(null);
  const notesFolderInputRef = useRef<HTMLInputElement>(null);
  const [fedupIgnoreDraft, setFedupIgnoreDraft] = useState(general.fedupDefaultIgnorePatterns);
  const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const sevenzipPathDebounce = useRef<ReturnType<typeof setTimeout> | null>(null);
  const fedupIgnoreDebounce = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    setSevenzipPathDraft(general.sevenzipCustomPath);
  }, [general.sevenzipCustomPath]);

  useEffect(() => {
    setNotesFolderDraft(general.notesFolder);
    setNotesFolderError(null);
  }, [general.notesFolder]);

  // Committed on Enter or blur, never per keystroke: a half-typed path must not
  // become the notes folder. The backend validates; a rejection shows inline.
  const commitNotesFolder = (value: string) => {
    if (value.trim() === general.notesFolder) {
      setNotesFolderError(null);
      return;
    }
    const unsubscribe = client.subscribeMessages((message) => {
      if (message.type === "Error" && message.code === "BAD_SETTING") {
        unsubscribe();
        setNotesFolderError(message.message);
      } else if (message.type === "StatePatch" && message.domain === "settings") {
        unsubscribe();
      }
    });
    send("notesFolder", value);
  };

  useEffect(() => {
    setFedupIgnoreDraft(general.fedupDefaultIgnorePatterns);
  }, [general.fedupDefaultIgnorePatterns]);

  useEffect(() => {
    setMaxImageDraft(general.maxImageSizeMb);
  }, [general.maxImageSizeMb]);

  const probeCommand = async () => {
    setCommandProbing(true);
    try {
      const result = await invoke<ShellCommandStatus>("probe_fbro_command");
      setShellCommand(result);
    } catch (error) {
      setCommandStatus(error instanceof Error ? error.message : String(error));
      setShellCommand(null);
    } finally {
      setCommandProbing(false);
    }
  };

  useEffect(() => {
    void probeCommand();
  }, []);

  useEffect(() => () => {
    if (debounceRef.current) clearTimeout(debounceRef.current);
    if (sevenzipPathDebounce.current) clearTimeout(sevenzipPathDebounce.current);
    if (fedupIgnoreDebounce.current) clearTimeout(fedupIgnoreDebounce.current);
  }, []);

  const onMaxImageChange = (raw: string) => {
    const n = parseInt(raw, 10);
    if (Number.isNaN(n)) return;
    const clamped = Math.max(1, Math.min(2048, n));
    setMaxImageDraft(clamped);
    if (debounceRef.current) clearTimeout(debounceRef.current);
    debounceRef.current = setTimeout(() => send("maxImageSizeMb", clamped), 250);
  };

  const installCommand = async () => {
    setCommandBusy(true);
    setCommandStatus(null);
    try {
      const result = await invoke<{ path: string; command: string }>("install_fbro_command");
      setCommandStatus(`Installed ${result.command} at ${result.path}`);
      await probeCommand();
    } catch (error) {
      setCommandStatus(error instanceof Error ? error.message : String(error));
    } finally {
      setCommandBusy(false);
    }
  };

  const removeCommand = async () => {
    setCommandBusy(true);
    setCommandStatus(null);
    try {
      const result = await invoke<{ path: string; command: string }>("remove_fbro_command");
      setCommandStatus(`Removed ${result.command} from ${result.path}`);
      await probeCommand();
    } catch (error) {
      setCommandStatus(error instanceof Error ? error.message : String(error));
    } finally {
      setCommandBusy(false);
    }
  };

  const commandHint = shellCommand?.installed
    ? shellCommand.managed
      ? `Installed at ${shellCommand.path}`
      : `Detected at ${shellCommand.path}; removal is only available for the fbro-managed command.`
    : "Not installed";
  const commandAction = shellCommand?.installed && shellCommand.managed ? "remove" : "install";
  const commandButtonLabel = commandBusy
    ? commandAction === "remove"
      ? "Removing…"
      : "Installing…"
    : commandProbing
      ? "Checking…"
      : commandAction === "remove"
        ? "Remove fbro command"
        : shellCommand?.installed
          ? "Install managed fbro command"
          : "Install fbro command";

  const resetLocationSorts = () => {
    setConfirmLocationReset(false);
    client.sendIntent("ResetLocationSortSettings");
  };

  return (
    <div className="settings-tab">
      {(general.supportsOsNotifications || general.supportsOsNotificationSettings) && (
        <div className="settings-tab__section">
          <div className="settings-notifications-heading">
            <h3 className="settings-tab__section-title">Notifications</h3>
            <button type="button" className="settings-notifications-info"
              title="About OS notifications" aria-label="About OS notifications"
              aria-describedby={notificationHelpOpen ? "notification-help-tooltip" : undefined}
              data-testid="notification-help" data-tooltip-id="notification-help-tooltip"
              onClick={() => notificationHelpRef.current?.open({ anchorSelect: '[data-testid="notification-help"]' })}
              onKeyDown={(e) => {
                if (e.defaultPrevented || e.key !== "Escape" || !notificationHelpOpen) return;
                e.preventDefault();
                e.stopPropagation();
                setNotificationHelpOpen(false);
              }}>
              <IconInfoCircle size={16} aria-hidden />
            </button>
          </div>
          <label className="settings-tab__option">
            <input
              type="checkbox"
              data-testid="os-notifications-enabled"
              checked={general.osNotificationsEnabled}
              disabled={!general.supportsOsNotifications}
              onChange={(e) => send("osNotificationsEnabled", e.target.checked)}
            />
            <span>Show background OS notifications</span>
          </label>
          <Tooltip id="notification-help-tooltip" ref={notificationHelpRef}
            className="settings-notifications-tooltip" place="bottom-start" positionStrategy="fixed"
            border="1px solid var(--border-focus)" arrowColor="var(--bg-elev)"
            clickable delayShow={0} delayHide={100}
            openEvents={{ mouseenter: true, focus: true }}
            isOpen={notificationHelpOpen} setIsOpen={setNotificationHelpOpen}
            globalCloseEvents={{ clickOutsideAnchor: true }}>
            {!general.supportsOsNotifications && general.osNotificationPlatform === "macos" && (
              <p data-testid="os-notifications-unavailable">
                Native notifications are unavailable in this development build. Use the signed fbro.app to receive them. The system settings below apply to that app.
              </p>
            )}
            {!general.supportsOsNotifications && general.osNotificationPlatform === "windows" && (
              <p data-testid="os-notifications-unavailable">
                Native notifications are unavailable in this development build. Use the installed fbro application to receive them. The system settings below apply to that app.
              </p>
            )}
            <p>
              Notify while no fbro window is active. Completion and cancellation alerts require operations lasting at least 30 seconds. Failures, transfer starts, pairing requests, and connection changes notify immediately.
            </p>
            {general.supportsOsNotificationSettings && general.osNotificationPlatform === "macos" && (
              <p data-testid="macos-notifications-notice">
                macOS also controls notification permission. Enable Allow notifications in System Settings → Notifications → fbro. If permission was denied, macOS won’t ask again.
              </p>
            )}
            {general.supportsOsNotificationSettings && general.osNotificationPlatform === "windows" && (
              <p data-testid="windows-notifications-notice">
                Windows controls notification banners in Settings → System → Notifications → fbro. Windows does not ask for permission. Focus assist can hide banners.
              </p>
            )}
          </Tooltip>
          {general.supportsOsNotificationSettings && (
            <>
              <div className="settings-tab__option">
                <button type="button" className="settings-button"
                  data-testid="open-os-notification-settings"
                  disabled={!connected} aria-disabled={openingNotificationSettings || !connected}
                  aria-busy={openingNotificationSettings}
                  onClick={openNotificationSettings}>
                  {openingNotificationSettings ? "Opening…" : "Open notification settings"}
                </button>
              </div>
              {notificationSettingsError && <p role="alert">{notificationSettingsError}</p>}
            </>
          )}
        </div>
      )}
      <div className="settings-tab__section">
        <h3 className="settings-tab__section-title">Shell command</h3>
        <div className="settings-tab__option">
          <button
            className={`settings-button ${commandAction === "remove" ? "settings-button--danger" : "settings-button--primary"}`}
            type="button"
            onClick={commandAction === "remove" ? removeCommand : installCommand}
            disabled={commandBusy || commandProbing}
          >
            {commandButtonLabel}
          </button>
          <span>Use <code>fbro .</code> or <code>fbro ~/my_folder</code> from a terminal</span>
        </div>
        <div className="settings-tab__hint">
          {commandProbing ? "Checking fbro command…" : commandHint}
        </div>
        {commandStatus && (
          <div className="settings-tab__hint">
            {commandStatus}
          </div>
        )}
      </div>
      <div className="settings-tab__section">
        <h3 className="settings-tab__section-title">Panels</h3>
        <label className="settings-tab__option">
          <span className="settings-tab__select-label">Minimum panel width</span>
          <select
            className="settings-tab__select"
            data-testid="panel-min-width"
            value={general.panelMinWidthPercent}
            aria-describedby="panel-width-hint"
            onChange={(e) => send("panelMinWidthPercent", Number(e.target.value))}
          >
            {[10, 15, 20, 25, 30, 35, 40, 45].map((percent) => (
              <option key={percent} value={percent}>{percent}%</option>
            ))}
          </select>
        </label>
        <p id="panel-width-hint" className="settings-tab__hint">
          Drag the divider between the panels to resize them. Neither panel can get narrower than this.
        </p>
        <div className="settings-tab__option">
          <button
            type="button"
            className="modal__btn"
            data-testid="reset-panel-widths"
            onClick={() => client.sendIntent("ResetPanelWidths", undefined, {})}
          >
            Reset panel widths
          </button>
        </div>
        <FolderSizeCacheInput label="Panel folder size cache (seconds)"
          setting="panelSizeCacheSeconds" value={general.panelSizeCacheSeconds} max={86400} client={client} />
        <label className="settings-tab__option">Geo Grid map style
          <input key={general.geoMapStyle} type="text" className="settings-tab__text-input" defaultValue={general.geoMapStyle}
            placeholder="OpenFreeMap (automatic)" data-testid="geo-map-style"
            onKeyDown={e => {
              if (e.key === "Enter") {
                e.preventDefault();
                e.stopPropagation();
                send("geoMapStyle", e.currentTarget.value);
              }
            }}
            onBlur={e => { if (e.target.value !== general.geoMapStyle) send("geoMapStyle", e.target.value); }} />
        </label>
        <p className="settings-tab__hint">Use an HTTPS MapLibre style URL, leave blank for OpenFreeMap, or enter off.
          Map providers receive requests for the area you view.</p>
        <FolderSizeCacheInput label="Disk Space Explorer cache (minutes)"
          setting="diskExplorerCacheMinutes" value={general.diskExplorerCacheMinutes} max={1440} client={client} />
        <p id="folder-size-cache-hint" className="settings-tab__hint">
          Reuse measured folder sizes for up to one day. Set either duration to 0 to disable reuse in that view.
        </p>
      </div>
      <div className="settings-tab__section">
        <h3 className="settings-tab__section-title">Files</h3>
        <label className="settings-tab__option">
          <input
            type="checkbox"
            checked={general.showHiddenDefault}
            onChange={(e) => send("showHiddenDefault", e.target.checked)}
          />
          <span>Show hidden files by default</span>
        </label>
        <label className="settings-tab__option">
          <input
            type="checkbox"
            checked={general.rememberWindowState}
            onChange={(e) => send("rememberWindowState", e.target.checked)}
          />
          <span>Remember window position and size</span>
        </label>
        <label className="settings-tab__option">
          <input
            type="checkbox"
            checked={general.savePanelViewMode}
            onChange={(e) => send("savePanelViewMode", e.target.checked)}
          />
          <span>Save panel listing mode (list / grid) per panel across sessions</span>
        </label>
        <label className="settings-tab__option">
          <input
            type="checkbox"
            data-testid="remember-sort-per-location"
            checked={general.rememberSortPerLocation}
            onChange={(e) => send("rememberSortPerLocation", e.target.checked)}
          />
          <span>Remember sorting per location</span>
        </label>
        <div className="settings-tab__option">
          <span data-testid="location-settings-count">
            {general.locationSettingsCount === 0
              ? "No remembered locations"
              : `${general.locationSettingsCount} remembered location${general.locationSettingsCount === 1 ? "" : "s"}${general.rememberSortPerLocation ? "" : " retained for up to 30 days"}`}
          </span>
          <button
            className="settings-button settings-button--danger"
            data-testid="reset-location-sorts"
            type="button"
            disabled={general.locationSettingsCount === 0}
            onClick={() => setConfirmLocationReset(true)}
          >
            Reset remembered sorting
          </button>
        </div>
        <label className="settings-tab__option">
          <input
            type="checkbox"
            checked={general.persistPanelTabs}
            onChange={(e) => send("persistPanelTabs", e.target.checked)}
          />
          <span>Restore all panel tabs across sessions (otherwise only the active tab returns)</span>
        </label>
        <div className="settings-tab__option" style={{ flexDirection: "column", alignItems: "flex-start", gap: 6 }}>
          <span>Fedup default ignore patterns</span>
          <div className="settings-tab__fedup-ignore-editor">
            <textarea
              className="settings-tab__fedup-ignore-input"
              value={fedupIgnoreDraft}
              onChange={(e) => {
                setFedupIgnoreDraft(e.target.value);
                if (fedupIgnoreDebounce.current) clearTimeout(fedupIgnoreDebounce.current);
                const v = e.target.value;
                fedupIgnoreDebounce.current = setTimeout(() => send("fedupDefaultIgnorePatterns", v), 350);
              }}
              spellCheck={false}
              autoComplete="off"
              autoCorrect="off"
              autoCapitalize="off"
              rows={5}
            />
          </div>
          <div className="settings-tab__hint">
            One wildcard name pattern per line. Fedup can use these to skip files and folders before scanning.
          </div>
        </div>
      </div>
      <div className="settings-tab__section">
        <h3 className="settings-tab__section-title">Terminal</h3>
        <label className="settings-tab__option">
          <span>Quick terminal editor</span>
          <select value={general.quickTerminalEditor} onChange={(e) => send("quickTerminalEditor", e.target.value)}>
            <option value="nano">Nano</option>
            <option value="vim">Vim</option>
          </select>
        </label>
        {isMac && (
          <label className="settings-tab__option">
            <input
              type="checkbox"
              checked={general.zshEmacsKeymap}
              onChange={(e) => send("zshEmacsKeymap", e.target.checked)}
            />
            <span>Use Emacs keys in new zsh terminal sessions</span>
          </label>
        )}
      </div>
      <div className="settings-tab__section">
        <h3 className="settings-tab__section-title">Process panel</h3>
        <label className="settings-tab__option">
          <input
            type="checkbox"
            checked={general.procTreeMode}
            onChange={(e) => send("procTreeMode", e.target.checked)}
          />
          <span>Process tree view (navigate into a process to see its children)</span>
        </label>
      </div>
      <div className="settings-tab__section">
        <h3 className="settings-tab__section-title">File Operations</h3>
        <label className="settings-tab__option">
          <input
            type="checkbox"
            checked={general.preserveAttributes}
            onChange={(e) => send("preserveAttributes", e.target.checked)}
          />
          <span>Preserve file timestamps and permissions when copying</span>
        </label>
        <label className="settings-tab__option">
          <input
            type="checkbox"
            checked={general.autoResumeCopies}
            onChange={(e) => send("autoResumeCopies", e.target.checked)}
          />
          <span>Auto-retry interrupted copies</span>
        </label>
      </div>
      <div className="settings-tab__section">
        <h3 className="settings-tab__section-title">7-Zip extractor</h3>
        <div className="settings-tab__option" style={{ flexDirection: "column", alignItems: "flex-start", gap: 6 }}>
          <label className="settings-tab__option" style={{ margin: 0 }}>
            <input
              type="radio"
              name="sevenzip-extractor"
              checked={general.sevenzipExtractor === "auto"}
              onChange={() => send("sevenzipExtractor", "auto")}
            />
            <span>Auto-detect on PATH (recommended)</span>
          </label>
          <label className="settings-tab__option" style={{ margin: 0 }}>
            <input
              type="radio"
              name="sevenzip-extractor"
              checked={general.sevenzipExtractor === "custom"}
              onChange={() => send("sevenzipExtractor", "custom")}
            />
            <span>Custom path</span>
          </label>
          <input
            type="text"
            placeholder="C:\Program Files\7-Zip\7z.exe"
            value={sevenzipPathDraft}
            disabled={general.sevenzipExtractor !== "custom"}
            onChange={(e) => {
              setSevenzipPathDraft(e.target.value);
              if (sevenzipPathDebounce.current) clearTimeout(sevenzipPathDebounce.current);
              const v = e.target.value;
              sevenzipPathDebounce.current = setTimeout(() => send("sevenzipCustomPath", v), 350);
            }}
            style={{ width: "100%", maxWidth: 480, marginLeft: 24 }}
          />
          <label className="settings-tab__option" style={{ margin: 0 }}>
            <input
              type="radio"
              name="sevenzip-extractor"
              checked={general.sevenzipExtractor === "internal"}
              onChange={() => send("sevenzipExtractor", "internal")}
            />
            <span>Internal (pure Rust, no native dependency)</span>
          </label>
        </div>
        <div className="settings-tab__hint">
          {general.sevenzipResolvedPath
            ? `Using ${general.sevenzipResolvedPath}`
            : general.sevenzipExtractor === "internal"
              ? "Using the in-process extractor"
              : general.sevenzipExtractor === "custom"
                ? sevenzipPathDraft.trim() === ""
                  ? "No custom path set — will fall back to the in-process extractor"
                  : `Path not found — will fall back to the in-process extractor`
                : "No 7z / 7zz / 7za binary found on PATH — will fall back to the in-process extractor"}
        </div>
      </div>
      <div className="settings-tab__section">
        <h3 className="settings-tab__section-title">Notes</h3>
        <label className="settings-tab__option" style={{ flexDirection: "column", alignItems: "flex-start", gap: 6 }}>
          <span>Notes folder</span>
          <input
            ref={notesFolderInputRef}
            type="text"
            data-testid="settings-notes-folder"
            placeholder="Default (scratch folder in the fbro config directory)"
            value={notesFolderDraft}
            aria-invalid={notesFolderError ? true : undefined}
            onChange={(e) => setNotesFolderDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.defaultPrevented || e.key !== "Enter") return;
              e.preventDefault();
              commitNotesFolder(notesFolderDraft);
            }}
            onBlur={() => commitNotesFolder(notesFolderDraft)}
            style={{ width: "100%", maxWidth: 480 }}
          />
        </label>
        <div className="settings-tab__hint" role={notesFolderError ? "alert" : undefined} data-testid="settings-notes-folder-hint">
          {notesFolderError
            ?? `New notes go to ${general.notesFolderResolved}. Changing the folder does not move existing notes.`}
        </div>
        {general.notesFolder !== "" && (
          <button
            type="button"
            className="modal__btn"
            data-testid="settings-notes-folder-default"
            onClick={() => {
              setNotesFolderDraft("");
              commitNotesFolder("");
              notesFolderInputRef.current?.focus();
            }}
          >
            Use default folder
          </button>
        )}
      </div>
      <div className="settings-tab__section">
        <h3 className="settings-tab__section-title">Data files</h3>
        <div className="settings-tab__path-row">
          <span className="settings-tab__path-label">Session</span>
          <code className="settings-tab__path-value">{general.sessionPath}</code>
        </div>
        <div className="settings-tab__path-row">
          <span className="settings-tab__path-label">Bookmarks</span>
          <code className="settings-tab__path-value">{general.bookmarksPath}</code>
        </div>
      </div>
      <div className="settings-tab__section">
        <h3 className="settings-tab__section-title">Viewer</h3>
        {!isMac && (
          <label className="settings-tab__option">
            <input type="checkbox" data-testid="settings-enable-heic2any"
              checked={general.enableHeic2any}
              onChange={(e) => send("enableHeic2any", e.target.checked)} />
            <span>Preview HEIC/HEIF images with HEIC2ANY</span>
          </label>
        )}
        <label className="settings-tab__option">
          <input
            type="checkbox"
            checked={general.ludicrousMode}
            onChange={(e) => send("ludicrousMode", e.target.checked)}
          />
          <span>Ludicrous mode (load very large images in the viewer)</span>
        </label>
        <label className="settings-tab__option" style={{ opacity: general.ludicrousMode ? 1 : 0.5 }}>
          <span style={{ minWidth: 180 }}>Max image size (MiB):</span>
          <input
            type="number"
            min={1}
            max={2048}
            step={1}
            value={maxImageDraft}
            disabled={!general.ludicrousMode}
            onChange={(e) => onMaxImageChange(e.target.value)}
            onWheel={stepNumberInputOnWheel}
            style={{ width: 90 }}
          />
        </label>
      </div>
      {confirmLocationReset && (
        <ModalLayer
          modalId="reset-location-sorts"
          initialFocusRef={locationResetCancelRef}
          className="modal-overlay--no-click"
          onKeyDown={(event) => {
            event.stopPropagation();
            if (event.key === "Escape") setConfirmLocationReset(false);
          }}
        >
          <ModalDialog
            ariaLabel="Reset remembered sorting"
            role="alertdialog"
            testId="reset-location-sorts-modal"
          >
            <div className="modal__header">Reset remembered sorting</div>
            <div className="modal__body">
              <p className="modal__summary">
                Forget sorting remembered for {general.locationSettingsCount} location{general.locationSettingsCount === 1 ? "" : "s"}? This cannot be undone.
              </p>
              <div className="modal__actions">
                <button
                  className="settings-button settings-button--danger"
                  data-testid="confirm-reset-location-sorts"
                  type="button"
                  onClick={resetLocationSorts}
                >
                  Reset sorting
                </button>
                <button
                  ref={locationResetCancelRef}
                  className="modal__btn"
                  type="button"
                  onClick={() => setConfirmLocationReset(false)}
                >
                  Cancel
                </button>
              </div>
            </div>
          </ModalDialog>
        </ModalLayer>
      )}
    </div>
  );
}
