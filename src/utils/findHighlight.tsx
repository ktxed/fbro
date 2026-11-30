import type { ReactNode } from "react";

export interface FindRange {
  start: number;
  end: number;
}

/** Case-insensitive literal scan; returns non-overlapping ranges in `text`. */
export function findLiteralRanges(text: string, query: string): FindRange[] {
  if (!query) return [];
  const lower = text.toLowerCase();
  const q = query.toLowerCase();
  const out: FindRange[] = [];
  let pos = 0;
  let idx: number;
  while ((idx = lower.indexOf(q, pos)) !== -1) {
    out.push({ start: idx, end: idx + q.length });
    pos = idx + q.length;
  }
  return out;
}

/**
 * Wrap `ranges` of `text` in `<mark>`. `activeIdx` is an index into `ranges`
 * (or -1 / out of range for none). Empty text renders a non-breaking space.
 */
export function highlightRanges(text: string, ranges: FindRange[], activeIdx: number): ReactNode {
  if (ranges.length === 0) return text || " ";
  const parts: ReactNode[] = [];
  let pos = 0;
  for (let i = 0; i < ranges.length; i++) {
    const m = ranges[i];
    if (m.start > pos) parts.push(text.slice(pos, m.start));
    parts.push(
      <mark key={m.start} className={`viewer__find-match${i === activeIdx ? " viewer__find-match--active" : ""}`}>
        {text.slice(m.start, m.end)}
      </mark>,
    );
    pos = m.end;
  }
  if (pos < text.length) parts.push(text.slice(pos));
  return parts;
}
