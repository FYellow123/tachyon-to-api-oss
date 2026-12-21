import { useState } from "react";
import { Alert, Badge, Button, Checkbox, Code, CopyButton, Group, List, Modal, Stack, Text } from "@mantine/core";
import { api, CLIENTS, type ClientId, type Installation, type Problem, type Status } from "../../api";
import { Reveal } from "../../components/Reveal";
import { Smooth } from "../../components/Smooth";
import { Tile } from "../../components/Tile";
import { asProblem, clientName, useI18n, type MessageKey } from "../../i18n";


type Props = { status: Status; onStatus: (status: Status) => void };

/// How Claude Code and OpenCode are installed. What the app installs (Claude Code's native
/// install, the OpenCode desktop app) it uninstalls too; the other ways come with their command.
export function ClientsTile({ status, onStatus }: Props) {
  const { t, words } = useI18n();
  const [uninstalling, setUninstalling] = useState<ClientId | null>(null);
  return (

    <Tile>
      <Text fw={750} className="tta-display">
        {t("settings.section.clients")}
      </Text>
      <Text size="xs" c="dimmed" mb="sm">
        {t("settings.clients.hint")}
      </Text>
      <Stack gap="lg">
        {CLIENTS.map((client) => {
          const state = status.clients[client];
          const installed = state.installations.length > 0;
          return (
            <div key={client}>
              <Group gap="xs" mb={6}>
                <Text fw={600} size="sm">
                  {clientName(client, t)}
                </Text>
                <Badge size="sm" variant="light" color={installed ? "teal" : "gray"}>
                  {t(installed ? "settings.clients.installed" : "settings.clients.missing")}
                </Badge>
              </Group>
              {/* An install or an uninstall changes what is listed. */}
              <Smooth>
                {!installed && (
                  <Text size="sm" c="dimmed">
                    {t("settings.clients.missing.hint")}
                  </Text>
                )}
                <Stack gap="sm">
                  {state.installations.map((installation) => (
                    <InstallationRow
                      key={`${installation.kind}|${installation.path}`}
                      installation={installation}
                      busy={state.busy !== null || status.quitting !== null}
                      uninstalling={state.busy === "uninstalling"}
                      onUninstall={() => setUninstalling(client)}
                    />
                  ))}
                </Stack>
              </Smooth>
              <Reveal show={!!state.error && state.busy === null}>
                <Text size="xs" c="var(--tta-err)" mt={6} style={{ wordBreak: "break-word" }}>
                  {t("settings.clients.failed", { error: words(state.error) })}
                </Text>
              </Reveal>
            </div>
          );
        })}
      </Stack>
      {uninstalling && (
        <UninstallModal client={uninstalling} status={status} onStatus={onStatus} onClose={() => setUninstalling(null)} />
      )}
    </Tile>

  );
}

function kindText(installation: Installation, t: (key: MessageKey, args?: Record<string, string>) => string): string {
  const name = t(`settings.clients.kind.${installation.kind}` as MessageKey, { editor: installation.editor ?? "" });
  return installation.version ? `${name} · ${installation.version}` : name;
}

type RowProps = { installation: Installation; busy: boolean; uninstalling: boolean; onUninstall: () => void };

