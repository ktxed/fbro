import { useEffect, useImperativeHandle, useLayoutEffect, useRef, useState, type Ref } from "react";
import Map from "ol/Map";
import View from "ol/View";
import LayerGroup from "ol/layer/Group";
import { defaults } from "ol/interaction/defaults";
import { boundingExtent } from "ol/extent";
import { getPointResolution } from "ol/proj";
import { apply } from "ol-mapbox-style";
import "ol/ol.css";
import type { PanelState } from "../ws/types";
import type { WsClient } from "../ws/client";
import { useAppState } from "../store";
import { resolveColorScheme } from "../theme/colorSchemes";
import { EntryThumb } from "./EntryThumb";
import { formatPrimaryBinding } from "../commands/interactive";
import { IconLayoutGrid, IconList, IconMaximize, IconPlayerPause, IconPlayerPlay, IconX } from "@tabler/icons-react";

type Group = NonNullable<PanelState["geoGroups"]>[number];
type Member = Group[number];
export type GeoNavigation = {
  centerListingItem: (index: number) => void;
  key: (key: string, shift: boolean, pan: boolean) => boolean;
};
type Props = {
  panel: PanelState;
  client: WsClient;
  navigation: Ref<GeoNavigation>;
  thumb: (name: string) => string | null;
  focus: () => void;
  close: () => void;
};
const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
const SLIDE_INTERVAL_MS = 5000;

function Pin({ group, current, paused, dim, thumb, open, drill }: {
  group: Group; current: number; paused: boolean; dim: boolean; thumb: Props["thumb"];
  open: (item: Member) => void; drill: () => void;
}) {
  const [hover, setHover] = useState(false);
  const [fading, setFading] = useState(false);
  const [frame, setFrame] = useState(Math.max(0, current));
  const shown = group[frame % group.length];
  useLayoutEffect(() => {
    if (current >= 0) setFrame(current);
  }, [current, group]);
  useEffect(() => {
    setFading(false);
    if (group.length < 2 || paused || hover) return;
    let swap: number | undefined;
    const timer = window.setInterval(() => {
      if (document.hidden) return;
      setFading(true);
      swap = window.setTimeout(() => {
        setFrame(n => (n + 1) % group.length);
        setFading(false);
      }, reduced() ? 0 : 280);
    }, SLIDE_INTERVAL_MS);
    return () => { clearInterval(timer); clearTimeout(swap); };
  }, [group, paused, hover, current]);
  const url = thumb(shown[1]);
  return <div className="geo-pin" data-dim={dim} data-current={current >= 0} data-fading={fading}
    onPointerEnter={() => setHover(true)} onPointerLeave={() => setHover(false)}>
    <button className="geo-photo" tabIndex={-1} title={shown[1]} aria-label={shown[1]}
      data-testid="geo-photo" onClick={() => open(shown)}>
      <EntryThumb key={shown[1]} entry={{ name: shown[1], kind: "file" }} thumbUrl={url && url + "&foreground=1"} />
    </button>
    {group.length > 1 && <button className="geo-badge" tabIndex={-1} onClick={drill}
      data-testid="geo-badge" title={`Explore ${group.length} files`}>{group.length > 99 ? "99+" : group.length}</button>}
  </div>;
}

