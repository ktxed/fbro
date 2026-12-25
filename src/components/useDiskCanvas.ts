import { useLayoutEffect, useRef } from "react";
import { useAppState } from "../store";

type Axis = { origin: number; span: number };
type View = { x: Axis; y: Axis };
type Tile = { x0: number; y0: number; x1: number; y1: number; data: { index: number } };
type Size = { width: number; height: number };

const overview: View = { x: { origin: 0, span: 1000 }, y: { origin: 0, span: 400 } };

function frame(start: number, end: number, extent: number): Axis {
  const span = Math.min(extent, Math.max((end - start) * 4, Number.EPSILON * extent));
  const origin = Math.max(0, Math.min(extent - span, (start + end - span) / 2));
  return { origin, span };
}

// Interpolate magnification logarithmically so very deep zooms don't jump
// on the last frame. Keep the point shared by both views in place.
function between(a: Axis, b: Axis, t: number): Axis {
  if (t >= 1) return b;
  const span = a.span * Math.pow(b.span / a.span, t);
  const progress = a.span === b.span ? t : (span - a.span) / (b.span - a.span);
  return { origin: a.origin + (b.origin - a.origin) * progress, span };
}

function project(value: number, axis: Axis, pixels: number) {
  return Math.min(pixels, Math.max(0, (value - axis.origin) / axis.span * pixels));
}

function palette(canvas: HTMLCanvasElement) {
  const style = getComputedStyle(canvas);
  const token = (name: string) => style.getPropertyValue(name).trim();
  return {
    category: (name: string) => token("--disk-" + name.toLowerCase()),
    other: token("--text-muted"), selected: token("--bg-cursor-focused"),
    light: token("--text-info"),
  };
}

function paintTile(ctx: CanvasRenderingContext2D, colors: ReturnType<typeof palette>,
  kind: string | undefined, active: boolean, x: number, y: number, width: number, height: number) {
  const tint = kind ? colors.category(kind) : colors.other;
  const w = width - 2, h = height - 2;
  if (w < 1 || h < 1) return;
  ctx.beginPath();
  if (ctx.roundRect) ctx.roundRect(x + 1, y + 1, w, h, Math.min(6, w / 6, h / 6));
  else ctx.rect(x + 1, y + 1, w, h);
  ctx.fillStyle = tint;
  ctx.globalAlpha = active ? 0.65 : 0.46;
  ctx.fill();

  if (active) {
    const gradient = ctx.createLinearGradient(x, y, x + w * 0.45, y + h);
    gradient.addColorStop(0, colors.light);
    gradient.addColorStop(1, colors.selected);
    ctx.fillStyle = gradient;
    ctx.globalAlpha = 0.08;
    ctx.fill();
  }
  ctx.strokeStyle = active ? colors.light : tint;
  ctx.lineWidth = active ? 2 : 1;
  ctx.globalAlpha = active ? 0.95 : 0.42;
  ctx.stroke();
  ctx.globalAlpha = 1;
}

// Canvas paints the surfaces. Native buttons keep text, pointer targets and
// accessible names aligned with the exact same clipped rectangles each frame.
export function useDiskCanvas(tiles: Tile[], current: Tile | undefined, size: Size, loading: boolean, page?: number) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const view = useRef(overview);
  const { activeColorScheme, colorSchemes } = useAppState().settings.general;
  const lastPage = useRef(page);
  const zoom = !!current && (page === undefined || current !== tiles[0]) && size.width > 0 && size.height > 0 && (
    (current.x1 - current.x0) * size.width / 1000 < 38 ||
    (current.y1 - current.y0) * size.height / 400 < 24
  );

  useLayoutEffect(() => {
    const surface = canvas.current;
    if (!surface || loading || !tiles.length || !size.width || !size.height) {
      view.current = overview;
      return;
    }
    const ctx = surface.getContext("2d");
    const colors = palette(surface);
    const buttons = surface.parentElement!.querySelectorAll<HTMLButtonElement>(".disk-tile");
    const { width, height } = size;
    const ratio = window.devicePixelRatio || 1;
    const start = lastPage.current === page ? view.current : overview;
    lastPage.current = page;
    const end = zoom && current ? {
      x: frame(current.x0, current.x1, 1000),
      y: frame(current.y0, current.y1, 400),
    } : overview;
    const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
    const moving = (["x", "y"] as const).some(k =>
      start[k].origin !== end[k].origin || start[k].span !== end[k].span);
    let animation = 0;
    const began = performance.now();

    function draw(now: number) {
      const elapsed = moving && !motion.matches ? Math.min(1, Math.max(0, now - began) / 280) : 1;
      const t = elapsed * elapsed * (3 - 2 * elapsed);
      const x = between(start.x, end.x, t), y = between(start.y, end.y, t);
      view.current = { x, y };
      if (ctx) {
        ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
        ctx.clearRect(0, 0, width, height);
      }
      for (let i = 0; i < tiles.length; i++) {
        const tile = tiles[i], button = buttons[i];
        const left = project(tile.x0, x, width), top = project(tile.y0, y, height);
        const w = project(tile.x1, x, width) - left, h = project(tile.y1, y, height) - top;
        const visible = w > 0 && h > 0;
        if (button.hidden !== !visible) button.hidden = !visible;
        if (!visible) continue;
        const active = tile === current;
        button.style.left = left + "px";
        button.style.top = top + "px";
        button.style.width = w + "px";
        button.style.height = h + "px";
        if (ctx) paintTile(ctx, colors, button.dataset.category, active, left, top, w, h);
      }
      if (elapsed < 1) animation = requestAnimationFrame(draw);
    }

    if (ctx) {
      if (surface.width !== Math.round(width * ratio)) surface.width = Math.round(width * ratio);
      if (surface.height !== Math.round(height * ratio)) surface.height = Math.round(height * ratio);
    }
    surface.dataset.painted = String(!!ctx);
    draw(began);
    return () => cancelAnimationFrame(animation);
  }, [tiles, size, current, zoom, loading, page, activeColorScheme, colorSchemes]);

  return { canvas, zoom };
}
