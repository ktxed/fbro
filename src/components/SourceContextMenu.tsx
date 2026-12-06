import { autoUpdate, flip, FloatingPortal, offset, shift, useFloating } from "@floating-ui/react";
import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { type Icon, IconLogout, IconRefresh, IconSettings, IconTrash } from "@tabler/icons-react";
import { useAppDispatch, useAppState, type EjectAction, type PendingSourceMenu, type SettingsTab } from "../store";
import { useColorScheme } from "../theme/useColorScheme";
import { useFocusReturn } from "../hooks/useFocusReturn";
import { handoffFocusToOpener } from "../utils/focusReturn";
import type { WsClient } from "../ws/client";

/** One menu item: an action name, label, optional icon, and a destructive flag. */
interface SourceMenuItem {
  action: string;
  label: string;
  icon?: Icon;
  /** Destructive items ask for a second activation while jobs are active. */
  destructive?: boolean;
}

export function SourceContextMenu({ menu, client }: { menu: PendingSourceMenu; client: WsClient }) {
  const state = useAppState();
  const dispatch = useAppDispatch();
  const source = state.sources[menu.sourceId];
  const [highlighted, setHighlighted] = useState(0);
  const [armedAction, setArmedAction] = useState<string | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const returnFocusRef = useFocusReturn();
  const colorScheme = useColorScheme();

  // Generic list builder (D3): eject items and remote items share one list,
  // so the menu is generic. Items are derived from `source.kind`.
  const items = useMemo<SourceMenuItem[]>(() => {
    if (source?.kind === "remote") {
      const peerName = source.peer?.name ?? "remote fbro";
      return [
        { action: "force-reconnect", label: "Force reconnect", icon: IconRefresh },
        { action: "sharing-settings", label: "Sharing settings…", icon: IconSettings },
        { action: "disconnect-peer", label: `Disconnect ${peerName}`, icon: IconLogout, destructive: true },
        { action: "remove-source", label: "Remove source", icon: IconTrash, destructive: true },
      ];
    }
    if (source?.eject) {
      return [
        { action: "unmount-volume", label: "Unmount volume…" },
        ...(source.eject.canEjectDrive
          ? [{ action: "eject-drive" as const, label: "Eject entire drive…" }]
          : []),
      ];
    }
    return [];
  }, [source]);

  // Active jobs = anything that would lose progress if we yank the driver out
  // from under it. Same count as the sharing tab's Disconnect confirm.
  const activeJobCount = Object.values(state.jobs).filter(
    (j) =>
      j.state === "Queued" ||
      j.state === "Running" ||
      j.state === "AwaitingDecision",
  ).length;

  // Two-step confirm for destructive items when jobs are active. Same pattern
  // as the sharing tab — Tauri's WKWebView silently drops window.confirm().
  useEffect(() => {
    if (!armedAction) return;
    const id = setTimeout(() => setArmedAction(null), 4000);
    return () => clearTimeout(id);
  }, [armedAction]);

  const reference = useMemo(() => ({
    getBoundingClientRect: () => DOMRect.fromRect({
      x: menu.anchorLeft,
      y: menu.anchorTop,
      width: menu.anchorRight - menu.anchorLeft,
      height: menu.anchorBottom - menu.anchorTop,
    }),
  }), [menu.anchorLeft, menu.anchorTop, menu.anchorRight, menu.anchorBottom]);
  const { refs, floatingStyles } = useFloating({
    open: true,
    placement: "bottom-start",
    strategy: "fixed",
    whileElementsMounted: autoUpdate,
    middleware: [offset(4), flip({ padding: 8 }), shift({ padding: 8 })],
  });
  useLayoutEffect(() => {
    refs.setReference(reference);
  }, [refs, reference]);
  const setMenuRef = useCallback((node: HTMLDivElement | null) => {
    refs.setFloating(node);
    menuRef.current = node;
    const cleanup = returnFocusRef(node);
    node?.focus({ preventScroll: true });
    return cleanup;
  }, [refs.setFloating, returnFocusRef]);
  const close = () => {
    dispatch({ type: "CLOSE_SOURCE_MENU" });
  };
  const run = (item: SourceMenuItem) => {
    // Destructive items with jobs running arm first and keep the menu open;
    // the second activation runs the intent.
    if (item.destructive && activeJobCount > 0 && armedAction !== item.action) {
      setArmedAction(item.action);
      return;
    }
    // Hand focus back to the opener before the menu unmounts, then act. The
    // sharing-settings modal takes focus itself once it opens.
    handoffFocusToOpener(menuRef.current);
    close();
    switch (item.action) {
      case "unmount-volume":
      case "eject-drive":
        dispatch({ type: "OPEN_EJECT", eject: { sourceId: menu.sourceId, action: item.action as EjectAction, requestId: null, error: null } });
        break;
      case "force-reconnect":
        client.sendIntent("ReconnectRemoteSource", undefined, { sourceId: menu.sourceId });
        break;
      case "sharing-settings":
        dispatch({ type: "OPEN_SETTINGS", tab: "sharing" as SettingsTab });
        break;
      case "disconnect-peer":
        client.sendIntent("DisconnectRemotePeer", undefined, { sourceId: menu.sourceId });
        break;
      case "remove-source":
        client.sendIntent("RemoveRemoteSource", undefined, { sourceId: menu.sourceId });
        break;
    }
  };

  // Auto-close: drop the dependence on `eject`; close only when the source is
  // gone from state (backend sources patch removed it).
  useEffect(() => {
    if (!source) close();
  }, [source]);

  const labelFor = (item: SourceMenuItem) => {
    if (armedAction !== item.action) return item.label;
    const jobs = `${activeJobCount} active job${activeJobCount === 1 ? "" : "s"}`;
    return item.action === "disconnect-peer"
      ? `Disconnect anyway (${jobs})`
      : `Remove anyway (${jobs})`;
  };

  const onKeyDown = (event: React.KeyboardEvent) => {
    if (event.defaultPrevented) return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      // Nested state first: Escape disarms a pending confirmation.
      if (armedAction) setArmedAction(null);
      else close();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp" || event.key === "Home" || event.key === "End") {
      event.preventDefault();
      event.stopPropagation();
      if (items.length === 0) return;
      setHighlighted((current) => event.key === "Home" ? 0 : event.key === "End" ? items.length - 1 : (current + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length);
    } else if (event.key === "Enter") {
      event.preventDefault();
      event.stopPropagation();
      const item = items[highlighted];
      if (item) run(item);
    } else if (event.key === "Tab") {
      event.preventDefault();
      event.stopPropagation();
    }
  };

  // Separator between non-destructive and destructive groups (remote only).
  const firstDestructiveIndex = items.findIndex((item) => item.destructive);
  const separatorIndex = firstDestructiveIndex > 0 && !items[firstDestructiveIndex - 1].destructive
    ? firstDestructiveIndex
    : -1;

  return (
    <FloatingPortal>
      <div className="context-menu__overlay" data-color-scheme={colorScheme.id} data-color-scheme-base={colorScheme.base} style={{ colorScheme: colorScheme.mode }} onMouseDown={close} onContextMenu={(event) => event.preventDefault()}>
        <div
          className="context-menu"
          ref={setMenuRef}
          role="menu"
          tabIndex={-1}
          onKeyDown={onKeyDown}
          data-testid="source-context-menu"
          style={floatingStyles}
          onMouseDown={(event) => event.stopPropagation()}
        >
          {items.map((item, index) => (
            <Fragment key={item.action}>
              {index === separatorIndex && <div className="context-menu__separator" aria-hidden />}
              <button
                type="button"
                className={`context-menu__item${index === highlighted ? " context-menu__item--active" : ""}${armedAction === item.action ? " context-menu__item--armed" : ""}`}
                role="menuitem"
                data-testid={`source-${item.action}`}
                onMouseEnter={() => setHighlighted(index)}
                onClick={() => run(item)}
                title={armedAction === item.action
                  ? "Activate again to confirm"
                  : item.label}
              >
                <span className="context-menu__label">
                  {item.icon && <item.icon className="context-menu__icon" size={15} aria-hidden />}
                  {labelFor(item)}
                </span>
              </button>
            </Fragment>
          ))}
        </div>
      </div>
    </FloatingPortal>
  );
}
