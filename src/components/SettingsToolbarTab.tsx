import { useEffect, useRef, useState } from "react";
import {
  IconArrowDown, IconArrowUp, IconEyeOff, IconFolderOpen, IconGripVertical,
  IconLayoutBottombar, IconLayoutNavbar, IconPin, IconPinnedFilled, IconPlus, IconTrash,
} from "@tabler/icons-react";
import { invoke } from "@tauri-apps/api/core";
import { COMMAND_PALETTE_COMMAND_IDS, formatPrimaryBinding } from "../commands/interactive";
import { useInputHistory } from "../hooks/useInputHistory";
import { useNotifications } from "../notifications/service";
import { useAppState } from "../store";
import type { WsClient } from "../ws/client";
import type { ToolbarButton, ToolbarSettings } from "../ws/types";
import { InputHistoryDropdown } from "./InputHistoryDropdown";
import { rovingIndexForKey } from "./modalKeyboard";
import { useBroCatalog } from "./SettingsBrosTab";
import { showsLabel, toolbarDetails } from "./SharedToolbar";

const placements = [
  ["hidden", "Hidden", IconEyeOff], ["top", "Top", IconLayoutNavbar], ["bottom", "Bottom", IconLayoutBottombar],
] as const;
const templates: Record<string, string[]> = {
  Grouped: ["panel.toggle_view_mode", "panel.toggle_hidden", "|", "panel.selection.calculate_sizes", "panel.disk_space", "panel.geo_grid", "|", "native:zip", "native:extract-zip"],
  Developer: ["panel.toggle_hidden", "file.compare", "app.open_terminal", "|", "builtin:generate-hashes", "builtin:check-hashes"],
  Photographer: ["panel.toggle_view_mode", "panel.geo_grid", "panel.viewer.embed", "|", "panel.disk_space", "panel.selection.calculate_sizes", "|", "native:zip", "native:extract-zip"],
  Minimalist: ["file.view", "file.copy", "file.move", "|", "panel.toggle_view_mode", "panel.selection.calculate_sizes"],
};

function itemKey(item: ToolbarButton) {
  return item.kind + ":" + ("id" in item ? item.id : "path" in item ? item.path : "");
}

function programName(path: string) {
  return path.split(/[/\\]/).pop()?.replace(/\.(exe|app)$/i, "") || "Program";
}

