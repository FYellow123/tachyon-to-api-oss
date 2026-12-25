import type { ReactNode } from "react";
import { Alert, Button, Group, Stack, Text } from "@mantine/core";
import { api, type RequestRecord, type Status } from "../../api";
import { Reveal } from "@ui/components/Reveal";
import { useI18n } from "@ui/i18n";
import { useRun } from "@ui/useRun";
import { DefaultModelTile } from "./DefaultModelTile";
import { LoginTile } from "./LoginTile";
import { NoticesTile } from "@ui/pages/notices/NoticesTile";
import { RoutingTile } from "./RoutingTile";
import { TodayTile } from "./TodayTile";

type Props = {
  status: Status;
  onStatus: (status: Status) => void;
  todayRequests: RequestRecord[];
  onOpenMcp: () => void; // the MCP box in the routing diagram: the MCP page
  right?: ReactNode; // what follows the status tiles in the right column
};

/// The banners and the status tiles: routing, the default model and the recent events on the left
/// (the user's choice, 2026-11-27), the login and today on the right.
export function StatusPage({ status, onStatus, todayRequests, onOpenMcp, right }: Props) {
  const { t, words } = useI18n();
  const { busy, error, setError, run } = useRun(onStatus);

  const quitting = status.quitting !== null;
  return (
    <Stack gap="md">
      {/* The banners open and close, so the tiles under them slide. */}
      <Reveal show={quitting} gap="md">
        <Alert color="orange">
          <Group justify="space-between">
            <Text size="sm">{t("status.quitting", { count: status.quitting ?? 0 })}</Text>
            <Button size="xs" color="orange" onClick={() => run("quit", api.quit)}>
              {t("status.quit_now")}
            </Button>
          </Group>
        </Alert>
      </Reveal>
      <Reveal show={!!status.server_error} gap="md">
        <Alert color="red">{t("status.server_error", { error: words(status.server_error) })}</Alert>
      </Reveal>
      <Reveal show={status.blocked_by !== null} gap="md">
        <Alert color="yellow">{t("status.blocked", { port: status.blocked_by ?? 0 })}</Alert>
      </Reveal>
      <Reveal show={!!status.credit_error} gap="md">
        <Alert color="red">{t("status.credit_error", { code: status.credit_error ?? "" })}</Alert>
      </Reveal>
      <Reveal show={status.update.state === "ready"} gap="md">
        <Alert color="teal">{t("status.update_ready", { version: status.update.state === "ready" ? status.update.version : "" })}</Alert>
      </Reveal>
      <Reveal show={!!error} gap="md">
        <Alert color="red" withCloseButton onClose={() => setError(null)}>
          {words(error)}
        </Alert>
      </Reveal>

      {/* Two columns of fixed widths, each tile as tall as what is in it (2026-11-20). What the
          page adds under them (the usage tile) goes on in the right one. */}
      <div className="tta-columns">
        <div className="tta-column">
        <RoutingTile
          status={status}
          busy={busy}
          onSwitch={(client, enabled) => run(client, () => api.setRouting(client, enabled))}
          onMaster={(enabled) => run("master", () => api.setMaster(enabled))}
          onRouteNow={() => run("route_now", api.routeNow)}
          // Takes minutes and runs beside the rest; the row shows the progress and any failure.
          onInstall={(client, kind) => api.installClient(client, kind).then(onStatus, () => {})}
          onOpenMcp={onOpenMcp}
        />

        <DefaultModelTile
          status={status}
          busy={busy}
          onModel={(model) => run("model", () => api.setDefaultModel(model))}
          onEffort={(effort) => run("effort", () => api.setDefaultEffort(effort))}
        />

        <NoticesTile notices={status.notices} />
        </div>

        <div className="tta-column">
        <LoginTile
          status={status}
          busy={busy}
          onRelogin={() => run("login", api.relogin)}
          onLogout={() => run("logout", api.logout)}
        />

        <TodayTile records={todayRequests} />

        {right}
        </div>
      </div>
    </Stack>
  );
}
