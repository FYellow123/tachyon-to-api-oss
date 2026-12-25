import { useState } from "react";
import { Button, Group, Switch, Text } from "@mantine/core";
import { api, type Problem, type Status } from "../../api";
import { Reveal } from "@ui/components/Reveal";
import { asProblem, useI18n } from "@ui/i18n";
import { Section } from "@ui/pages/settings/Section";

type Props = { status: Status; onStatus: (status: Status) => void; onError: (error: Problem | null) => void };

/// The trace log's switch. Not part of the form: it takes effect at once, and only for this run
/// of the app (the next start has it off again). While it is on, the day's folder is shown.
export function TraceSection({ status, onStatus, onError }: Props) {
  const { t } = useI18n();
  const [busy, setBusy] = useState(false);
  const { enabled, folder } = status.trace;

  async function flip(next: boolean) {
    setBusy(true);
    try {
      onStatus(await api.setTrace(next));
      onError(null);
    } catch (e) {
      onError(asProblem(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Section title={t("settings.section.trace")} hint={t("settings.trace.hint")}>
      <Switch
        label={t("settings.trace.switch")}
        description={t("settings.trace.switch.hint")}
        checked={enabled}
        disabled={busy || status.quitting !== null}
        onChange={(event) => flip(event.currentTarget.checked)}
      />
      <Reveal show={enabled} gap="sm">
        <Group gap="sm" wrap="nowrap" align="center">
          <Button
            variant="default"
            size="xs"
            style={{ flexShrink: 0 }} // the path next to it is long: it wraps, the button keeps its text
            onClick={() => api.openFolder("trace").catch((e) => onError(asProblem(e)))}
          >
            {t("settings.trace.open")}
          </Button>
          <Text size="xs" c="dimmed" style={{ overflowWrap: "anywhere" }}>
            {folder}
          </Text>
        </Group>
      </Reveal>
    </Section>
  );
}
