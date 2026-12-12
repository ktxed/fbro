import { IconHome, IconPlugConnectedX, IconRefresh } from "@tabler/icons-react";
import type { InteractiveCommand, PanelState, RemoteSourceStatus, Source } from "../ws/types";
import type { WsClient } from "../ws/client";
import { formatPrimaryBinding } from "../commands/interactive";

const STATUS_TEXT: Record<string, string> = {
  unresponsive: "Not responding.",
  reconnecting: "Reconnecting…",
  disconnected: "Disconnected. Reconnecting…",
  dead: "Unreachable.",
};

/**
 * What a panel shows while its remote source is down: why, and the two ways
 * out (reconnect now, or leave for the home folder). `compact` is the banner
 * for a panel that still lists entries from before the source went away; the
 * full form replaces the empty listing. Both are mouse conveniences: the same
 * actions are the Refresh (reconnects and refreshes) and Go Home commands.
 */
export function RemoteUnavailableNotice({ panelId, panel, source, status, compact, commands, client }: {
  panelId: string;
  panel: PanelState;
  source: Source | undefined;
  status: RemoteSourceStatus | undefined;
  compact: boolean;
  commands: Record<string, InteractiveCommand>;
  client: WsClient;
}) {
  const name = source?.name ?? "This remote source";
  const reason = [STATUS_TEXT[status?.status ?? "reconnecting"] ?? "Reconnecting…", status?.message]
    .filter(Boolean).join(" ");
  const refreshKey = formatPrimaryBinding(commands["panel.refresh"]);
  const homeKey = formatPrimaryBinding(commands["panel.navigate_home"]);

  // Keyboard users have the commands above; clicking must not take focus away
  // from the listing.
  const keepFocus = (event: React.MouseEvent) => event.preventDefault();

  return (
    <div
      className={`panel__unreachable${compact ? " panel__unreachable--compact" : ""}`}
      role="status"
      data-testid="panel-unreachable"
      data-panel-id={panelId}
      data-source-id={panel.sourceId}
    >
      <IconPlugConnectedX size={compact ? 16 : 28} className="panel__unreachable-icon" aria-hidden />
      <div className="panel__unreachable-text">
        <strong>{compact ? `${name} is not reachable` : `${name} is not reachable right now`}</strong>
        <span>{reason} fbro keeps trying and will refresh this folder when it is back.</span>
        {!compact && (refreshKey || homeKey) && (
          <span className="panel__unreachable-hint">
            {refreshKey && <><kbd>{refreshKey}</kbd> reconnects now. </>}
            {homeKey && <><kbd>{homeKey}</kbd> goes to your home folder.</>}
          </span>
        )}
      </div>
      <div className="panel__unreachable-actions">
        <button
          type="button"
          tabIndex={-1}
          data-testid="panel-unreachable-reconnect"
          title={["Reconnect now", refreshKey].filter(Boolean).join(" · ")}
          onMouseDown={keepFocus}
          onClick={() => client.sendIntent("ReconnectRemoteSource", undefined, { sourceId: panel.sourceId })}
        >
          <IconRefresh size={14} aria-hidden />
          <span>Reconnect now</span>
        </button>
        <button
          type="button"
          tabIndex={-1}
          data-testid="panel-unreachable-home"
          title={["Go to your home folder", homeKey].filter(Boolean).join(" · ")}
          onMouseDown={keepFocus}
          onClick={() => client.sendIntent("NavigateHome", panelId)}
        >
          <IconHome size={14} aria-hidden />
          <span>Go home</span>
        </button>
      </div>
    </div>
  );
}
