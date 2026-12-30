import { isMac, modKey } from "../utils/platform";
import { lazy, Suspense } from "react";
import type { GeoNavigation } from "./GeoMap";
const GeoMap = lazy(() => import("./GeoMap"));
import { category, groupCategory, DiskSize, DiskStrip } from "./DiskDetails";
import { DiskMap, type MapNavigation } from "./DiskMap";
import { publishNotification } from "../notifications/service";
import { useState, useEffect, useLayoutEffect, useRef, useCallback, useMemo } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Tooltip, type TooltipRefProps } from "react-tooltip";
import type { PanelState, PinnedLocation, VFSEntry, Source } from "../ws/types";
import type { WsClient } from "../ws/client";
import {
  executeCommand,
  formatPrimaryBinding,
  executeTargetedCommand,
  findMatchingCommand,
  GLOBAL_SHORTCUT_COMMAND_IDS,
  CHEAT_SHEET_COMMAND_ID,
  PANEL_SHORTCUT_COMMAND_IDS,
} from "../commands/interactive";
import { useAppDispatch, useAppState } from "../store";
import { IconChevronDown, IconChevronUp, IconChevronRight, IconChevronLeft, IconArrowUpRight, IconX, IconAlertTriangle, IconActivity, IconHistory, IconGitBranch, IconGitCompare, IconLock, IconMinus, IconNetwork, IconListCheck, IconPlus, IconRestore, IconCopy, IconPhoto, IconTrash, IconPencil, IconCursorText, IconRobot, IconArrowsMove, IconFolderOpen, IconFolder, IconFile, IconNotes, IconList, IconLayoutGrid, IconEye, IconCalculator } from "@tabler/icons-react";
import { contextualEntryIsSelected, contextualOperationAvailable, resolveContextualTarget, type ContextualTarget } from "../contextualOperations";

// Maps Source.iconName (BE-provided) to a Tabler icon component for rendering
// in the volume bar. Sources with an iconName render the icon in place of
// their text label; unknown names fall back to the text label.
const SOURCE_ICONS: Record<string, React.ComponentType<{ size?: number }>> = {
  activity: IconActivity,
  history: IconHistory,
  "list-check": IconListCheck,
  notes: IconNotes,
};
import { BookmarksPopover } from "./BookmarksPopover";
import { PanelTabBar } from "./PanelTabBar";
import { PanelTabList } from "./PanelTabList";
import { PanelTerminal } from "./PanelTerminal";
import { PanelEditor } from "./PanelEditor";
import { EntryThumb } from "./EntryThumb";
import { isDeveloperTextPath, isLikelyBinaryPath } from "../utils/binaryPath";
import { isArchiveSourceId, isGlobalSelectionSourceId, isSearchSourceId } from "../utils/sourceId";
import { isLetterKey, rovingIndexForKey } from "./modalKeyboard";
import { GitModal } from "./GitModal";
import { scheduleFocusReturn } from "../utils/focusReturn";
import { usePanelFocusReturnOnRemoval } from "../hooks/useFocusReturn";
import type { GitActivity } from "./gitActivity";
import previewThrobberUrl from "../assets/win98-flag-throbber-64nn.gif";
import { RemoteUnavailableNotice } from "./RemoteUnavailableNotice";

// react-tooltip 6 opens on focus only for keyboard focus; the panel moves focus
// to inline buttons from script on arrow keys, so keep the v5 behaviour.
const TOOLTIP_OPEN_EVENTS = { mouseenter: true, focus: true } as const;

const ROW_HEIGHT = 22;
const GRID_THUMB_SIZE = 128;
const PREVIEW_THUMB_SIZE = 280;
const GRID_CARD_MIN_WIDTH = 144;
const GRID_GAP = 8;
const GRID_PADDING = 16; // 8px on each side from .panel__list--grid padding
const FILTER_DEBOUNCE_MS = 200;
const IMAGE_PREVIEW_EXTENSIONS = new Set([
  "avif", "bmp", "gif", "heic", "heif", "ico", "jpeg", "jpg", "png", "svg", "tif", "tiff", "webp",
]);
const SORT_COLUMNS = [
  { id: "kind", label: "Kind" },
  { id: "name", label: "Name" },
  { id: "size", label: "Size" },
  { id: "date", label: "Date" },
] as const;

type InlineOperationItem = {
  id: string;
  testId: string;
  label: string;
  ariaLabel: string;
  icon: React.ReactNode;
  run: () => void;
  danger?: boolean;
  armed?: boolean;
  preview?: { url: string; name: string };
};

type PreviewContinuation = {
  acknowledgedCursor: number;
  queuedTargets: number[];
};

function PreviewTooltipImage({ url, name }: { url: string; name: string }) {
  const [loadedUrl, setLoadedUrl] = useState<string | null>(null);
  const [failedUrl, setFailedUrl] = useState<string | null>(null);
  if (failedUrl === url) return null;
  return (
    <>
      {loadedUrl !== url && (
        <img className="panel__file-preview-throbber" src={previewThrobberUrl} alt="" aria-hidden />
      )}
      <img
        src={url}
        alt={name}
        style={loadedUrl === url ? undefined : { display: "none" }}
        onLoad={() => setLoadedUrl(url)}
        onError={() => setFailedUrl(url)}
      />
    </>
  );
}

function InlineOperationButtons({ panelId, tooltipId, items }: {
  panelId: string;
  tooltipId: string;
  items: readonly InlineOperationItem[];
}) {
  const returnFocusRef = usePanelFocusReturnOnRemoval(panelId);
  const stopRowInteraction = (event: React.SyntheticEvent) => event.stopPropagation();
  return items.map((item) => (
    <button
      key={item.id}
      ref={returnFocusRef}
      type="button"
      tabIndex={-1}
      className={[
        "panel__inline-operation",
        item.danger ? "panel__inline-operation--danger" : "",
        item.armed ? "panel__inline-operation--armed" : "",
      ].filter(Boolean).join(" ")}
      data-testid={item.testId}
      data-inline-operation={item.id}
      data-tooltip-id={item.preview ? `file-inline-preview-${panelId}` : tooltipId}
      data-tooltip-content={item.label}
      data-preview-url={item.preview?.url}
      data-preview-name={item.preview?.name}
      title={item.label}
      aria-label={item.ariaLabel}
      onMouseDown={stopRowInteraction}
      onDoubleClick={stopRowInteraction}
      onClick={(event) => {
        event.stopPropagation();
        item.run();
      }}
    >
      {item.icon}
    </button>
  ));
}

function GitBubbleActions({
  panelId,
  path,
  label,
  staged,
  client,
  onExitKeyboardMode,
  onRestoreStageFocus,
  fileOperations,
}: {
  panelId: string;
  path: string;
  label: string;
  staged: boolean;
  client: WsClient;
  onExitKeyboardMode: () => void;
  onRestoreStageFocus: () => void;
  fileOperations: readonly InlineOperationItem[];
}) {
  const [rollbackArmed, setRollbackArmed] = useState(false);

  useEffect(() => {
    setRollbackArmed(false);
  }, [path, staged]);

  const runPathAction = (name: "GitStagePaths" | "GitUnstagePaths" | "GitRollbackPaths") => {
    setRollbackArmed(false);
    client.sendIntent(name, undefined, { panelId, paths: [path] });
  };
  const runStageAction = () => {
    onRestoreStageFocus();
    runPathAction(staged ? "GitUnstagePaths" : "GitStagePaths");
  };
  const runRollbackAction = () => {
    if (rollbackArmed) {
      onExitKeyboardMode();
      runPathAction("GitRollbackPaths");
    }
    else setRollbackArmed(true);
  };
  const gitOperations: InlineOperationItem[] = [
    ...(!isLikelyBinaryPath(path) ? [{
      id: "git.view-diff",
      testId: "git-inline-view-diff",
      label: "View Git diff",
      ariaLabel: `View Git diff for ${path}`,
      icon: <IconGitCompare size={13} aria-hidden />,
      run: () => {
        setRollbackArmed(false);
        client.sendIntent("GitViewDiff", undefined, { panelId, targetPath: path });
      },
    } satisfies InlineOperationItem] : []),
    {
      id: staged ? "git.unstage" : "git.stage",
      testId: staged ? "git-inline-unstage" : "git-inline-stage",
      label: staged ? "Unstage" : "Stage",
      ariaLabel: `${staged ? "Unstage" : "Stage"} ${path}`,
      icon: staged ? <IconMinus size={13} aria-hidden /> : <IconPlus size={13} aria-hidden />,
      run: runStageAction,
    },
    {
      id: "git.rollback",
      testId: "git-inline-rollback",
      label: rollbackArmed ? "Confirm rollback" : "Rollback",
      ariaLabel: `${rollbackArmed ? "Confirm rollback" : "Rollback"} ${path}`,
      icon: rollbackArmed ? <IconAlertTriangle size={13} aria-hidden /> : <IconRestore size={13} aria-hidden />,
      run: runRollbackAction,
      danger: true,
      armed: rollbackArmed,
    },
  ];
  const handleToolbarKeyDown = (event: React.KeyboardEvent<HTMLSpanElement>) => {
    const unmodified = !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey;
    if (unmodified && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
      const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("button")];
      const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
      if (buttons.length > 0 && current >= 0) {
        event.preventDefault();
        event.stopPropagation();
        if (event.key === "ArrowLeft" && current === 0) {
          onExitKeyboardMode();
        } else {
          const direction = event.key === "ArrowRight" ? 1 : -1;
          buttons[(current + direction + buttons.length) % buttons.length].focus();
        }
      }
      return;
    }
    if (event.key === "Enter" || event.key === " ") {
      event.stopPropagation();
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onExitKeyboardMode();
      return;
    }
    if (event.key === "ArrowUp" || event.key === "ArrowDown") {
      onExitKeyboardMode();
    }
  };

  return (
    <span className="panel__git-bubble panel__git-bubble--actions" data-testid="git-inline-bubble">
      <span className="panel__git-bubble-label">{label}</span>
      <span className="panel__git-bubble-buttons panel__inline-toolbar" role="toolbar" aria-label={`Git and file actions for ${path}`} onKeyDown={handleToolbarKeyDown}>
        <InlineOperationButtons
          panelId={panelId}
          tooltipId={`git-inline-actions-${panelId}`}
          items={[
            ...fileOperations.filter((item) => item.id === "panel.browse-archive"),
            ...gitOperations,
            ...fileOperations.filter((item) => item.id !== "panel.browse-archive"),
          ]}
        />
      </span>
    </span>
  );
}

function computeGridMetrics(listEl: HTMLElement | null, geoCardHeight?: number) {
  if (!listEl) return { cols: 1, cardWidth: GRID_CARD_MIN_WIDTH, cardHeight: 168, pageRows: 1 };
  // A tab or layout can be briefly hidden while it is being swapped. Avoid
  // turning that transient measurement into invalid absolute card positions.
  const width = listEl.getBoundingClientRect().width || listEl.clientWidth;
  const inner = Math.max(GRID_CARD_MIN_WIDTH, Number.isFinite(width) ? width - GRID_PADDING : GRID_CARD_MIN_WIDTH);
  const cols = Math.max(1, Math.floor((inner + GRID_GAP) / (GRID_CARD_MIN_WIDTH + GRID_GAP)));
  const cardWidth = Math.floor((inner - (cols - 1) * GRID_GAP) / cols);
  // Card height = thumb (4:3 from card width)
  //               + name (~16px, 1 line)
  //               + size (~13px) + date (~13px) on separate lines
  //               + 4px card padding × 2 + a few px slack
  // Total non-thumb chrome ≈ 52 px.
  const cardHeight = geoCardHeight ?? (Math.round(cardWidth * 0.75) + 52);
  const pageRows = Math.max(1, Math.floor(listEl.clientHeight / (cardHeight + GRID_GAP)));
  return { cols, cardWidth, cardHeight, pageRows };
}

function colorClassForEntry(entry: VFSEntry): string | undefined {
  if (entry.name.startsWith(".") && entry.name !== "..") return "cc-dot";
  return entry.cc;
}

function SortHeader({ sort, panelId, client }: {
  sort: PanelState["sort"];
  panelId: string;
  client: WsClient;
}) {
  function handleSort(by: string) {
    const order = sort.by === by && sort.order === "asc" ? "desc" : "asc";
    client.sendIntent("SetSort", panelId, { by, order });
  }

  function tri(col: string) {
    const active = sort.by === col;
    const Icon = active && sort.order === "desc" ? IconChevronDown : IconChevronUp;
    return <span className={`panel__sort-tri${active ? " panel__sort-tri--active" : ""}`}><Icon size={9} /></span>;
  }

  return (
    <div className="panel__sort-header">
      <span className="panel__sort-kind" onClick={() => handleSort("kind")}>{tri("kind")}</span>
      <span className="panel__sort-name" onClick={() => handleSort("name")}>Name {tri("name")}</span>
      <span className="panel__sort-size" onClick={() => handleSort("size")}>Size {tri("size")}</span>
      <span className="panel__sort-date" onClick={() => handleSort("date")}>Date {tri("date")}</span>
    </div>
  );
}

function SortSelector({
  draft,
  current,
}: {
  draft: PanelState["sort"];
  current: PanelState["sort"];
}) {
  return (
    <div className="panel__sort-selector" data-testid="panel-sort-selector">
      <div className="panel__sort-selector-row">
        {SORT_COLUMNS.map((column) => {
          const active = draft.by === column.id;
          const applied = current.by === column.id;
          const Icon = draft.order === "desc" ? IconChevronDown : IconChevronUp;
          return (
            <div
              key={column.id}
              className={[
                "panel__sort-selector-col",
                active ? "panel__sort-selector-col--active" : "",
                applied ? "panel__sort-selector-col--applied" : "",
              ].filter(Boolean).join(" ")}
              data-sort-column={column.id}
              data-sort-active={active ? "true" : "false"}
            >
              <span className="panel__sort-selector-label">{column.label}</span>
              <span className="panel__sort-selector-icon">
                {active ? <Icon size={14} /> : applied ? (current.order === "desc" ? <IconChevronDown size={13} /> : <IconChevronUp size={13} />) : null}
              </span>
            </div>
          );
        })}
      </div>
    </div>
  );
}

interface PanelProps {
  panelId: string;
  onPreviewVideoSpace?: (repeat: boolean) => boolean;
  panel: PanelState;
  isFocused: boolean;
  modalActive: boolean;
  client: WsClient;
  sources: Record<string, Source>;
  otherPanelId: string;
  onRowPointerDown: (payload: { absIndex: number; clientX: number; clientY: number }) => void;
  dragActive: boolean;
  dragSource: boolean;
  dragHovered: boolean;
  dragDropAllowed: boolean;
  dragHoverAbsIndex: number | null;
  externalDragHovered: boolean;
}

function PanelViewControls({ panel, client, blocked }: {
  panel: PanelState;
  client: WsClient;
  blocked: boolean;
}) {
  const state = useAppState();
  const dispatch = useAppDispatch();
  const context = { state, dispatch, client, panel, panelId: panel.panelId };
  const source = state.sources[panel.sourceId];
  const supportsSizes = (source?.kind === "filesystem" && source.mounted) || isArchiveSourceId(panel.sourceId);
  const grid = panel.viewMode === "grid" && panel.supportsThumbnails;
  const busy = panel.calculatingSize.length > 0;

  function control(label: string, command: string, { available = true, selected = false } = {}) {
    const disabled = blocked || panel.status !== "ready" || !available;
    const binding = formatPrimaryBinding(state.commands[command]);
    const hint = command === "panel.toggle_view_mode" ? "toggles the active panel’s view" : "on the active panel";
    return {
      tabIndex: -1,
      disabled,
      "aria-label": label,
      title: binding ? `${label} · ${binding} ${hint}` : label,
      onClick: () => {
        if (!disabled && !selected) executeCommand(command, context);
      },
    };
  }

  return (
    <div className="panel__view-controls" role="group" aria-label={`View controls for the ${panel.slotId} panel`}
      onMouseDown={event => event.preventDefault()}>
      <div className="panel__view-modes">
        <button type="button" data-testid="panel-view-list" aria-pressed={!grid}
          {...control("List view", "panel.toggle_view_mode", { selected: !grid })}>
          <IconList size={15} aria-hidden />
        </button>
        <button type="button" data-testid="panel-view-grid" aria-pressed={grid}
          {...control("Grid view", "panel.toggle_view_mode", { available: panel.supportsThumbnails, selected: grid })}>
          <IconLayoutGrid size={15} aria-hidden />
        </button>
      </div>
      <button type="button" data-testid="panel-show-hidden" aria-pressed={panel.showHidden}
        {...control("Show hidden files", "panel.toggle_hidden")}>
        <IconEye size={15} aria-hidden />
      </button>
      <button type="button" data-testid="panel-folder-sizes" aria-busy={busy}
        {...control(busy ? "Toggle folder size calculations" : "Calculate folder sizes", "panel.selection.calculate_sizes", { available: supportsSizes })}>
        <IconCalculator size={15} aria-hidden />
      </button>
    </div>
  );
}

