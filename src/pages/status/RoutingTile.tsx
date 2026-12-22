import { useEffect, useRef, useState } from "react";
import { Button, Menu, Progress, Switch, Text } from "@mantine/core";
import { CLIENTS, onClientProgress, type ClientId, type ClientProgress, type ClientState, type InstallKind, type Status } from "../../api";
import { Tile } from "../../components/Tile";
import { Reveal } from "../../components/Reveal";
import { Smooth } from "../../components/Smooth";
import { megabytes } from "../../format";
import { flip } from "../../fx";
import { clientName, useI18n, type MessageKey, type Translate } from "../../i18n";
import { FlowDiagram } from "./FlowDiagram";

type Props = {
  status: Status;
  busy: ReadonlySet<string>;
  onSwitch: (client: ClientId, enabled: boolean) => void;
  onMaster: (enabled: boolean) => void;
  onRouteNow: () => void; // route Claude Code though sessions of it are running
  onInstall: (client: ClientId, kind?: InstallKind) => void; // kind: one of its `installs`; none: the usual one
  onOpenMcp: () => void; // the MCP box clicked in the diagram
};

/// The download progress of the installs running now.
function useProgress(status: Status): Partial<Record<ClientId, ClientProgress>> {
  const [progress, setProgress] = useState<Partial<Record<ClientId, ClientProgress>>>({});
  useEffect(() => {
    const unlisten = onClientProgress((p) => setProgress((current) => ({ ...current, [p.client]: p })));
    return () => {
      unlisten.then((stop) => stop());
    };
  }, []);
  // A download that is over takes its progress with it: the next one starts from nothing.
  const downloading = CLIENTS.filter((client) => status.clients[client].busy === "downloading").join();
  useEffect(() => {
    setProgress((current) => {
      const kept = Object.entries(current).filter(([client]) => downloading.includes(client));
      return kept.length === Object.keys(current).length ? current : Object.fromEntries(kept);
    });
  }, [downloading]);
  return progress;
}

