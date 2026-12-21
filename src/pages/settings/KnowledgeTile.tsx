import { Button, Group, PasswordInput, Stack, Text } from "@mantine/core";
import { SERVICES, type Settings, type Status } from "../../api";
import { Tile } from "../../components/Tile";
import { linkText, serviceName, useI18n } from "../../i18n";
import type { Update } from "./form";

type Props = { form: Settings; status: Status; update: Update };

/// The Confluence / Jira / Bitbucket / Backlog tokens: created by "connect" on the status page, or
/// pasted here. Clearing one (and saving) disconnects it; the token on the server is left alone.
/// SharePoint has no token (the app uses the login window's session): its row says how it is and
/// disconnects it, also when the settings are saved.
export function KnowledgeTile({ form, status, update }: Props) {
  const { t, words } = useI18n();
  const sharepoint = form.knowledge.sharepoint;
  // Disconnected here, not saved yet: the app still shows it connected.
  const leaving = !sharepoint.connected && status.knowledge.sharepoint.state !== "none";
  return (
    <Tile>
      <Text fw={750} className="tta-display">
        {t("settings.knowledge")}
      </Text>
      <Text size="xs" c="dimmed" mb="sm">
        {t("settings.knowledge.hint")}
      </Text>
      <Stack gap="md">
        {SERVICES.map((service) => {
          const value = form.knowledge[service];
          return (
            <Group key={service} align="flex-end" wrap="nowrap" gap="xs">
              <PasswordInput
                style={{ flex: 1 }}
                label={t("settings.knowledge.token", { service: serviceName(service) })}
                description={linkText(status.knowledge[service], t, words)}
                value={value.token}
                onChange={(event) => update("knowledge", { [service]: { ...value, token: event.currentTarget.value } })}
              />
              <Button
                variant="default"
                disabled={!value.token}
                onClick={() => update("knowledge", { [service]: { ...value, token: "" } })}
              >
                {t("settings.knowledge.clear")}
              </Button>
            </Group>
          );
        })}
        <Group align="center" justify="space-between" wrap="nowrap" gap="xs">
          <div style={{ minWidth: 0 }}>
            <Text size="sm" fw={500}>
              SharePoint
            </Text>
            <Text size="xs" c="dimmed">
              {leaving ? t("settings.knowledge.sharepoint.leaving") : linkText(status.knowledge.sharepoint, t, words, "sharepoint")}
            </Text>
            <Text size="xs" c="dimmed">
              {t("settings.knowledge.sharepoint.hint")}
            </Text>
          </div>
          <Button
            variant="default"
            style={{ flexShrink: 0 }}
            disabled={!sharepoint.connected}
            onClick={() => update("knowledge", { sharepoint: { ...sharepoint, connected: false } })}
          >
            {t("settings.knowledge.disconnect")}
          </Button>
        </Group>
      </Stack>
    </Tile>
  );
}