function VolumeHeader({ sources, panel, onNavigateToSource, onMountSource, client, blocked }: {
  blocked: boolean;
  sources: Record<string, Source>;
  panel: PanelState;
  onNavigateToSource: (sourceId: string) => void;
  onMountSource: (sourceId: string) => void;
  client: WsClient;
}) {
  const dispatch = useAppDispatch();
  const { remoteSourceStatus: remoteStatus, pinnedLocations } = useAppState();
  const listRef = useRef<HTMLDivElement>(null);
  const [canLeft, setCanLeft] = useState(false);
  const [canRight, setCanRight] = useState(false);
  const [expandedRemoteIds, setExpandedRemoteIds] = useState<Set<string>>(() => new Set());
  const [overflowingRemoteIds, setOverflowingRemoteIds] = useState<Set<string>>(() => new Set());

  const updateArrows = useCallback(() => {
    const el = listRef.current;
    if (!el) return;
    setCanLeft(el.scrollLeft > 0);
    setCanRight(el.scrollLeft + el.clientWidth < el.scrollWidth - 1);
  }, []);

  const updateRemoteOverflow = useCallback(() => {
    const el = listRef.current;
    if (!el) return;
    setOverflowingRemoteIds((current) => {
      const next = new Set<string>();
      el.querySelectorAll<HTMLElement>(".panel__remote-volume").forEach((node) => {
        const sourceId = node.dataset.sourceId;
        const label = node.querySelector<HTMLElement>(".panel__volume-btn-label");
        if (!sourceId || !label) return;
        if (expandedRemoteIds.has(sourceId)) {
          if (current.has(sourceId)) next.add(sourceId);
          return;
        }
        if (label.scrollWidth > label.clientWidth + 1) {
          next.add(sourceId);
        }
      });
      if (next.size === current.size && [...next].every((id) => current.has(id))) {
        return current;
      }
      return next;
    });
  }, [expandedRemoteIds]);

  useLayoutEffect(() => {
    const strip = listRef.current;
    if (!strip) return;
    // The divider changes the viewport. Zoom and remote expansion can
    // change just the content width. Neither should undo manual scrolling.
    const observer = new ResizeObserver(() => {
      updateArrows();
      updateRemoteOverflow();
    });
    observer.observe(strip);
    for (const item of strip.children) observer.observe(item);
    return () => observer.disconnect();
  }, [sources, pinnedLocations, updateArrows, updateRemoteOverflow]);

  // Keep the active source visible when it changes (Next Source, navigation, …).
  useLayoutEffect(() => {
    const el = listRef.current;
    if (!el) return;
    const node = Array.from(el.querySelectorAll<HTMLElement>("[data-source-id]"))
      .find((n) => n.dataset.sourceId === panel.sourceId);
    if (!node) return;
    const box = el.getBoundingClientRect();
    const rect = node.getBoundingClientRect();
    if (rect.left < box.left) el.scrollLeft -= box.left - rect.left;
    else if (rect.right > box.right) el.scrollLeft += rect.right - box.right;
    updateArrows();
  }, [panel.sourceId, sources, updateArrows]);

  const scroll = (dir: number) => {
    const strip = listRef.current;
    if (!strip) return;
    // On very narrow splits a fixed step could skip entire sources.
    strip.scrollBy({ left: dir * Math.min(80, strip.clientWidth), behavior: "smooth" });
  };

  const onWheel = (e: React.WheelEvent) => {
    const el = listRef.current;
    if (!el || el.scrollWidth <= el.clientWidth) return;
    e.preventDefault();
    el.scrollBy({ left: e.deltaY !== 0 ? e.deltaY : e.deltaX, behavior: "smooth" });
  };

  const visibleSources = Object.values(sources).filter(src => !src.shadow);
  const renderSource = (src: Source) => {
    const Icon = src.iconName ? SOURCE_ICONS[src.iconName] : undefined;
    const isVirtual = src.kind === "virtual";
    const isRemote = src.kind === "remote";
    const status = isRemote ? remoteStatus[src.id] : undefined;
    // The reducer drops the entry when "connected" — anything we
    // see here means the supervisor is unhappy.
    const isDegraded = !!status;
    const classes = [
      "panel__volume-btn",
      src.id === panel.sourceId ? "panel__volume-btn--active" : "",
      !src.mounted ? "panel__volume-btn--unmounted" : "",
      Icon ? "panel__volume-btn--icon-only" : "",
      isVirtual ? "panel__volume-btn--virtual" : "",
      isRemote ? "panel__volume-btn--remote" : "",
      isDegraded ? `panel__volume-btn--${status!.status}` : "",
    ].filter(Boolean).join(" ");
    const baseTitle = src.mounted
      ? isRemote && src.peer
        ? `Remote source:\n\t${src.name}\nPeer: \n\t${src.peer.name}${src.peer.os ? ` (${src.peer.os})` : ""}\nAccess: read-only`
        : (Icon ? src.name : src.rootPath)
      : `${src.name} (unmounted — click to mount)`;
    const title = isDegraded
      ? `${baseTitle}\n${status!.status}${status!.message ? `: ${status!.message}` : ""}\nClick to reconnect now.`
      : baseTitle;
    const onClick = () => {
      if (isDegraded) {
        client.sendIntent("ReconnectRemoteSource", undefined, { sourceId: src.id });
        return;
      }
      if (src.mounted) onNavigateToSource(src.id);
      else onMountSource(src.id);
    };
    if (isRemote) {
      const expanded = expandedRemoteIds.has(src.id);
      const canExpand = overflowingRemoteIds.has(src.id);
      const toggleExpanded = () => {
        setExpandedRemoteIds((current) => {
          const next = new Set(current);
          if (next.has(src.id)) next.delete(src.id);
          else next.add(src.id);
          return next;
        });
      };
      return (
        <span
          key={src.id}
          data-source-id={src.id}
          className={`panel__remote-volume${src.id === panel.sourceId ? " panel__remote-volume--active" : ""}${canExpand ? " panel__remote-volume--expandable" : ""}${expanded ? " panel__remote-volume--expanded" : ""}${isDegraded ? ` panel__remote-volume--${status!.status}` : ""}`}
          title={title}
        >
          <button
            className={classes}
            tabIndex={-1}
            onClick={onClick}
            onContextMenu={(event) => {
              event.preventDefault();
              event.stopPropagation();
              event.currentTarget.focus();
              const rect = event.currentTarget.getBoundingClientRect();
              dispatch({ type: "OPEN_SOURCE_MENU", menu: {
                sourceId: src.id,
                anchorLeft: rect.left,
                anchorRight: rect.right,
                anchorTop: rect.top,
                anchorBottom: rect.bottom,
              } });
            }}
            title={title}
          >
            <IconNetwork size={13} className="panel__volume-btn-net" aria-hidden />
            {!isDegraded && <IconLock size={12} className="panel__volume-btn-lock" aria-hidden />}
            <span className="panel__volume-btn-label">{src.name}</span>
            {isDegraded && (
              <span className="panel__volume-btn-spinner" aria-hidden title={status!.status === "unresponsive" ? "Not responding — click to reconnect" : "Reconnecting — click to retry"}>
                ⟳
              </span>
            )}
          </button>
          {canExpand && (
            <button
              className="panel__remote-volume-toggle"
              tabIndex={-1}
              onClick={toggleExpanded}
              title={expanded ? "Collapse remote volume label" : "Expand remote volume label"}
            >
              {expanded ? "<<" : ">>"}
            </button>
          )}
        </span>
      );
    }
    return (
      <button
        key={src.id}
        data-source-id={src.id}
        className={classes}
        tabIndex={-1}
        onClick={onClick}
        onContextMenu={src.eject ? (event) => {
          event.preventDefault();
          event.stopPropagation();
          event.currentTarget.focus();
          const rect = event.currentTarget.getBoundingClientRect();
          dispatch({ type: "OPEN_SOURCE_MENU", menu: {
            sourceId: src.id,
            anchorLeft: rect.left,
            anchorRight: rect.right,
            anchorTop: rect.top,
            anchorBottom: rect.bottom,
          } });
        } : undefined}
        title={title}
      >
        {Icon ? <Icon size={14} /> : src.name}
      </button>
    );
  };
  // Pinned locations hand off to a real source (e.g. the notes folder).
  const renderPinned = (location: PinnedLocation) => {
    const Icon = SOURCE_ICONS[location.iconName];
    return (
      <button
        key={`pinned:${location.id}`}
        data-testid={`pinned-location-${location.id}`}
        className={`panel__volume-btn panel__volume-btn--virtual${Icon ? " panel__volume-btn--icon-only" : ""}`}
        tabIndex={-1}
        title={location.name}
        aria-label={location.name}
        onClick={() => client.sendIntent(location.action, undefined, { panelId: panel.panelId, requestId: crypto.randomUUID() })}
      >
        {Icon ? <Icon size={14} /> : location.name}
      </button>
    );
  };

  return (
    // Sources without an app menu must not fall through to the WebView's native one.
    <div className="panel__volumes" onContextMenu={(event) => event.preventDefault()}>
      <button className="panel__volumes-arrow" disabled={!canLeft} tabIndex={-1} onClick={() => scroll(-1)}><IconChevronLeft size={14} /></button>
      <div className="panel__volumes-list" ref={listRef} onScroll={updateArrows} onWheel={onWheel}>
        {visibleSources.flatMap(src => [renderSource(src), ...pinnedLocations
          .filter((location) => location.afterSourceId === src.id)
          .map(renderPinned)])}
        {pinnedLocations
          .filter((location) => !location.afterSourceId || !visibleSources.some((src) => src.id === location.afterSourceId))
          .map(renderPinned)}
      </div>
      <button className="panel__volumes-arrow" disabled={!canRight} tabIndex={-1} onClick={() => scroll(1)}><IconChevronRight size={14} /></button>
      {(panel.viewMode === "list" || panel.viewMode === "grid") && (
        <PanelViewControls panel={panel} client={client} blocked={blocked} />
      )}
    </div>
  );
}

function buildBreadcrumbs(path: string): Array<{ label: string; path: string }> {
  if (!path) return [];

  const normalized = path.replace(/\\/g, "/");
  if (normalized === "/") {
    return [{ label: "/", path: "/" }];
  }

  const isAbsolute = normalized.startsWith("/");
  const parts = normalized.split("/").filter(Boolean);
  const crumbs: Array<{ label: string; path: string }> = [];

  if (isAbsolute) {
    crumbs.push({ label: "/", path: "/" });
  }

  let currentPath = isAbsolute ? "" : "";
  for (const part of parts) {
    currentPath = isAbsolute
      ? `${currentPath}/${part}`
      : currentPath
        ? `${currentPath}/${part}`
        : part;
    // Windows drive root: "C:" alone is relative (CWD on that drive); "C:/" is absolute.
    const crumbPath = /^[A-Za-z]:$/.test(currentPath) ? `${currentPath}/` : (currentPath || "/");
    crumbs.push({ label: part, path: crumbPath });
  }

  return crumbs;
}

type CrumbIntent = { name: string; scope?: string; args?: Record<string, unknown> };

function PathBreadcrumbs({ panelId, path, client, shadowSource, blocked }: {
  panelId: string;
  path: string;
  client: WsClient;
  shadowSource?: import("../ws/types").ShadowSource;
  blocked: boolean;
}) {
  const dispatch = useAppDispatch();
  const listRef = useRef<HTMLDivElement>(null);

  // When inside an archive, build breadcrumbs for the archive's host path first,
  // then append the internal archive path crumbs.
  const archiveCrumbs = useMemo(() => shadowSource ? buildBreadcrumbs(shadowSource.archivePath) : [], [shadowSource]);
  const innerCrumbs = useMemo(() => {
    if (!shadowSource) return buildBreadcrumbs(path);
    if (!path) return [];
    // Build relative crumbs for the path inside the archive.
    const parts = path.split("/").filter(Boolean);
    const result: Array<{ label: string; path: string }> = [];
    let current = "";
    for (const part of parts) {
      current = current ? `${current}/${part}` : part;
      result.push({ label: part, path: current });
    }
    return result;
  }, [path, shadowSource]);

  const allCrumbs = shadowSource ? [...archiveCrumbs, ...innerCrumbs] : buildBreadcrumbs(path);
  const archiveBoundary = shadowSource ? archiveCrumbs.length : -1;

  useEffect(() => {
    const el = listRef.current;
    if (!el) return;
    const id = window.requestAnimationFrame(() => {
      el.scrollLeft = el.scrollWidth;
    });
    return () => window.cancelAnimationFrame(id);
  }, [path, allCrumbs.length]);

  const handleWheel = useCallback((e: React.WheelEvent<HTMLDivElement>) => {
    const el = listRef.current;
    if (!el || el.scrollWidth <= el.clientWidth) return;
    if (Math.abs(e.deltaX) < 0.5 && Math.abs(e.deltaY) < 0.5) return;
    e.preventDefault();
    el.scrollBy({ left: e.deltaX !== 0 ? e.deltaX : e.deltaY, behavior: "auto" });
  }, []);

  const fullTitle = shadowSource ? `${shadowSource.archivePath} :: ${path || "/"}` : path;

  /** What a click on crumb `index` does; null when it does nothing. */
  const crumbIntent = (index: number): CrumbIntent | null => {
    const crumb = allCrumbs[index];
    const isArchiveSegment = index < archiveBoundary;
    const isArchiveFile = index === archiveBoundary - 1;
    const isLast = index === allCrumbs.length - 1;
    if (isArchiveSegment && !isArchiveFile) {
      // A host-path crumb while in an archive: navigate up and out.
      return { name: "NavigateHome", scope: "focused-panel" };
    }
    if (isArchiveFile && !isLast) {
      // The archive crumb while inside it: navigate to the archive root.
      return { name: "NavigatePanelTo", scope: panelId, args: { panelId, path: "" } };
    }
    if (isArchiveFile) return null;
    // Within the archive, or a plain listing.
    return { name: "NavigatePanelTo", scope: panelId, args: { panelId, path: crumb.path } };
  };

  /** Inner archive crumbs are archive-relative; copy them under the archive. */
  const crumbCopyPath = (index: number): string => {
    const crumb = allCrumbs[index];
    if (!shadowSource || index < archiveBoundary) return crumb.path;
    return `${shadowSource.archivePath.replace(/[/\\]+$/, "")}/${crumb.path}`;
  };

  return (
    <div className="panel__path" title={fullTitle}>
      <div className="panel__path-scroll" ref={listRef} onWheel={handleWheel}>
        {allCrumbs.map((crumb, index) => {
          const isArchiveFile = index === archiveBoundary - 1;
          const isInner = shadowSource && index >= archiveBoundary;
          const isLast = index === allCrumbs.length - 1;

          const colorClass = (isArchiveFile || isInner) ? " panel__breadcrumb-btn--archive" : "";

          return (
            <span className="panel__breadcrumb" key={`${crumb.path}-${index}`}>
              {index > 0 && allCrumbs[index - 1]?.path !== "/" && (
                <span className={`panel__breadcrumb-sep${isArchiveFile ? " panel__breadcrumb-sep--archive" : ""}`}>
                  {isArchiveFile ? " :: " : "/"}
                </span>
              )}
              <button
                className={`panel__breadcrumb-btn${isLast ? " panel__breadcrumb-btn--active" : ""}${colorClass}`}
                type="button"
                tabIndex={-1}
                data-testid={`breadcrumb-${index}`}
                onClick={() => {
                  const intent = crumbIntent(index);
                  if (intent) client.sendIntent(intent.name, intent.scope, intent.args);
                }}
                onContextMenu={(event) => {
                  event.preventDefault();
                  if (blocked) return;
                  const rect = event.currentTarget.getBoundingClientRect();
                  const navigate = isLast ? null : crumbIntent(index);
                  dispatch({ type: "OPEN_CHROME_MENU", menu: {
                    kind: "breadcrumb",
                    panelId,
                    copyPath: crumbCopyPath(index),
                    ...(navigate ? { navigate } : {}),
                    anchorLeft: rect.left,
                    anchorRight: rect.right,
                    anchorTop: rect.top,
                    anchorBottom: rect.bottom,
                  } });
                }}
                title={crumb.path}
              >
                {crumb.label}
              </button>
            </span>
          );
        })}
      </div>
    </div>
  );
}

function fallbackIcon(entry: VFSEntry): React.ReactNode {
  switch (entry.kind) {
    case "directory": return <IconFolder size={14} aria-hidden />;
    case "symlink":   return <IconArrowUpRight size={14} />;
    case "file":      return <IconFile size={14} aria-hidden />;
    default:          return <span>?</span>;
  }
}

function LinkTargetHint({ entry }: { entry: VFSEntry }) {
  const TargetIcon = entry.targetKind === "directory" ? IconFolder : entry.targetKind === "file" ? IconFile : null;
  return (
    <>
      <span aria-hidden="true">→</span>
      {TargetIcon ? <TargetIcon className="panel__link-target-icon" size={12} aria-hidden="true" /> : " "}
      {entry.pathHint}
    </>
  );
}

