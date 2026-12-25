import { useState } from "react";
import { Accordion, Alert, Button, Group, Loader, Stack } from "@mantine/core";
import { api, type Folder, type Problem, type Status } from "./api";
import { Reveal } from "@ui/components/Reveal";
import { asProblem, useI18n } from "@ui/i18n";
import { DebugSection } from "@ui/pages/settings/DebugSection";
import { GeneralTile } from "@ui/pages/settings/GeneralTile";
import { KnowledgeSection } from "@ui/pages/settings/KnowledgeSection";
import { KnowledgeTile } from "@ui/pages/settings/KnowledgeTile";
import { SaveBar } from "@ui/pages/settings/SaveBar";
import { ServerSection } from "@ui/pages/settings/ServerSection";
import { UpdateTile } from "@ui/pages/settings/UpdateTile";
import { useSettingsForm } from "@ui/pages/settings/useSettingsForm";

type Props = { status: Status; onStatus: (status: Status) => void };

/// The settings this app shares with Tachyon to API, in the same words and the same order.
export function SettingsPage({ status, onStatus }: Props) {
  const { t, words } = useI18n();
  const { form, saved, loadError, update, setAddressBlocked, bar } = useSettingsForm(status, onStatus);
  // What a button of this page could not do (open a folder, an update): not the save bar's concern.
  const [actionError, setActionError] = useState<Problem | null>(null);

  if (loadError) return <Alert color="red">{t("settings.load_error", { error: words(loadError) })}</Alert>;
  if (!form || !saved) return <Loader size="sm" />;

  const open = (folder: Folder) => api.openFolder(folder).catch((e) => setActionError(asProblem(e)));
  return (
    <Stack gap="md" flex={1}>
      <Reveal show={!!actionError} gap="md">
        <Alert color="red" withCloseButton onClose={() => setActionError(null)}>
          {words(actionError)}
        </Alert>
      </Reveal>
      <GeneralTile form={form} update={update} />
      <UpdateTile status={status} onError={setActionError} />
      <KnowledgeTile form={form} status={status} update={update} />
      <Accordion variant="separated" chevronPosition="left">
        <Accordion.Item value="advanced">
          <Accordion.Control>{t("settings.advanced")}</Accordion.Control>
          <Accordion.Panel>
            <Stack gap="lg">
              <ServerSection form={form} update={update} saved={saved.server} url={status.url} onBlocked={setAddressBlocked} />
              <KnowledgeSection form={form} update={update} />
              <DebugSection form={form} update={update} />
            </Stack>
          </Accordion.Panel>
        </Accordion.Item>
      </Accordion>
      <Group>
        <Button variant="default" onClick={() => open("logs")}>
          {t("settings.open_logs")}
        </Button>
        <Button variant="default" onClick={() => open("data")}>
          {t("settings.open_data")}
        </Button>
      </Group>
      <SaveBar {...bar} />
    </Stack>
  );
}
