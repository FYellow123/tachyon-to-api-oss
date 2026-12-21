import { Switch } from "@mantine/core";
import { useI18n } from "../../i18n";
import { Section } from "./Section";
import type { SectionProps } from "./form";

/// Debug mode ([debug] enabled): keeps every request's full prompt and raw output, and every MCP
/// call's full answer, for the details on the request log and the MCP calls. Saved with the form;
/// takes effect for what comes after the save.
export function DebugSection({ form, update }: SectionProps) {
  const { t } = useI18n();
  return (
    <Section title={t("settings.section.debug")} hint={t("settings.debug.hint")}>
      <Switch
        label={t("settings.debug.switch")}
        description={t("settings.debug.switch.hint")}
        checked={form.debug.enabled}
        onChange={(event) => update("debug", { enabled: event.currentTarget.checked })}
      />
    </Section>
  );
}
