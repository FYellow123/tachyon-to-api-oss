// The prompt and raw output kept for a request in debug mode (an MCP call: its answer).

import { useState } from "react";
import { Alert, Button, Code, CopyButton, Group, ScrollArea, Stack, Tabs, Text } from "@mantine/core";
import { api, type Problem, type RequestRecord } from "../../api";
import { Reveal } from "../../components/Reveal";
import { asProblem, useI18n } from "../../i18n";

type DumpTexts = { prompt: string | null; output: string | null };

export function Dump({ record }: { record: RequestRecord }) {
  const { t, words } = useI18n();
  const [dump, setDump] = useState<DumpTexts | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<Problem | null>(null);

  // Nothing kept (debug mode and the trace log were off): nothing to show.
  if (!record.dumped) return null;
  if (!dump) {
    return (
      <Stack gap="xs" align="flex-start">
        <Button
          variant="light"
          loading={loading}
          onClick={() => {
            setLoading(true);
            setError(null);
            api
              .requestDump(record.id)
              .then(setDump)
              .catch((e) => setError(asProblem(e)))
              .finally(() => setLoading(false));
          }}
        >
          {t(record.mcp ? "requests.dump.mcp_load" : "requests.dump.load")}
        </Button>
        <Reveal show={!!error} gap="xs">
          <Alert color="red">{words(error)}</Alert>
        </Reveal>
      </Stack>
    );
  }
  if (record.mcp) return <DumpText text={dump.output} />;
  return (
    <Tabs defaultValue="prompt">
      <Tabs.List>
        <Tabs.Tab value="prompt">{t("requests.dump.prompt")}</Tabs.Tab>
        <Tabs.Tab value="output">{t("requests.dump.output")}</Tabs.Tab>
      </Tabs.List>
      <Tabs.Panel value="prompt" pt="xs">
        <DumpText text={dump.prompt} />
      </Tabs.Panel>
      <Tabs.Panel value="output" pt="xs">
        <DumpText text={dump.output} />
      </Tabs.Panel>
    </Tabs>
  );
}

function DumpText({ text }: { text: string | null }) {
  const { t } = useI18n();
  if (text === null) {
    return (
      <Text size="sm" c="dimmed">
        {t("requests.dump.missing")}
      </Text>
    );
  }
  return (
    <Stack gap="xs">
      <Group justify="flex-end">
        <CopyButton value={text}>
          {({ copied, copy }) => (
            <Button size="compact-xs" variant="light" color={copied ? "teal" : undefined} onClick={copy}>
              {copied ? t("common.copied") : t("common.copy")}
            </Button>
          )}
        </CopyButton>
      </Group>
      <ScrollArea h="calc(100vh - 260px)" type="auto">
        <Code block style={{ whiteSpace: "pre-wrap", wordBreak: "break-word" }}>
          {text}
        </Code>
      </ScrollArea>
    </Stack>
  );
}