function EntryIcon({ entry }: { entry: VFSEntry }) {
  const [loadedUrl, setLoadedUrl] = useState<string>();
  const [failedUrl, setFailedUrl] = useState<string>();
  const { fileServerPort, settings } = useAppState();
  const iconUrl = entry.iconName && fileServerPort > 0
    ? `http://127.0.0.1:${fileServerPort}/__icon__/${entry.iconName}?v=${settings.general.iconCacheRevision}`
    : undefined;
  const loaded = iconUrl !== undefined && loadedUrl === iconUrl && failedUrl !== iconUrl;
  return (
    <span className="panel__col-icon">
      {!loaded && fallbackIcon(entry)}
      {iconUrl && failedUrl !== iconUrl && (
        <img
          key={iconUrl}
          src={iconUrl}
          alt=""
          draggable={false}
          style={{ display: loaded ? undefined : "none" }}
          onLoad={() => setLoadedUrl(iconUrl)}
          onError={() => setFailedUrl(iconUrl)}
        />
      )}
    </span>
  );
}

function formatBytes(s: number): string {
  if (s < 1024) return `${s}`;
  if (s < 1024 * 1024) return `${(s / 1024).toFixed(1)}K`;
  if (s < 1024 * 1024 * 1024) return `${(s / (1024 * 1024)).toFixed(1)}M`;
  return `${(s / (1024 * 1024 * 1024)).toFixed(1)}G`;
}

function formatSize(entry: VFSEntry, calcSet: ReadonlySet<string>, directorySizeAsCount = false): string {
  if (entry.kind === "directory" || (entry.kind === "symlink" && entry.targetKind === "directory")) {
    if (calcSet.has(entry.name)) return "⏳";
    if (directorySizeAsCount && entry.size !== undefined) {
      return `${entry.size} item${entry.size === 1 ? "" : "s"}`;
    }
    if (entry.size !== undefined) return formatBytes(entry.size);
    return "<DIR>";
  }
  if (entry.size === undefined) return "";
  return formatBytes(entry.size);
}

