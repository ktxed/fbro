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

// Keep enough context to see adjacent tiles. Clip in world coordinates before
// converting to CSS so even a one-byte file beside a huge folder stays usable.
function viewport(start: number, end: number, extent: number) {
  const span = Math.min(extent, Math.max((end - start) * 4, Number.EPSILON * extent));
  const origin = Math.max(0, Math.min(extent - span, (start + end - span) / 2));
  return (value: number) => Math.max(0, Math.min(100, (value - origin) / span * 100));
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
  // Measure the unzoomed tile so zooming cannot toggle itself off. The name
  // disappears below 36 × 22 CSS pixels inside the two 1px borders.
  const zoom = current && size.width > 0 && size.height > 0 && (
    (current.x1 - current.x0) * size.width / 1000 < 38 ||
    (current.y1 - current.y0) * size.height / 400 < 24
  );
  const x = zoom ? viewport(current.x0, current.x1, 1000) : (n: number) => n / 10;
  const y = zoom ? viewport(current.y0, current.y1, 400) : (n: number) => n / 4;
  return <>
    <div ref={map} className="disk-map" data-testid="disk-map" role="group" aria-label="Disk usage by size" data-zoomed={!!zoom}>
      {loading ? "Measuring folders…" : !tiles.length ? "No measured bytes" : tiles.map(({ data, x0, x1, y0, y1 }) => {
        const left = x(x0), top = y(y0), width = x(x1) - left, height = y(y1) - top;
        if (width <= 0 || height <= 0) return null;
        const { index, name, size } = data;
        const entry = entries[index - offset];
        const label = name + (entry?.kind === "directory" ? "/" : "");
        const detail = format(size) + " · " + (size / total * 100).toFixed(1) + "%";
        return <button key={index} type="button" tabIndex={-1} disabled={!entry}
          className="disk-tile" data-kind={entry?.kind} data-testid="disk-tile"
          aria-current={cursor === index} title={label + " · " + detail}
          style={{ left: left + "%", top: top + "%", width: width + "%", height: height + "%" }}
          onMouseDown={e => e.preventDefault()} onClick={() => select(index)} onDoubleClick={() => open(entry)}>
          <strong>{label}</strong><span>{detail}</span>
        </button>;
      })}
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
