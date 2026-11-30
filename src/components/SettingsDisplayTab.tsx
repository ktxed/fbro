import { useEffect, useRef, useState } from "react";
import type { GeneralSettings } from "../ws/types";
import type { WsClient } from "../ws/client";
import { stepNumberInputOnWheel } from "../utils/numberInputWheel";
import { useAppDispatch, useAppState } from "../store";
import { colorSchemeOptionLabel, listColorSchemes, resolveColorScheme } from "../theme/colorSchemes";

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

interface SettingsDisplayTabProps {
  general: GeneralSettings;
  client: WsClient;
}

export function SettingsDisplayTab({ general, client }: SettingsDisplayTabProps) {
  const { connected } = useAppState();
  const dispatch = useAppDispatch();
  const pendingIconClear = useRef<string | null>(null);
  const [clearingIcons, setClearingIcons] = useState(false);
  const [iconCacheError, setIconCacheError] = useState<string>();
  useEffect(() => client.subscribeMessages((message) => {
    if ((message.type !== "ClearIconCacheOk" && message.type !== "ClearIconCacheFailed")
      || message.requestId !== pendingIconClear.current) return;
    pendingIconClear.current = null;
    setClearingIcons(false);
    setIconCacheError(message.type === "ClearIconCacheFailed" ? message.message : undefined);
  }), [client]);
  useEffect(() => {
    if (!connected && pendingIconClear.current) {
      pendingIconClear.current = null;
      setClearingIcons(false);
      setIconCacheError("Connection lost. Reconnect to try again.");
    }
  }, [connected]);
  const clearIconCache = () => {
    if (!connected || pendingIconClear.current) return;
    const requestId = crypto.randomUUID();
    pendingIconClear.current = requestId;
    setClearingIcons(true);
    setIconCacheError(undefined);
    client.sendIntent("ClearIconCache", undefined, { requestId });
  };
  const iconCacheSection = general.iconCacheDir ? (
    <div className="settings-tab__section" data-testid="file-icon-cache-settings">
      <h3 className="settings-tab__section-title">File icons</h3>
      <p className="settings-tab__hint">macOS file type icons are cached on disk for future launches.</p>
      <p className="settings-tab__hint">{general.iconCacheDir}</p>
      <button type="button" className="settings-button"
        data-testid="clear-file-icon-cache" onClick={clearIconCache}
        disabled={!connected} aria-disabled={clearingIcons || !connected}>
        {clearingIcons ? "Clearing…" : "Clear file icon cache"}
      </button>
      {iconCacheError && <p role="alert">{iconCacheError}</p>}
    </div>
  ) : null;

  const send = (key: string, value: boolean | number | string) => {
    client.sendIntent("SetGeneralOption", undefined, { key, value });
  };

  const [maxImageDraft, setMaxImageDraft] = useState(general.thumbnailMaxImageSizeMb);
  const [frameSkipDraft, setFrameSkipDraft] = useState(general.thumbnailVideoFrameSkip);
  const [compareMaxDraft, setCompareMaxDraft] = useState(general.compareMaxFileSizeMb);
  const maxImageTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const frameSkipTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const compareMaxTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    setMaxImageDraft(general.thumbnailMaxImageSizeMb);
  }, [general.thumbnailMaxImageSizeMb]);

  useEffect(() => {
    setFrameSkipDraft(general.thumbnailVideoFrameSkip);
  }, [general.thumbnailVideoFrameSkip]);

  useEffect(() => {
    setCompareMaxDraft(general.compareMaxFileSizeMb);
  }, [general.compareMaxFileSizeMb]);

  const onMaxImageChange = (raw: string) => {
    const n = parseInt(raw, 10);
    if (Number.isNaN(n)) return;
    const clamped = Math.max(1, Math.min(4096, n));
    setMaxImageDraft(clamped);
    if (maxImageTimer.current) clearTimeout(maxImageTimer.current);
    maxImageTimer.current = setTimeout(
      () => send("thumbnailMaxImageSizeMb", clamped),
      250,
    );
  };

  const onFrameSkipChange = (raw: string) => {
    const n = parseInt(raw, 10);
    if (Number.isNaN(n)) return;
    const clamped = Math.max(0, Math.min(60, n));
    setFrameSkipDraft(clamped);
    if (frameSkipTimer.current) clearTimeout(frameSkipTimer.current);
    frameSkipTimer.current = setTimeout(
      () => send("thumbnailVideoFrameSkip", clamped),
      250,
    );
  };

  const onCompareMaxChange = (raw: string) => {
    const n = parseInt(raw, 10);
    if (Number.isNaN(n)) return;
    const clamped = Math.max(1, Math.min(1024, n));
    setCompareMaxDraft(clamped);
    if (compareMaxTimer.current) clearTimeout(compareMaxTimer.current);
    compareMaxTimer.current = setTimeout(
      () => send("compareMaxFileSizeMb", clamped),
      250,
    );
  };

  const onClearCache = () => {
    client.sendIntent("ClearThumbnailCache");
  };

  const buttonBarSection = (
    <div className="settings-tab__section">
      <h3 className="settings-tab__section-title">Button bar</h3>
      <label className="settings-tab__option">
        <input
          type="checkbox"
          data-testid="show-button-bar"
          checked={general.showButtonBar}
          onChange={(e) => send("showButtonBar", e.target.checked)}
        />
        <span>Show bottom button bar</span>
      </label>
      <p className="settings-tab__hint">Keyboard shortcuts remain available when the bar is hidden.</p>
    </div>
  );
  const editorSection = (
    <div className="settings-tab__section">
      <h3 className="settings-tab__section-title">Editor</h3>
      <label className="settings-tab__option">
        <input
          type="checkbox"
          data-testid="editor-word-wrap"
          checked={general.editorWordWrap}
          onChange={(e) => send("editorWordWrap", e.target.checked)}
        />
        <span>Wrap long lines</span>
      </label>
      <label className="settings-tab__option">
        <input
          type="checkbox"
          data-testid="editor-line-numbers"
          checked={general.editorLineNumbers}
          onChange={(e) => send("editorLineNumbers", e.target.checked)}
        />
        <span>Show line numbers</span>
      </label>
      <label className="settings-tab__option">
        <input
          type="checkbox"
          data-testid="editor-show-whitespace"
          checked={general.editorShowWhitespace}
          onChange={(e) => send("editorShowWhitespace", e.target.checked)}
        />
        <span>Show whitespace</span>
      </label>
      <p className="settings-tab__hint">Applies to every built-in editor tab. The editor header and its shortcuts toggle the same options.</p>
    </div>
  );
  const compareSection = (
    <div className="settings-tab__section">
      <h3 className="settings-tab__section-title">Compare</h3>
      <label className="settings-tab__option">
        <span style={{ minWidth: 220 }}>Maximum text file size (MiB):</span>
        <input
          type="number"
          min={1}
          max={1024}
          step={1}
          value={compareMaxDraft}
          onChange={(e) => onCompareMaxChange(e.target.value)}
          onWheel={stepNumberInputOnWheel}
          style={{ width: 90 }}
        />
      </label>
      <label className="settings-tab__option">
        <span className="settings-tab__select-label">Differ</span>
        <select
          className="settings-tab__select"
          value={general.compareDifferMode}
          onChange={(e) => send("compareDifferMode", e.target.value)}
        >
          <option value="internal">Internal</option>
          <option value="external">External</option>
          <option value="auto">Auto</option>
        </select>
      </label>
      <label className="settings-tab__option">
        <span className="settings-tab__select-label">Diff view</span>
        <select
          className="settings-tab__select"
          value={general.diffViewMode}
          onChange={(e) => send("diffViewMode", e.target.value)}
        >
          <option value="split">Side by side</option>
          <option value="unified">Unified</option>
        </select>
      </label>
      <label className="settings-tab__option">
        <span style={{ minWidth: 220 }}>External differ executable:</span>
        <input
          className="settings-tab__text-input"
          type="text"
          value={general.compareExternalCommand}
          onChange={(e) => send("compareExternalCommand", e.target.value)}
          placeholder="meld"
        />
      </label>
    </div>
  );
  const manualScheme = resolveColorScheme(general.colorScheme, general.colorSchemes);
  const followingSystem = general.followSystemColorScheme && general.systemColorScheme !== null;
  const colorSchemeHint = followingSystem
    ? `Following system: ${resolveColorScheme(general.activeColorScheme, general.colorSchemes).label}`
    : general.followSystemColorScheme
      ? `System appearance unavailable; using ${manualScheme.label}.`
      : manualScheme.description;
  const colorSchemeSection = (
    <div className="settings-tab__section">
      <h3 className="settings-tab__section-title">Color Scheme</h3>
      <label className="settings-tab__option">
        <input
          type="checkbox"
          data-testid="follow-system-color-scheme"
          checked={general.followSystemColorScheme}
          aria-describedby="color-scheme-hint"
          onChange={(e) => send("followSystemColorScheme", e.target.checked)}
        />
        <span>Match system appearance</span>
      </label>
      <label className="settings-tab__option">
        <span className="settings-tab__select-label">Scheme</span>
        <select
          className="settings-tab__select"
          data-testid="color-scheme-select"
          value={manualScheme.id}
          disabled={followingSystem}
          aria-describedby="color-scheme-hint"
          onChange={(e) => send("colorScheme", e.target.value)}
        >
          {listColorSchemes(general.colorSchemes).map((scheme) => (
            <option key={scheme.id} value={scheme.id}>
              {colorSchemeOptionLabel(scheme)}
            </option>
          ))}
        </select>
      </label>
      <p className="settings-tab__hint" id="color-scheme-hint" data-testid="color-scheme-hint">
        {colorSchemeHint}
      </p>
      <div className="settings-tab__option">
        <button
          className="modal__btn"
          type="button"
          data-testid="customize-color-scheme"
          onClick={() => dispatch({ type: "OPEN_SETTINGS", tab: "colorScheme", showColorSchemeEditor: true })}
        >
          Customize…
        </button>
      </div>
    </div>
  );

  if (!general.supportsManagedThumbnails) {
    return (
      <div className="settings-tab">
        {buttonBarSection}
        {editorSection}
        {colorSchemeSection}
        {iconCacheSection}
        {compareSection}
        <h3>Thumbnails</h3>
        <p className="settings-tab__hint">
          On this platform fbro uses the OS-native thumbnail provider for
          local and streamed thumbnails.
        </p>
        <label className="settings-tab__option">
          <input
            type="checkbox"
            data-testid="stream-thumbnails"
            checked={general.streamThumbnails}
            onChange={(e) => send("streamThumbnails", e.target.checked)}
          />
          <span>Stream thumbnails to paired fbro clients</span>
        </label>
      </div>
    );
  }

  return (
    <div className="settings-tab">
      {buttonBarSection}
      {editorSection}
      {colorSchemeSection}
        {iconCacheSection}
      {compareSection}
      <div className="settings-tab__section" data-testid="managed-thumbnail-settings">
        <h3 className="settings-tab__section-title">Thumbnails</h3>
        <p className="settings-tab__hint">
          fbro generates thumbnails for images and videos itself on Linux,
          since freedesktop thumbnailers are not always installed.
        </p>
        <label className="settings-tab__option">
          <input
            type="checkbox"
            checked={general.enableVideoThumbnails}
            onChange={(e) => send("enableVideoThumbnails", e.target.checked)}
          />
          <span>Generate thumbnails for video files</span>
        </label>
        <label className="settings-tab__option">
          <input
            type="checkbox"
            data-testid="stream-thumbnails"
            checked={general.streamThumbnails}
            onChange={(e) => send("streamThumbnails", e.target.checked)}
          />
          <span>Stream thumbnails to paired fbro clients</span>
        </label>
        <label className="settings-tab__option">
          <span style={{ minWidth: 220 }}>Skip images larger than (MiB):</span>
          <input
            type="number"
            min={1}
            max={4096}
            step={1}
            value={maxImageDraft}
            onChange={(e) => onMaxImageChange(e.target.value)}
            onWheel={stepNumberInputOnWheel}
            style={{ width: 90 }}
          />
        </label>
        <label
          className="settings-tab__option"
          style={{ opacity: general.enableVideoThumbnails ? 1 : 0.5 }}
        >
          <span style={{ minWidth: 220 }}>Skip first N video frames:</span>
          <input
            type="number"
            min={0}
            max={60}
            step={1}
            value={frameSkipDraft}
            disabled={!general.enableVideoThumbnails}
            onChange={(e) => onFrameSkipChange(e.target.value)}
            onWheel={stepNumberInputOnWheel}
            style={{ width: 90 }}
          />
        </label>
      </div>
      <div className="settings-tab__section" data-testid="thumbnail-cache-settings">
        <h3 className="settings-tab__section-title">Cache</h3>
        <div className="settings-tab__path-row">
          <span className="settings-tab__path-label">Directory</span>
          <code className="settings-tab__path-value">
            {general.thumbnailCacheDir || "(unavailable)"}
          </code>
        </div>
        <div className="settings-tab__path-row">
          <span className="settings-tab__path-label">Size</span>
          <span className="settings-tab__path-value">
            {general.thumbnailCacheItemCount === 0
              ? "empty"
              : `${general.thumbnailCacheItemCount} item${general.thumbnailCacheItemCount === 1 ? "" : "s"}, ${formatBytes(general.thumbnailCacheSizeBytes)}`}
          </span>
        </div>
        <div className="settings-tab__option">
          <button
            className="modal__btn"
            type="button"
            onClick={onClearCache}
            disabled={general.thumbnailCacheItemCount === 0}
          >
            Clear thumbnail cache
          </button>
        </div>
      </div>
    </div>
  );
}
