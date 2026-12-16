import { useDiskCanvas } from "./useDiskCanvas";
import { IconX } from "@tabler/icons-react";
import { hierarchy, treemap, type HierarchyRectangularNode } from "d3-hierarchy";
import { useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type Ref } from "react";
import type { VFSEntry } from "../ws/types";

interface Tile {
  name: string;
  size: number;
  index: number;
  children?: Tile[];
}

type Rect = HierarchyRectangularNode<Tile>;
export type MapNavigation = { move: (key: string) => void };

function layout(entries: VFSEntry[], offset: number, total: number) {
  const children: Tile[] = [];
  let remaining = total;
  for (const [index, entry] of entries.entries()) {
    if (!entry.size) continue;
    children.push({ name: entry.name, size: entry.size, index: index + offset });
    remaining -= entry.size;
  }
  if (!offset && remaining > 0) children.push({ name: "Other", size: remaining, index: -1 });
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

export function DiskMap({ navigation, goToKey, entries, offset, total, loading, cursor, format, select, open, onClose, closeKey }: {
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
  const tiles = useMemo(() => layout(entries, offset, total), [entries, offset, total]);
  const current = tiles.find(tile => tile.data.index === cursor);
  useImperativeHandle(navigation, () => ({
    move(key) {
      const index = current && neighbor(tiles, current, key);
      if (index !== undefined) select(index);
      else if (key === "ArrowDown" || key === "ArrowUp") {
        // Reach zero-byte rows and entries outside the window.
        const next = cursor + (key === "ArrowDown" ? 1 : -1);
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
  const { canvas, zoom } = useDiskCanvas(tiles, current, size, loading);
  return <>
    <div ref={map} className="disk-map" data-testid="disk-map" role="group" aria-label="Disk usage by size" data-zoomed={!!zoom}>
      {loading ? "Measuring folders…" : !tiles.length ? "No measured bytes" : <>
        <canvas ref={canvas} aria-hidden="true" />
        {tiles.map(({ data }) => {
          const { index, name, size } = data;
          const entry = entries[index - offset];
          const label = name + (entry?.kind === "directory" ? "/" : "");
          const detail = format(size) + " · " + (size / total * 100).toFixed(1) + "%";
          return <button key={index} type="button" tabIndex={-1} disabled={!entry}
            className="disk-tile" data-kind={entry?.kind} data-testid="disk-tile"
            aria-current={cursor === index} title={label + " · " + detail}
            onMouseDown={e => e.preventDefault()} onClick={() => select(index)} onDoubleClick={() => open(entry)}>
            <strong>{label}</strong><span>{detail}</span>
          </button>;
        })}
      </>}
    </div>
    <div className="disk-caption">
      <span>{zoom || offset > 0 ? "Zoomed · " : ""}↔ ↕ Move · Enter Open · Backspace Up · {goToKey} Go to</span>
      <button type="button" className="disk-close" data-testid="disk-close" tabIndex={-1}
        title={["Close Disk Space Explorer", closeKey].filter(Boolean).join(" · ")}
        aria-label="Close Disk Space Explorer" onMouseDown={e => e.preventDefault()} onClick={onClose}>
        <IconX size={16} aria-hidden />
      </button>
    </div>
  </>;
}
