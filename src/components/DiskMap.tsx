import { useDiskCanvas } from "./useDiskCanvas";
import { stepNumberInputOnWheel } from "../utils/numberInputWheel";
import { IconChevronLeft, IconChevronRight, IconX } from "@tabler/icons-react";
import { hierarchy, treemap, type HierarchyRectangularNode } from "d3-hierarchy";
import { useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type Ref } from "react";
import { category, color, diskPercent, groupCategory, DiskStrip } from "./DiskDetails";
import type { DiskPage, DiskView, VFSEntry } from "../ws/types";

interface Tile {
  name: string;
  size: number;
  index: number;
  children?: Tile[];
}

type Rect = HierarchyRectangularNode<Tile>;
export type MapNavigation = { controls: () => void; move: (key: string) => void };

function layout(entries: VFSEntry[], offset: number, view?: DiskView) {
  const children: Tile[] = [];
  const indices = view?.order.length ? view.order : entries.map((_, i) => i);
  for (const index of indices) {
    const entry = entries[index] ?? view?.groups[index - entries.length];
    if (!entry) continue;
    if (!entry.size) continue;
    children.push({ name: entry.name, size: entry.size, index: index + offset });
  }
  const root = hierarchy<Tile>({ name: "", size: 0, index: -1, children }).sum(d => d.size);
  return treemap<Tile>().size([1000, 400])(root).children ?? [];
}

// Prefer a shared edge crossing the cursor tile's midpoint, then the closest
// part of that edge. Use world coordinates so zoom never changes neighbors.
function neighbor(tiles: Rect[], from: Rect, key: string) {
  const horizontal = key === "ArrowLeft" || key === "ArrowRight";
  const forward = key === "ArrowRight" || key === "ArrowDown";
  const axis = (r: Rect) => horizontal ? [r.x0, r.x1, r.y0, r.y1] : [r.y0, r.y1, r.x0, r.x1];
  const [start, end, low, high] = axis(from);
  const mid = (low + high) / 2;
  let best = Infinity;
  let index: number | undefined;
  for (const tile of tiles) {
    if (tile === from || tile.data.index < 0) continue;
    const [a, b, lo, hi] = axis(tile);
    const gap = forward ? a - end : start - b;
    if (gap < -1e-9 || hi <= low || lo >= high) continue;
    const distance = gap + Math.max(lo - mid, mid - hi, 0);
    if (distance < best) {
      best = distance;
      index = tile.data.index;
    }
  }
  return index;
}