export function SettingsToolbarTab({ client, close }: { client: WsClient; close: () => void }) {
  const state = useAppState();
  const { catalog } = useBroCatalog(client);
  const { toolbar, toolbarDefaults, showButtonBar } = state.settings.general;
  const [placement, setPlacement] = useState(toolbar.placement);
  const [appearance, setAppearance] = useState(toolbar.appearance);
  const [bar, setBar] = useState(showButtonBar);
  const [items, setItems] = useState(toolbar.items);
  const [selected, select] = useState(0);
  const index = Math.min(selected, items.length - 1);
  const current = items[index];
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState("all");
  const [cursor, setCursor] = useState(0);
  const rows = useRef<Array<HTMLButtonElement | null>>([]);
  const actions = useRef<Array<HTMLButtonElement | null>>([]);
  const preview = useRef<HTMLDivElement>(null);
  const dragging = useRef<number | null>(null);
  const pathRef = useRef<HTMLInputElement>(null);

  const available: ToolbarButton[] = [
    ...COMMAND_PALETTE_COMMAND_IDS.filter(id => state.commands[id]).map(id => ({ kind: "command" as const, id, showLabel: false })),
    ...catalog.bros.map(b => ({ kind: "bro" as const, id: b.id, label: b.name, showLabel: true })),
    ...state.bookmarks.map(b => ({ kind: "bookmark" as const, path: b.path, label: b.name || b.path, showLabel: true })),
  ];
  // Keep the starter commands easy to find in the unfiltered catalog.
  const featured = ["panel.toggle_view_mode", "panel.selection.calculate_sizes", "panel.disk_space", "panel.geo_grid",
    "native:zip", "native:extract-zip", "panel.toggle_hidden"];
  const rank = (item: ToolbarButton) => {
    const position = "id" in item ? featured.indexOf(item.id) : -1;
    return position < 0 ? featured.length : position;
  };
  const options = available.filter(item => {
    if (filter !== "all" && item.kind !== filter) return false;
    const { label } = toolbarDetails(item, state);
    return (label + " " + itemKey(item)).toLowerCase().includes(search.trim().toLowerCase());
  }).sort((a, b) => rank(a) - rank(b));
  const presets: Record<string, ToolbarButton[]> = { Essentials: toolbarDefaults.items };
  for (const [name, ids] of Object.entries(templates)) {
    const entries = ids.map(id => id === "|" ? { kind: "separator" as const }
      : available.find(item => "id" in item && item.id === id));
    if (entries.every(item => item !== undefined)) presets[name] = entries;
  }
  const preset = Object.keys(presets).find(name => {
    const entries = presets[name];
    return entries.length === items.length && entries.every((item, i) => {
      const pin = items[i];
      return itemKey(item) === itemKey(pin)
        && showsLabel(item, "perButton") === showsLabel(pin, "perButton")
        && (!("label" in item) || ("label" in pin && item.label === pin.label));
    });
  }) ?? "Custom";
  const hint = placement === "hidden" ? "Your buttons stay saved while the toolbar is hidden."
    : placement === "top" ? "The toolbar appears above both panels."
    : bar ? "The toolbar appears below jobs and above the F-bar." : "The toolbar appears below jobs at the bottom edge.";

  function replace(next: ToolbarButton) {
    setItems(items.map((item, i) => i === index ? next : item));
  }
  function add(item: ToolbarButton) {
    setItems([...items, item]);
    select(items.length);
  }
  function remove(i: number) {
    setItems(items.filter((_, n) => i !== n));
    select(Math.max(0, Math.min(index - Number(i < index), items.length - 2)));
  }
  function move(from: number, to: number) {
    const next = [...items];
    next.splice(to, 0, ...next.splice(from, 1));
    setItems(next);
    select(to);
    rows.current[to]?.focus();
  }
  function changeVisibility(show: boolean) {
    setItems(items.map((item, i) => item.kind === "separator" ? item : {
      ...item, showLabel: i === index ? show : showsLabel(item, appearance),
    }));
    setAppearance("perButton");
  }
  useEffect(() => {
    rows.current[index]?.scrollIntoView({ block: "nearest" });
    preview.current?.children[index]?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [index, items.length]);

  const invalid = items.findIndex(item => item.kind === "program" && !/^(?:\/|[a-z]:[\\/]|\\\\)/i.test(item.path));
  const apply = () => {
    if (invalid >= 0) return;
    const value: ToolbarSettings = {
      placement, appearance,
      items: items.map(item => {
        if (!("label" in item) || item.label.trim()) return item;
        const original = available.find(other => itemKey(other) === itemKey(item));
        const label = original && "label" in original ? original.label : item.kind === "bro" ? item.id : programName(item.path);
        return { ...item, label };
      }),
    };
    client.sendIntent("SetGeneralOption", undefined, { key: "toolbar", value });
    if (bar !== showButtonBar) client.sendIntent("SetGeneralOption", undefined, { key: "showButtonBar", value: bar });
    close();
  };
  const details = current && toolbarDetails(current, state);
  const editable = current && current.kind !== "separator";
  return (
    <div className="toolbar-settings">
      <h3>Shared toolbar</h3>
      <div className="toolbar-settings__placement">
        <div role="radiogroup" aria-label="Toolbar placement">
          {placements.map(([value, label, Icon]) => (
            <label key={value}>
              <input type="radio" name="placement" data-testid={`toolbar-${value}`} checked={placement === value}
                onChange={() => setPlacement(value)} />
              <Icon size={15} aria-hidden />{label}
            </label>
          ))}
        </div>
        <label><input type="checkbox" checked={bar} onChange={e => setBar(e.target.checked)} />Show bottom button bar (F-bar)</label>
      </div>
      <small>{hint}</small>
      <div className="toolbar-settings__formats">
        <label>Appearance
          <select value={appearance} onChange={e => setAppearance(e.target.value as ToolbarSettings["appearance"])}>
            <option value="perButton">Per button</option><option value="icons">Icons only</option>
            <option value="labels">Labels only</option><option value="both">Icons + labels</option>
          </select>
        </label>
        <label>Preset
          <select value={preset} onChange={e => { setItems(presets[e.target.value]); select(0); }}>
            {Object.keys(presets).map(name => <option key={name}>{name}</option>)}
            <option disabled>Custom</option>
          </select>
        </label>
      </div>
      <h3>Toolbar preview</h3>
      <div className="shared-toolbar toolbar-settings__preview" ref={preview} aria-label="Toolbar preview">
        {items.length === 0 && <small>Empty toolbar</small>}
        {items.map((item, i) => {
          if (item.kind === "separator") return <span key={i} role="separator" />;
          const { Icon, title, label } = toolbarDetails(item, state);
          return <button key={i} tabIndex={-1} title={title} aria-label={label} aria-current={i === index}
            onClick={() => { select(i); rows.current[i]?.focus(); }}>
            {appearance !== "labels" && <Icon size={15} aria-hidden />}
            {showsLabel(item, appearance) && <span>{label || (item.kind === "program" ? programName(item.path) : item.kind)}</span>}
          </button>;
        })}
      </div>
      <div className="toolbar-settings__columns">
        <section>
          <h3>Available actions</h3>
          <div className="toolbar-settings__tools">
            <input type="search" placeholder="Search actions…" aria-label="Search actions" value={search}
              onChange={e => { setSearch(e.target.value); setCursor(0); }}
              onKeyDown={e => {
                if (e.key === "ArrowDown") { e.preventDefault(); actions.current[0]?.focus(); }
                if (e.key === "Escape" && search) { e.preventDefault(); e.stopPropagation(); setSearch(""); }
              }} />
            <select aria-label="Filter actions" value={filter} onChange={e => { setFilter(e.target.value); setCursor(0); }}>
              <option value="all">All</option><option value="command">Commands</option>
              <option value="bro">Bros</option><option value="bookmark">Bookmarks</option>
            </select>
          </div>
          <div className="toolbar-settings__list" role="group" aria-label="Available actions">
            {!options.length && <small>{filter === "bro" && catalog.status === "loading" ? "Loading Bros…" : "No matching actions"}</small>}
            {options.map((item, i) => {
              const { Icon, label, title } = toolbarDetails(item, state);
              const pinned = items.findIndex(other => itemKey(other) === itemKey(item));
              const Pin = pinned >= 0 ? IconPinnedFilled : IconPin;
              return <button key={itemKey(item)} ref={el => { actions.current[i] = el; }}
                title={title} aria-label={label} aria-pressed={pinned >= 0}
                tabIndex={i === Math.min(cursor, options.length - 1) ? 0 : -1}
                onFocus={() => setCursor(i)} onClick={() => pinned >= 0 ? remove(pinned) : add(item)}
                onKeyDown={e => {
                  const next = rovingIndexForKey(e.key, i, options.length, "vertical");
                  if (next !== null) { e.preventDefault(); actions.current[next]?.focus(); }
                }}>
                <Icon size={15} aria-hidden /><span>{label}</span>
                <small>{item.kind === "command" ? formatPrimaryBinding(state.commands[item.id]) : item.kind === "bro" ? "Bro" : "Folder"}</small>
                <Pin size={16} aria-hidden />
              </button>;
            })}
          </div>
        </section>
        <section>
          <h3>Pinned buttons</h3>
          <div className="toolbar-settings__tools">
            <button data-testid="toolbar-add" onClick={() => {
              add({ kind: "program", label: "", path: "", showLabel: true });
              requestAnimationFrame(() => pathRef.current?.focus());
            }}><IconPlus size={14} aria-hidden />Program…</button>
            <button onClick={() => add({ kind: "separator" })}><IconPlus size={14} aria-hidden />Separator</button>
            {[-1, 1].map(delta => {
              const Icon = delta < 0 ? IconArrowUp : IconArrowDown;
              const label = delta < 0 ? "Move up" : "Move down";
              return <button key={delta} title={label} aria-label={label} disabled={!current || !items[index + delta]}
                onClick={() => move(index, index + delta)}><Icon size={15} aria-hidden /></button>;
            })}
            <button title="Remove" aria-label="Remove" disabled={!current} onClick={() => remove(index)}><IconTrash size={15} aria-hidden /></button>
          </div>
          <div role="listbox" aria-label="Pinned buttons" className="toolbar-settings__list">
            {items.map((item, i) => {
              const { Icon, label, title } = toolbarDetails(item, state);
              return <button key={i} role="option" draggable aria-selected={i === index} title={title ?? label}
                ref={el => { rows.current[i] = el; }} tabIndex={i === index ? 0 : -1}
                onDragStart={e => { dragging.current = i; e.dataTransfer.setData("text/plain", String(i)); }}
                onDragOver={e => { if (dragging.current !== null) e.preventDefault(); }}
                onDrop={e => { e.preventDefault(); if (dragging.current !== null) move(dragging.current, i); }}
                onDragEnd={() => { dragging.current = null; }}
                onClick={() => select(i)} onKeyDown={event => {
                  const next = rovingIndexForKey(event.key, i, items.length, "vertical");
                  if (next === null) return;
                  event.preventDefault();
                  select(next);
                  rows.current[next]?.focus();
                }}>
                <IconGripVertical size={14} aria-hidden /><Icon size={15} aria-hidden />
                <span>{label || (item.kind === "program" ? programName(item.path) : item.kind)}
                  {item.kind === "program" && <small>{item.path || "Enter a program path"}</small>}
                </span>
                {item.kind !== "separator" && !showsLabel(item, appearance) && <small>Icon only</small>}
              </button>;
            })}
          </div>
        </section>
      </div>
      <div className="toolbar-settings__field">
        <label><input type="checkbox" data-testid="toolbar-show-label" disabled={!editable}
          checked={!!editable && showsLabel(current, appearance)} onChange={e => changeVisibility(e.target.checked)} />Show label</label>
        <input type="text" aria-label="Button label" data-testid="toolbar-label"
          readOnly={!editable || current.kind === "command"} disabled={!editable || !showsLabel(current, appearance)}
          placeholder={current?.kind === "program" ? programName(current.path) : undefined}
          value={editable ? details.label : ""} onChange={e => {
            if ("label" in current) replace({ ...current, label: e.target.value });
          }} />
      </div>
      {current?.kind === "program" && <ProgramPath key={index} inputRef={pathRef} path={current.path}
        change={path => replace({ ...current, path })} />}
      <small>{!editable ? "Select a button to adjust its label." : current.kind === "command"
        ? "Fixed command label · " + details.title : details.title}</small>
      <div className="modal__actions">
        <button className="modal__btn" onClick={() => {
          setAppearance(toolbarDefaults.appearance); setItems(toolbarDefaults.items); select(0);
        }}>Restore defaults</button>
        {invalid >= 0 && <button className="modal__btn" onClick={() => select(invalid)}>Enter an absolute program path</button>}
        <button className="modal__btn modal__btn--primary" data-testid="toolbar-apply" disabled={invalid >= 0} onClick={apply}>Apply</button>
        <button className="modal__btn" onClick={close}>Cancel</button>
      </div>
    </div>
  );
}

function ProgramPath({ path, change, inputRef }: {
  path: string; change: (path: string) => void; inputRef: React.RefObject<HTMLInputElement | null>;
}) {
  const history = useInputHistory("toolbar.program", change);
  const notify = useNotifications();
  const [picking, setPicking] = useState(false);
  const browse = async () => {
    setPicking(true);
    try {
      const selected = await invoke<string | null>("pick_toolbar_program");
      if (selected) change(selected);
    } catch (error) {
      notify({ level: "error", message: String(error) });
    } finally {
      setPicking(false);
    }
  };
  return <div className="toolbar-settings__field">
    <label htmlFor="toolbar-path">Program path</label>
    <input id="toolbar-path" data-testid="toolbar-path" type="text" value={path} spellCheck={false}
      ref={el => { inputRef.current = el; history.inputRef.current = el; }} placeholder="Enter an executable path"
      onChange={e => change(e.target.value)} onKeyDown={history.onKeyDown}
      onBlur={() => { if (path) history.addToHistory(path); }} />
    {history.isOpen && <InputHistoryDropdown anchorEl={history.inputRef.current} items={history.items}
      activeIndex={history.activeIndex} onSelect={history.selectItem} onClose={history.close} />}
    <button className="settings-button" disabled={picking} onClick={browse}><IconFolderOpen size={15} aria-hidden /> Browse…</button>
  </div>;
}