function formatMtime(mtime: string | undefined): string {
  if (!mtime) return "";
  const secs = parseInt(mtime, 10);
  if (isNaN(secs)) return "";
  const d = new Date(secs * 1000);
  const p = (n: number) => n.toString().padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function splitNameExt(entry: VFSEntry): { base: string; ext: string } {
  const n = entry.name;
  if (entry.kind === "directory" || n === ".." || n.startsWith(".")) {
    return { base: n, ext: "" };
  }
  const i = n.lastIndexOf(".");
  if (i <= 0 || i === n.length - 1) return { base: n, ext: "" };
  return { base: n.slice(0, i), ext: n.slice(i) };
}

function isRestricted(entry: VFSEntry): boolean {
  const p = entry.permissions;
  if (!p) return false;
  if (p.startsWith("?")) return true;
  const tail = p.length >= 9 ? p.slice(-9) : p;
  if (tail.length === 9 && tail[1] !== "w") return true;
  return false;
}

/** True when returning from another Tauri window should leave DOM focus alone. */
function shouldKeepWindowFocusTarget(active: Element | null): boolean {
  if (!(active instanceof HTMLElement)) return false;
  if (active.closest(".panel-terminal")) return true;
  if (active.closest(".panel-editor")) return true;
  if (active.closest(".embedded-viewer")) return true;
  if (active.closest(".dt-input")) return true;
  if (active.isContentEditable) return true;
  return active instanceof HTMLInputElement
    || active instanceof HTMLTextAreaElement
    || active instanceof HTMLSelectElement;
}

function isImagePreviewCandidate(entry: VFSEntry): boolean {
  if (entry.kind !== "file" && !(entry.kind === "symlink" && entry.targetKind === "file")) return false;
  const extension = entry.name.split(".").pop()?.toLowerCase();
  return !!extension && IMAGE_PREVIEW_EXTENSIONS.has(extension);
}

export function Panel({
  panelId,
  onPreviewVideoSpace,
  panel,
  isFocused,
  modalActive,
  client,
  sources,
  otherPanelId,
  onRowPointerDown,
  dragActive,
  dragSource,
  dragHovered,
  dragDropAllowed,
  dragHoverAbsIndex,
  externalDragHovered,
}: PanelProps) {
  const appState = useAppState();
  const dispatch = useAppDispatch();
  const [gitOpen, setGitOpen] = useState(false);
  const [gitActivity, setGitActivity] = useState<GitActivity | null>(null);
  const [gridMetrics, setGridMetrics] = useState<{ cols: number; cardWidth: number; cardHeight: number; pageRows: number }>({ cols: 1, cardWidth: GRID_CARD_MIN_WIDTH, cardHeight: 168, pageRows: 1 });
  const listRef = useRef<HTMLDivElement>(null);
  const focusDivRef = useRef<HTMLDivElement>(null);
  const previewTooltipRef = useRef<TooltipRefProps | null>(null);
  const previewContinuationRef = useRef<PreviewContinuation | null>(null);
  const [previewAnchor, setPreviewAnchor] = useState<number | null>(null);
  const [previewContinuationActive, setPreviewContinuationActive] = useState(false);
  const restoreInlineStageFocusRef = useRef(false);
  const bookmarkBtnRef = useRef<HTMLButtonElement>(null);
  const rightDrag = useRef({ active: false, everMoved: false, startRow: -1, mode: "select" as "select" | "deselect", preSelection: [] as number[] });
  const termFocusFnRef = useRef<(() => void) | null>(null);
  const prevTerminalSessionRef = useRef(panel.terminalSessionId);
  const contextMenuOpenRef = useRef(false);
  const contextMenuHoldStartRef = useRef(0);
  const contextMenuPendingRef = useRef<null | {
    entry: VFSEntry;
    absIndex: number;
    rect: DOMRect;
    targetScope: "entry" | "selection";
    targetCount: number;
  }>(null);
  const suppressNextContextMenuRef = useRef(false);
  const calcSet = new Set(panel.calculatingSize ?? []);
  const [tooltipCard, setTooltipCard] = useState<{
    absIndex: number;
    top: number;
    left: number;
    width: number;
  } | null>(null);
  const [tooltipNameClipped, setTooltipNameClipped] = useState(false);
  const tooltipNameRef = useRef<HTMLDivElement | null>(null);

  const previewAvailableAt = useCallback((absIndex: number) => {
    const entry = panel.entries[absIndex - (panel.windowStart ?? 0)];
    // An adjacent cursor target can briefly sit outside a large directory's
    // loaded window. Defer the decision until that window arrives instead of
    // treating the missing slice as a non-image boundary.
    if (!entry) return null;
    if (!isImagePreviewCandidate(entry) || appState.fileServerPort <= 0) return false;
    const target = resolveContextualTarget(panel, absIndex, entry);
    return !!target && contextualOperationAvailable("file.preview", appState, target);
  }, [appState, panel]);

  const cancelPreviewContinuation = useCallback((closeTooltip = true) => {
    previewContinuationRef.current = null;
    setPreviewAnchor(null);
    setPreviewContinuationActive(false);
    if (closeTooltip) previewTooltipRef.current?.close();
  }, []);

  const armPreviewContinuation = useCallback((direction: "up" | "down") => {
    let continuation = previewContinuationRef.current;
    if (!continuation) {
      const tooltip = previewTooltipRef.current;
      const anchor = tooltip?.activeAnchor;
      const anchorRow = anchor?.closest<HTMLElement>("[data-abs-index]");
      const anchorCursor = Number(anchorRow?.dataset.absIndex);
      if (!tooltip?.isOpen
        || !anchor?.getAttribute("data-preview-url")
        || anchorCursor !== panel.cursor
        || !previewAvailableAt(panel.cursor)) return;
      continuation = { acknowledgedCursor: panel.cursor, queuedTargets: [] };
      previewContinuationRef.current = continuation;
      setPreviewContinuationActive(true);
    }

    const predictedCursor = continuation.queuedTargets.at(-1) ?? continuation.acknowledgedCursor;
    const targetCursor = predictedCursor + (direction === "down" ? 1 : -1);
    if (previewAvailableAt(targetCursor) === false) {
      cancelPreviewContinuation();
      return;
    }
    continuation.queuedTargets.push(targetCursor);
  }, [cancelPreviewContinuation, panel.cursor, previewAvailableAt]);

  useEffect(() => {
    if (!previewContinuationActive) return;
    const closeOnPointerDeparture = (event: PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      const anchor = previewTooltipRef.current?.activeAnchor;
      const tooltip = document.getElementById(`file-inline-preview-${panelId}`);
      if (anchor?.contains(target) || tooltip?.contains(target)) return;
      cancelPreviewContinuation();
    };
    window.addEventListener("pointermove", closeOnPointerDeparture);
    window.addEventListener("pointerdown", closeOnPointerDeparture);
    return () => {
      window.removeEventListener("pointermove", closeOnPointerDeparture);
      window.removeEventListener("pointerdown", closeOnPointerDeparture);
    };
  }, [cancelPreviewContinuation, panelId, previewContinuationActive]);

  useEffect(() => {
    if (!isFocused || panel.viewMode !== "list") cancelPreviewContinuation();
  }, [cancelPreviewContinuation, isFocused, panel.viewMode]);

  useEffect(() => {
    cancelPreviewContinuation();
  }, [cancelPreviewContinuation, panel.path, panel.sourceId]);

  useEffect(() => {
    const continuation = previewContinuationRef.current;
    if (!continuation || panel.cursor === continuation.acknowledgedCursor) return;
    const targetIndex = continuation.queuedTargets.indexOf(panel.cursor);
    const targetAvailable = previewAvailableAt(panel.cursor);
    if (targetIndex < 0 || targetAvailable === false) {
      cancelPreviewContinuation();
      return;
    }
    if (targetAvailable === null) return;

    continuation.acknowledgedCursor = panel.cursor;
    continuation.queuedTargets.splice(0, targetIndex + 1);
    // Removing the old row makes react-tooltip close its active anchor.
    // Give each acknowledged target its own instance so that cleanup cannot
    // close the next preview. Its selector also follows virtual row mounts.
    setPreviewAnchor(panel.cursor);
  }, [cancelPreviewContinuation, panel.cursor, previewAvailableAt]);

  const closeGitModal = useCallback(() => {
    setGitOpen(false);
    setGitActivity(null);
  }, []);
  const beginGitActivity = useCallback((activity: GitActivity) => {
    setGitActivity(activity);
  }, []);
  const openGitRepository = useCallback(() => {
    setGitOpen(true);
  }, []);
  useEffect(() => {
    const result = appState.gitActionResult;
    if (!gitActivity || gitActivity.status !== "running" || !result || result.activityId !== gitActivity.id || result.panelId !== panelId || result.action !== gitActivity.action) return;
    setGitActivity({
      id: gitActivity.id,
      action: gitActivity.action,
      status: result.success ? "complete" : "failed",
      message: result.success ? `${gitActivity.message.replace(/…$/, "")} complete` : (result.message ?? "Git action failed"),
      suggestedUrl: result.success ? result.suggestedUrl : undefined,
      code: result.code,
      suggestedBranchName: result.suggestedBranchName,
    });
  }, [appState.gitActionResult, gitActivity, panelId]);

  const diskView = panel.viewMode === "disk" ? panel.diskView : undefined;
  const isWindowed = panel.totalCount !== undefined && panel.totalCount > panel.entries.length;
  const totalCount = panel.totalCount ?? panel.entries.length;
  const emptySource = sources[panel.sourceId];
  const isFolderListing = emptySource?.kind === "filesystem" || emptySource?.kind === "remote"
    || isArchiveSourceId(panel.sourceId) || !!panel.shadowSource;
  const showEmptyFolder = isFolderListing && !isGlobalSelectionSourceId(panel.sourceId)
    && !isSearchSourceId(panel.sourceId) && panel.tabKind === "listing"
    && panel.status === "ready" && totalCount === 0 && !diskView?.groups.length;
  const emptyActions = showEmptyFolder && !panel.filter && !panel.shadowSource ? [
    { id: "file.touch", label: "Create a new file", capability: "Touch", testId: "empty-folder-new-file" },
    { id: "file.mkdir", label: "Create a new folder", capability: "NewFolder", testId: "empty-folder-new-folder" },
  ].filter((action) => emptySource?.supports.includes(action.capability)) : [];
  const emptyActionId = emptyActions[0]?.id;
  const emptyActionOwnedFocusRef = useRef(false);
  const [emptyActionIndex, setEmptyActionIndex] = useState(0);
  const focusListing = useCallback(() => {
    const suggestion = listRef.current?.querySelector<HTMLButtonElement>(".panel__empty-actions button");
    (suggestion ?? focusDivRef.current)?.focus({ preventScroll: true });
  }, []);
  const windowStart = panel.windowStart ?? 0;
  const geo = panel.viewMode === "geo";
  // Two filename lines at 1.3em plus card padding and border. Keep the same
  // stride for expanded cards, scrolling, and keyboard page navigation.
  const geoCardHeight = geo ? Math.max(56, 2 * Math.ceil(appState.fontSize * 1.3) + 10) : undefined;
  const geoNavigation = useRef<GeoNavigation>(null);
  const isGrid = (panel.viewMode === "grid" || (geo && panel.geoLayout !== "list")) && panel.supportsThumbnails;
  const gitHeaderState = panel.git ? (panel.git.clean ? "ready" : "warning") : null;
  const selectionSet = useMemo(() => new Set(panel.selection), [panel.selection]);

  const [filterInput, setFilterInput] = useState(panel.filter?.value ?? "");
  const filterInputRef = useRef<HTMLInputElement>(null);
  const filterDebounceRef = useRef<number>(0);
  const shouldFocusFilterRef = useRef(false);
  const sortSelectorOpen = appState.activeSortSelectorPanelId === panelId;
  const tabListOpen = appState.activeTabListPanelId === panelId;
  const sortSelectorOpenRef = useRef(sortSelectorOpen);
  const [sortDraft, setSortDraft] = useState<PanelState["sort"]>(panel.sort);

  const sendFilterValue = useCallback((value: string) => {
    client.sendIntent("SetFilter", panelId, { value });
  }, [client, panelId]);

  const flushFilterValue = useCallback((value: string) => {
    clearTimeout(filterDebounceRef.current);
    if (value.trim() === (panel.filter?.value ?? "")) return;
    sendFilterValue(value);
  }, [panel.filter?.value, sendFilterValue]);

  const focusPanel = useCallback(() => {
    shouldFocusFilterRef.current = false;
    focusDivRef.current?.focus();
  }, []);

  const restoreFilterFocus = useCallback(() => {
    if (!panel.filterModeActive) return;
    shouldFocusFilterRef.current = true;
    window.setTimeout(() => filterInputRef.current?.focus(), 0);
  }, [panel.filterModeActive]);

  const requestInlineStageFocusRestore = useCallback(() => {
    restoreInlineStageFocusRef.current = true;
  }, []);

  useEffect(() => {
    if (!restoreInlineStageFocusRef.current) return;
    const frame = requestAnimationFrame(() => {
      const cursorRow = listRef.current?.querySelector<HTMLElement>(`[data-abs-index="${panel.cursor}"]`);
      const stageButton = cursorRow?.querySelector<HTMLButtonElement>('[data-testid="git-inline-stage"], [data-testid="git-inline-unstage"]');
      if (stageButton) {
        stageButton.focus();
        restoreInlineStageFocusRef.current = false;
      }
    });
    return () => cancelAnimationFrame(frame);
  }, [panel.cursor, panel.entries, panel.status]);

  const closeSortSelector = useCallback(() => {
    if (appState.activeSortSelectorPanelId === panelId) {
      dispatch({ type: "CLOSE_SORT_SELECTOR" });
      restoreFilterFocus();
    }
  }, [appState.activeSortSelectorPanelId, dispatch, panelId, restoreFilterFocus]);

  const applySortSelector = useCallback(() => {
    client.sendIntent("SetSort", panelId, sortDraft);
    dispatch({ type: "CLOSE_SORT_SELECTOR" });
    restoreFilterFocus();
  }, [client, dispatch, panelId, restoreFilterFocus, sortDraft]);

  const handleSortSelectorKeyDown = useCallback((e: React.KeyboardEvent) => {
    e.preventDefault();
    e.stopPropagation();

    if (e.key === "Escape") {
      closeSortSelector();
      return;
    }
    if (e.key === "Enter") {
      applySortSelector();
      return;
    }
    if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      setSortDraft((current) => ({ ...current, order: current.order === "asc" ? "desc" : "asc" }));
      return;
    }
    if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
      setSortDraft((current) => {
        const idx = SORT_COLUMNS.findIndex((column) => column.id === current.by);
        const direction = e.key === "ArrowRight" ? 1 : -1;
        const nextIdx = (Math.max(0, idx) + direction + SORT_COLUMNS.length) % SORT_COLUMNS.length;
        return { ...current, by: SORT_COLUMNS[nextIdx].id };
      });
    }
  }, [applySortSelector, closeSortSelector]);

  const closeFilterMode = useCallback((options?: { clear?: boolean }) => {
    const clear = options?.clear ?? false;
    clearTimeout(filterDebounceRef.current);
    if (clear) {
      setFilterInput("");
      if ((panel.filter?.value ?? "") !== "" || filterInput.trim() !== "") {
        sendFilterValue("");
      }
    } else {
      flushFilterValue(filterInput);
    }
    shouldFocusFilterRef.current = false;
    client.sendIntent("SetFilterMode", panelId, { active: false });
    focusDivRef.current?.focus();
  }, [client, filterInput, flushFilterValue, panel.filter?.value, panelId, sendFilterValue]);

  const openFilterMode = useCallback((initialValue: string) => {
    clearTimeout(filterDebounceRef.current);
    shouldFocusFilterRef.current = true;
    setFilterInput(initialValue);
    client.sendIntent("SetFilterMode", panelId, { active: true });
    window.setTimeout(() => filterInputRef.current?.focus(), 0);
  }, [client, panelId]);

  // Track grid metrics (cols/cardWidth/cardHeight) as the panel resizes so
  // absolute card positions, the virtual sizer, and RequestWindow math all
  // agree on geometry.
  useEffect(() => {
    const list = listRef.current;
    if (!list) return;
    const update = () => {
      const m = computeGridMetrics(list, geoCardHeight);
      setGridMetrics((prev) =>
        prev.cols === m.cols && prev.cardWidth === m.cardWidth && prev.cardHeight === m.cardHeight && prev.pageRows === m.pageRows
          ? prev
          : m,
      );
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(list);
    return () => ro.disconnect();
  }, [geoCardHeight]);

  // `g` changes the rendering mode without necessarily resizing this element,
  // so ResizeObserver alone can leave a stale column count in place. Refresh
  // before the first grid paint to keep the row/column coordinates coherent.
  useLayoutEffect(() => {
    if (!isGrid) return;
    const list = listRef.current;
    if (!list) return;
    const metrics = computeGridMetrics(list, geoCardHeight);
    setGridMetrics((previous) =>
      previous.cols === metrics.cols
        && previous.cardWidth === metrics.cardWidth
        && previous.cardHeight === metrics.cardHeight
        && previous.pageRows === metrics.pageRows
        ? previous
        : metrics,
    );
  }, [isGrid, panelId, geoCardHeight]);

  // Cursor-dwell tooltip: in grid mode, after the listing cursor stays on a
  // card for 2 s and that card has any ellipsed text, render an expanded
  // clone of the card showing the full content. Hidden the moment the
  // cursor moves, the panel loses focus, or the panel leaves grid mode.
  // Expanded grid card: clicking a clipped card renders a wider clone with
  // full metadata. Cursor movement, focus loss, and leaving grid mode hide it.
  const isGridView = isGrid;
  useEffect(() => {
    if (!isGridView || !isFocused) {
      setTooltipCard(null);
    }
  }, [isGridView, isFocused]);

  useEffect(() => {
    setTooltipCard((current) => current && current.absIndex !== panel.cursor ? null : current);
  }, [panel.cursor]);

  useEffect(() => {
    setTooltipCard(null);
  }, [panel.path, panel.sourceId, geoCardHeight]);

  // After the tooltip mounts/updates, check whether the name is *still*
  // clipped (its 2-line clamp is overflowing). If so, expose an [i] button
  // that opens the file-info modal — same behaviour as pressing `i`.
  useLayoutEffect(() => {
    if (!tooltipCard) {
      if (tooltipNameClipped) setTooltipNameClipped(false);
      return;
    }
    const el = tooltipNameRef.current;
    if (!el) return;
    const clipped = el.scrollHeight > el.clientHeight + 1 || el.scrollWidth > el.clientWidth + 1;
    if (clipped !== tooltipNameClipped) setTooltipNameClipped(clipped);
  }, [tooltipCard, tooltipNameClipped]);

  // Backend panel activation owns initial focus. Temporary surfaces hand it
  // back themselves; clearing their guard must not overwrite an exact opener.
  const activationFocusPendingRef = useRef(true);
  useEffect(() => {
    if (!isFocused) {
      activationFocusPendingRef.current = true;
      return;
    }
    if (modalActive || !activationFocusPendingRef.current) return;
    activationFocusPendingRef.current = false;
    if (panel.tabKind === "editor") return; // PanelEditor focuses CodeMirror itself
    if (focusDivRef.current?.contains(document.activeElement)) return;
    if (panel.filterModeActive && shouldFocusFilterRef.current) {
      window.setTimeout(() => filterInputRef.current?.focus(), 0);
    } else {
      focusListing();
    }
  }, [isFocused, modalActive, panel.filterModeActive, panel.tabKind, focusListing]);

  // The filter input may mount only after the backend accepts SetFilterMode.
  useEffect(() => {
    if (isFocused && !modalActive && panel.filterModeActive) {
      // The palette and shared toolbar can also request filter mode.
      shouldFocusFilterRef.current = true;
      filterInputRef.current?.focus({ preventScroll: true });
    }
  }, [panel.filterModeActive]);

  const emptyListingFocusPendingRef = useRef(false);
  useEffect(() => {
    setEmptyActionIndex(0);
    emptyListingFocusPendingRef.current = true;
  }, [emptyActionId, panel.path, panel.sourceId, isFocused, panel.filterModeActive, sortSelectorOpen]);

  useEffect(() => {
    // Navigation may finish while a modal closes. Complete that transition
    // once it is uncovered; ordinary modal closes preserve their exact opener.
    if (!emptyListingFocusPendingRef.current || !isFocused || modalActive || panel.filterModeActive || sortSelectorOpen) return;
    emptyListingFocusPendingRef.current = false;
    const active = document.activeElement;
    if (active instanceof Element && active.closest(".panel-terminal")) return;
    if (emptyActionId) focusListing();
    else if (emptyActionOwnedFocusRef.current) {
      emptyActionOwnedFocusRef.current = false;
      focusDivRef.current?.focus({ preventScroll: true });
    }
  }, [emptyActionId, panel.path, panel.sourceId, isFocused, modalActive, panel.filterModeActive, sortSelectorOpen, focusListing]);

  // A separate viewer/compare window takes OS focus. On return, WebKitGTK
  // often leaves document.activeElement on the panel (or a toolbar button)
  // while no longer delivering keys. Re-assert listing focus so panel
  // shortcuts such as `g` work on the first keypress.
  useEffect(() => {
    if (!isFocused) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    const restoreFocus = () => {
      if (modalActive) return;
      const active = document.activeElement;
      if (shouldKeepWindowFocusTarget(active)) return;
      if (panel.tabKind === "editor") {
        focusDivRef.current?.querySelector<HTMLElement>(".cm-content")?.focus({ preventScroll: true });
        return;
      }
      if (panel.filterModeActive) {
        filterInputRef.current?.focus({ preventScroll: true });
        return;
      }
      const el = focusDivRef.current;
      if (!el) return;
      // Same-node focus() is a no-op on WebKit; blur first so key routing resumes.
      if (active === el) el.blur();
      el.focus({ preventScroll: true });
      focusListing();
    };
    window.addEventListener("focus", restoreFocus);
    void getCurrentWindow()
      .onFocusChanged(({ payload: focused }) => {
        if (focused) restoreFocus();
      })
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {
        // DOM window focus remains the fallback (synthetic e2e events, non-Tauri).
      });
    return () => {
      cancelled = true;
      window.removeEventListener("focus", restoreFocus);
      unlisten?.();
    };
  }, [isFocused, modalActive, panel.filterModeActive, panel.tabKind, focusListing]);

  useEffect(() => {
    if (sortSelectorOpen) {
      setSortDraft(panel.sort);
    }
  }, [sortSelectorOpen, panel.sort]);

  useEffect(() => {
    if (sortSelectorOpen && (!isFocused || modalActive)) {
      dispatch({ type: "CLOSE_SORT_SELECTOR" });
    }
  }, [dispatch, isFocused, modalActive, sortSelectorOpen]);

  useEffect(() => {
    sortSelectorOpenRef.current = sortSelectorOpen;
  }, [sortSelectorOpen]);

  useEffect(() => {
    return () => {
      if (sortSelectorOpenRef.current) {
        dispatch({ type: "CLOSE_SORT_SELECTOR" });
      }
    };
  }, [dispatch]);

  // The tab list mirrors the sort selector's auto-close rules: it never
  // outlives the panel focus, a modal, the multi-tab condition, or the panel.
  // A panel that does not have backend focus yet but already holds DOM focus —
  // opened from the count button of an unfocused panel, whose listing then
  // sends SwitchFocus — keeps its list.
  useEffect(() => {
    if (!tabListOpen) return;
    // `modalActive` is what this render saw. Opening the list from the command
    // palette closes the palette in the very same commit, so that prop is still
    // true here and would dismiss the list the instant it appeared. Ask the live
    // layer stack instead, the way `focusReturn.ts` does; a modal or context
    // menu opened later changes `modalActive` and re-runs this guard.
    const layerAbovePanel = !!document.querySelector("[data-modal-id], .context-menu");
    const panelHoldsFocus = focusDivRef.current?.contains(document.activeElement) ?? false;
    if (layerAbovePanel || (!isFocused && !panelHoldsFocus)) {
      dispatch({ type: "CLOSE_TAB_LIST" });
    }
  }, [dispatch, isFocused, modalActive, tabListOpen]);

  useEffect(() => {
    if (!tabListOpen) return;
    const slot = appState.slots[panel.slotId];
    if (!slot || slot.tabPanelIds.length <= 1) dispatch({ type: "CLOSE_TAB_LIST" });
  }, [appState.slots, dispatch, panel.slotId, tabListOpen]);

  const tabListOpenRef = useRef(tabListOpen);
  useEffect(() => {
    tabListOpenRef.current = tabListOpen;
  }, [tabListOpen]);

  useEffect(() => {
    return () => {
      if (tabListOpenRef.current) {
        dispatch({ type: "CLOSE_TAB_LIST" });
      }
    };
  }, [dispatch]);

  // Restore focus to the listing when the embedded terminal closes.
  useEffect(() => {
    const prev = prevTerminalSessionRef.current;
    prevTerminalSessionRef.current = panel.terminalSessionId;
    if (prev !== undefined && panel.terminalSessionId === undefined) {
      if (isFocused) scheduleFocusReturn({ element: null, panelId });
      if (appState.maximizedTerminalPanelId === panelId) {
        dispatch({ type: "SET_MAXIMIZED_TERMINAL", panelId: null });
      }
    }
  }, [panel.terminalSessionId, isFocused, appState.maximizedTerminalPanelId, panelId, dispatch]);

  useEffect(() => {
    if (!panel.filterModeActive) {
      shouldFocusFilterRef.current = false;
      setFilterInput(panel.filter?.value ?? "");
      return;
    }
    if (document.activeElement !== filterInputRef.current) {
      setFilterInput(panel.filter?.value ?? "");
    }
  }, [panel.filter?.value, panel.filterModeActive]);

  useEffect(() => {
    if (!panel.filterModeActive) {
      clearTimeout(filterDebounceRef.current);
      return;
    }
    if (filterInput.trim() === (panel.filter?.value ?? "")) {
      clearTimeout(filterDebounceRef.current);
      return;
    }
    clearTimeout(filterDebounceRef.current);
    filterDebounceRef.current = window.setTimeout(() => {
      sendFilterValue(filterInput);
    }, FILTER_DEBOUNCE_MS);
    return () => clearTimeout(filterDebounceRef.current);
  }, [filterInput, panel.filter?.value, panel.filterModeActive, sendFilterValue]);

  // Window request on scroll — coalesced to one per animation frame so a fast
  // scrollbar drag doesn't saturate the WS channel with hundreds of intents.
  // The window-slice patches now ride on their own monotonic windowVersion
  // (decoupled from the structural version guard), so missing one mid-drag
  // is harmless — the next frame resends with the latest scrollTop.
  const windowRafRef = useRef(0);
  const windowEpochRef = useRef(panel.panelEpoch);
  windowEpochRef.current = panel.panelEpoch;
  // Seed from existing state so remounting a tab does not replay an old,
  // already-consumed anchor adjustment.
  const appliedViewportAnchorRef = useRef(panel.viewportAnchor?.version ?? 0);
  const cursorViewportOffsetRef = useRef<number | null>(null);
  const viewportAnchorReserveRef = useRef(0);
  const isGridMode = isGrid;
  const captureCursorViewportOffset = useCallback(() => {
    const list = listRef.current;
    const row = list?.querySelector<HTMLElement>(`[data-abs-index="${panel.cursor}"]`);
    if (!list || !row) {
      cursorViewportOffsetRef.current = null;
      return;
    }
    const listRect = list.getBoundingClientRect();
    const rowRect = row.getBoundingClientRect();
    const visible = rowRect.bottom > listRect.top && rowRect.top < listRect.bottom;
    cursorViewportOffsetRef.current = visible ? rowRect.top - listRect.top : null;
  }, [panel.cursor]);
  const handleScroll = useCallback(() => {
    if (!isWindowed && !isGridMode) return;
    if (windowRafRef.current) return;
    windowRafRef.current = requestAnimationFrame(() => {
      windowRafRef.current = 0;
      const list = listRef.current;
      if (!list) return;
      const scrollTop = list.scrollTop;
      const viewportHeight = list.clientHeight;
      if (isGridMode) {
        const { cols, cardHeight } = computeGridMetrics(list, geoCardHeight);
        const rowStride = cardHeight + GRID_GAP;
        const firstVisibleRow = Math.floor(scrollTop / rowStride);
        const visibleRows = Math.ceil((scrollTop + viewportHeight) / rowStride) - firstVisibleRow;
        const bufferRows = visibleRows; // 1 screen on each side
        const startRow = Math.max(0, firstVisibleRow - bufferRows);
        const start = startRow * cols;
        const count = (visibleRows + 2 * bufferRows) * cols;
        client.sendIntent("RequestWindow", panelId, {
          start, count, panelEpoch: windowEpochRef.current,
          visibleStart: firstVisibleRow * cols, visibleCount: visibleRows * cols,
        });
        return;
      }
      const firstVisible = Math.floor(scrollTop / ROW_HEIGHT);
      const visibleCount = Math.ceil(viewportHeight / ROW_HEIGHT);
      const buffer = visibleCount; // 1 screen buffer on each side
      const start = Math.max(0, firstVisible - buffer);
      const count = visibleCount + 2 * buffer;
      client.sendIntent("RequestWindow", panelId, { start, count });
    });
  }, [isWindowed, isGridMode, panelId, client, geoCardHeight]);
  useEffect(() => {
    // New listing data needs a geometry report without scrolling back to the
    // cursor when only the buffered render slice changes length.
    if (isGridMode) handleScroll();
  }, [panel.panelEpoch, panel.entries.length, panel.geoGroups, isGridMode, handleScroll]);
  const handleListScroll = useCallback(() => {
    captureCursorViewportOffset();
    handleScroll();
  }, [captureCursorViewportOffset, handleScroll]);

  // A quiet rescan keeps the cursor on the same entry, but sorted insertions
  // can move that entry to a different absolute index. Measure the actual DOM
  // displacement so zoomed rows and grid geometry stay pixel-stable.
  useLayoutEffect(() => {
    const anchor = panel.viewportAnchor;
    const list = listRef.current;
    if (list && panel.selection.length === 0 && viewportAnchorReserveRef.current > 0) {
      viewportAnchorReserveRef.current = 0;
      list.style.removeProperty("--viewport-anchor-reserve");
    }
    const previousOffset = cursorViewportOffsetRef.current;
    const row = list?.querySelector<HTMLElement>(`[data-abs-index="${panel.cursor}"]`);
    if (anchor && anchor.version > appliedViewportAnchorRef.current) {
      appliedViewportAnchorRef.current = anchor.version;
      if (list && row && previousOffset !== null) {
        const currentOffset = row.getBoundingClientRect().top - list.getBoundingClientRect().top;
        const targetScrollTop = list.scrollTop + currentOffset - previousOffset;
        if (panel.selection.length > 0) {
          const contentTail = list.lastElementChild as HTMLElement | null;
          const listRect = list.getBoundingClientRect();
          const contentHeight = contentTail
            ? contentTail.getBoundingClientRect().bottom - listRect.top + list.scrollTop
            : 0;
          const requiredReserve = Math.max(
            0,
            Math.ceil(targetScrollTop + list.clientHeight - contentHeight),
          );
          if (requiredReserve !== viewportAnchorReserveRef.current) {
            viewportAnchorReserveRef.current = requiredReserve;
            list.style.setProperty("--viewport-anchor-reserve", `${requiredReserve}px`);
          }
        }
        list.scrollTop = targetScrollTop;
        handleScroll();
      }
    }
    captureCursorViewportOffset();
    // Zoom CSS is already applied. Refresh once more for surrounding flex
    // layout changes that settle after this measurement.
    const settledCaptureFrame = requestAnimationFrame(captureCursorViewportOffset);
    return () => cancelAnimationFrame(settledCaptureFrame);
  }, [appState.fontSize, captureCursorViewportOffset, handleScroll, panel.cursor, panel.selection.length, panel.viewportAnchor]);

  useEffect(() => () => {
    if (windowRafRef.current) {
      cancelAnimationFrame(windowRafRef.current);
      // Reset the ref too — otherwise (notably under React StrictMode in dev,
      // which runs every effect mount/cleanup/mount) the cancelled rAF leaves
      // the ref holding a phantom non-zero handle. The next mount's
      // handleScroll then sees a "pending" rAF that will never fire and
      // silently coalesces every scroll forever.
      windowRafRef.current = 0;
    }
  }, []);

  // Scroll cursor into view and ensure the window covers the scroll position.
  // Also fires when isWindowed transitions (e.g. sort/filter completes) so the
  // correct window is always loaded for whatever scrollTop the list has.
  useEffect(() => {
    const list = listRef.current;
    if (!list) return;

    if (diskView?.order.length) {
      list.querySelector<HTMLElement>(".panel__row--cursor")?.scrollIntoView({ block: "nearest" });
      return;
    }
    const isGridView = isGrid;

    if (isGridView) {
      // Cards are absolute-positioned at row*(cardH+gap), so we can scroll
      // to any cursor — even one that hasn't been delivered yet — and let
      // handleScroll() request the window for the new position.
      const { cols, cardHeight } = gridMetrics;
      const cardRow = Math.floor(panel.cursor / Math.max(1, cols));
      const cardTop = cardRow * (cardHeight + GRID_GAP);
      const cardBottom = cardTop + cardHeight;
      if (cardTop < list.scrollTop) {
        list.scrollTop = cardTop;
      } else if (cardBottom > list.scrollTop + list.clientHeight) {
        list.scrollTop = cardBottom - list.clientHeight;
      }
      handleScroll();
      return;
    }

    if (isWindowed) {
      // In windowed mode, use absolute cursor position to scroll
      const cursorTop = panel.cursor * ROW_HEIGHT;
      const cursorBottom = cursorTop + ROW_HEIGHT;
      if (cursorTop < list.scrollTop) {
        list.scrollTop = cursorTop;
      } else if (cursorBottom > list.scrollTop + list.clientHeight) {
        list.scrollTop = cursorBottom - list.clientHeight;
      }
      // After any cursor/isWindowed change, reload the window for the
      // (possibly just-scrolled-to) position.
      handleScroll();
    } else {
      const row = list.children[panel.cursor] as HTMLElement | undefined;
      if (!row) return;
      const listRect = list.getBoundingClientRect();
      const rowRect = row.getBoundingClientRect();
      const rowTop = rowRect.top - listRect.top + list.scrollTop;
      const rowBottom = rowTop + row.offsetHeight;
      if (rowTop < list.scrollTop) {
        list.scrollTop = rowTop;
      } else if (rowBottom > list.scrollTop + list.clientHeight) {
        list.scrollTop = rowBottom - list.clientHeight;
      }
    }
  }, [panel.cursor, diskView, panel.viewMode, panel.geoLayout, panel.supportsThumbnails, gridMetrics, isWindowed, handleScroll]);


  const openContextMenuForEntry = useCallback((
    entry: VFSEntry,
    absIndex: number,
    rect: DOMRect,
    explicitTarget?: { targetScope: "entry" | "selection"; targetCount: number },
  ) => {
    const dirPath = panel.path.replace(/[/\\]+$/, "");
    const fullPath = entry.sourcePath ?? (entry.name === ".." ? dirPath : `${dirPath}/${entry.name}`);
    if (entry.name === "..") return;
    const targetsSelection = explicitTarget
      ? explicitTarget.targetScope === "selection"
      : contextualEntryIsSelected(panel, absIndex, entry);
    const targetCount = explicitTarget?.targetCount ?? (targetsSelection ? panel.selection.length : 1);

    if (!isFocused) {
      client.sendIntent("SwitchFocus", undefined, { to: panelId });
    }
    client.sendIntent("SetCursor", panelId, { index: absIndex });
    rightDrag.current.active = false;
    contextMenuOpenRef.current = true;
    dispatch({
      type: "OPEN_CONTEXT_MENU",
      menu: {
        panelId,
        absIndex,
        name: entry.name,
        kind: entry.kind,
        size: entry.size,
        dirPath,
        fullPath,
        anchorLeft: rect.left,
        anchorRight: rect.right,
        anchorTop: rect.top,
        anchorBottom: rect.bottom,
        isShadow: !!panel.shadowSource,
        targetScope: targetsSelection ? "selection" : "entry",
        targetCount,
      },
    });
  }, [client, dispatch, isFocused, panel.path, panel.selection, panel.shadowSource, panelId]);

  const openContextMenuAtCursor = useCallback(() => {
    const entry = panel.entries[panel.cursor - (panel.windowStart ?? 0)];
    if (!entry || entry.name === "..") return;

    const row = listRef.current?.querySelector<HTMLElement>(`[data-abs-index="${panel.cursor}"]`);
    const rect = row?.getBoundingClientRect() ?? focusDivRef.current?.getBoundingClientRect();
    if (!rect) return;
    const dirPath = panel.path.replace(/[/\\]+$/, "");
    const fullPath = entry.sourcePath ?? `${dirPath}/${entry.name}`;
    const targetsSelection = contextualEntryIsSelected(panel, panel.cursor, entry);
    dispatch({
      type: "OPEN_CONTEXT_MENU",
      menu: {
        panelId,
        absIndex: panel.cursor,
        name: entry.name,
        kind: entry.kind,
        size: entry.size,
        dirPath,
        fullPath,
        anchorLeft: rect.left,
        anchorRight: rect.right,
        anchorTop: rect.top,
        anchorBottom: rect.bottom,
        isShadow: !!panel.shadowSource,
        targetScope: targetsSelection ? "selection" : "entry",
        targetCount: targetsSelection ? panel.selectedEntries.length : 1,
      },
    });
  }, [dispatch, panel, panelId]);

  // End right-drag on mouse up anywhere; if the right button was held long
  // enough without becoming a drag, open the contextual menu on release.
  useEffect(() => {
    const onMouseUp = (e: MouseEvent) => {
      if (e.button === 2) {
        const heldLongEnough = contextMenuHoldStartRef.current > 0 && Date.now() - contextMenuHoldStartRef.current >= 400;
        const pending = contextMenuPendingRef.current;
        if (pending && heldLongEnough && !rightDrag.current.everMoved) {
          suppressNextContextMenuRef.current = true;
          openContextMenuForEntry(pending.entry, pending.absIndex, pending.rect, {
            targetScope: pending.targetScope,
            targetCount: pending.targetCount,
          });
        }
        rightDrag.current.active = false;
        contextMenuHoldStartRef.current = 0;
        contextMenuPendingRef.current = null;
      }
    };
    window.addEventListener("mouseup", onMouseUp);
    return () => window.removeEventListener("mouseup", onMouseUp);
  }, [openContextMenuForEntry]);

  const disk = panel.viewMode === "disk";
  const mapNavigation = useRef<MapNavigation>(null);
  const diskPage = diskView?.mode === "flat" ? panel.diskPage : undefined;
  const pageStart = diskPage ? diskPage.index * diskPage.size : 0;
  function jumpDiskPage(index: number) {
    if (!diskPage || index < 0 || index * diskPage.size >= totalCount) return;
    focusDivRef.current?.focus();
    client.sendIntent("SetCursor", panelId, { index: index * diskPage.size });
  }
  const goToKey = isMac ? "⌘↓" : "Ctrl+↓";
  function changeDiskView(args: {mode?: string; group?: string; up?: boolean}) {
    client.sendIntent("SetDiskView", panelId, { ...args, panelEpoch: panel.panelEpoch, revision: diskView?.revision });
  }
  function deleteUsage(entry: VFSEntry) {
    if (entry.name === "..") return;
    const dirPath = panel.path.replace(/[/\\]+$/, "");
    executeTargetedCommand("file.delete", { state: appState, dispatch, client }, {
      panelId, dirPath, name: entry.name, kind: entry.kind, size: entry.size,
      fullPath: entry.sourcePath ?? dirPath + "/" + entry.name, scope: "entry",
    });
  }

  function revealUsage(entry: VFSEntry) {
    if (appState.panels[otherPanelId]?.tabKind !== "listing") {
      publishNotification(dispatch, { message: "Open a listing in the other panel first.", level: "warning" });
      return;
    }
    if (entry.name.startsWith(".") && !appState.panels[otherPanelId].showHidden) {
      client.sendIntent("ToggleHidden", otherPanelId, {});
    }
    client.sendIntent("NavigateToHistoryEntry", undefined, {
      panelId: otherPanelId, sourceId: panel.sourceId, path: panel.path, cursorHint: entry.name,
    });
  }

  function handleKeyDown(e: React.KeyboardEvent) {
    if (e.defaultPrevented) return;
    if (modalActive) {
      e.preventDefault();
      return;
    }
    // Keys typed inside the embedded terminal must not trigger panel shortcuts —
    // otherwise typing a literal `t` into the shell would close the terminal.
    if (e.target instanceof Element && e.target.closest(".panel-terminal, .panel-editor")) {
      return;
    }
    if (sortSelectorOpen) {
      handleSortSelectorKeyDown(e);
      return;
    }
    if (tabListOpen) {
      // The tab list owns the keyboard. Its own handler stops propagation, so
      // a key reaching here came from outside it: swallow it rather than run
      // a panel shortcut over the open list.
      e.preventDefault();
      return;
    }
    const unmodified = !e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey;
    const panMap = e.altKey && e.shiftKey && e.key.startsWith("Arrow");
    if (geo && e.target === focusDivRef.current && !e.ctrlKey && !e.metaKey && (!e.altKey || panMap)) {
      if (e.key === "Escape" && panel.filter) {
        closeFilterMode({ clear: true });
        e.preventDefault();
        e.stopPropagation();
        return;
      }
      if (geoNavigation.current?.key(e.key, e.shiftKey, panMap)) {
        e.preventDefault();
        e.stopPropagation();
        return;
      }
    }
    if (disk && e.target === focusDivRef.current) {
      // Disk inherits list bindings (including Left for Go Up). The map
      // owns every plain arrow, even at the edge of a nested group.
      if (unmodified && e.key.startsWith("Arrow")) {
        e.preventDefault();
        e.stopPropagation();
        mapNavigation.current?.move(e.key);
        return;
      }
      if (diskPage && e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && (e.key === "PageUp" || e.key === "PageDown")) {
        e.preventDefault(); e.stopPropagation();
        jumpDiskPage(diskPage.index + (e.key === "PageUp" ? -1 : 1));
        return;
      }
      if (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && isLetterKey(e, "g")) {
        e.preventDefault(); e.stopPropagation();
        mapNavigation.current?.controls();
        return;
      }
      if (diskView?.order.length && unmodified) {
        const command = findMatchingCommand(appState.commands, [
          "panel.cursor.first", "panel.cursor.last", "panel.cursor.page_up", "panel.cursor.page_down",
        ], e.nativeEvent, panel.viewMode);
        if (command) {
          e.preventDefault(); e.stopPropagation();
          const order = diskView.order;
          const page = Math.max(1, Math.floor((listRef.current?.clientHeight ?? 0) / ROW_HEIGHT));
          const pos = order.indexOf(panel.cursor);
          const next = command.id === "panel.cursor.first" ? 0
            : command.id === "panel.cursor.last" ? order.length - 1
            : pos + (command.id === "panel.cursor.page_down" ? page : -page);
          client.sendIntent("SetCursor", panelId, { index: order[Math.max(0, Math.min(order.length - 1, next))] });
          return;
        }
      }
      if (diskView?.trail.length && findMatchingCommand(appState.commands, ["panel.navigate_up"], e.nativeEvent, panel.viewMode)) {
        e.preventDefault(); e.stopPropagation();
        if (!e.repeat) changeDiskView({ up: true });
        return;
      }
      const goTo = modKey(e) && !e.shiftKey && !e.altKey && e.key === "ArrowDown";
      const remove = unmodified && e.key === "Delete";
      const open = findMatchingCommand(appState.commands, ["panel.open", "panel.open_entry"], e.nativeEvent, panel.viewMode);
      if (goTo || remove || open) {
        e.preventDefault();
        e.stopPropagation();
        const entry = diskPage ? diskPage.entries[panel.cursor - pageStart] : panel.entries[panel.cursor - (panel.windowStart ?? 0)];
        const group = diskView?.groups[panel.cursor - panel.entries.length];
        if (group && open && !e.repeat) changeDiskView({ group: group.name });
        if (!entry || e.repeat) return;
        if (remove) deleteUsage(entry);
        else if (goTo || entry.kind !== "directory") revealUsage(entry);
        else client.sendIntent("OpenEntry", panelId);
        return;
      }
    }
    // Space can operate the displayed video without moving listing focus.
    // Inputs and inline/native controls retain their own Space behavior.
    if (e.target === focusDivRef.current && unmodified && e.key === " "
      && onPreviewVideoSpace?.(e.repeat)) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    if (panel.viewMode === "list" && findMatchingCommand(appState.commands, ["panel.open_entry"], e.nativeEvent, panel.viewMode)) {
      const cursorRow = listRef.current?.querySelector<HTMLElement>(`[data-abs-index="${panel.cursor}"]`);
      // Singleton directories have no toolbar, so Right drills down. A
      // directory anchoring a multi-selection does have bulk actions and Right
      // enters that toolbar; Enter remains the way to open the directory.
      const firstAction = cursorRow?.querySelector<HTMLButtonElement>(".panel__inline-toolbar button");
      if (firstAction) {
        e.preventDefault();
        e.stopPropagation();
        firstAction.focus();
        return;
      }
    }
    const gitActionsCommand = findMatchingCommand(appState.commands, ["panel.git.actions"], e.nativeEvent, panel.viewMode);
    if (gitActionsCommand) {
      e.preventDefault();
      e.stopPropagation();
      if (panel.git) openGitRepository();
      else publishNotification(dispatch, { message: "Git repository actions are available inside a local Git repository", level: "warning" });
      return;
    }
    if (panel.filterModeActive && e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeFilterMode({ clear: true });
      return;
    }
    if (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10")) {
      e.preventDefault();
      e.stopPropagation();
      openContextMenuAtCursor();
      return;
    }
    // When the terminal is open and the listing has focus (after Esc), pressing t
    // should re-focus the terminal rather than closing it.
    if (panel.terminalSessionId !== undefined && termFocusFnRef.current) {
      const toggleCmd = findMatchingCommand(appState.commands, ["panel.toggle_embedded_terminal"], e.nativeEvent, panel.viewMode);
      if (toggleCmd) {
        e.preventDefault();
        e.stopPropagation();
        termFocusFnRef.current();
        return;
      }
    }
    const command = findMatchingCommand(appState.commands, PANEL_SHORTCUT_COMMAND_IDS, e.nativeEvent, isGrid ? "grid" : panel.viewMode);
    if (command) {
      e.preventDefault();
      e.stopPropagation();
      if (e.repeat && (command.id === "panel.selection.toggle_or_size"
        || command.id === "panel.selection.calculate_sizes"
        || command.id === "panel.selection.select_by_mask"
        || command.id === "panel.selection.deselect_by_mask")) return;
      if (command.id === "panel.cursor.up" || command.id === "panel.cursor.down") {
        armPreviewContinuation(command.id === "panel.cursor.up" ? "up" : "down");
      } else if (previewContinuationRef.current) {
        cancelPreviewContinuation();
      }
      executeCommand(command.id, {
        state: appState,
        dispatch,
        client,
        panelId,
        panel,
        sources,
        otherPanelId,
        onOpenFilter: (initialValue) => {
          openFilterMode(initialValue);
        },
        onOpenContextMenu: () => {
          openContextMenuAtCursor();
        },
        getPanelPageSize: () => {
          const list = listRef.current;
          return list ? Math.max(1, Math.floor(list.clientHeight / ROW_HEIGHT)) : 1;
        },
        getGridCols: () => computeGridMetrics(listRef.current, geoCardHeight).cols,
        getGridPageRows: () => computeGridMetrics(listRef.current, geoCardHeight).pageRows,
      });
      return;
    }
  }

  const handleFilterKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    // Printable selection-mask bindings belong to the text editor, including
    // Shift-produced +. Other shifted registry commands retain their behavior.
    const maskCommand = findMatchingCommand(appState.commands,
      ["panel.selection.select_by_mask", "panel.selection.deselect_by_mask"], e.nativeEvent, panel.viewMode);
    if (maskCommand) {
      e.stopPropagation();
      return;
    }
    // A printable cheat-sheet binding (default `?`, a glob character) is
    // typed into the filter; a Ctrl/Cmd binding still opens the sheet.
    if (e.key.length === 1 && !e.ctrlKey && !e.metaKey
      && findMatchingCommand(appState.commands, [CHEAT_SHEET_COMMAND_ID], e.nativeEvent, panel.viewMode)) {
      e.stopPropagation();
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      e.stopPropagation();
      closeFilterMode();
      return;
    }
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeFilterMode({ clear: true });
      return;
    }
    const hasEditModifier = e.ctrlKey || e.metaKey;
    // Shift-modified printable keys may be panel shortcuts (for example the
    // Shift+S sort selector), so let those reach the panel command handler.
    // Unmatched shifted keys are still stopped below and keep their normal
    // text-input behaviour.
    const isPrintable = e.key.length === 1 && !e.shiftKey && !e.altKey && !hasEditModifier;
    const isEditShortcut = hasEditModifier && ["a", "c", "v", "x", "z", "y"].includes(e.key.toLowerCase());
    const isLocalEditingKey =
      isPrintable ||
      isEditShortcut ||
      e.key === "Backspace" ||
      e.key === "Delete" ||
      e.key === "ArrowLeft" ||
      e.key === "ArrowRight" ||
      e.key === "Home" ||
      e.key === "End";

    if (isLocalEditingKey) {
      e.stopPropagation();
      return;
    }

    const matchingPanelCommand = findMatchingCommand(appState.commands, PANEL_SHORTCUT_COMMAND_IDS, e.nativeEvent, isGrid ? "grid" : panel.viewMode);
    if (matchingPanelCommand) {
      // Listing navigation leaves the editor. Opening a temporary surface
      // keeps the input as its opener so it can hand focus back on close.
      const id = matchingPanelCommand.id;
      if (id.startsWith("panel.cursor.") || id.startsWith("panel.selection.") || [
        "panel.open", "panel.open_entry", "panel.navigate_up", "panel.navigate_home",
        "panel.history.back", "panel.history.forward", "panel.refresh",
        "panel.source.next", "panel.source.previous", "panel.bookmarks.browse", "panel.sort.open",
      ].some((commandId) => commandId === id)) focusPanel();
      return;
    }

    const matchingGlobalCommand = findMatchingCommand(appState.commands, GLOBAL_SHORTCUT_COMMAND_IDS, e.nativeEvent, panel.viewMode);
    if (matchingGlobalCommand) {
      return;
    }

    e.stopPropagation();
  };

  const isGlobalSelectionsRoot = isGlobalSelectionSourceId(panel.sourceId) && panel.path === "";
  const itemCount = diskView?.count ?? totalCount;
  // In non-windowed mode recompute total from live entries so calculated dir sizes are included.
  const totalSize = diskView ? diskView.total : isGlobalSelectionsRoot
    ? undefined
    : !isWindowed
      ? panel.entries.reduce((sum, e) => e.size !== undefined ? sum + e.size : sum, 0)
      : panel.totalSize;
  const selCount = panel.selection.length;
  // In windowed mode entries outside the window aren't available on the FE, so skip sel size.
  const selSize = !isGlobalSelectionsRoot && !isWindowed && selCount > 0
    ? panel.selection.reduce((sum, i) => {
        const e = panel.entries[i];
        return e && e.size !== undefined ? sum + e.size : sum;
      }, 0)
    : undefined;
  const statusText =
    panel.status === "loading"
      ? "Loading…"
      : selCount > 0
        ? `${selCount} / ${itemCount} item${itemCount !== 1 ? "s" : ""}${selSize !== undefined && totalSize !== undefined && (selSize > 0 || totalSize > 0) ? ` (${formatBytes(selSize)} / ${formatBytes(totalSize)})` : ""}`
        : `${itemCount} item${itemCount !== 1 ? "s" : ""}${totalSize !== undefined && totalSize > 0 ? ` (${formatBytes(totalSize)})` : ""}`;

  const source = sources[panel.sourceId];
  const diskText = (source?.freeBytes !== undefined && source?.totalBytes !== undefined)
    ? `${formatBytes(source.freeBytes)} / ${formatBytes(source.totalBytes)} free`
    : "";

  function handleClearSelection() {
    shouldFocusFilterRef.current = false;
    if (!isFocused && !modalActive) {
      client.sendIntent("SwitchFocus", undefined, { to: panelId });
    }
    client.sendIntent("ClearSelection", panelId);
    focusDivRef.current?.focus();
  }

  const entryPathFor = (entry: VFSEntry): string | null => {
    if (entry.sourcePath) return entry.sourcePath;
    if (entry.name === "..") return null;
    if (entry.kind !== "file" && !(entry.kind === "symlink" && entry.targetKind === "file")) return null;
    const dir = panel.path.replace(/[/\\]+$/, "");
    return `${dir}/${entry.name}`;
  };

  const thumbUrlFor = (entry: VFSEntry, size: number = GRID_THUMB_SIZE): string | null => {
    const entryPath = entryPathFor(entry);
    if (!entryPath || appState.fileServerPort <= 0) return null;
    if (source?.kind === "remote") {
      return `http://127.0.0.1:${appState.fileServerPort}/__remote_thumb__/${encodeURIComponent(panel.sourceId)}/${size}/${encodeURIComponent(entry.mtime ?? "0")}/${encodeURIComponent(String(entry.size ?? 0))}/${encodeURIComponent(entryPath)}`;
    }
    return `http://127.0.0.1:${appState.fileServerPort}/__thumb__/${size}/${encodeURIComponent(entryPath)}?panelId=${encodeURIComponent(panelId)}&panelEpoch=${panel.panelEpoch}`;
  };

  // Warm the preview-size thumbnail for the cursor entry and its next neighbor
  // so the inline preview tooltip opens instantly — the same idea as the
  // viewer's neighbor preloading. Only explicitly eligible sources qualify;
  // the backend independently checks each marked request and resolved target.
  // Successful warmups populate the BE LRU and disk thumbnail cache.
  const [windowFocused, setWindowFocused] = useState(() => document.hasFocus());
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    const focus = () => setWindowFocused(true);
    const blur = () => setWindowFocused(false);
    window.addEventListener("focus", focus);
    window.addEventListener("blur", blur);
    void getCurrentWindow().onFocusChanged(({ payload }) => setWindowFocused(payload))
      .then(fn => { if (disposed) fn(); else unlisten = fn; }).catch(() => {});
    return () => {
      disposed = true;
      window.removeEventListener("focus", focus);
      window.removeEventListener("blur", blur);
      unlisten?.();
    };
  }, []);
  useEffect(() => {
    if (!windowFocused || source?.prefetchEligible !== true || panel.viewMode !== "list" || !panel.supportsThumbnails || appState.fileServerPort <= 0) return;
    const windowStart = panel.windowStart ?? 0;
    const candidates = [panel.entries[panel.cursor - windowStart], panel.entries[panel.cursor + 1 - windowStart]]
      .filter((entry): entry is VFSEntry => !!entry && isImagePreviewCandidate(entry));
    const urls = candidates
      .map((entry) => thumbUrlFor(entry, PREVIEW_THUMB_SIZE))
      .filter((url): url is string => !!url);
    if (urls.length === 0) return;
    const controller = new AbortController();
    const timer = window.setTimeout(() => {
      for (const url of urls) {
        // Consume the response so a speculative fetch cannot retain an unread body.
        void fetch(`${url}${url.includes("?") ? "&" : "?"}prefetch=1`, { signal: controller.signal }).then(r => r.arrayBuffer()).catch(() => {});
      }
    }, 200);
    return () => { window.clearTimeout(timer); controller.abort(); };
  }, [windowFocused, panel.cursor, panel.entries, panel.windowStart, panel.panelEpoch, panel.viewMode, panel.supportsThumbnails, panel.sourceId, source?.kind, source?.prefetchEligible, appState.fileServerPort]);

  const runContextualFileCommand = (
    target: ContextualTarget,
    commandId: "panel.pass_to_bro" | "file.compare" | "file.copy" | "file.move" | "file.rename" | "file.delete" | "file.edit_builtin",
  ) => {
    const { primary } = target;
    executeTargetedCommand(commandId, { state: appState, dispatch, client }, {
      panelId,
      dirPath: target.dirPath,
      fullPath: primary.fullPath,
      name: primary.name,
      kind: primary.kind,
      size: primary.size,
      scope: target.scope,
      entries: target.entries,
    });
  };

  const inlineFileOperationsFor = (target: ContextualTarget): InlineOperationItem[] => {
    const entry = target.primary.entry;
    const targetLabel = target.count > 1 ? `${target.count} selected items` : target.primary.name;
    const available = (id: Parameters<typeof contextualOperationAvailable>[0]) =>
      contextualOperationAvailable(id, appState, target);
    const previewThumbUrl = entry && available("file.preview") && isImagePreviewCandidate(entry) ? thumbUrlFor(entry, PREVIEW_THUMB_SIZE) : null;
    const previewUrl = previewThumbUrl ? `${previewThumbUrl}${previewThumbUrl.includes("?") ? "&" : "?"}foreground=1` : null;
    const operations: InlineOperationItem[] = [];
    if (available("file.edit_builtin") && isDeveloperTextPath(target.primary.name)) operations.push({
      id: "file.edit_builtin",
      testId: "file-inline-edit",
      label: "Edit",
      ariaLabel: `Edit ${target.primary.name} in editor tab`,
      icon: <IconPencil size={13} aria-hidden />,
      run: () => runContextualFileCommand(target, "file.edit_builtin"),
    });
    if (available("panel.browse-archive")) operations.push({
      id: "panel.browse-archive",
      testId: "file-inline-browse-archive",
      label: "Browse archive",
      ariaLabel: `Browse ${target.primary.name} as archive`,
      icon: <IconFolderOpen size={13} aria-hidden />,
      run: () => {
        focusPanel();
        client.sendIntent("OpenEntry", panelId);
      },
    });
    if (available("panel.jump-to-location")) operations.push({
      id: "panel.jump-to-location",
      testId: "file-inline-jump-to-location",
      label: "Jump to location",
      ariaLabel: `Jump to location of ${target.primary.name}`,
      icon: <IconArrowUpRight size={13} aria-hidden />,
      run: () => {
        focusPanel();
        client.sendIntent("NavigateToSearchResult", undefined, {
          panelId,
          fullPath: target.primary.fullPath,
          kind: target.primary.kind,
        });
      },
    });
    if (previewUrl) operations.push({
        id: "file.preview",
        testId: "file-inline-preview",
        label: "Preview",
        ariaLabel: `Preview ${target.primary.name}`,
        icon: <IconPhoto size={13} aria-hidden />,
        preview: { url: previewUrl, name: target.primary.name },
        run: () => client.sendIntent("ViewFile", undefined, {
          panelId, path: panel.path, sourceId: panel.sourceId, filename: target.primary.name,
        }),
      });
    if (available("file.compare")) operations.push({
      id: "file.compare",
      testId: "file-inline-compare",
      label: "Compare",
      ariaLabel: `Compare ${targetLabel}`,
      icon: <IconGitCompare size={13} aria-hidden />,
      run: () => runContextualFileCommand(target, "file.compare"),
    });
    if (available("panel.pass-to-bro")) operations.push({
        id: "panel.pass-to-bro",
        testId: "file-inline-pass-to-bro",
        label: "Pass to Bro",
        ariaLabel: `Pass ${targetLabel} to Bro`,
        icon: <IconRobot size={13} aria-hidden />,
        run: () => runContextualFileCommand(target, "panel.pass_to_bro"),
      });
    if (available("file.copy")) operations.push({
        id: "file.copy",
        testId: "file-inline-copy",
        label: "Copy",
        ariaLabel: `Copy ${targetLabel}`,
        icon: <IconCopy size={13} aria-hidden />,
        run: () => runContextualFileCommand(target, "file.copy"),
      });
    if (available("file.move")) operations.push({
      id: "file.move",
      testId: "file-inline-move",
      label: "Move",
      ariaLabel: `Move ${targetLabel}`,
      icon: <IconArrowsMove size={13} aria-hidden />,
      run: () => runContextualFileCommand(target, "file.move"),
    });
    if (available("file.rename")) operations.push({
        id: "file.rename",
        testId: "file-inline-rename",
        label: "Rename",
        ariaLabel: `Rename ${target.primary.name}`,
        icon: <IconCursorText size={13} aria-hidden />,
        run: () => runContextualFileCommand(target, "file.rename"),
      });
    if (available("file.delete")) operations.push({
        id: "file.delete",
        testId: "file-inline-delete",
        label: "Delete",
        ariaLabel: `Delete ${targetLabel}`,
        icon: <IconTrash size={13} aria-hidden />,
        danger: true,
        run: () => runContextualFileCommand(target, "file.delete"),
      });
    return operations;
  };

  const handleInlineToolbarKeyDown = (event: React.KeyboardEvent<HTMLSpanElement>) => {
    const unmodified = !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey;
    if (unmodified && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
      const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("button")];
      const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
      if (buttons.length > 0 && current >= 0) {
        event.preventDefault();
        event.stopPropagation();
        if (event.key === "ArrowLeft" && current === 0) {
          focusPanel();
        } else {
          const direction = event.key === "ArrowRight" ? 1 : -1;
          buttons[(current + direction + buttons.length) % buttons.length].focus();
        }
      }
      return;
    }
    if (event.key === "Enter" || event.key === " ") {
      event.stopPropagation();
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      focusPanel();
      return;
    }
    if (event.key === "ArrowUp" || event.key === "ArrowDown") focusPanel();
  };

  const openEntry = (entry: VFSEntry, absIndex: number) => {
    setTooltipCard(null);
    dispatch({ type: "CLOSE_CONTEXT_MENU" });
    client.sendIntent("SetCursor", "focused-panel", { index: absIndex });
    if (entry.kind === "directory" || (entry.kind === "symlink" && entry.targetKind === "directory")) {
      client.sendIntent("OpenEntry", "focused-panel");
      return;
    }
    if (source?.kind === "remote" || panel.sourceId === "journal") {
      client.sendIntent("ViewFile", undefined, {
        panelId,
        path: panel.path,
        sourceId: panel.sourceId,
        filename: entry.name,
      });
      return;
    }
    client.sendIntent("OpenFile", "focused-panel");
  };

  const showExpandedCardForClick = (absIndex: number) => {
    if (!isGrid) return;
    const list = listRef.current;
    if (!list) return;
    const card = list.querySelector<HTMLElement>(`[data-abs-index="${absIndex}"]`);
    if (!card) return;

    const overflowing = Array.from(
      card.querySelectorAll<HTMLElement>(".panel__card-name, .panel__card-size, .panel__card-date"),
    ).some((el) => el.scrollWidth > el.clientWidth + 1);
    if (!overflowing) {
      setTooltipCard(null);
      return;
    }

    const { cols, cardWidth, cardHeight } = gridMetrics;
    const safeCols = Math.max(1, cols);
    const row = Math.floor(absIndex / safeCols);
    const col = absIndex % safeCols;
    const innerWidth = Math.max(GRID_CARD_MIN_WIDTH, list.clientWidth - GRID_PADDING);
    const tooltipWidth = Math.min(cardWidth * 2, innerWidth);
    const cardLeft = (GRID_PADDING / 2) + col * (cardWidth + GRID_GAP);
    const cardCenter = cardLeft + cardWidth / 2;
    const desiredLeft = cardCenter - tooltipWidth / 2;
    const maxLeft = (GRID_PADDING / 2) + innerWidth - tooltipWidth;
    const left = Math.max(GRID_PADDING / 2, Math.min(desiredLeft, maxLeft));
    const top = row * (cardHeight + GRID_GAP);
    setTooltipCard({ absIndex, top, left, width: tooltipWidth });
  };

  function centerGeoItem(e: React.MouseEvent, index: number) {
    if (!geo || e.button !== 0 || e.shiftKey || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.target instanceof Element && e.target.closest("button")) return;
    geoNavigation.current?.centerListingItem(index);
  }

  function rowEventHandlers(entry: VFSEntry, absIndex: number) {
    return {
      onMouseDown: (e: React.MouseEvent) => {
        if (e.button === 2) {
          const rect = DOMRect.fromRect({
            x: e.clientX,
            y: e.clientY,
            width: 0,
            height: 0,
          });
          if (!isFocused) client.sendIntent("SwitchFocus", undefined, { to: panelId });
          const mode = selectionSet.has(absIndex) ? "deselect" : "select";
          const targetsSelection = selectionSet.has(absIndex);
          rightDrag.current = { active: true, everMoved: false, startRow: absIndex, mode, preSelection: [...panel.selection] };
          contextMenuOpenRef.current = false;
          contextMenuHoldStartRef.current = Date.now();
          contextMenuPendingRef.current = entry.name === ".." ? null : {
            entry,
            absIndex,
            rect,
            targetScope: targetsSelection ? "selection" : "entry",
            targetCount: targetsSelection ? panel.selection.length : 1,
          };
          focusDivRef.current?.focus();
          return;
        }
        e.preventDefault();
        dispatch({ type: "CLOSE_CONTEXT_MENU" });
        if (!isFocused) client.sendIntent("SwitchFocus", undefined, { to: panelId });
        if (e.shiftKey) {
          // Shift+click: union linear range from current cursor to this item.
          // Same absolute-index range in list and grid (not a 2D rectangle).
          client.sendIntent("ExtendSelectionTo", panelId, { index: absIndex });
          focusDivRef.current?.focus();
          return;
        }
        client.sendIntent("SetCursor", panelId, { index: absIndex });
        onRowPointerDown({ absIndex, clientX: e.clientX, clientY: e.clientY });
        focusDivRef.current?.focus();
      },
      onMouseEnter: () => {
        const drag = rightDrag.current;
        if (!drag.active) return;
        drag.everMoved = true;
        const lo = Math.min(drag.startRow, absIndex);
        const hi = Math.max(drag.startRow, absIndex);
        const rangeSet = new Set<number>();
        for (let r = lo; r <= hi; r++) rangeSet.add(r);
        let indices: number[];
        if (drag.mode === "deselect") {
          indices = drag.preSelection.filter(idx => !rangeSet.has(idx));
        } else {
          const merged = new Set(drag.preSelection);
          rangeSet.forEach(r => merged.add(r));
          indices = [...merged];
        }
        client.sendIntent("SetSelection", panelId, { indices });
      },
      onContextMenu: (e: React.MouseEvent) => {
        e.preventDefault();
        if (contextMenuOpenRef.current) {
          window.setTimeout(() => {
            contextMenuOpenRef.current = false;
          }, 0);
          return;
        }
        if (suppressNextContextMenuRef.current) {
          suppressNextContextMenuRef.current = false;
          return;
        }
        if (contextMenuHoldStartRef.current > 0 && Date.now() - contextMenuHoldStartRef.current >= 400) {
          return;
        }
        if (!rightDrag.current.everMoved) {
          client.sendIntent("ToggleSelectionAtIndex", panelId, { index: absIndex });
        }
      },
      onDoubleClick: () => {
        openEntry(entry, absIndex);
      },
      onClick: (e: React.MouseEvent) => {
        centerGeoItem(e, absIndex);
        showExpandedCardForClick(absIndex);
      },
    };
  }

  function renderCard(
    entry: VFSEntry,
    absIndex: number,
    pos?: { top: number; left: number; width: number; height: number },
    options?: { tooltip?: boolean; thumbWidth?: number },
  ) {
    const isTooltip = options?.tooltip === true;
    const handlers = isTooltip ? null : rowEventHandlers(entry, absIndex);
    const colorClass = colorClassForEntry(entry);
    const baseStyle: React.CSSProperties | undefined = pos
      ? { position: "absolute", top: pos.top, left: pos.left, width: pos.width, height: pos.height }
      : undefined;
    // Pin the thumb to the original card width inside the tooltip so the
    // wider tooltip card doesn't grow the thumbnail.
    const style = isTooltip && options?.thumbWidth !== undefined
      ? { ...(baseStyle ?? {}), ["--panel-thumb-w" as any]: `${options.thumbWidth}px` }
      : baseStyle;
    return (
      <div
        // The tooltip is a parallel render of the same card; give it a
        // distinct key so React doesn't try to reconcile it against the
        // underlying card sharing the same absIndex.
        key={isTooltip ? `tooltip-${absIndex}` : absIndex}
        role={isTooltip ? undefined : "row"}
        data-testid={isTooltip ? "panel-expanded-card" : "panel-entry"}
        data-abs-index={isTooltip ? undefined : absIndex}
        data-entry-name={isTooltip ? undefined : entry.name}
        data-entry-kind={isTooltip ? undefined : entry.kind}
        title={entry.kind === "symlink" ? entry.pathHint : entry.pathHint ? entry.sourcePath : undefined}
        className={[
          "panel__card",
          isTooltip ? "panel__card--tooltip" : "",
          !isTooltip && absIndex === panel.cursor ? "panel__card--cursor" : "",
          selectionSet.has(absIndex) ? "panel__card--selected" : "",
          !isTooltip && dragActive && dragDropAllowed && dragHoverAbsIndex === absIndex ? "panel__card--drop-target" : "",
        ].filter(Boolean).join(" ")}
        style={style}
        {...(handlers ?? {})}
      >
        <EntryThumb entry={entry} thumbUrl={thumbUrlFor(entry)} />
        {isTooltip ? (
          <div className="panel__card-name-row">
            <div
              ref={tooltipNameRef}
              className={`panel__card-name${colorClass ? ` ${colorClass}` : ""}`}
              title={entry.name}
            >
              {entry.name}
            </div>
            {tooltipNameClipped && (
              <button
                type="button"
                className="panel__card-info-btn"
                title={["File info", formatPrimaryBinding(appState.commands["file.info"])].filter(Boolean).join(" · ")}
                onMouseDown={(e) => {
                  // Don't let the listing's cursor / focus logic intercept.
                  e.stopPropagation();
                  e.preventDefault();
                }}
                onClick={(e) => {
                  e.stopPropagation();
                  const dirPath = panel.path.replace(/[/\\]+$/, "");
                  const fullPath = entry.sourcePath
                    ? entry.sourcePath
                    : entry.name === ".."
                      ? dirPath
                      : `${dirPath}/${entry.name}`;
                  dispatch({
                    type: "OPEN_INFO",
                    info: {
                      name: entry.name,
                      kind: entry.kind,
                      targetKind: entry.targetKind,
                      linkTarget: entry.kind === "symlink" ? entry.pathHint : undefined,
                      fullPath,
                      dirPath,
                      size: entry.size,
                      mtime: entry.mtime,
                      btime: entry.btime,
                      permissions: entry.permissions,
                      iconName: entry.iconName,
                    },
                  });
                }}
              >
                i
              </button>
            )}
          </div>
        ) : (
          <div className={`panel__card-name${colorClass ? ` ${colorClass}` : ""}`} title={entry.name}>{entry.name}</div>
        )}
        {entry.kind === "symlink" && entry.pathHint && (
          <div className="panel__card-path-hint" title={entry.pathHint} aria-label={`Symbolic link target: ${entry.targetKind ?? "unavailable"}, ${entry.pathHint}`}>
            <LinkTargetHint entry={entry} />
          </div>
        )}
        <div className="panel__card-meta">
          <span className="panel__card-size">{formatSize(entry, calcSet, isGlobalSelectionsRoot)}</span>
          <span className="panel__card-date">{formatMtime(entry.mtime)}</span>
        </div>
      </div>
    );
  }

  function renderRow(entry: VFSEntry, absIndex: number) {
    const colorClass = colorClassForEntry(entry);
    const gitDetails = entry.gitDetails;
    const gitSummary = gitDetails
      ? [
          `${gitDetails.changedCount} changed file${gitDetails.changedCount === 1 ? "" : "s"}`,
          ...gitDetails.samplePaths,
          ...(gitDetails.changedCount > gitDetails.samplePaths.length ? ["…"] : []),
        ].join("\n")
      : undefined;
    const gitInline = gitDetails
      ? entry.kind === "directory" && gitDetails.samplePaths[0]
        ? `${gitDetails.changedCount} · ${gitDetails.samplePaths[0]}`
        : entry.gitStatus === "untracked"
          ? `${gitDetails.changedCount} untracked file${gitDetails.changedCount === 1 ? "" : "s"}`
          : `${gitDetails.changedCount} change${gitDetails.changedCount === 1 ? "" : "s"}`
      : undefined;
    const inlineGitPath = entry.kind === "file" && gitDetails?.changedCount === 1
      ? gitDetails.samplePaths[0]
      : undefined;
    const inlineGitChange = inlineGitPath
      ? panel.git?.changes.find(change => change.path === inlineGitPath)
      : undefined;
    const contextualTarget = !disk && absIndex === panel.cursor ? resolveContextualTarget(panel, absIndex, entry) : null;
    const singleTarget = contextualTarget?.count === 1;
    // A singleton directory uses Right Arrow for drill-down and does not need
    // a shortcut bar. Directories can still participate in bulk selections.
    const fileOperations = contextualTarget && (contextualTarget.count > 1 || (entry.kind !== "directory" && !(entry.kind === "symlink" && entry.targetKind === "directory")))
      ? inlineFileOperationsFor(contextualTarget)
      : [];
    return (
      <div
        key={absIndex}
        role="row"
        data-testid="panel-entry"
        data-abs-index={absIndex}
        data-entry-name={entry.name}
        data-entry-kind={entry.kind}
        title={entry.kind === "symlink" ? entry.pathHint : entry.pathHint ? entry.sourcePath : undefined}
        className={[
          "panel__row",
          (absIndex + (panel.zebraPhase ?? 0)) % 2 === 1 ? "panel__row--alt" : "",
          absIndex === panel.cursor ? "panel__row--cursor" : "",
          selectionSet.has(absIndex) ? "panel__row--selected" : "",
          dragActive && dragDropAllowed && dragHoverAbsIndex === absIndex ? "panel__row--drop-target" : "",
        ].filter(Boolean).join(" ")}
        style={isWindowed ? { position: "absolute", top: absIndex * ROW_HEIGHT, height: ROW_HEIGHT, left: 0, right: 0 } : undefined}
        onMouseDown={(e) => {
          if (e.button === 2) {
            const rect = DOMRect.fromRect({
              x: e.clientX,
              y: e.clientY,
              width: 0,
              height: 0,
            });
            if (!isFocused) client.sendIntent("SwitchFocus", undefined, { to: panelId });
            const mode = selectionSet.has(absIndex) ? "deselect" : "select";
            const targetsSelection = selectionSet.has(absIndex);
            rightDrag.current = { active: true, everMoved: false, startRow: absIndex, mode, preSelection: [...panel.selection] };
            contextMenuOpenRef.current = false;
            contextMenuHoldStartRef.current = Date.now();
            contextMenuPendingRef.current = entry.name === ".." ? null : {
              entry,
              absIndex,
              rect,
              targetScope: targetsSelection ? "selection" : "entry",
              targetCount: targetsSelection ? panel.selection.length : 1,
            };
            focusDivRef.current?.focus();
            return;
          }
          e.preventDefault();
          dispatch({ type: "CLOSE_CONTEXT_MENU" });
          if (!isFocused) client.sendIntent("SwitchFocus", undefined, { to: panelId });
          if (e.shiftKey) {
            // Shift+click: union linear range from current cursor to this item.
            // Same absolute-index range in list and grid (not a 2D rectangle).
            client.sendIntent("ExtendSelectionTo", panelId, { index: absIndex });
            focusDivRef.current?.focus();
            return;
          }
          client.sendIntent("SetCursor", panelId, { index: absIndex });
          onRowPointerDown({ absIndex, clientX: e.clientX, clientY: e.clientY });
          focusDivRef.current?.focus();
        }}
        onMouseEnter={() => {
          const drag = rightDrag.current;
          if (!drag.active) return;
          drag.everMoved = true;
          const lo = Math.min(drag.startRow, absIndex);
          const hi = Math.max(drag.startRow, absIndex);
          const rangeSet = new Set<number>();
          for (let r = lo; r <= hi; r++) rangeSet.add(r);
          let indices: number[];
          if (drag.mode === "deselect") {
            indices = drag.preSelection.filter(idx => !rangeSet.has(idx));
          } else {
            const merged = new Set(drag.preSelection);
            rangeSet.forEach(r => merged.add(r));
            indices = [...merged];
          }
          client.sendIntent("SetSelection", panelId, { indices });
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          if (contextMenuOpenRef.current) {
            window.setTimeout(() => {
              contextMenuOpenRef.current = false;
            }, 0);
            return;
          }
          if (suppressNextContextMenuRef.current) {
            suppressNextContextMenuRef.current = false;
            return;
          }
          if (contextMenuHoldStartRef.current > 0 && Date.now() - contextMenuHoldStartRef.current >= 400) {
            return;
          }
          if (!rightDrag.current.everMoved) {
            client.sendIntent("ToggleSelectionAtIndex", panelId, { index: absIndex });
          }
        }}
        onClick={geo ? e => centerGeoItem(e, absIndex) : undefined}
        onDoubleClick={() => {
          if (disk && entry.kind !== "directory") revealUsage(entry);
          else openEntry(entry, absIndex);
        }}
      >
        <EntryIcon entry={entry} />
        {(() => {
          const { base, ext } = splitNameExt(entry);
          const restricted = isRestricted(entry);
          return (
            <span className={`panel__name${colorClass ? ` ${colorClass}` : ""}`}>
              <span className="panel__name-base">{base}</span>
              {ext && <span className="panel__name-ext">{ext}</span>}
              {entry.pathHint && (
                <span className="panel__path-hint" data-testid="path-hint" aria-label={entry.kind === "symlink" ? `Symbolic link target: ${entry.targetKind ?? "unavailable"}, ${entry.pathHint}` : undefined}>
                  {entry.kind === "symlink" ? <LinkTargetHint entry={entry} /> : entry.pathHint}
                </span>
              )}
              {restricted && (
                <button
                  type="button"
                  className="panel__name-warn"
                  title={entry.permissions ?? ""}
                  onMouseDown={(e) => { e.stopPropagation(); e.preventDefault(); }}
                  onClick={(e) => {
                    e.stopPropagation();
                    const dirPath = panel.path.replace(/[/\\]+$/, "");
                    const fullPath = entry.sourcePath
                      ? entry.sourcePath
                      : entry.name === ".."
                        ? dirPath
                        : `${dirPath}/${entry.name}`;
                    dispatch({
                      type: "OPEN_INFO",
                      info: {
                        name: entry.name,
                        kind: entry.kind,
                        targetKind: entry.targetKind,
                        linkTarget: entry.kind === "symlink" ? entry.pathHint : undefined,
                        fullPath,
                        dirPath,
                        size: entry.size,
                        mtime: entry.mtime,
                        btime: entry.btime,
                        permissions: entry.permissions,
                        iconName: entry.iconName,
                      },
                    });
                  }}
                >
                  <IconAlertTriangle size={15} />
                </button>
              )}
              {entry.gitStatus && <span className="panel__git-status" data-tooltip-id={`git-summary-${panelId}`} data-tooltip-content={gitSummary ? `Git: ${entry.gitStatus}\n${gitSummary}` : `Git: ${entry.gitStatus}`}>{entry.gitStatus === "untracked" ? "?" : entry.gitStatus === "modified" ? "M" : entry.gitStatus === "deleted" ? "D" : entry.gitStatus === "conflicted" ? "!" : "●"}</span>}
              {absIndex === panel.cursor && singleTarget && gitInline && (inlineGitPath && inlineGitChange
                ? <GitBubbleActions panelId={panelId} path={inlineGitPath} label={gitInline} staged={inlineGitChange.indexStatus !== " " && inlineGitChange.indexStatus !== "?"} client={client} onExitKeyboardMode={focusPanel} onRestoreStageFocus={requestInlineStageFocusRestore} fileOperations={fileOperations} />
                : <span className="panel__git-bubble" data-tooltip-id={`git-summary-${panelId}`} data-tooltip-content={gitSummary}>{gitInline}</span>)}
              {absIndex === panel.cursor && (!singleTarget || !inlineGitChange) && fileOperations.length > 0 && (
                <span className="panel__git-bubble panel__git-bubble--actions panel__file-bubble" data-testid="file-inline-bubble">
                  {contextualTarget && contextualTarget.count > 1 && <span className="panel__git-bubble-label">{contextualTarget.count} selected</span>}
                  <span className="panel__git-bubble-buttons panel__inline-toolbar" role="toolbar" aria-label={contextualTarget && contextualTarget.count > 1 ? `File actions for ${contextualTarget.count} selected items` : `File actions for ${entry.name}`} onKeyDown={handleInlineToolbarKeyDown}>
                    <InlineOperationButtons panelId={panelId} tooltipId={`file-inline-actions-${panelId}`} items={fileOperations} />
                  </span>
                </span>
              )}
            </span>
          );
        })()}
        {disk ? <DiskSize size={entry.size} total={totalSize ?? 0} label={formatSize(entry, calcSet)} kind={category(entry)} />
          : <span className="panel__size">{formatSize(entry, calcSet, isGlobalSelectionsRoot)}</span>}
        {disk ? <span className="disk-actions panel__git-bubble-buttons" role="group" aria-label={entry.name}>
          <InlineOperationButtons panelId={panelId} tooltipId={`file-inline-actions-${panelId}`} items={[
            {
              id: "disk.go_to", testId: "disk-reveal", label: `Go to in other panel (${goToKey})`,
              ariaLabel: `Go to ${entry.name} in other panel`, icon: <IconArrowUpRight size={15} aria-hidden />,
              run: () => { focusDivRef.current?.focus(); revealUsage(entry); },
            },
            {
              id: "file.delete", testId: "disk-delete", label: "Delete", danger: true,
              ariaLabel: `Delete ${entry.name}`, icon: <IconTrash size={15} aria-hidden />,
              run: () => { focusDivRef.current?.focus(); deleteUsage(entry); },
            },
          ]} />
        </span> : <span className="panel__mtime">{formatMtime(entry.mtime)}</span>}
      </div>
    );
  }

  return (
    <div
      className={[
        "panel",
        isFocused ? "panel--focused" : "",
        dragActive && dragSource ? "panel--drag-source" : "",
        dragActive && dragHovered ? "panel--drag-hover" : "",
        dragActive && dragDropAllowed ? "panel--drag-hover-valid" : "",
        externalDragHovered ? "panel--external-drag-hover" : "",
      ].filter(Boolean).join(" ")}
      data-testid={`panel-${panelId}`}
      data-panel-id={panelId}
      ref={focusDivRef}
      tabIndex={0}
      onKeyDown={handleKeyDown}
      onFocus={(event) => {
        emptyActionOwnedFocusRef.current = event.target instanceof Element
          && event.target.closest(".panel__empty-actions") !== null;
        if (!isFocused && !modalActive) {
          client.sendIntent("SwitchFocus", undefined, { to: panelId });
        }
      }}
    >
      {(() => {
        const slot = appState.slots[panel.slotId];
        if (!slot) return null;
        // Show the tab bar in every panel whenever any panel has >1 tab — keeps
        // breadcrumb / listing rows aligned across panels.
        const anyTabbed = Object.values(appState.slots).some(
          (s) => s.tabPanelIds.length > 1,
        );
        if (!anyTabbed) return null;
        return <PanelTabBar slot={slot} panels={appState.panels} sources={appState.sources} client={client} blocked={modalActive} />;
      })()}

      {tabListOpen && (() => {
        // Anchored at the panel root, before the kind-specific body, so the
        // list also opens over a terminal or editor tab reached through the
        // count button or the palette.
        const slot = appState.slots[panel.slotId];
        if (!slot) return null;
        return (
          <PanelTabList
            panelId={panelId}
            slot={slot}
            panels={appState.panels}
            sources={appState.sources}
            client={client}
          />
        );
      })()}

      {panel.tabKind === "editor" && panel.editor ? (
        <PanelEditor
          panelId={panelId}
          panel={{ ...panel, editor: panel.editor }}
          client={client}
          dispatch={dispatch}
          commands={appState.commands}
          focused={isFocused}
          blocked={modalActive}
          previewing={!!appState.embeddedViewer && appState.embeddedViewer.sourceSlotId === panel.slotId}
          maximized={appState.maximizedEditorPanelId === panelId}
          onRunCommand={(commandId) => executeCommand(commandId, {
            state: appState,
            dispatch,
            client,
            panelId,
            panel,
            sources,
            otherPanelId,
            onOpenCommandPalette: () => dispatch({ type: "OPEN_COMMAND_PALETTE" }),
          })}
        />
      ) : panel.tabKind === "terminal" && panel.terminalSessionId !== undefined ? (
        <PanelTerminal
          client={client}
          panelId={panelId}
          sessionId={panel.terminalSessionId}
          commands={appState.commands}
          fontSize={appState.fontSize}
          solo
          maximized={appState.maximizedTerminalPanelId === panelId}
          onToggleMaximize={() => dispatch({
            type: "SET_MAXIMIZED_TERMINAL",
            panelId: appState.maximizedTerminalPanelId === panelId ? null : panelId,
          })}
          onFocusRef={(fn) => { termFocusFnRef.current = fn; }}
          onClose={() => client.sendIntent("panel.tab.close", undefined, { panelId })}
          onBlurToListing={() => focusDivRef.current?.focus()}
        />
      ) : (
      <>
      <div className={`panel__header${gitHeaderState ? ` panel__header--git-${gitHeaderState}` : ""}`}>
        <PathBreadcrumbs panelId={panelId} path={panel.path} client={client} shadowSource={panel.shadowSource} blocked={modalActive} />
        {panel.git && <button className={`panel__git-btn panel__git-btn--${gitHeaderState}`} tabIndex={-1} data-tooltip-id={`git-chip-${panelId}`} data-tooltip-content={panel.git.clean ? `Git ${panel.git.branch}: no staged changes` : `Git ${panel.git.branch}: staged changes present — switching is allowed when Git can preserve them; pull remains disabled`} onClick={openGitRepository}><IconGitBranch size={16} /><span className="panel__git-btn-label">{panel.git.branch}</span>{!panel.git.clean && <IconAlertTriangle className="panel__git-btn-warning" size={13} />}</button>}
        <button
          className="panel__home-btn"
          tabIndex={-1}
          title={["New tab", formatPrimaryBinding(appState.commands["panel.tab.new"])].filter(Boolean).join(" · ")}
          onClick={() => client.sendIntent("panel.tab.new", undefined, { slotId: panel.slotId, source: "clone" })}
        >+</button>
        <button
          className="panel__home-btn"
          tabIndex={-1}
          title="Navigate to source root"
          onClick={() => client.sendIntent("NavigateSourceRoot", panelId)}
        >/</button>
        <button
          className="panel__home-btn"
          tabIndex={-1}
          title="Navigate to home folder"
          onClick={() => client.sendIntent("NavigateHome", panelId)}
        >~</button>
        <button
          ref={bookmarkBtnRef}
          className={`panel__bookmark-btn${appState.bookmarks.some((b) => b.path === panel.path) ? " panel__bookmark-btn--active" : ""}`}
          tabIndex={-1}
          title={["Bookmarks", formatPrimaryBinding(appState.commands["panel.bookmarks.open"])].filter(Boolean).join(" · ")}
          onClick={() => {
            if (appState.bookmarksOpen?.panelId === panelId) dispatch({ type: "CLOSE_BOOKMARKS" });
            else dispatch({ type: "OPEN_BOOKMARKS", panelId });
          }}
        >★</button>
        {appState.bookmarksOpen?.panelId === panelId && (
          <BookmarksPopover
            anchorEl={bookmarkBtnRef.current}
            panelId={panelId}
            currentPath={panel.path}
            bookmarks={appState.bookmarks}
            client={client}
          />
        )}
      </div>

      {gitOpen && panel.git && <GitModal panelId={panelId} git={panel.git} client={client} activity={gitActivity} onActivityChange={beginGitActivity} onClose={closeGitModal} />}

      <VolumeHeader sources={sources} panel={panel} client={client} blocked={modalActive} onNavigateToSource={(sourceId) => { shouldFocusFilterRef.current = false; client.sendIntent("NavigateToSource", panelId, { sourceId }); }} onMountSource={(sourceId) => { shouldFocusFilterRef.current = false; client.sendIntent("MountSource", panelId, { sourceId }); }} />

      {geo ? <Suspense fallback={<div className="geo-map">Loading map…</div>}>
        <GeoMap key={panelId + panel.path} panel={panel} client={client} navigation={geoNavigation}
          thumb={name => thumbUrlFor({ name, kind: "file" }, 128)}
          focus={() => {
            if (!isFocused) client.sendIntent("SwitchFocus", undefined, { to: panelId });
            focusDivRef.current?.focus();
          }}
          close={() => executeCommand("panel.tab.close", { state: appState, dispatch, client, panelId, panel })} />
      </Suspense> : disk ? <DiskMap
        view={diskView}
        change={changeDiskView}
        focus={() => focusDivRef.current?.focus()}
        goToKey={goToKey}
        closeKey={formatPrimaryBinding(appState.commands["panel.tab.close"])}
        onClose={() => executeCommand("panel.tab.close", { state: appState, dispatch, client, panelId, panel })}
        navigation={mapNavigation}
        page={diskPage}
        jump={jumpDiskPage}
        entries={diskPage?.entries ?? panel.entries}
        offset={pageStart}
        total={totalSize ?? 0}
        loading={panel.status === "loading"}
        cursor={panel.cursor}
        format={formatBytes}
        select={(index) => {
          if (index >= (diskView?.order.length || itemCount)) return;
          focusDivRef.current?.focus();
          client.sendIntent("SetCursor", panelId, { index });
        }}
        open={(entry) => entry.kind === "directory" ? client.sendIntent("OpenEntry", panelId) : revealUsage(entry)}
      /> : <SortHeader sort={panel.sort} panelId={panelId} client={client} />}

      {panel.tabKind === "listing" && (panel.status === "unreachable" || (emptySource?.kind === "remote" && appState.remoteSourceStatus[panel.sourceId] !== undefined)) && (
        <RemoteUnavailableNotice
          panelId={panelId}
          panel={panel}
          source={emptySource}
          status={appState.remoteSourceStatus[panel.sourceId]}
          compact={panel.entries.length > 0}
          commands={appState.commands}
          client={client}
        />
      )}

      <div className={`panel__list${geo ? " geo-list" : ""}${isGrid ? " panel__list--grid" : ""}`} ref={listRef} onScroll={handleListScroll} onMouseDown={(e) => { if (e.target === e.currentTarget) focusDivRef.current?.focus(); }} style={modalActive ? { overflow: "hidden" } : undefined}>
        {geo && showEmptyFolder ? <div className="panel__empty" role="status">
          {panel.geoCount ? "No media in view" : panel.filter ? "No matching geotagged media" : "No geotagged media in this folder"}
        </div> : showEmptyFolder ? (
          <div className="panel__empty" data-testid="panel-empty-folder">
            <p role="status">{panel.filter ? "No matching items." : `🙄 ${panel.showHidden ? "This folder is empty." : "This folder has no visible items."} Someone should probably do something about that.`}</p>
            {emptyActions.length > 0 && (
              <ul className="panel__empty-actions" aria-label="Suggestions" onKeyDown={(event) => {
                if (event.defaultPrevented || modalActive) return;
                const unmodified = !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey;
                if (!unmodified) return;
                const next = rovingIndexForKey(event.key, emptyActionIndex, emptyActions.length, "vertical");
                if (next !== null) {
                  event.preventDefault();
                  event.stopPropagation();
                  setEmptyActionIndex(next);
                  const button = event.currentTarget.querySelectorAll<HTMLButtonElement>("button")[next];
                  button?.focus();
                  button?.scrollIntoView({ block: "nearest" });
                } else if (event.key === "Enter" || event.key === " ") {
                  // Keep native button activation, but do not open a panel entry too.
                  event.stopPropagation();
                }
              }}>
                {emptyActions.map((action, index) => (
                  <li key={action.id}>
                    <button type="button" tabIndex={index === emptyActionIndex ? 0 : -1}
                      data-testid={action.testId} data-command-id={action.id}
                      onFocus={() => setEmptyActionIndex(index)}
                      onClick={() => {
                        if (modalActive) return;
                        executeCommand(action.id, { state: appState, dispatch, client, panelId, panel, sources, otherPanelId });
                      }}>
                      <span>{action.label}</span>
                      <kbd>{formatPrimaryBinding(appState.commands[action.id])}</kbd>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
        ) : isGrid ? (
          (() => {
            const { cols, cardWidth, cardHeight } = gridMetrics;
            const totalRows = Math.ceil(totalCount / Math.max(1, cols));
            const sizerHeight = totalRows * (cardHeight + GRID_GAP);
            return (
              <div className="panel__virtual-sizer" style={{ height: sizerHeight, position: "relative" }}>
                {panel.entries.map((entry, i) => {
                  const absIndex = windowStart + i;
                  const row = Math.floor(absIndex / Math.max(1, cols));
                  const col = absIndex % Math.max(1, cols);
                  const top = row * (cardHeight + GRID_GAP);
                  const left = (GRID_PADDING / 2) + col * (cardWidth + GRID_GAP);
                  return renderCard(entry, absIndex, { top, left, width: cardWidth, height: cardHeight });
                })}
                {tooltipCard && (() => {
                  const sliceIdx = tooltipCard.absIndex - windowStart;
                  const entry = sliceIdx >= 0 && sliceIdx < panel.entries.length ? panel.entries[sliceIdx] : null;
                  if (!entry) return null;
                  return renderCard(entry, tooltipCard.absIndex, {
                    top: tooltipCard.top,
                    left: tooltipCard.left,
                    width: tooltipCard.width,
                    height: cardHeight,
                  }, { tooltip: true, thumbWidth: cardWidth });
                })()}
                {panel.status === "loading" && panel.entries.length === 0 && (
                  <div className="panel__loading" role="status">
                    <img src={previewThrobberUrl} alt="" aria-hidden />
                    <span>Loading…</span>
                  </div>
                )}
              </div>
            );
          })()
        ) : diskView?.order.length ? diskView.order.map(index => {
          const entry = panel.entries[index];
          if (entry) return renderRow(entry, index);
          const group = diskView.groups[index - panel.entries.length];
          if (!group) return null;
          return <div key={index} role="row" data-testid="disk-group" data-abs-index={index}
            className={"panel__row disk-group" + (panel.cursor === index ? " panel__row--cursor" : "")}
            onMouseDown={e => {
              e.preventDefault();
              if (!isFocused) client.sendIntent("SwitchFocus", undefined, { to: panelId });
              focusDivRef.current?.focus();
              client.sendIntent("SetCursor", panelId, { index });
            }}
            onDoubleClick={() => changeDiskView({ group: group.name })}>
            <span className="panel__name">▸ {group.name} · {group.count.toLocaleString()} items</span>
            <DiskStrip mix={group.mix} />
            <DiskSize size={group.size} total={diskView.total} label={formatBytes(group.size)} kind={groupCategory(group)} />
            <span className="disk-placeholder" />
          </div>;
        }) : isWindowed ? (
          <div className="panel__virtual-sizer" style={{ height: totalCount * ROW_HEIGHT, position: "relative" }}>
            {panel.entries.map((entry, i) => renderRow(entry, windowStart + i))}
          </div>
        ) : (
          <>
            {panel.entries.map((entry, i) => renderRow(entry, i))}
            {panel.status === "loading" && panel.entries.length === 0 && (
              <div className="panel__loading" role="status">
                <img src={previewThrobberUrl} alt="" aria-hidden />
                <span>Loading…</span>
              </div>
            )}
          </>
        )}
      </div>

      {sortSelectorOpen && (
        <SortSelector draft={sortDraft} current={panel.sort} />
      )}

      {panel.filterModeActive && (
        <div className="panel__filter-bar">
          <input
            ref={filterInputRef}
            className="panel__filter-input"
            value={filterInput}
            onChange={e => setFilterInput(e.target.value)}
            onKeyDown={handleFilterKeyDown}
            onFocus={() => {
              shouldFocusFilterRef.current = true;
            }}
            placeholder="filter…"
            spellCheck={false}
          />
        </div>
      )}

      <div className="panel__footer">
        <div className="panel__footer-left">
          {selCount > 0 && (
            <button
              className="panel__selection-clear"
              tabIndex={-1}
              type="button"
              title="Clear selection"
              aria-label="Clear selection"
              onMouseDown={(e) => e.preventDefault()}
              onClick={handleClearSelection}
            >
              <IconX size={12} />
            </button>
          )}
          <span className="panel__footer-status">{statusText}</span>
        </div>
        <div className="panel__footer-right">
          {panel.filter && <span className="panel__filter-active">/{panel.filter.value}/</span>}
          {!panel.showHidden && (
            <button
              type="button"
              className="panel__hidden-indicator"
              data-tooltip-id="hidden-files"
              data-tooltip-content="Hidden files are hidden (press . to show)"
              onClick={() => client.sendIntent("ToggleHidden", panelId, {})}
            >
              H
            </button>
          )}
          {diskText && (
            <span
              className="panel__disk-text"
              onClick={() => client.sendIntent("RequestStateSnapshot", undefined, {})}
            >
              {diskText}
            </span>
          )}
        </div>
      </div>
      <Tooltip id="hidden-files" delayShow={0} openEvents={TOOLTIP_OPEN_EVENTS} />
      <Tooltip id={`git-summary-${panelId}`} className="panel__git-tooltip" delayShow={120} place="bottom" border="1px solid var(--border-focus)" arrowColor="var(--bg-elev)" openEvents={TOOLTIP_OPEN_EVENTS} />
      <Tooltip id={`git-chip-${panelId}`} className="panel__git-tooltip" delayShow={120} place="bottom" border="1px solid var(--border-focus)" arrowColor="var(--bg-elev)" openEvents={TOOLTIP_OPEN_EVENTS} />
      <Tooltip id={`git-inline-actions-${panelId}`} className="panel__git-tooltip panel__git-icon-tooltip" delayShow={180} place="bottom" border="1px solid var(--border-focus)" arrowColor="var(--bg-elev)" openEvents={TOOLTIP_OPEN_EVENTS} />
      <Tooltip id={`file-inline-actions-${panelId}`} className="panel__git-tooltip panel__git-icon-tooltip" delayShow={180} place="bottom" border="1px solid var(--border-focus)" arrowColor="var(--bg-elev)" openEvents={TOOLTIP_OPEN_EVENTS} />
      <Tooltip
        key={previewAnchor ?? "automatic"}
        ref={previewTooltipRef}
        defaultIsOpen={previewAnchor !== null}
        anchorSelect={previewAnchor === null ? undefined :
          `[data-testid="panel-${CSS.escape(panelId)}"] [data-abs-index="${previewAnchor}"] [data-inline-operation="file.preview"]`}
        openEvents={TOOLTIP_OPEN_EVENTS}
        id={`file-inline-preview-${panelId}`}
        className="panel__file-preview-tooltip"
        delayShow={220}
        place="bottom"
        border="1px solid var(--border-focus)"
        arrowColor="var(--bg-elev)"
        opacity={1}
        globalCloseEvents={{ escape: true }}
        afterHide={() => {
          if (!previewContinuationRef.current?.queuedTargets.length && !previewTooltipRef.current?.isOpen) {
            cancelPreviewContinuation(false);
          }
        }}
        render={({ activeAnchor }) => {
          const previewUrl = activeAnchor?.getAttribute("data-preview-url");
          if (!previewUrl) return null;
          return (
            <PreviewTooltipImage
              url={previewUrl}
              name={activeAnchor?.getAttribute("data-preview-name") ?? "File preview"}
            />
          );
        }}
      />
      {panel.terminalSessionId !== undefined && (
        <PanelTerminal
          client={client}
          panelId={panelId}
          sessionId={panel.terminalSessionId}
          commands={appState.commands}
          fontSize={appState.fontSize}
          maximized={appState.maximizedTerminalPanelId === panelId}
          onToggleMaximize={() => dispatch({
            type: "SET_MAXIMIZED_TERMINAL",
            panelId: appState.maximizedTerminalPanelId === panelId ? null : panelId,
          })}
          onFocusRef={(fn) => { termFocusFnRef.current = fn; }}
          onClose={() => client.sendIntent("ClosePanelTerminal", panelId)}
          onPromote={() => client.sendIntent("panel.terminal.promote", undefined, { panelId })}
          onBlurToListing={() => focusDivRef.current?.focus()}
        />
      )}
      </>
      )}
    </div>
  );
}
