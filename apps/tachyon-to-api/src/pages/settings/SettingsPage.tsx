import { useState } from "react";
import { Alert, Button, Group, Loader, Stack } from "@mantine/core";
import { api, type Problem, type Status } from "../../api";
import { Reveal } from "@ui/components/Reveal";
import { asProblem, useI18n } from "@ui/i18n";
import { GeneralTile } from "@ui/pages/settings/GeneralTile";
import { KnowledgeTile } from "@ui/pages/settings/KnowledgeTile";
import { SaveBar } from "@ui/pages/settings/SaveBar";
import { UpdateTile } from "@ui/pages/settings/UpdateTile";
import { useSettingsForm } from "@ui/pages/settings/useSettingsForm";
import { AdvancedSettings } from "./AdvancedSettings";
import { capacityValid } from "./CapacitySection";
import { ClientsTile } from "./ClientsTile";

type Props = { status: Status; onStatus: (status: Status) => void };

/// The default model and effort, like the switches, are set on the status page (the model in the
/// tray too): what the form holds of them is never saved (the app keeps its own).
export function SettingsPage({ status, onStatus }: Props) {
  const { t, words } = useI18n();
  const { form, saved, loadError, update, take, setAddressBlocked, bar } = useSettingsForm(status, onStatus);
  // What a button of this page could not do (open a folder, an update, the trace log): not the
  // save bar's concern.
  const [actionError, setActionError] = useState<Problem | null>(null);

  if (loadError) return <Alert color="red">{t("settings.load_error", { error: words(loadError) })}</Alert>;
  if (!form || !saved) return <Loader size="sm" />;

  const capacitiesValid = Object.values(form.models.capacity).every(capacityValid);
  const valid = bar.valid && form.tachyon.tool_namespaces.length > 0 && capacitiesValid;

  // A measurement already saved its value.
  function capacityMeasured(model: string, bytes: number) {
    take((settings) => ({ ...settings, models: { ...settings.models, capacity: { ...settings.models.capacity, [model]: bytes } } }));
  }

  return (
    <Stack gap="md" flex={1}>
      <Reveal show={!!actionError} gap="md">
        <Alert color="red" withCloseButton onClose={() => setActionError(null)}>
          {words(actionError)}
        </Alert>
      </Reveal>

      <GeneralTile form={form} update={update} />

      <UpdateTile status={status} onError={setActionError} />

      <ClientsTile status={status} onStatus={onStatus} />

      <KnowledgeTile form={form} status={status} update={update} />

      <AdvancedSettings
        form={form}
        update={update}
        savedCapacity={saved.models.capacity}
        onCapacityMeasured={capacityMeasured}
        savedServer={saved.server}
        url={status.url}
        onAddressBlocked={setAddressBlocked}
        status={status}
        onStatus={onStatus}
        onError={setActionError}
      />

      <Group>
        <Button variant="default" onClick={() => api.openFolder("logs").catch((e) => setActionError(asProblem(e)))}>
          {t("settings.open_logs")}
        </Button>
        <Button variant="default" onClick={() => api.openFolder("data").catch((e) => setActionError(asProblem(e)))}>
          {t("settings.open_data")}
        </Button>
      </Group>

      <SaveBar {...bar} valid={valid} />
    </Stack>
  );
}
