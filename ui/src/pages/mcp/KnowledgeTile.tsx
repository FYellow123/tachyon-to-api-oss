import { Anchor, Button, Group, Stack, Switch, Text } from "@mantine/core";
import { LINKS, type LinkId, type McpClientId, type Status } from "../../api";
import { Reveal } from "../../components/Reveal";
import { Smooth } from "../../components/Smooth";
import { Tile } from "../../components/Tile";
import { listText } from "../../format";
import { flip } from "../../fx";
import { clientName, serviceName, useI18n } from "../../i18n";
import { McpDiagram, needsConnect } from "./McpDiagram";
import { SmbLine } from "./SmbLine";
import { TeamsLine } from "./TeamsLine";

type Props = {
  status: Status;
  busy: ReadonlySet<string>;
  onConnect: (services: LinkId[]) => void;
  onMcp: (enabled: boolean) => void;
  onClient: (client: McpClientId, enabled: boolean) => void; // one of the clients' own switch
  onSmb: (enabled: boolean) => void;
  onTeams: (enabled: boolean) => void;
  onTeamsPermission: () => void; // macOS refuses the Teams app's data: to the system settings
  onStatus: (status: Status) => void;
};

/// The company knowledge search, the MCP page's one tile (the user's choice of two layouts,
/// 2026-11-27): the MCP switch in the title row, what it does now, the diagram (whose boxes say
/// how each system is and connect it, and switch the search on and off for each of Claude Code,
/// Codex, OpenCode and Kiro), the line of Teams (the chats left out) and the file server's (its
/// index, or the progress of making it). Why a system cannot be reached, or why its last connect failed, is written under
/// that (each line opens and closes, and so does the row they share with "connect all", which
/// connects every system that needs it when there are two or more). So is what to do when macOS keeps the app from the
/// Teams app's data, with the way to the system settings and to switch Teams off (its box opens the settings then).
export function KnowledgeTile({ status, busy, onConnect, onMcp, onClient, onSmb, onTeams, onTeamsPermission, onStatus }: Props) {
  const { t, lang, words } = useI18n();
  const knowledge = status.knowledge;
  const teams = knowledge.teams;
  const quitting = status.quitting !== null;
  const connecting = busy.has("knowledge") || LINKS.some((s) => knowledge[s].state === "connecting");
  const missing = LINKS.filter((s) => needsConnect(knowledge[s]));

  const mcp = (
    <Group gap={8} wrap="nowrap">
      <Text size="xs" c="dimmed">
        MCP
      </Text>
      <Switch
        size="lg"
        aria-label={t("status.knowledge.mcp")}
        title={t("status.knowledge.mcp")}
        checked={knowledge.mcp}
        disabled={quitting || busy.has("mcp")}
        onChange={(event) => flip(event, onMcp)}
      />
    </Group>
  );
  const registered = listText(
    lang,
    knowledge.registered.map((c) => clientName(c, t)),
  );
  // The reasons the boxes have no room for.
  const details = LINKS.map((service) => {
    const link = knowledge[service];
    const args = { service: serviceName(service), error: words(link.error) };
    if (link.state === "unreachable") return { key: service, text: t("status.knowledge.unreachable", args), color: "var(--tta-warn)" };
    if (link.error) return { key: service, text: t("status.knowledge.failed", args), color: "var(--tta-err)" };
    return { key: service, text: null, color: undefined };
  });

  return (
    <Tile title={t("status.knowledge")} extra={mcp}>
      {/* On and off it may take another line. */}
      <Smooth>
        <Text size="xs" c="dimmed" mb="md">
          {knowledge.mcp
            ? registered
              ? t("status.knowledge.mcp.on", { clients: registered })
              : t("status.knowledge.mcp.on.none")
            : t("status.knowledge.mcp.off")}
        </Text>
      </Smooth>
      <McpDiagram
        status={status}
        busy={busy}
        canConnect={!quitting && !connecting}
        onConnect={(service) => onConnect([service])}
        onClient={onClient}
        onSmb={onSmb}
        onTeams={onTeams}
        onTeamsPermission={onTeamsPermission}
      />
      <div className="tta-mcp-lines">
        <TeamsLine status={status} onStatus={onStatus} />
        <SmbLine status={status} />
      </div>
      <Reveal show={teams.enabled && teams.found && teams.blocked}>
        <Text size="xs" c="var(--tta-warn)" mt="sm" style={{ wordBreak: "break-word" }}>
          {t("teams.line.blocked", { app: t("app.title") })}{" "}
          <Anchor component="button" type="button" inherit onClick={onTeamsPermission}>
            {t("teams.line.settings")}
          </Anchor>
          {" · "}
          <Anchor component="button" type="button" inherit disabled={quitting || busy.has("teams")} onClick={() => onTeams(false)}>
            {t("teams.line.off")}
          </Anchor>
        </Text>
      </Reveal>
      <Reveal show={details.some((line) => line.text !== null) || missing.length > 1}>
        <Group justify="space-between" align="center" wrap="nowrap" gap="sm" mt="sm">
          <Stack gap={2} style={{ minWidth: 0 }}>
            {details.map((line) => (
              <Reveal key={line.key} show={line.text !== null} gap={2}>
                <Text size="xs" c={line.color} style={{ wordBreak: "break-word" }}>
                  {line.text}
                </Text>
              </Reveal>
            ))}
          </Stack>
          {missing.length > 1 && (
            <Button
              size="xs"
              title={t("status.knowledge.hint")}
              onClick={() => onConnect(missing)}
              disabled={quitting || connecting}
              style={{ flexShrink: 0, marginLeft: "auto" }}
            >
              {t("status.knowledge.connect_all")}
            </Button>
          )}
        </Group>
      </Reveal>
    </Tile>
  );
}