export default function GeoMap({ panel, client, navigation, thumb, focus, close }: Props) {
  const { settings: { general }, commands } = useAppState();
  const dark = resolveColorScheme(general.activeColorScheme, general.colorSchemes).mode === "dark";
  const style = general.geoMapStyle || "https://tiles.openfreemap.org/styles/" + (dark ? "dark" : "positron");
  const target = useRef<HTMLDivElement>(null);
  const pins = useRef<HTMLDivElement>(null);
  const map = useRef<Map | null>(null);
  const history = useRef<{ center: number[]; zoom: number }[]>([]);
  const [only, setOnly] = useState<string>();
  const [paused, setPaused] = useState(reduced);
  const [failed, setFailed] = useState(false);
  const groups = panel.geoGroups ?? [];
  const currentIndices = groups.map(group => group.findIndex(m => m[0] === panel.cursor));
  const pending = useRef<string | undefined>(undefined);
  const fitted = useRef(false);
  const duration = reduced() ? 0 : 420;
  const { panelId, panelEpoch, geoBounds } = panel;
  const send = (name: string, args: Record<string, unknown>) => client.sendIntent(name, panelId, { ...args, panelEpoch });
  function report() {
    const m = map.current;
    if (!m || !geoBounds || !m.getSize()?.every(Boolean)) return;
    const v = m.getView();
    if (target.current) target.current.dataset.zoom = String(v.getZoom());
    send("SetGeoViewport", { extent: v.calculateExtent(m.getSize()), resolution: v.getResolution(), only, focus: pending.current });
    pending.current = undefined;
  }
  function position() {
    const m = map.current;
    if (!m || !pins.current) return;
    const [w,h] = m.getSize() ?? [0,0];
    groups.forEach((g,i) => {
      const p = m.getPixelFromCoordinate(g[Math.max(0, currentIndices[i])][2]);
      const el = pins.current?.children[i] as HTMLElement | undefined;
      if (p && el) {
        el.hidden = p[0] < 0 || p[1] < 0 || p[0] > w || p[1] > h;
        el.style.left = Math.max(44, Math.min(w-40,p[0])) + "px";
        el.style.top = Math.max(74, Math.min(h-8,p[1])) + "px";
      }
    });
  }
  const latest = useRef({ report, position });
  useLayoutEffect(() => { latest.current = { report, position }; position(); });
  useLayoutEffect(() => {
    const m = new Map({ target: target.current!, controls: [],
      interactions: defaults({ keyboard: false, altShiftDragRotate: false, pinchRotate: false }),
      view: new View({ center: [0,0], zoom: 2, maxZoom: 20, enableRotation: false }) });
    map.current = m;
    m.on("postrender", () => latest.current.position());
    m.on("moveend", () => latest.current.report());
    m.on("pointerdrag", () => setOnly(undefined));
    return () => { map.current = null; m.dispose(); };
  }, []);
  useEffect(() => {
    const m = map.current!;
    setFailed(false);
    if (style === "off" || !geoBounds) return;
    const layer = new LayerGroup();
    let live = true;
    m.addLayer(layer);
    void apply(layer, style, { webfonts: false }).catch(() => { if (live) setFailed(true); });
    return () => { live = false; m.removeLayer(layer); };
  }, [style, !!geoBounds]);

  function fit(bounds = geoBounds, ms = duration, maxZoom = 13) {
    const m = map.current!;
    if (!bounds) return;
    const [w,h] = m.getSize() ?? [0,0];
    const x = Math.min(48, w/4);
    m.getView().fit(bounds, { padding: [Math.min(78,h/3),x,20,x], duration: ms, maxZoom });
  }
  useEffect(() => {
    if (!geoBounds) return;
    if (!fitted.current) {
      if (panel.geoFocus) {
        const [name, point] = panel.geoFocus;
        const view = map.current!.getView();
        pending.current = name;
        view.setCenter(point);
        view.setZoom(view.getMaxZoom());
      } else {
        fit(geoBounds, 0);
      }
      fitted.current = true;
    }
    report();
  }, [panel.geoScan, geoBounds, only]);
  useEffect(() => { setOnly(undefined); }, [panelEpoch]);
  function remember(keepGroup = false) {
    const v = map.current!.getView();
    history.current.push({ center: v.getCenter()!, zoom: v.getZoom()! });
    if (!keepGroup) setOnly(undefined);
  }
  function center([index,name,point]: Member, zoomIn = false) {
    remember();
    const view = map.current!.getView();
    const size = Math.min(...map.current!.getSize()!);
    const res = 10000 / size / getPointResolution(view.getProjection(),1,point);
    pending.current = name;
    send("SetCursor", { index });
    const resolution = zoomIn ? Math.max(view.getMinResolution(), view.getResolution()! / 4) : res;
    view.animate({ center: point, resolution, duration },
      done => { if (done && pending.current === name) latest.current.report(); });
  }
  function drill(group: Group, clicked?: Member) {
    if (clicked && group.length === 1) return center(clicked, true);
    const bounds = boundingExtent(group.map(m => m[2]));
    const view = map.current!.getView();
    // Focus immediately, then preserve identity when zoom reindexes the listing.
    if (clicked) send("SetCursor", { index: clicked[0] });
    if ((bounds[0] === bounds[2] && bounds[1] === bounds[3]) || view.getZoom()! >= 19.99) {
      if (only !== group[0][1]) pending.current = clicked?.[1];
      setOnly(group[0][1]);
      return;
    }
    remember();
    pending.current = clicked?.[1];
    fit(bounds, duration, 20);
  }
  function zoom(delta: number) {
    remember();
    const view = map.current!.getView();
    view.animate({ zoom: view.getZoom()! + delta, duration });
  }
  useImperativeHandle(navigation, () => ({
    centerListingItem(index) {
      const view = map.current!.getView();
      for (const group of groups) {
        const item = group.find(m => m[0] === index);
        if (!item) continue;
        const [, name, point] = item;
        view.cancelAnimations();
        const zoom = view.getMaxZoom();
        if (view.getZoom() === zoom && point.every((value, i) => value === view.getCenter()?.[i])) return;
        remember(true);
        // Mouse-down already set the cursor. Keep that file as the viewport changes.
        pending.current = name;
        view.animate({ center: point, zoom, duration });
        return;
      }
    },
    key(key, shift, pan) {
      if (pan) {
        const m = map.current!;
        const [w,h] = m.getSize()!;
        const x = key === "ArrowLeft" ? .25 : key === "ArrowRight" ? .75 : .5;
        const y = key === "ArrowUp" ? .25 : key === "ArrowDown" ? .75 : .5;
        remember();
        m.getView().animate({ center: m.getCoordinateFromPixel([x*w,y*h]), duration });
        return true;
      }
      if (key === "Enter") {
        const i = currentIndices.findIndex(index => index >= 0);
        if (i >= 0) {
          if (shift) drill(groups[i]);
          else center(groups[i][currentIndices[i]]);
        }
      } else if (key === "0") { setOnly(undefined); fit(); }
      else if (key === "Pause") setPaused(p => !p);
      else if (key === "+" || key === "-") zoom(key === "+" ? 1 : -1);
      else if (key === "Escape" && only) setOnly(undefined);
      else if (key === "Escape" && history.current.length) {
        map.current!.getView().animate({ ...history.current.pop()!, duration });
      } else return false;
      return true;
    },
  }));
  const rows = panel.geoLayout === "list";
  const layoutLabel = rows ? "Switch to thumbnail grid" : "Switch to compact rows";
  const slideLabel = paused ? "Play slideshow" : "Pause slideshow";
  const LayoutIcon = rows ? IconLayoutGrid : IconList;
  const SlideIcon = paused ? IconPlayerPlay : IconPlayerPause;
  return <div className="geo-map" data-testid="geo-map" onMouseDown={e => {
    if (e.target instanceof Element && e.target.closest("button")) e.preventDefault();
    focus();
  }}>
    <div className="geo-surface">
      <div ref={target} className="geo-base" />
      <div ref={pins} className="geo-pins">{groups.map((g,i) =>
        <Pin key={g[0][1]} group={g} current={currentIndices[i]} paused={paused} thumb={thumb}
          dim={groups.length > 6 && i % 3 === 1} open={item => drill(g, item)} drill={() => drill(g)} />)}</div>
      <div className="geo-tools">
        <button tabIndex={-1} aria-label="Zoom in" title="Zoom in" onClick={() => zoom(1)}>+</button>
        <button tabIndex={-1} aria-label="Zoom out" title="Zoom out" onClick={() => zoom(-1)}>−</button>
      </div>
      {geoBounds && <div className="geo-credit">{failed ? "Map unavailable" : style === "off" ? "Map off" :
        general.geoMapStyle ? "Custom map" : "OpenFreeMap · © OpenMapTiles · © OpenStreetMap contributors"}</div>}
    </div>
    <div className="disk-caption">
      <span>{panel.status === "loading" ? "Reading GPS…" : (only ? "At pin " : "In view ") + (panel.totalCount ?? panel.entries.length) + " / " + (panel.geoCount ?? 0)}</span>
      <button type="button" aria-label="Fit all" aria-keyshortcuts="0" title="Fit all · 0"
        onClick={() => { setOnly(undefined); fit(); }}>
        <IconMaximize size={16} aria-hidden />
      </button>
      <button type="button" aria-label={slideLabel} aria-keyshortcuts="Pause" title={slideLabel}
        onClick={() => setPaused(!paused)}>
        <SlideIcon size={16} aria-hidden />
      </button>
      <button type="button" data-testid="geo-layout-toggle" aria-label={layoutLabel}
        title={[layoutLabel, formatPrimaryBinding(commands["panel.toggle_view_mode"])].filter(Boolean).join(" · ")}
        onClick={() => send("SetGeoLayout", { layout: rows ? "grid" : "list" })}>
        <LayoutIcon size={16} aria-hidden />
      </button>
      <button type="button" title="Close Geo Grid" aria-label="Close Geo Grid" onClick={close}>
        <IconX size={16} aria-hidden />
      </button>
    </div>
  </div>;
}
