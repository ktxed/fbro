import { invoke } from "@tauri-apps/api/core";
import { IconArchive, IconArchiveOff, IconCommand, IconDeviceDesktop, IconFolder, IconRobot, IconSeparatorVertical } from "@tabler/icons-react";
import { COMMAND_ICONS } from "../commands/commandIcons";
import { COMMAND_PALETTE_COMMAND_IDS, executeCommand, formatPrimaryBinding } from "../commands/interactive";
import { useNotifications } from "../notifications/service";
import { useAppDispatch, useAppState, type AppState } from "../store";
import type { ToolbarButton, ToolbarSettings } from "../ws/types";
import type { WsClient } from "../ws/client";
import { useToolbarContextMenu } from "./ChromeContextMenu";
import { useModalStack } from "./ModalStack";

export function toolbarDetails(item: ToolbarButton, state: AppState) {
  const panel = state.panels[state.focus];
  switch (item.kind) {
    case "separator":
      return { Icon: IconSeparatorVertical, label: "Separator" };
    case "bookmark":
      return { Icon: IconFolder, label: item.label, title: item.path, pressed: panel?.path === item.path };
    case "program":
      return { Icon: IconDeviceDesktop, label: item.label, title: item.path };
    case "bro": {
      const Icon = item.id.startsWith("native:extract-") ? IconArchiveOff
        : ["native:zip", "native:7z", "native:tar"].includes(item.id) ? IconArchive : IconRobot;
      return { Icon, label: item.label, title: `${item.label} · ${item.id}` };
    }
    case "command": {
      const command = state.commands[item.id];
      const label = command?.title ?? item.id;
      const key = formatPrimaryBinding(command);
      const toggles: Record<string, boolean | undefined> = {
        "panel.toggle_hidden": panel?.showHidden,
        "panel.toggle_view_mode": panel?.viewMode === "grid",
        "app.toggle_button_bar": state.settings.general.showButtonBar,
      };
      return {
        Icon: COMMAND_ICONS[item.id] ?? IconCommand, label, title: key ? `${label} (${key})` : label,
        disabled: !command || !COMMAND_PALETTE_COMMAND_IDS.some(id => id === item.id),
        pressed: toggles[item.id],
      };
    }
  }
}

export function useToolbarAction(client: WsClient, onOpenJobsView: () => void) {
  const state = useAppState();
  const dispatch = useAppDispatch();
  const notify = useNotifications();
  return (index: number, opposite = false) => {
    const item = state.settings.general.toolbar.items[index];
    if (!item || item.kind === "separator") return;
    if (item.kind === "program") {
      void invoke("launch_toolbar_program", { index, path: item.path })
        .catch(error => notify({ level: "error", message: `${item.label} — ${error}` }));
      return;
    }
    if (item.kind === "bookmark") {
      const panelId = opposite ? state.layout.panels.find(id => id !== state.focus) : state.focus;
      if (panelId) client.sendIntent("NavigatePanelTo", undefined, { panelId, path: item.path });
      return;
    }
    if (!executeCommand(item.kind === "bro" ? "panel.pass_to_bro" : item.id, {
      state, dispatch, client, onOpenJobsView,
      pinnedBro: item.kind === "bro" ? { id: item.id, label: item.label } : undefined,
    })) {
      notify({ message: "This action is unavailable here." });
    }
  };
}

export function showsLabel(item: ToolbarButton, appearance: ToolbarSettings["appearance"]) {
  return item.kind !== "separator" && (appearance === "perButton" ? item.showLabel : appearance !== "icons");
}

export function SharedToolbar({ client, onOpenJobsView }: { client: WsClient; onOpenJobsView: () => void }) {
  const state = useAppState();
  const { hasActiveModal } = useModalStack();
  const activate = useToolbarAction(client, onOpenJobsView);
  const openContextMenu = useToolbarContextMenu();
  const { items, placement, appearance } = state.settings.general.toolbar;
  if (!items.some(item => item.kind !== "separator")) return null;
  return (
    <div className={`shared-toolbar shared-toolbar--${placement}`} role="group" aria-label="Shared toolbar"
      onMouseDown={event => event.preventDefault()} onContextMenu={openContextMenu}>
      {items.map((item, index) => {
        if (item.kind === "separator") return <span key={index} role="separator" aria-orientation="vertical" />;
        const { Icon, label, title, disabled, pressed } = toolbarDetails(item, state);
        return (
          <button key={index} tabIndex={-1} title={title} aria-label={label} aria-pressed={pressed}
            data-testid={`toolbar-button-${index}`} disabled={disabled}
            onClick={event => {
              if (!hasActiveModal && !state.pendingContextMenu && !state.pendingSourceMenu
                && !state.pendingChromeMenu && !state.bookmarksOpen) activate(index, event.shiftKey);
            }}>
            {appearance !== "labels" && <Icon size={16} aria-hidden />}
            {showsLabel(item, appearance) && <span>{label}</span>}
          </button>
        );
      })}
    </div>
  );
}
