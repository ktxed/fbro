import type { FileOpProgress } from "../ws/types";

export function jobProgressPercent(p?: FileOpProgress): number | undefined {
  if (!p) return undefined;
  const raw = p.totalBytesTotal > 0
    ? 100 * p.totalBytesCopied / p.totalBytesTotal
    : p.overallPercent ?? (p.totalFiles > 0
      ? 100 * p.completedFiles / p.totalFiles
      : undefined);
  if (raw === undefined || !Number.isFinite(raw)) return undefined;
  return Math.max(0, Math.min(100, Math.round(raw)));
}
