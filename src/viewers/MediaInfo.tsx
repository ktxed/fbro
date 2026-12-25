import { useMemo, useRef, useState, useEffect } from "react";
import { CopyButton } from "../components/CopyButton";
import { MnemonicLabel } from "../components/MnemonicLabel";
import { useFocusReturn } from "../hooks/useFocusReturn";
import type { ViewerMetadataResult } from "../ws/types";
import type { WsClient } from "../ws/client";

type Tag = ViewerMetadataResult["entries"][number];

function group({ directory, name }: Tag) {
  if (directory.endsWith(".gps") || /^gps/i.test(name)) return "GPS";
  if (/Date|TimeOriginal|OffsetTime/.test(name)) return "Date & Time";
  if (/Make|Model|Lens|Serial|Software|Camera/.test(name)) return "Camera";
  if (/Exposure|FNumber|ISO|Aperture|Focal|Flash|Metering|WhiteBalance|Shutter/.test(name)) return "Exposure";
  if (directory === "track") return "Video";
  if (/Image|Pixel|Color|Resolution|Orientation|Compression|Bits/.test(name)) return "Image";
  return "Other";
}

function summary({ entries, gps }: ViewerMetadataResult) {
  const values = new Map(entries.filter(t => t.directory === "track" || t.directory.startsWith("ifd0."))
    .map(t => [t.name, t.value]));
  const get = (key: string) => values.get(key) || "";
  const decimal = (key: string) => {
    const raw = get(key);
    const [n, d = 1] = raw.split(" ")[0].split("/").map(Number);
    return raw && d && Number.isFinite(n / d) ? String(Number((n / d).toFixed(2))) : "";
  };
  const make = get("Make"), model = get("Model");
  const camera = model.toLowerCase().startsWith(make.toLowerCase()) ? model : [make, model].filter(Boolean).join(" ");
  const focal = decimal("FocalLength"), aperture = decimal("FNumber");
  const shutter = get("ExposureTime").split(" ")[0], iso = get("ISOSpeedRatings");
  const settings = [focal && focal + " mm", aperture && "f/" + aperture, shutter && shutter + " s", iso && "ISO " + iso];
  const width = get("ExifImageWidth") || get("ImageWidth") || get("Width");
  const height = get("ExifImageHeight") || get("ImageHeight") || get("Height");
  const duration = Number(get("DurationMs")) / 1000;
  const coordinate = (v: number, positive: string, negative: string) => Math.abs(v).toFixed(5) + "° " + (v < 0 ? negative : positive);
  return {
    camera, lens: get("LensModel"), settings: settings.filter(Boolean).join("  "),
    rows: [
      ["Taken", get("DateTimeOriginal") || get("CreateDate")],
      ["Size", width && height && width + " × " + height + (get("DurationMs") ? "" : " · " + (+width * +height / 1e6).toFixed(1) + " MP")],
      ["Duration", get("DurationMs") && [duration / 3600, duration / 60 % 60, duration % 60].map(n => String(Math.floor(n)).padStart(2, "0")).join(":")],
      ["GPS", gps && coordinate(gps[0], "N", "S") + ", " + coordinate(gps[1], "E", "W")],
    ].filter(row => row[1]),
  };
}

export function MediaInfo({ client, sourceId, path, filename, advanced, toggle, quick }: {
  client: WsClient | null; sourceId: string; path: string; filename: string; advanced: boolean; toggle: () => void; quick: boolean;
}) {
  const [data, setData] = useState<ViewerMetadataResult | null>(null);
  useEffect(() => {
    if (!client) return;
    const requestId = crypto.randomUUID();
    const unsubscribe = client.subscribeMessages(message => {
      if (message.type === "ViewerMetadataResult" && message.requestId === requestId) setData(message);
    });
    client.sendIntent("GetViewerMetadata", undefined, { requestId, sourceId, path });
    return unsubscribe;
  }, [client, sourceId, path]);
  const [expired, setExpired] = useState(false);
  useEffect(() => {
    if (!data || data.entries.length) return;
    const timer = setTimeout(() => setExpired(true), 2500);
    return () => clearTimeout(timer);
  }, [data]);
  const restore = useFocusReturn();
  const [feedback, setFeedback] = useState("");
  const scroll = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!feedback) return;
    const timer = setTimeout(() => setFeedback(""), 1800);
    return () => clearTimeout(timer);
  }, [feedback]);
  useEffect(() => { if (scroll.current) scroll.current.scrollTop = 0; }, [advanced]);
  const { groups, text, info } = useMemo(() => {
    const sections = new Map<string, Tag[]>();
    for (const tag of data?.entries ?? []) {
      const key = group(tag);
      if (!sections.has(key)) sections.set(key, []);
      sections.get(key)!.push(tag);
    }
    const order = ["Camera", "Exposure", "Image", "Date & Time", "GPS", "Video", "Other"];
    const groups = Array.from(sections).sort(([a], [b]) => order.indexOf(a) - order.indexOf(b));
    const text = [filename, ...groups.map(([name, tags]) => "[" + name + "]\n" +
      tags.map(t => t.directory + "." + t.name + ": " + t.value).join("\n"))].join("\n\n");
    return { groups, text, info: data && summary(data) };
  }, [data, filename]);

  if (expired) return null;
  return <aside ref={restore} className={"media-info" + (advanced ? " media-info--advanced" : "")}
    data-testid="media-info" aria-label="Media information">
    {!info || !groups.length ? <span role="status">{data ? data.error || "No metadata available" : "Reading metadata…"}</span> :
      <>
        <div className="media-info__scroll" tabIndex={0} ref={scroll}>
          {info.camera && <strong>{info.camera}</strong>}
          {info.lens && <div>{info.lens}</div>}
          {advanced ? groups.map(([name, tags]) => <section key={name}>
            <strong>{name}</strong>
            <dl>{tags.map(t => <div key={t.directory + "." + t.name}>
              <dt title={t.directory}>{t.name}</dt><dd>{t.value}</dd>
            </div>)}</dl>
          </section>) : <>
            {info.settings && <strong>{info.settings}</strong>}
            <dl>{info.rows.map(([label, value]) => <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}</dl>
            {!info.rows.length && !info.camera && !info.lens && !info.settings && <span>{data?.entries.length} metadata fields</span>}
          </>}
        </div>
        <div className="media-info__actions">
          <button type="button" className="viewer__mode-btn" onClick={toggle} aria-expanded={advanced}
            aria-keyshortcuts="A" data-testid="metadata-expand">
            {advanced ? <>Show less <kbd>A</kbd></> : <span><MnemonicLabel text="Show all" mnemonic="a" /></span>}
          </button>
          <CopyButton className="viewer__mode-btn" text={text} what="metadata" aria-keyshortcuts="C"
            data-testid="metadata-copy" onCopied={ok => { if (!quick) setFeedback(ok ? "Copied" : "Copy failed"); }}>
            <span role="status">{feedback || <MnemonicLabel text="Copy all" mnemonic="c" />}</span>
          </CopyButton>
        </div>
      </>}
  </aside>;
}
