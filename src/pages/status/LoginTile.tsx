import { useState } from "react";
import { Badge, Button, Group, Loader, Popover, Stack, Text } from "@mantine/core";
import type { Status } from "../../api";
import { Tile } from "../../components/Tile";
import { useI18n } from "../../i18n";

type LoginTileProps = { status: Status; busy: ReadonlySet<string>; onRelogin: () => void; onLogout: () => void };

export function LoginTile({ status, busy, onRelogin, onLogout }: LoginTileProps) {
  const { t, words } = useI18n();
  const login = status.login;
  const working = login.state === "checking" || login.state === "logging_in" || busy.has("logout");
  const [confirming, setConfirming] = useState(false);

  // Every state has the same shape, so the tile keeps its height (the routing tile beside it spans
  // this row, 2026-11-06): an icon, two lines (the second cut to one line, in full on hover), and
  // the buttons.
  let badge;
  let icon;
  let tone: "user" | "busy" | "error" | "idle";
  let title: string;
  let detail = "";
  switch (login.state) {
    case "checking":
    case "logging_in":
      badge = (
        <Badge key="working" className="tta-pop" color="yellow" leftSection={<Loader size={10} color="yellow" />}>
          {t(login.state === "checking" ? "status.login.checking" : "status.login.logging_in")}
        </Badge>
      );
      tone = "busy";
      icon = <Loader size={18} color="var(--tta-accent)" />;
      title = t(login.state === "checking" ? "status.login.checking" : "status.login.logging_in");
      if (login.state === "logging_in" && login.visible) detail = t("status.login.window");
      break;
    case "logged_in":
      badge = (
        <Badge key="in" className="tta-pop" color="green">
          {t("status.login.logged_in")}
        </Badge>
      );
      tone = "user";
      icon = Array.from(login.name.trim())[0] ?? "?";
      title = login.name;
      detail = login.email;
      break;
    case "failed":
      badge = (
        <Badge key="failed" className="tta-pop" color="red">
          {t("status.login.failed")}
        </Badge>
      );
      tone = "error";
      icon = "!";
      title = t("status.login.failed");
      detail = words(login.error);
      break;
    case "logged_out":
    case "declined":
      // Declined (the login window was closed) reads "not logged in": nobody logged out.
      title = t(login.state === "declined" ? "status.login.failed" : "status.login.logged_out");
      badge = (
        <Badge key="out" className="tta-pop" color="gray">
          {title}
        </Badge>
      );
      tone = "idle";
      icon = "–";
      detail = t(login.state === "declined" ? "status.login.declined.hint" : "status.login.logged_out.hint");
      break;
  }
  const body = (
    <Group gap="sm" wrap="nowrap" w="100%">
      <span className="tta-avatar" data-tone={tone} aria-hidden="true">
        {icon}
      </span>
      <div style={{ minWidth: 0 }}>
        <Text fw={700} size="sm" truncate title={title}>
          {title}
        </Text>
        <Text size="xs" c={tone === "error" ? "var(--tta-err)" : "dimmed"} truncate title={detail || undefined}>
          {detail || "\u00a0" /* an empty line keeps the height */}
        </Text>
      </div>
    </Group>
  );
  const disabled = working || status.quitting !== null;
  const loggedOut = login.state === "logged_out" || login.state === "declined";
  return (
    <Tile title={t("status.login")} extra={badge}>
      <Stack gap="sm" align="flex-start">
        {body}
        <Group gap="xs">
          <Button
            variant={loggedOut ? "filled" : "default"}
            onClick={onRelogin}
            loading={busy.has("login")}
            disabled={disabled}
          >
            {t(loggedOut ? "status.login_now" : "status.relogin")}
          </Button>
          {(login.state === "logged_in" || login.state === "failed") && (
            <Popover opened={confirming} onChange={setConfirming} width={300} position="bottom-start" withArrow shadow="md">
              <Popover.Target>
                <Button
                  variant="subtle"
                  color="red"
                  c="var(--tta-err)" // Mantine's dark red text on this subtle button is nearly white
                  onClick={() => setConfirming((open) => !open)}
                  loading={busy.has("logout")}
                  disabled={disabled}
                >
                  {t("status.logout")}
                </Button>
              </Popover.Target>
              <Popover.Dropdown>
                <Text size="sm">{t("status.logout.confirm")}</Text>
                <Group justify="flex-end" gap="xs" mt="sm">
                  <Button size="xs" variant="default" onClick={() => setConfirming(false)}>
                    {t("common.cancel")}
                  </Button>
                  <Button
                    size="xs"
                    color="red"
                    onClick={() => {
                      setConfirming(false);
                      onLogout();
                    }}
                  >
                    {t("status.logout")}
                  </Button>
                </Group>
              </Popover.Dropdown>
            </Popover>
          )}
        </Group>
      </Stack>
    </Tile>
  );
}
