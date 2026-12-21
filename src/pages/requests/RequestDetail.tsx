import { Alert, Code, Group, Stack, Table, Text } from "@mantine/core";
import type { McpCall, RequestRecord } from "../../api";
import { ArrowIcon } from "../../components/icons";
import { integer, seconds } from "../../format";
import { clientName, useI18n, type MessageKey } from "../../i18n";
import { Dump } from "./Dump";
import { argumentsOf, argumentText, systemsText } from "./mcp";
import { Duration, ResultBadge, stopReason } from "./Result";

/// The ways a request's Tachyon chat comes about (RequestRecord.chat) that have a text.
const CHATS = ["continued", "resumed", "first", "unmatched", "full", "unusable", "off", "free", "single"];

export function RequestDetail({ record }: { record: RequestRecord }) {
  const { t, lang, words } = useI18n();
  const yesNo = (value: boolean) => t(value ? "common.yes" : "common.no");
  const count = (value: number) => integer(lang, value);
  const chat = record.chat && CHATS.includes(record.chat) ? t(`requests.chat.${record.chat}` as MessageKey) : (record.chat ?? t("common.none"));
  const duration = record.duration_ms !== null ? t("requests.seconds", { value: seconds(lang, record.duration_ms) }) : t("common.none");
  const head: [MessageKey, string][] = [
    ["requests.field.id", record.id],
    ["requests.field.started", record.started],
    ["requests.field.client", clientName(record.client, t)],
    ["requests.field.user_agent", record.user_agent || t("common.none")],
  ];
  const keyed = (list: [MessageKey, string][]): [string, string][] => list.map(([key, value]) => [t(key), value]);
  const mcp = record.mcp;
  const rows: [string, string][] = mcp ? mcpRows(mcp) : keyed([...head, ...messageRows()]);

  function mcpRows(mcp: McpCall): [string, string][] {
    const args = Object.entries(argumentsOf(mcp)).map(([name, value]): [string, string] => [t("requests.field.mcp_arg", { name }), argumentText(value)]);
    return [
      ...keyed(head),
      [t("requests.field.mcp_tool"), mcp.tool],
      ...args,
      [t("requests.field.mcp_systems"), systemsText(mcp.systems, t, lang)],
      [t("requests.field.duration"), duration],
      [t("requests.col.returned"), count(record.output_chars)],
    ];
  }

  function messageRows(): [MessageKey, string][] {
    return [
      ["requests.field.client_model", record.client_model || t("common.none")],
      ["requests.field.model", record.model ?? t("common.none")],
      ["requests.field.effort", record.effort ?? t("common.none")],
      ["requests.field.stream", yesNo(record.stream)],
      ["requests.field.thinking", yesNo(record.thinking)],
      ["requests.field.tools", count(record.tools)],
      ["requests.field.files", count(record.files)],
      ["requests.field.prompt_chars", count(record.prompt_chars)],
      ["requests.field.chat", chat],
      ["requests.field.sent_chars", record.chat ? count(record.sent_chars) : t("common.none")],
      ["requests.field.duration", duration],
      ["requests.field.stop_reason", stopReason(record.stop_reason, t)],
      ["requests.field.tool_calls", count(record.tool_calls)],
      ["requests.field.bridge_rounds", count(record.bridge_rounds)],
      ["requests.field.output_chars", count(record.output_chars)],
      ["requests.field.thinking_chars", count(record.thinking_chars)],
      ["requests.field.web_sources", count(record.web_sources)],
    ];
  }
  return (
    <Stack gap="md">
      <Group gap="sm">
        <span className="tta-big" style={{ fontSize: 30 }}>
          <Duration record={record} />
        </span>
        <ResultBadge key={record.state} record={record} t={t} />
      </Group>
      {record.model && (
        <div className="tta-map">
          <Code>{record.client_model || t("common.none")}</Code>
          <ArrowIcon width={16} height={16} color="var(--mantine-color-dimmed)" />
          <Code style={{ boxShadow: "inset 0 0 0 1px var(--tta-accent)" }}>{record.model}</Code>
          {record.effort && <Code>{record.effort}</Code>}
        </div>
      )}
      {record.error && (
        <Alert color="red" title={record.error.status ? `${t("requests.field.error")} ${record.error.status}` : t("requests.field.error")}>
          <Text size="sm" style={{ whiteSpace: "pre-wrap", wordBreak: "break-word" }}>
            {record.error.problem ? words(record.error.problem) : record.error.message}
          </Text>
        </Alert>
      )}
      <Table withRowBorders={false} verticalSpacing={2} fz="sm">
        <Table.Tbody>
          {rows.map(([label, value]) => (
            <Table.Tr key={label}>
              <Table.Td c="dimmed" w={180} style={{ verticalAlign: "top" }}>
                {label}
              </Table.Td>
              <Table.Td style={{ wordBreak: "break-word" }}>{value}</Table.Td>
            </Table.Tr>
          ))}
        </Table.Tbody>
      </Table>
      {/* Reset when the request ends: only then is its output written. */}
      <Dump key={record.state} record={record} />
    </Stack>
  );
}