/// A routing switch per client, under the diagram of the requests going through the proxy (whose
/// client boxes do the same when clicked); the master switch in the title row pauses all routing
/// (the client switches are greyed out then and keep their state). A client that is not installed
/// has an install button instead of its switch (with a choice, where the app can install more than
/// one kind of it: Codex's command line or desktop app). What a row says only some of the time (a download's
/// bar, why an install failed, that the routing is not on yet, that Claude Code waits for its
/// running sessions to end, that a client keeps its own models) opens and closes.
export function RoutingTile({ status, busy, onSwitch, onMaster, onRouteNow, onInstall, onOpenMcp }: Props) {
  const { t, words } = useI18n();
  const progress = useProgress(status);
  // Whose choice of what to install is open: by its button, or by its box in the diagram.
  const [choosing, setChoosing] = useState<ClientId | null>(null);
  // How many sessions Claude Code's routing waits for, kept while that line closes.
  const sessions = useRef(0);
  const quitting = status.quitting !== null;
  const paused = !status.master;
  const master = (
    <Switch
      size="lg"
      aria-label={t("status.master")}
      checked={status.master}
      disabled={quitting || busy.has("master")}
      onChange={(event) => flip(event, onMaster)}
    />
  );
  const installButton = (state: ClientState, installing: boolean, onClick?: () => void) => (
    <Button size="xs" onClick={onClick} loading={installing} disabled={quitting || state.installs.length === 0 || state.busy !== null}>
      {t("status.client.install")}
    </Button>
  );
  return (
    <Tile title={t("status.routing")} extra={master}>
      <FlowDiagram
        status={status}
        busy={busy}
        onSwitch={onSwitch}
        onInstall={(client) => (status.clients[client].installs.length > 1 ? setChoosing(client) : onInstall(client))}
        onOpenMcp={onOpenMcp}
      />
      {CLIENTS.map((client) => {
        const state = status.clients[client];
        const installed = state.installations.length > 0;
        // Shown until it is found installed (an uninstall in progress keeps the switch).
        const installing = state.busy === "downloading" || state.busy === "installing";
        const downloading = state.busy === "downloading";
        const failed = !installed && !installing && !!state.error;
        const wanted = installed && !paused && status.switches[client] && !status.routed[client];
        // Claude Code waits for its running sessions to end (they would be moved to the proxy).
        const waiting = wanted && client === "claude_code" && status.waiting !== null;
        if (waiting) sessions.current = status.waiting ?? 0;
        const pending = wanted && !waiting;
        // Logged in: it keeps its own models, and Tachyon's are only added.
        const ownModels = installed && status.routed[client] && status.own_models[client];
        const total = downloading ? (progress[client]?.total ?? null) : null;
        const received = progress[client]?.received ?? 0;
        return (
          <div key={client} className="tta-route-row" data-paused={paused || undefined}>
            <div style={{ flex: 1, minWidth: 0 }}>
              <Text fw={700} size="sm">
                {clientName(client, t)}
              </Text>
              <Smooth>
                {/* tta-nums: the megabytes of a download count up several times a second. */}
                <Text size="xs" c="dimmed" className="tta-nums">
                  {installed && !installing
                    ? t(`status.routing.${client}` as MessageKey)
                    : installText(client, state, progress[client], t)}
                </Text>
              </Smooth>
              <Reveal show={installing}>
                <Progress mt={6} size="sm" value={total ? (received / total) * 100 : 100} animated={!total} striped={!total} />
              </Reveal>
              <Reveal show={failed}>
                <Text size="xs" c="var(--tta-err)" mt={4} style={{ wordBreak: "break-word" }}>
                  {t("status.client.install_failed", { error: words(state.error) })}
                </Text>
              </Reveal>
              <Reveal show={pending}>
                <Text size="xs" c="var(--tta-warn)" mt={4}>
                  {t("status.routing.pending")}
                </Text>
              </Reveal>
              <Reveal show={ownModels}>
                <Text size="xs" c="dimmed" mt={4}>
                  {t("status.routing.own_models", { client: clientName(client, t) })}
                </Text>
              </Reveal>
              {client === "claude_code" && (
                <Reveal show={waiting}>
                  <Text size="xs" c="var(--tta-warn)" mt={4}>
                    {t("status.routing.waiting", { count: sessions.current })}
                  </Text>
                  <Button size="compact-xs" variant="default" mt={6} onClick={onRouteNow} disabled={quitting || busy.has("route_now")}>
                    {t("status.routing.route_now")}
                  </Button>
                </Reveal>
              )}
            </div>
            {installed && !installing ? (
              <Switch
                size="lg"
                aria-label={clientName(client, t)}
                checked={status.switches[client]}
                disabled={quitting || paused || busy.has(client)}
                onChange={(event) => flip(event, (enabled) => onSwitch(client, enabled))}
              />
            ) : state.installs.length > 1 ? (
              <Menu position="bottom-end" withinPortal opened={choosing === client} onChange={(opened) => setChoosing(opened ? client : null)}>
                <Menu.Target>{installButton(state, installing)}</Menu.Target>
                <Menu.Dropdown>
                  {state.installs.map((kind) => (
                    <Menu.Item key={kind} onClick={() => onInstall(client, kind)}>
                      {t(`status.client.install.${client}.${kind}` as MessageKey)}
                    </Menu.Item>
                  ))}
                </Menu.Dropdown>
              </Menu>
            ) : (
              installButton(state, installing, () => onInstall(client))
            )}
          </div>
        );
      })}
    </Tile>
  );
}

/// What a client that is not installed says: what the install does, or how far it is.
function installText(client: ClientId, state: ClientState, progress: ClientProgress | undefined, t: Translate): string {
  if (state.busy === "downloading") {
    const received = megabytes(progress?.received ?? 0);
    return progress?.total
      ? t("status.client.downloading", { received, total: megabytes(progress.total) })
      : t("status.client.downloading_unknown", { received });
  }
  if (state.busy === "installing") return t("status.client.installing");
  if (state.installs.length === 0) return t("status.client.not_installable");
  return t(`status.client.missing.${client}` as MessageKey);
}
