import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type WheelEvent as ReactWheelEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { IconArrowsMaximize, IconChevronDown, IconChevronUp, IconColumns2, IconLayoutRows, IconTextWrap, IconX } from "@tabler/icons-react";
import { resolveWsUrl, WsClient } from "../ws/client";
import type {
  BEMessage,
  CompareDiffReadyMessage,
  CompareDiffResult,
  CompareDiffRow,
  StatePatchMessage,
  StateSnapshotMessage,
} from "../ws/types";
import { applyZoom, DEFAULT_FONT_SIZE } from "../utils/zoom";
import { shortcutLetter } from "./modalKeyboard";
import { DEFAULT_COLOR_SCHEME_ID, resolveColorScheme, type ColorSchemeCatalog, type ColorSchemeId } from "../theme/colorSchemes";
import { CustomSchemeStyles } from "./CustomSchemeStyles";
import { FindBar } from "./FindBar";
import { useInputHistory } from "../hooks/useInputHistory";
import { useFocusReturn } from "../hooks/useFocusReturn";
import { findLiteralRanges, highlightRanges, type FindRange } from "../utils/findHighlight";

type DiffViewMode = "split" | "unified";

// Match the integral line height in .diff-table to avoid WebKit paint seams.
const DIFF_ROW_HEIGHT = 20;
const DIFF_WHEEL_ROWS = 3;
const DIFF_HORIZONTAL_SCROLL_STEP = 80;

interface DiffViewerAppProps {
  requestId: string;
  windowLabel: string;
  initialColorScheme?: string | null;
}

function shortPath(path: string) {
  const normalized = path.replace(/\\/g, "/");
  const parts = normalized.split("/").filter(Boolean);
  return parts.slice(-3).join("/") || path;
}

function lineText(value?: string) {
  return value === undefined || value === "" ? "\u00A0" : value;
}

function normalizedWheelDelta(delta: number, deltaMode: number, pageSize: number) {
  if (delta === 0) return 0;
  if (deltaMode === 1) return delta * DIFF_ROW_HEIGHT;
  if (deltaMode === 2) return delta * pageSize;
  if (Number.isInteger(delta) && Math.abs(delta) < DIFF_ROW_HEIGHT) {
    return Math.sign(delta) * DIFF_ROW_HEIGHT * DIFF_WHEEL_ROWS;
  }
  return delta;
}

function diffRowClassName(
  kind: CompareDiffRow["kind"],
  active: boolean,
  activeBlockStart: boolean,
  activeBlockEnd: boolean,
) {
  const classes = ["diff-table__row", `diff-table__row--${kind}`];
  if (active) classes.push("diff-table__row--active-change");
  if (activeBlockStart) classes.push("diff-table__row--active-change-start");
  if (activeBlockEnd) classes.push("diff-table__row--active-change-end");
  return classes.join(" ");
}