function InstallationRow({ installation, busy, uninstalling, onUninstall }: RowProps) {
  const { t } = useI18n();
  return (
    <Group justify="space-between" wrap="nowrap" align="flex-start" gap="md">
      <div style={{ minWidth: 0 }}>
        <Text size="sm" fw={500}>
          {kindText(installation, t)}
        </Text>
        <Text size="xs" c="dimmed" ff="monospace" style={{ wordBreak: "break-all" }}>
          {installation.path}
        </Text>
        {!installation.removable && (
          <Text size="xs" c="dimmed" mt={4}>
            {installation.command
              ? t("settings.clients.by_command")
              : t(installation.kind === "claude_desktop" ? "settings.clients.by_system.claude_desktop" : "settings.clients.by_system")}
          </Text>
        )}
        {!installation.removable && installation.command && (
          <Group gap={6} mt={4} wrap="nowrap">
            <Code style={{ wordBreak: "break-all" }}>{installation.command}</Code>
            <CopyButton value={installation.command}>
              {({ copied, copy }) => (
                <Button size="compact-xs" variant="subtle" onClick={copy}>
                  {t(copied ? "common.copied" : "common.copy")}
                </Button>
              )}
            </CopyButton>
          </Group>
        )}
      </div>
      {installation.removable && (
        <Button
          size="xs"
          variant="default"
          c="var(--tta-err)"
          style={{ flexShrink: 0 }}
          onClick={onUninstall}
          loading={uninstalling}
          disabled={busy}
        >
          {t("settings.clients.uninstall")}
        </Button>
      )}
    </Group>
  );
}

type ModalProps = { client: ClientId; status: Status; onStatus: (status: Status) => void; onClose: () => void };

/// Confirm an uninstall; the config and history go too only when asked.
function UninstallModal({ client, status, onStatus, onClose }: ModalProps) {
  const { t, words } = useI18n();
  const state = status.clients[client];
  const [deleteData, setDeleteData] = useState(false);
  const [error, setError] = useState<Problem | null>(null);
  const working = state.busy === "uninstalling";
  const removable = state.installations.filter((i) => i.removable);
  const others = state.installations.filter((i) => !i.removable);

  async function uninstall() {
    setError(null);
    try {
      onStatus(await api.uninstallClient(client, deleteData));
      onClose();
    } catch (e) {
      setError(asProblem(e));
    }
  }

  return (
    <Modal
      opened
      onClose={() => !working && onClose()}
      title={<Text fw={700}>{t("settings.clients.uninstall.title", { client: clientName(client, t) })}</Text>}
      size="lg"
      centered
    >
      <Stack gap="sm">
        <Text size="sm">{t("settings.clients.uninstall.removes")}</Text>
        <List size="xs" spacing={2}>
          {removable
            .flatMap((i) => i.removes)
            .map((path) => (
              <List.Item key={path}>
                <Text size="xs" ff="monospace" style={{ wordBreak: "break-all" }}>
                  {path}
                </Text>
              </List.Item>
            ))}
        </List>
        <Text size="xs" c="dimmed">
          {t("settings.clients.uninstall.routing")}
        </Text>
        {others.length > 0 && (
          <Text size="xs" c="dimmed">
            {t("settings.clients.uninstall.others", { others: others.map((i) => kindText(i, t)).join("、") })}
          </Text>
        )}
        <Checkbox
          mt="xs"
          label={t("settings.clients.uninstall.delete_data")}
          checked={deleteData}
          disabled={state.data.length === 0 || working}
          onChange={(event) => setDeleteData(event.currentTarget.checked)}
        />
        <Reveal show={deleteData} gap="sm">
          <Alert color="red" variant="light">
            <Text size="xs">{t("settings.clients.uninstall.delete_data.warning")}</Text>
            <List size="xs" spacing={2} mt={4}>
              {state.data.map((path) => (
                <List.Item key={path}>
                  <Text size="xs" ff="monospace" style={{ wordBreak: "break-all" }}>
                    {path}
                  </Text>
                </List.Item>
              ))}
            </List>
            {others.length > 0 && (
              <Text size="xs" mt={4}>
                {t("settings.clients.uninstall.delete_data.shared")}
              </Text>
            )}
          </Alert>
        </Reveal>
        <Reveal show={!!error} gap="sm">
          <Alert color="red" style={{ wordBreak: "break-word" }}>
            {words(error)}
          </Alert>
        </Reveal>
        <Group justify="flex-end" gap="xs" mt="sm">
          <Button variant="default" onClick={onClose} disabled={working}>
            {t("common.cancel")}
          </Button>
          <Button color="red" onClick={uninstall} loading={working}>
            {t("settings.clients.uninstall")}
          </Button>
        </Group>
      </Stack>
    </Modal>
  );
}
