import { Accordion, Stack } from "@mantine/core";
import { useI18n } from "@ui/i18n";
import { AliasSection } from "./AliasSection";
import { KnowledgeSection } from "@ui/pages/settings/KnowledgeSection";
import { CapacitySection } from "./CapacitySection";
import { DebugSection } from "@ui/pages/settings/DebugSection";
import { EffortSection } from "./EffortSection";
import type { Problem, Settings, Status } from "../../api";
import type { SectionProps } from "@ui/pages/settings/form";
import { ServerSection } from "@ui/pages/settings/ServerSection";
import { TachyonSection } from "./TachyonSection";
import { TraceSection } from "./TraceSection";

type Props = SectionProps & {
  /// [models] capacity as saved (see CapacitySection).
  savedCapacity: Record<string, number>;
  onCapacityMeasured: (model: string, bytes: number) => void;
  savedServer: Settings["server"]; // [server] as saved (see ServerSection)
  url: string | null; // where the proxy listens now
  onAddressBlocked: (blocked: boolean) => void;
  // For the trace log's switch, which is not part of the form.
  status: Status;
  onStatus: (status: Status) => void;
  onError: (error: Problem | null) => void;
};

/// What the model list hangs on besides the settings: whether the user is logged in, and the
/// model data in use (its last update among the recent events). Not the login's state itself: a
/// login that fails passes through several, and each would ask for the list again.
function modelsKey(status: Status): string {
  const catalog = status.notices.filter((n) => n.key === "catalog_updated").map((n) => n.time).pop() ?? "";
  return `${status.login.state === "logged_in"} ${catalog}`;
}

/// The settings most users never touch, folded away.
export function AdvancedSettings(props: Props) {
  const { form, update, savedCapacity, onCapacityMeasured, savedServer, url, onAddressBlocked, status, onStatus, onError } = props;
  const { t } = useI18n();
  return (
    <Accordion variant="separated" chevronPosition="left">
      <Accordion.Item value="advanced">
        <Accordion.Control>{t("settings.advanced")}</Accordion.Control>
        <Accordion.Panel>
          <Stack gap="lg">
            <ServerSection form={form} update={update} saved={savedServer} url={url} onBlocked={onAddressBlocked} />
            <TachyonSection form={form} update={update} />
            <KnowledgeSection form={form} update={update} />
            <AliasSection form={form} update={update} />
            <CapacitySection form={form} update={update} saved={savedCapacity} refresh={modelsKey(status)} onMeasured={onCapacityMeasured} />
            <EffortSection form={form} update={update} />
            <DebugSection form={form} update={update} />
            <TraceSection status={status} onStatus={onStatus} onError={onError} />
          </Stack>
        </Accordion.Panel>
      </Accordion.Item>
    </Accordion>
  );
}
