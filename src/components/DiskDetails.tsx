import categories from "../diskCategories.json";
import type { VFSEntry, DiskGroup } from "../ws/types";

const extensions = new Map(Object.entries(categories).flatMap(([kind, list]) =>
  list.split(" ").map(ext => [ext, kind] as const)));

export function category(entry: VFSEntry) {
  if (entry.kind === "directory") return "Folders";
  return (entry.name.includes(".") && extensions.get(entry.name.split(".").pop()!.toLowerCase())) || "Other";
}

export function groupCategory(group: DiskGroup) {
  const kinds = Object.keys(group.mix);
  return kinds.length === 1 ? kinds[0] : "Other";
}

export function color(kind: string) {
  return "var(--disk-" + kind.toLowerCase() + ")";
}

export function DiskStrip({ mix }: Pick<DiskGroup, "mix">) {
  return <i className="disk-strip" aria-hidden>{Object.entries(mix).map(([key, value]) =>
    <i key={key} style={{ flex: value, background: color(key) }} />)}</i>;
}

export function diskPercent(pct: number) {
  return pct > 0 && pct < 0.1 ? "<0.1%" : pct.toFixed(1) + "%";
}

export function DiskSize({ size, total, label, kind }: {
  size?: number; total: number; label: string; kind: string;
}) {
  const pct = total && size ? 100 * size / total : 0;
  return <>
    <span className="panel__size disk-size" data-testid="disk-size">
      <i style={{ width: pct + "%", background: color(kind) }} />{label}
    </span>
    <span className="disk-percent">{size === undefined ? "—" : diskPercent(pct)}</span>
  </>;
}