export function DiskMap({ view, page, jump, change, focus, navigation, goToKey, entries, offset, total, loading, cursor, format, select, open, onClose, closeKey }: {
  view?: DiskView;
  page?: DiskPage;
  jump: (index: number) => void;
  change: (args: { mode?: string; group?: string; up?: boolean }) => void;
  focus: () => void;
  onClose: () => void;
  closeKey?: string;
  navigation: Ref<MapNavigation>;
  goToKey: string;
  entries: VFSEntry[];
  offset: number;
  total: number;
  loading: boolean;
  cursor: number;
  format: (size: number) => string;
  select: (index: number) => void;
  open: (entry: VFSEntry) => void;
}) {
  const tiles = useMemo(() => layout(entries, offset, view), [entries, offset, view]);
  const [draft, setDraft] = useState<string>();
  const pages = page && view ? Math.ceil(view.count / page.size) : 0;
  const controls = useRef<HTMLSelectElement>(null);
  const [selectedType, setHighlight] = useState("");
  const highlight = view?.mix[selectedType] !== undefined ? selectedType : "";
  const [split, setSplit] = useState(60);
  const current = tiles.find(tile => tile.data.index === cursor);
  useImperativeHandle(navigation, () => ({
    controls: () => controls.current?.focus(),
    move(key) {
      const index = current && neighbor(tiles, current, key);
      if (index !== undefined) select(index);
      else if (key === "ArrowDown" || key === "ArrowUp") {
        // Reach zero-byte rows and entries outside the window.
        const delta = key === "ArrowDown" ? 1 : -1;
        const next = view?.order.length ? view.order[view.order.indexOf(cursor) + delta] : cursor + delta;
        if (next >= 0) select(next);
      }
    },
  }));
  const map = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  useLayoutEffect(() => {
    const observer = new ResizeObserver(([entry]) => setSize(entry.contentRect));
    observer.observe(map.current!);
    return () => observer.disconnect();
  }, []);
  const { canvas, zoom } = useDiskCanvas(tiles, current, size, loading, page?.index);
  return <>
    <div ref={map} className="disk-map" style={{ flexGrow: split / (100 - split) }} data-testid="disk-map" role="group" aria-label="Disk usage by size" data-zoomed={!!zoom}>
      {loading ? "Measuring folders…" : !tiles.length ? "No measured bytes" : <>
        <canvas ref={canvas} aria-hidden="true" />
        {tiles.map(({ data }) => {
          const { index, name, size } = data;
          const entry = entries[index - offset];
          const group = view?.groups[index - entries.length];
          const kind = entry ? category(entry) : group ? groupCategory(group) : "Other";
          const label = (group ? "▸ " : "") + name + (entry?.kind === "directory" ? "/" : "");
          const detail = (group ? group.count.toLocaleString() + " items · " : "") + format(size) + " · " + diskPercent(size / total * 100);
          return <button key={index} type="button" tabIndex={-1} disabled={!entry && !group}
            data-category={kind} data-dim={!!highlight && !(group ? group.mix[highlight] : kind === highlight)}
            className="disk-tile" data-kind={entry?.kind} data-testid="disk-tile"
            aria-current={cursor === index} title={label + " · " + detail}
            onMouseDown={e => e.preventDefault()} onClick={() => select(index)} onDoubleClick={() => group ? change({ group: name }) : open(entry)}>
            <strong>{label}</strong><span>{detail}</span>{group && <DiskStrip mix={group.mix} />}
          </button>;
        })}
      </>}
    </div>
    <div className="disk-controls" onKeyDown={e => {
      e.stopPropagation();
      if (e.key === "Escape") { e.preventDefault(); focus(); }
    }}>
      <div role="separator" aria-label="Map height" aria-orientation="horizontal" tabIndex={0}
        aria-valuenow={split} aria-valuemin={20} aria-valuemax={80} className="disk-divider"
        onKeyDown={e => {
          if (e.key === "ArrowUp" || e.key === "ArrowDown") {
            e.preventDefault();
            setSplit(Math.min(80, Math.max(20, split + (e.key === "ArrowUp" ? -5 : 5))));
          }
        }}
        onPointerDown={e => { e.preventDefault(); e.currentTarget.setPointerCapture(e.pointerId); }}
        onPointerMove={e => {
          if (!e.currentTarget.hasPointerCapture(e.pointerId) || !map.current) return;
          const rect = map.current.getBoundingClientRect();
          const list = e.currentTarget.closest(".panel")?.querySelector(".panel__list");
          const height = rect.height + (list?.clientHeight ?? 0);
          setSplit(Math.min(80, Math.max(20, Math.round(100 * (e.clientY - rect.top) / height))));
        }} />
      {page && view && <div className="disk-pagination" data-testid="disk-pagination">
        <button type="button" title="Previous page (Alt+PageUp)" aria-label="Previous page" aria-keyshortcuts="Alt+PageUp"
          data-testid="disk-prev" disabled={page.index === 0} onMouseDown={e => e.preventDefault()}
          onClick={() => jump(page.index - 1)}><IconChevronLeft size={15} aria-hidden /></button>
        <label>Page <input type="number" min={1} max={pages} step={1} aria-label="Map page" data-testid="disk-page"
          value={draft ?? page.index + 1} onChange={e => setDraft(e.target.value)}
          placeholder={String(page.index + 1)} onWheel={stepNumberInputOnWheel}
          onFocus={() => setDraft("")} onBlur={() => setDraft(undefined)}
          onKeyDown={e => {
            if (e.defaultPrevented || e.key !== "Enter") return;
            e.preventDefault();
            if (!e.currentTarget.validity.valid || !e.currentTarget.value) return;
            jump(e.currentTarget.valueAsNumber - 1);
          }} /> / {pages}</label>
        <button type="button" title="Next page (Alt+PageDown)" aria-label="Next page" aria-keyshortcuts="Alt+PageDown"
          data-testid="disk-next" disabled={page.index + 1 === pages} onMouseDown={e => e.preventDefault()}
          onClick={() => jump(page.index + 1)}><IconChevronRight size={15} aria-hidden /></button>
        <span aria-live="polite">{(offset + 1).toLocaleString()}–{(offset + entries.length).toLocaleString()} of {view.count.toLocaleString()}</span>
        <span>{format(page.bytes)} / {format(total)}</span>
      </div>}
      <div className="disk-legend">
        <select ref={controls} aria-label="Group by" aria-keyshortcuts="Alt+G" title="Group by (Alt+G)" data-testid="disk-mode"
          value={view?.mode || "auto"} onChange={e => { change({ mode: e.target.value }); focus(); }}>
          <option value="auto">Auto</option><option value="date">By date</option>
          <option value="type">By type</option><option value="flat">Flat</option>
        </select>
        {view?.trail.length ? <button onClick={() => { change({ up: true }); focus(); }}>↑ {view.trail.join(" › ")}</button> : null}
        {Object.entries(view?.mix ?? {}).sort((a,b) => b[1]-a[1]).map(([kind, bytes]) =>
          <button key={kind} aria-pressed={highlight === kind} onMouseDown={e => e.preventDefault()} onClick={() => setHighlight(highlight === kind ? "" : kind)}>
            <i style={{ background: color(kind) }} />{kind} {format(bytes)} · {diskPercent(total ? bytes * 100 / total : 0)}
          </button>)}
      </div>
    </div>
    <div className="disk-caption">
      <span>{zoom ? "Zoomed · " : ""}↔ ↕ Move · Enter Open · Backspace Up · {goToKey} Go to · Alt+G Group</span>
      <button type="button" className="disk-close" data-testid="disk-close" tabIndex={-1}
        title={["Close Disk Space Explorer", closeKey].filter(Boolean).join(" · ")}
        aria-label="Close Disk Space Explorer" onMouseDown={e => e.preventDefault()} onClick={onClose}>
        <IconX size={16} aria-hidden />
      </button>
    </div>
  </>;
}
