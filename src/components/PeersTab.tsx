import { useAppState } from "../store";
import type { DiscoveredPeer, PairedPeer, Source } from "../ws/types";
import type { WsClient } from "../ws/client";

/** Same threshold as Settings → Sharing: an mDNS entry not re-resolved for this
 *  long no longer proves the peer is on the network. */
const FRESH_WITHIN_MS = 30_000;

type PeerLiveState = "connected" | "degraded" | "unresponsive" | "reconnecting" | "dead" | "online" | "offline";

const STATE_LABEL: Record<PeerLiveState, string> = {
  connected: "Connected",
  degraded: "Partly down",
  unresponsive: "Not responding",
  reconnecting: "Reconnecting",
  dead: "Unreachable",
  online: "On the network",
  offline: "Not seen",
};

function sourceFingerprint(source: Source): string | undefined {
  return source.peer?.fingerprint
    ?? (source.id.startsWith("remote:") ? source.id.split(":")[1] : undefined);
}

function ageLabel(ms: number): string {
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 5) return "just now";
  if (seconds < 60) return `${seconds}s ago`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ago`;
  return `${Math.floor(seconds / 3600)}h ago`;
}

/**
 * One state per peer, from strongest evidence to weakest: our own mounted
 * sources (a live SFTP session beats mDNS), then a fresh mDNS entry or an
 * incoming session, then nothing. The store drops a source's status while it
 * is healthy, so a mounted source without an entry is connected.
 */
export function peerLiveState(
  mountStatuses: Array<string | undefined>,
  discoveredFresh: boolean,
  incoming: number,
): PeerLiveState {
  if (mountStatuses.length > 0) {
    const down = mountStatuses.filter((status) => status !== undefined);
    if (down.length === 0) return "connected";
    if (down.length < mountStatuses.length) return "degraded";
    if (down.includes("dead")) return "dead";
    return down.every((status) => status === "unresponsive") ? "unresponsive" : "reconnecting";
  }
  return discoveredFresh || incoming > 0 ? "online" : "offline";
}

function Chip({ label, value }: { label: string; value: string }) {
  return (
    <span className="jobs-modal__summary-chip">
      <span className="jobs-modal__summary-label">{label}</span>
      <span className="jobs-modal__summary-value">{value}</span>
    </span>
  );
}

function PeerRow({ peer, discovered, mounts, incoming, now, client }: {
  peer: PairedPeer;
  discovered: DiscoveredPeer | undefined;
  mounts: Array<{ source: Source; status: string | undefined }>;
  incoming: number;
  now: number;
  client: WsClient;
}) {
  const fresh = !!discovered && now - discovered.lastSeen <= FRESH_WITHIN_MS;
  const live = peerLiveState(mounts.map((mount) => mount.status), fresh, incoming);
  const host = discovered?.host ?? peer.lastHost;
  const port = discovered?.port ?? peer.lastSftpPort;
  const address = host ? (port ? `${host}:${port}` : host) : null;
  const down = mounts.filter((mount) => mount.status !== undefined).length;
  const seen = discovered ? `seen ${ageLabel(now - discovered.lastSeen)}` : "not announced on the network";

  return (
    <div className="jobs-modal__row" data-testid="peer-row" data-fingerprint={peer.fingerprint} data-peer-state={live}>
      <div className="jobs-modal__row-header">
        <span className="jobs-modal__type">{peer.name}</span>
        {peer.os && <span className="jobs-modal__timestamp">{peer.os}</span>}
        <span className={`jobs-modal__state jobs-modal__state--${live}`} data-testid="peer-state">{STATE_LABEL[live]}</span>
        {mounts.length > 0 && (
          <button
            type="button"
            className="jobs-modal__source-reconnect"
            data-testid="peer-reconnect"
            onClick={() => {
              for (const mount of mounts) {
                client.sendIntent("ReconnectRemoteSource", undefined, { sourceId: mount.source.id });
              }
            }}
          >
            Reconnect now
          </button>
        )}
      </div>
      <div className="jobs-modal__paths">
        <span className="jobs-modal__path" title={address ?? undefined}>
          {address ? `${address} · ${seen}` : seen}
        </span>
      </div>
      <div className="jobs-modal__summary">
        <Chip label="We browse" value={mounts.length === 0 ? "nothing" : `${mounts.length} source${mounts.length === 1 ? "" : "s"}${down > 0 ? `, ${down} down` : ""}`} />
        <Chip label="They browse us" value={incoming === 0 ? "no" : `${incoming} session${incoming === 1 ? "" : "s"}`} />
      </div>
    </div>
  );
}

export function PeersTab({ client, now }: { client: WsClient; now: number }) {
  const state = useAppState();
  const paired = [...state.shareConfig.pairedPeers].sort((a, b) => a.name.localeCompare(b.name));
  const pairedFingerprints = new Set(paired.map((peer) => peer.fingerprint));
  const discoveredByFp = new Map(
    state.discoveredPeers.filter((peer) => peer.pubkeyFp).map((peer) => [peer.pubkeyFp as string, peer]),
  );
  const mountsByFp = new Map<string, Array<{ source: Source; status: string | undefined }>>();
  for (const source of Object.values(state.sources)) {
    if (source.kind !== "remote" || source.shadow) continue;
    const fingerprint = sourceFingerprint(source);
    if (!fingerprint) continue;
    const list = mountsByFp.get(fingerprint) ?? [];
    list.push({ source, status: state.remoteSourceStatus[source.id]?.status });
    mountsByFp.set(fingerprint, list);
  }
  const nearby = state.discoveredPeers
    .filter((peer) => !(peer.pubkeyFp && pairedFingerprints.has(peer.pubkeyFp)))
    .sort((a, b) => a.name.localeCompare(b.name));

  if (paired.length === 0 && nearby.length === 0) {
    return <div className="jobs-modal__empty">No paired or nearby peers.</div>;
  }

  return (
    <div data-testid="peers-view">
      {paired.length > 0 && (
        <section>
          <div className="jobs-modal__section-title">Paired peers</div>
          {paired.map((peer) => (
            <PeerRow
              key={peer.fingerprint}
              peer={peer}
              discovered={discoveredByFp.get(peer.fingerprint)}
              mounts={mountsByFp.get(peer.fingerprint) ?? []}
              incoming={state.incomingSessions[peer.fingerprint] ?? 0}
              now={now}
              client={client}
            />
          ))}
        </section>
      )}
      {nearby.length > 0 && (
        <section>
          <div className="jobs-modal__section-title">Nearby, not paired</div>
          {nearby.map((peer) => (
            <div className="jobs-modal__row" key={peer.id} data-testid="nearby-peer-row">
              <div className="jobs-modal__row-header">
                <span className="jobs-modal__type">{peer.name}</span>
                {peer.os && <span className="jobs-modal__timestamp">{peer.os}</span>}
                <span className={`jobs-modal__state jobs-modal__state--${now - peer.lastSeen <= FRESH_WITHIN_MS ? "online" : "offline"}`}>
                  {now - peer.lastSeen <= FRESH_WITHIN_MS ? "On the network" : "Stale"}
                </span>
              </div>
              <div className="jobs-modal__paths">
                <span className="jobs-modal__path">{peer.host}:{peer.port} · seen {ageLabel(now - peer.lastSeen)}</span>
              </div>
            </div>
          ))}
        </section>
      )}
    </div>
  );
}
