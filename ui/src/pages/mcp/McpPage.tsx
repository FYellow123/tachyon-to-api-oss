import type { ReactNode } from "react";
import { Alert, Stack } from "@mantine/core";
import { api, type RequestRecord, type Status } from "../../api";
import { Reveal } from "../../components/Reveal";
import { useI18n } from "../../i18n";
import { useRun } from "../../useRun";
import { RequestsPage } from "../requests/RequestsPage";
import { KnowledgeTile } from "./KnowledgeTile";

type Props = {
  status: Status;
  onStatus: (status: Status) => void;
  todayRequests: RequestRecord[]; // every request of today: the log shows the MCP calls among them
  notice?: ReactNode; // above the connections
  children?: ReactNode; // between the connections and the log
};

/// The company knowledge search (MCP), a page of its own beside the one about Tachyon (the
/// user's choice, 2026-11-27): the connections, then the log of the MCP tools' calls, which goes
/// on into the earlier days. Like the Tachyon page it scrolls, and the navigation scrolls to its
/// parts, marked `data-part` (App.tsx). The systems' addresses and tokens stay in the settings.
export function McpPage({ status, onStatus, todayRequests, notice, children }: Props) {
  const { words } = useI18n();
  const { busy, error, setError, run } = useRun(onStatus);
  return (
    <div className="tta-home">
      <Stack gap="md" data-part="connections">
        {notice}
        <Reveal show={!!error} gap="md">
          <Alert color="red" withCloseButton onClose={() => setError(null)}>
            {words(error)}
          </Alert>
        </Reveal>
        <KnowledgeTile
          status={status}
          busy={busy}
          // Waits while the user logs in; the system's box shows the progress.
          onConnect={(services) => run("knowledge", () => api.knowledgeConnect(services))}
          onMcp={(enabled) => run("mcp", () => api.setKnowledgeMcp(enabled))}
          onClient={(client, enabled) => run(`mcp:${client}`, () => api.setKnowledgeMcpClient(client, enabled))}
          onSmb={(enabled) => run("smb", () => api.setKnowledgeSmb(enabled))}
          onTeams={(enabled) => run("teams", () => api.setKnowledgeTeams(enabled))}
          onTeamsPermission={() => run("teams", api.openTeamsPermission)}
          onStatus={onStatus}
        />
        {children}
      </Stack>
      <RequestsPage kind="mcp" todayRequests={todayRequests} />
    </div>
  );
}