export function DiffViewerApp({ requestId, windowLabel, initialColorScheme }: DiffViewerAppProps) {
  const [result, setResult] = useState<CompareDiffResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [navigationError, setNavigationError] = useState<string | null>(null);
  const [mode, setMode] = useState<DiffViewMode>("split");
  const [wordWrap, setWordWrap] = useState(false);
  const [loading, setLoading] = useState(true);
  const [activeChangeIndex, setActiveChangeIndex] = useState(0);
  const [colorSchemeId, setColorSchemeId] = useState<ColorSchemeId>(() => initialColorScheme ?? DEFAULT_COLOR_SCHEME_ID);
  const [colorSchemeCatalog, setColorSchemeCatalog] = useState<ColorSchemeCatalog | undefined>();
  const clientRef = useRef<WsClient | null>(null);
  // The backend owns the saved layout; the settings patch (also broadcast to
  // this window) keeps `mode` in sync, so the next diff window opens the same way.
  const changeMode = useCallback((next: DiffViewMode) => {
    setMode(next);
    clientRef.current?.sendIntent("SetGeneralOption", undefined, { key: "diffViewMode", value: next });
  }, []);
  const resultRef = useRef<CompareDiffResult | null>(null);
  const currentFontSizeRef = useRef(DEFAULT_FONT_SIZE);
  const splitBodyRef = useRef<HTMLElement | null>(null);
  const unifiedBodyRef = useRef<HTMLElement | null>(null);
  const leftPaneRef = useRef<HTMLDivElement | null>(null);
  const rightPaneRef = useRef<HTMLDivElement | null>(null);
  const leftTableRef = useRef<HTMLTableElement | null>(null);
  const rightTableRef = useRef<HTMLTableElement | null>(null);
  const splitScrollSourceRef = useRef<HTMLDivElement | null>(null);
  const splitScrollReleaseRef = useRef<number | null>(null);

  // ── Find ────────────────────────────────────────────────────────────────
  const [findOpen, setFindOpen] = useState(false);
  const [findQuery, setFindQuery] = useState("");
  const [findIdx, setFindIdx] = useState(0);
  const findHistory = useInputHistory("diff.find", setFindQuery);
  const findReturnRef = useFocusReturn();

  useEffect(() => {
    let cancelled = false;
    resolveWsUrl().then((wsUrl) => {
      if (cancelled) return;
      const client = new WsClient("viewer", wsUrl);
      clientRef.current = client;
      client.onConnected = () => {
        client.sendIntent("GetCompareDiff", undefined, { requestId });
      };
      client.onMessage = (msg: BEMessage) => {
        if (msg.type === "StateSnapshot") {
          const snapshot = msg as StateSnapshotMessage;
          const fontSize = snapshot.domains.fontSize;
          if (fontSize !== undefined) {
            currentFontSizeRef.current = fontSize;
            applyZoom(fontSize);
          }
          setColorSchemeId(snapshot.domains.settings?.general.activeColorScheme ?? DEFAULT_COLOR_SCHEME_ID);
          setColorSchemeCatalog(snapshot.domains.settings?.general.colorSchemes);
          const savedMode = snapshot.domains.settings?.general.diffViewMode;
          if (savedMode === "split" || savedMode === "unified") setMode(savedMode);
        }
        if (msg.type === "StatePatch") {
          const patch = msg as StatePatchMessage;
          if (patch.domain === "settings" && patch.patch.fontSize !== undefined) {
            const fontSize = patch.patch.fontSize as number;
            currentFontSizeRef.current = fontSize;
            applyZoom(fontSize);
          }
          if (patch.domain === "settings") {
            const general = patch.patch.general as
              | { activeColorScheme?: string; colorSchemes?: ColorSchemeCatalog; diffViewMode?: DiffViewMode }
              | undefined;
            if (general?.diffViewMode === "split" || general?.diffViewMode === "unified") setMode(general.diffViewMode);
            if (general?.colorSchemes !== undefined) setColorSchemeCatalog(general.colorSchemes);
            if (general?.activeColorScheme !== undefined) setColorSchemeId(general.activeColorScheme);
          }
        }
        if (msg.type === "CompareDiffReady") {
          const ready = msg as CompareDiffReadyMessage;
          if (ready.requestId !== requestId) return;
          resultRef.current = ready.result;
          setResult(ready.result);
          setError(null);
          setNavigationError(null);
          setLoading(false);
        }
        if (msg.type === "CompareDiffFailed") {
          const failed = msg as { requestId: string; message: string };
          if (failed.requestId !== requestId) return;
          if (resultRef.current) setNavigationError(failed.message);
          else setError(failed.message);
          setLoading(false);
        }
      };
      client.connect();
    });
    return () => {
      cancelled = true;
      clientRef.current?.destroy();
      clientRef.current = null;
    };
  }, [requestId]);

  useEffect(() => {
    if (!result) return;
    try {
      void getCurrentWindow()
        .setTitle(`${result.left.name} ↔ ${result.right.name} — fbro compare`)
        .catch(() => {});
    } catch {
      // Browser tests do not expose a Tauri window.
    }
  }, [result]);

  const closeWindow = () => {
    clientRef.current?.sendIntent("CloseCompareWindow", undefined, {
      requestId,
      label: windowLabel,
    });
    try {
      void getCurrentWindow().close();
    } catch {
      // Backend close handles Tauri contexts; browser tests can ignore it.
    }
  };

  const toggleMaximize = () => {
    try {
      void getCurrentWindow().toggleMaximize().catch((cause) => {
        setNavigationError(`Could not toggle maximize: ${String(cause)}`);
      });
    } catch (cause) {
      setNavigationError(`Could not toggle maximize: ${String(cause)}`);
    }
  };

  const changedBlocks = useMemo(() => {
    if (!result) return [];
    const starts: number[] = [];
    result.rows.forEach((row, index) => {
      if (row.kind === "equal") return;
      if (index === 0 || result.rows[index - 1]?.kind === "equal") {
        starts.push(index);
      }
    });
    return starts;
  }, [result]);

  const changeBlockByRow = useMemo(() => {
    const blocks = new Map<number, number>();
    if (!result) return blocks;
    let blockIndex = -1;
    result.rows.forEach((row, index) => {
      if (row.kind === "equal") return;
      if (index === 0 || result.rows[index - 1]?.kind === "equal") {
        blockIndex += 1;
      }
      if (blockIndex >= 0) blocks.set(index, blockIndex);
    });
    return blocks;
  }, [result]);

  useEffect(() => {
    setActiveChangeIndex(0);
  }, [result]);

  const jumpChange = useCallback((delta: number) => {
    setActiveChangeIndex((current) => {
      if (changedBlocks.length === 0) return 0;
      return (current + delta + changedBlocks.length) % changedBlocks.length;
    });
  }, [changedBlocks.length]);

  const scrollDiffVertically = useCallback((destination: "start" | "end" | "page-up" | "page-down" | "line-up" | "line-down") => {
    const source = mode === "split" ? leftPaneRef.current : unifiedBodyRef.current;
    if (!source) return;
    let scrollTop: number;
    if (destination === "start") {
      scrollTop = 0;
    } else if (destination === "end") {
      scrollTop = source.scrollHeight;
    } else if (destination === "line-up" || destination === "line-down") {
      scrollTop = source.scrollTop + (destination === "line-down" ? DIFF_ROW_HEIGHT : -DIFF_ROW_HEIGHT);
    } else {
      const page = Math.max(DIFF_ROW_HEIGHT, source.clientHeight - DIFF_ROW_HEIGHT);
      scrollTop = source.scrollTop + (destination === "page-down" ? page : -page);
    }
    source.scrollTop = scrollTop;
    if (mode === "split" && rightPaneRef.current) {
      rightPaneRef.current.scrollTop = source.scrollTop;
    }
  }, [mode]);

  const scrollDiffHorizontally = useCallback((delta: number) => {
    const source = mode === "split" ? leftPaneRef.current : unifiedBodyRef.current;
    if (!source) return;
    source.scrollLeft += delta;
    if (mode === "split" && rightPaneRef.current) {
      rightPaneRef.current.scrollLeft = source.scrollLeft;
    }
  }, [mode]);

  useEffect(() => {
    if (changedBlocks.length === 0) return;
    const activeRow = changedBlocks[activeChangeIndex] ?? changedBlocks[0];
    const el = document.querySelector<HTMLElement>(`[data-diff-row="${activeRow}"]`);
    el?.scrollIntoView({ block: "center", inline: "nearest" });
  }, [activeChangeIndex, changedBlocks, mode]);

  // Matches in row order. Cells are keyed `row:side`; an equal row shows the
  // same text on both split sides, so it counts once and both sides share the
  // entry (and so the active highlight).
  const find = useMemo(() => {
    const cells = new Map<string, { ranges: FindRange[]; first: number }>();
    let total = 0;
    if (!findOpen || !findQuery || !result) return { cells, total };
    result.rows.forEach((row, index) => {
      const sides: { side: string; text: string | undefined }[] = mode === "split"
        ? [{ side: "left", text: row.leftText }, { side: "right", text: row.rightText }]
        : [{ side: "unified", text: row.kind === "insert" ? row.rightText : row.leftText }];
      for (const { side, text } of sides) {
        if (!text) continue;
        if (side === "right" && row.kind === "equal") {
          const left = cells.get(`${index}:left`);
          if (left) cells.set(`${index}:right`, left);
          continue;
        }
        const ranges = findLiteralRanges(text, findQuery);
        if (ranges.length === 0) continue;
        cells.set(`${index}:${side}`, { ranges, first: total });
        total += ranges.length;
      }
    });
    return { cells, total };
  }, [findOpen, findQuery, result, mode]);

  const findTotal = find.total;
  const findNext = useCallback(() => {
    setFindIdx((i) => (findTotal === 0 ? 0 : (i + 1) % findTotal));
  }, [findTotal]);
  const findPrev = useCallback(() => {
    setFindIdx((i) => (findTotal === 0 ? 0 : (i - 1 + findTotal) % findTotal));
  }, [findTotal]);

  useEffect(() => {
    setFindIdx((i) => (findTotal === 0 ? 0 : Math.min(i, findTotal - 1)));
  }, [findTotal]);

  useEffect(() => {
    if (!findOpen || findTotal === 0) return;
    const frame = requestAnimationFrame(() => {
      document.querySelector<HTMLElement>(".viewer__find-match--active")
        ?.scrollIntoView({ block: "center", inline: "nearest" });
    });
    return () => cancelAnimationFrame(frame);
  }, [findOpen, findIdx, findQuery, findTotal, mode]);

  const findCell = (index: number, side: string, text: string | undefined) => {
    const entry = find.cells.get(`${index}:${side}`);
    return entry && text ? highlightRanges(text, entry.ranges, findIdx - entry.first) : lineText(text);
  };

  const findLabel = !findQuery
    ? ""
    : findTotal === 0
      ? "No matches"
      : `${Math.min(findIdx + 1, findTotal)} / ${findTotal}`;

  const focusFindInput = () => {
    // Select the previous query so typing replaces it instead of appending.
    setTimeout(() => {
      const input = findHistory.inputRef.current as HTMLInputElement | null;
      input?.focus();
      input?.select();
    }, 0);
  };

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      // Typing in the find input (or a focused find button) is not a diff shortcut.
      const target = event.target as HTMLElement | null;
      if (target?.closest(".viewer__find-bar")) return;
      if (event.key === "Escape") {
        event.preventDefault();
        if (findOpen) setFindOpen(false);
        else closeWindow();
        return;
      }
      if (findOpen && event.key === "Enter" && !event.ctrlKey && !event.metaKey && !event.altKey) {
        event.preventDefault();
        if (event.shiftKey) findPrev(); else findNext();
        return;
      }
      if (!event.ctrlKey && !event.metaKey && !event.altKey && shortcutLetter(event) === "f") {
        event.preventDefault();
        setFindOpen(true);
        if (event.shiftKey) findPrev();
        focusFindInput();
        return;
      }
      if (event.key === "1") changeMode("split");
      if (event.key === "2") changeMode("unified");
      if (!event.ctrlKey && !event.metaKey && !event.altKey) {
        const key = shortcutLetter(event) ?? "";
        if ((key === "j" || key === "k") && result?.navigation) {
          event.preventDefault();
          setNavigationError(null);
          clientRef.current?.sendIntent("NavigateCompareDiff", undefined, {
            requestId,
            direction: key === "j" ? "next" : "prev",
          });
          return;
        }
        if (["p", "n", "s", "u", "w", "m", "c"].includes(key)) event.preventDefault();
        if (key === "p") jumpChange(-1);
        if (key === "n") jumpChange(1);
        if (key === "s") changeMode("split");
        if (key === "u") changeMode("unified");
        if (key === "w") setWordWrap((current) => !current);
        if (key === "m") toggleMaximize();
        if (key === "c") closeWindow();
      }
      if (event.key === "Home") {
        event.preventDefault();
        scrollDiffVertically("start");
        return;
      }
      if (event.key === "End") {
        event.preventDefault();
        scrollDiffVertically("end");
        return;
      }
      if (event.key === "PageUp") {
        event.preventDefault();
        scrollDiffVertically("page-up");
        return;
      }
      if (event.key === "PageDown") {
        event.preventDefault();
        scrollDiffVertically("page-down");
        return;
      }
      if (event.key === "ArrowDown") {
        event.preventDefault();
        if (changedBlocks.length <= 1) scrollDiffVertically("line-down");
        else jumpChange(1);
      }
      if (event.key === "ArrowUp") {
        event.preventDefault();
        if (changedBlocks.length <= 1) scrollDiffVertically("line-up");
        else jumpChange(-1);
      }
      if (event.key === "ArrowLeft") {
        event.preventDefault();
        scrollDiffHorizontally(-DIFF_HORIZONTAL_SCROLL_STEP);
      }
      if (event.key === "ArrowRight") {
        event.preventDefault();
        scrollDiffHorizontally(DIFF_HORIZONTAL_SCROLL_STEP);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [changedBlocks.length, findNext, findOpen, findPrev, jumpChange, requestId, result?.navigation, scrollDiffHorizontally, scrollDiffVertically]);

  const colorScheme = resolveColorScheme(colorSchemeId, colorSchemeCatalog);
  const rowCount = result?.rows.length ?? 0;
  const changedCount = useMemo(
    () => result?.rows.filter((row) => row.kind !== "equal").length ?? 0,
    [result],
  );

  const syncSplitScroll = useCallback((source: HTMLDivElement, target: HTMLDivElement | null) => {
    if (!target) return;
    if (splitScrollSourceRef.current && splitScrollSourceRef.current !== source) return;
    splitScrollSourceRef.current = source;
    if (target.scrollLeft !== source.scrollLeft) target.scrollLeft = source.scrollLeft;
    if (target.scrollTop !== source.scrollTop) target.scrollTop = source.scrollTop;
    if (splitScrollReleaseRef.current !== null) {
      cancelAnimationFrame(splitScrollReleaseRef.current);
    }
    splitScrollReleaseRef.current = requestAnimationFrame(() => {
      if (splitScrollSourceRef.current === source) splitScrollSourceRef.current = null;
      splitScrollReleaseRef.current = null;
    });
  }, []);

  const handleSplitWheel = useCallback((event: ReactWheelEvent<HTMLDivElement>, target: HTMLDivElement | null) => {
    if (!target || (event.deltaX === 0 && event.deltaY === 0)) return;
    event.preventDefault();
    const source = event.currentTarget;
    const horizontalInput = event.shiftKey && event.deltaX === 0 ? event.deltaY : event.deltaX;
    const verticalInput = event.shiftKey && event.deltaX === 0 ? 0 : event.deltaY;
    source.scrollBy({
      left: normalizedWheelDelta(horizontalInput, event.deltaMode, source.clientWidth),
      top: normalizedWheelDelta(verticalInput, event.deltaMode, source.clientHeight),
      behavior: "auto",
    });
    syncSplitScroll(source, target);
  }, [syncSplitScroll]);

  useEffect(() => () => {
    if (splitScrollReleaseRef.current !== null) {
      cancelAnimationFrame(splitScrollReleaseRef.current);
    }
  }, []);

  useLayoutEffect(() => {
    if (mode !== "split" || !result) return;
    const body = splitBodyRef.current;
    const leftPane = leftPaneRef.current;
    const rightPane = rightPaneRef.current;
    const leftTable = leftTableRef.current;
    const rightTable = rightTableRef.current;
    if (!body || !leftPane || !rightPane || !leftTable || !rightTable) return;
    if (wordWrap) {
      body.style.removeProperty("--diff-split-content-width");
      return;
    }
    let cancelled = false;

    const measureContentWidth = () => {
      if (cancelled) return;
      body.style.removeProperty("--diff-split-content-width");
      const width = Math.ceil(Math.max(
        leftTable.scrollWidth,
        rightTable.scrollWidth,
        leftPane.clientWidth,
        rightPane.clientWidth,
      ));
      body.style.setProperty("--diff-split-content-width", `${width}px`);
    };

    measureContentWidth();
    window.addEventListener("resize", measureContentWidth);
    void document.fonts?.ready.then(measureContentWidth);
    return () => {
      cancelled = true;
      window.removeEventListener("resize", measureContentWidth);
    };
  }, [mode, result, wordWrap]);

  useLayoutEffect(() => {
    if (mode !== "split" || !result) return;
    const leftRows = Array.from(leftTableRef.current?.rows ?? []);
    const rightRows = Array.from(rightTableRef.current?.rows ?? []);
    const clearRowHeights = () => {
      leftRows.forEach((row) => row.style.removeProperty("height"));
      rightRows.forEach((row) => row.style.removeProperty("height"));
    };
    clearRowHeights();
    if (!wordWrap) return;

    let frame: number | null = null;
    let cancelled = false;
    const alignRowHeights = () => {
      clearRowHeights();
      leftRows.forEach((leftRow, index) => {
        const rightRow = rightRows[index];
        if (!rightRow) return;
        const height = Math.max(leftRow.getBoundingClientRect().height, rightRow.getBoundingClientRect().height);
        leftRow.style.height = `${height}px`;
        rightRow.style.height = `${height}px`;
      });
    };
    const scheduleAlignment = () => {
      if (cancelled) return;
      if (frame !== null) cancelAnimationFrame(frame);
      frame = requestAnimationFrame(alignRowHeights);
    };

    scheduleAlignment();
    window.addEventListener("resize", scheduleAlignment);
    void document.fonts?.ready.then(scheduleAlignment);
    return () => {
      cancelled = true;
      if (frame !== null) cancelAnimationFrame(frame);
      window.removeEventListener("resize", scheduleAlignment);
      clearRowHeights();
    };
  }, [mode, result, wordWrap]);

  const renderSplitRows = (side: "left" | "right") => result?.rows.map((row, index) => {
    const blockIndex = changeBlockByRow.get(index);
    const active = blockIndex !== undefined && blockIndex === activeChangeIndex;
    const activeBlockStart = active && changeBlockByRow.get(index - 1) !== blockIndex;
    const activeBlockEnd = active && changeBlockByRow.get(index + 1) !== blockIndex;
    return (
      <tr
        key={index}
        className={diffRowClassName(row.kind, active, activeBlockStart, activeBlockEnd)}
        data-diff-row={index}
        data-diff-side={side}
      >
        <td className="diff-table__line">{side === "left" ? row.leftLine ?? "" : row.rightLine ?? ""}</td>
        <td className="diff-table__code">{findCell(index, side, side === "left" ? row.leftText : row.rightText)}</td>
      </tr>
    );
  });

  return (
    <div
      className={wordWrap ? "diff-viewer diff-viewer--wrap" : "diff-viewer"}
      data-testid="diff-viewer"
      data-color-scheme={colorScheme.id}
      data-color-scheme-base={colorScheme.base}
      style={{ colorScheme: colorScheme.mode }}
    >
      <CustomSchemeStyles catalog={colorSchemeCatalog} />
      <header className="diff-viewer__toolbar">
        <div className="diff-viewer__titles">
          <div className="diff-viewer__title">Compare</div>
          {result && (
            <div className="diff-viewer__subtitle">
              {shortPath(result.left.path)} <span>vs</span> {shortPath(result.right.path)}
            </div>
          )}
        </div>
        <div className="diff-viewer__actions">
          <div className="diff-viewer__jump" aria-label="Change navigation">
            <button
              className="diff-viewer__jump-btn"
              type="button"
              onClick={() => jumpChange(-1)}
              disabled={changedBlocks.length === 0}
              aria-label="Previous change"
              title="Previous change (P / Up)"
            >
              <IconChevronUp size={16} aria-hidden />
            </button>
            <span className="diff-viewer__jump-count">
              {changedBlocks.length === 0 ? "0/0" : `${activeChangeIndex + 1}/${changedBlocks.length}`}
            </span>
            <button
              className="diff-viewer__jump-btn"
              type="button"
              onClick={() => jumpChange(1)}
              disabled={changedBlocks.length === 0}
              aria-label="Next change"
              title="Next change (N / Down)"
            >
              <IconChevronDown size={16} aria-hidden />
            </button>
          </div>
          <div className="diff-viewer__segmented" role="group" aria-label="Diff view mode">
            <button
              className={mode === "split" ? "diff-viewer__segmented-btn diff-viewer__segmented-btn--active" : "diff-viewer__segmented-btn"}
              type="button"
              onClick={() => changeMode("split")}
              aria-label="Side by side view"
              title="Side by side (S / 1)"
            >
              <IconColumns2 size={16} aria-hidden />
            </button>
            <button
              className={mode === "unified" ? "diff-viewer__segmented-btn diff-viewer__segmented-btn--active" : "diff-viewer__segmented-btn"}
              type="button"
              onClick={() => changeMode("unified")}
              aria-label="Unified view"
              title="Unified (U / 2)"
            >
              <IconLayoutRows size={16} aria-hidden />
            </button>
          </div>
          <button
            className={wordWrap ? "diff-viewer__toggle diff-viewer__toggle--active" : "diff-viewer__toggle"}
            type="button"
            aria-pressed={wordWrap}
            aria-label="Toggle word wrap"
            title="Toggle word wrap (W)"
            onClick={() => setWordWrap((current) => !current)}
          >
            <IconTextWrap size={16} aria-hidden />
          </button>
          <button className="diff-viewer__toggle" type="button" aria-label="Toggle maximize" title="Toggle maximize (M)" onClick={toggleMaximize}>
            <IconArrowsMaximize size={16} aria-hidden />
          </button>
          <button className="diff-viewer__close" type="button" aria-label="Close compare window" title="Close (C / Esc)" onClick={closeWindow}>
            <IconX size={16} aria-hidden />
          </button>
        </div>
      </header>

      {loading && <main className="diff-viewer__status">Loading diff…</main>}
      {error && <main className="diff-viewer__status diff-viewer__status--error">{error}</main>}
      {result && (
        <>
          <div className="diff-viewer__meta">
            <span>{result.identical ? "No differences" : `${changedCount} changed rows`}</span>
            <span>{rowCount} total rows</span>
            {result.navigation && (
              <span>{result.navigation.currentIndex + 1}/{result.navigation.total} changed files · J/K next/prev file</span>
            )}
            {navigationError && <span className="diff-viewer__meta-error">{navigationError}</span>}
          </div>
          {mode === "split" ? (
            <main ref={splitBodyRef} className="diff-viewer__body diff-viewer__body--split">
              <div className="diff-viewer__file-header">
                <span>{result.left.name}</span>
                <span>{result.right.name}</span>
              </div>
              <div className="diff-viewer__split-panes">
                <div
                  ref={leftPaneRef}
                  className="diff-viewer__split-pane"
                  data-testid="diff-split-left"
                  onWheel={(event) => handleSplitWheel(event, rightPaneRef.current)}
                  onScroll={(event) => syncSplitScroll(event.currentTarget, rightPaneRef.current)}
                >
                  <table ref={leftTableRef} className="diff-table diff-table--split">
                    <tbody>{renderSplitRows("left")}</tbody>
                  </table>
                </div>
                <div
                  ref={rightPaneRef}
                  className="diff-viewer__split-pane diff-viewer__split-pane--right"
                  data-testid="diff-split-right"
                  onWheel={(event) => handleSplitWheel(event, leftPaneRef.current)}
                  onScroll={(event) => syncSplitScroll(event.currentTarget, leftPaneRef.current)}
                >
                  <table ref={rightTableRef} className="diff-table diff-table--split">
                    <tbody>{renderSplitRows("right")}</tbody>
                  </table>
                </div>
              </div>
            </main>
          ) : (
            <main ref={unifiedBodyRef} className="diff-viewer__body">
              <table className="diff-table diff-table--unified">
                <tbody>
                  {result.rows.map((row, index) => {
                    const prefix = row.kind === "insert" ? "+" : row.kind === "delete" ? "-" : " ";
                    const text = row.kind === "insert" ? row.rightText : row.leftText;
                    const blockIndex = changeBlockByRow.get(index);
                    const active = blockIndex !== undefined && blockIndex === activeChangeIndex;
                    const activeBlockStart = active && changeBlockByRow.get(index - 1) !== blockIndex;
                    const activeBlockEnd = active && changeBlockByRow.get(index + 1) !== blockIndex;
                    return (
                      <tr
                        key={index}
                        className={diffRowClassName(row.kind, active, activeBlockStart, activeBlockEnd)}
                        data-diff-row={index}
                      >
                        <td className="diff-table__line">{row.leftLine ?? ""}</td>
                        <td className="diff-table__line">{row.rightLine ?? ""}</td>
                        <td className="diff-table__prefix">{prefix}</td>
                        <td className="diff-table__code">{findCell(index, "unified", text)}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </main>
          )}
        </>
      )}
      {findOpen && result && (
        <FindBar
          query={findQuery}
          onQueryChange={(value) => { setFindQuery(value); setFindIdx(0); }}
          label={findLabel}
          onPrev={findPrev}
          onNext={findNext}
          onClose={() => setFindOpen(false)}
          history={findHistory}
          returnRef={findReturnRef}
        />
      )}
    </div>
  );
}
