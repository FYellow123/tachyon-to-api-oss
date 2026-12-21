import { Fragment, memo, useState, type ReactNode } from "react";
import { Table, Text } from "@mantine/core";
import type { Lang, RequestRecord } from "../../api";
import { integer, listJoints, timeOf } from "../../format";
import { clientName, sourceName, useI18n, type MessageKey, type Translate } from "../../i18n";
import { mcpSubject, systemLabel } from "./mcp";
import { Duration, ResultBadge } from "./Result";

/// A column: its header, how a record shows in it, and how the cell is laid out. Short cells stay
/// on one line (nowrap); the others share what is left.
type Column = {
  header: MessageKey;
  cell: (r: RequestRecord, t: Translate, lang: Lang) => ReactNode;
  right?: boolean;
  nowrap?: boolean;
  mono?: boolean;
  breakWords?: boolean;
};

const TIME: Column = { header: "requests.col.time", cell: (r) => timeOf(r.started), nowrap: true, mono: true };
const CLIENT: Column = { header: "requests.col.client", cell: (r, t) => clientName(r.client, t), nowrap: true };
const DURATION: Column = { header: "requests.col.duration", cell: (r) => <Duration record={r} />, right: true, nowrap: true };
// Keyed by state: the badge pops in again when the request ends.
const RESULT: Column = { header: "requests.col.result", cell: (r, t) => <ResultBadge key={r.state} record={r} t={t} />, nowrap: true };

/// The chat requests (/v1/messages).
const CHAT: Column[] = [
  TIME,
  CLIENT,
  {
    header: "requests.col.model",
    cell: (r, t) => (
      <>
        <Text size="sm" span>
          {r.client_model || t("common.none")}
        </Text>
        {r.model && r.model !== r.client_model && (
          <Text size="xs" c="dimmed" span>
            {" → "}
            {r.model}
          </Text>
        )}
      </>
    ),
  },
  { header: "requests.col.effort", cell: (r, t) => r.effort ?? t("common.none") },
  DURATION,
  RESULT,
  { header: "requests.col.tool_calls", cell: (r, _t, lang) => integer(lang, r.tool_calls), right: true },
  { header: "requests.col.output", cell: (r, _t, lang) => integer(lang, r.output_chars), right: true },
];

/// The MCP tools' calls: what each asked for, the systems it reached and what came back.
const MCP: Column[] = [
  TIME,
  CLIENT,
  { header: "requests.col.tool", cell: (r) => r.mcp?.tool, nowrap: true, mono: true },
  { header: "requests.col.subject", cell: (r, t) => (r.mcp && mcpSubject(r.mcp)) || t("common.none"), breakWords: true },
  { header: "requests.col.systems", cell: (r, t, lang) => <Systems record={r} t={t} lang={lang} /> },
  DURATION,
  RESULT,
  { header: "requests.col.returned", cell: (r, _t, lang) => integer(lang, r.output_chars), right: true },
];

/// A day of the log: what its line says, and its requests (newest first).
export type DayRecords = { day: string; label: string; records: RequestRecord[] };

type Props = {
  days: DayRecords[]; // newest first
  empty: string; // under a day that has nothing to show
  onSelect: (id: string) => void;
};

/// Every request event and status change renders the page again: a table only when its
/// records did, and then only the rows of those that changed.
export const RequestTable = memo(function RequestTable(props: Props) {
  return <RecordTable {...props} columns={CHAT} />;
});

export const McpTable = memo(function McpTable(props: Props) {
  return <RecordTable {...props} columns={MCP} />;
});

/// One table for all the days shown: a line with the day, then that day's requests.
function RecordTable({ days, empty, onSelect, columns }: Props & { columns: Column[] }) {
  const { t } = useI18n();
  return (
    <div className="tta-table-wrap">
      <Table.ScrollContainer minWidth={680}>
        <Table highlightOnHover verticalSpacing={8} horizontalSpacing="sm" fz="sm">
          <Table.Thead>
            <Table.Tr>
              {columns.map((c) => (
                <Table.Th key={c.header} ta={c.right ? "right" : undefined}>
                  {t(c.header)}
                </Table.Th>
              ))}
            </Table.Tr>
          </Table.Thead>
          <Table.Tbody>
            {days.map(({ day, label, records }) => (
              <Fragment key={day}>
                <Table.Tr className="tta-day-row">
                  <Table.Td colSpan={columns.length}>{label}</Table.Td>
                </Table.Tr>
                {records.length === 0 && (
                  <Table.Tr className="tta-day-row" data-empty>
                    <Table.Td colSpan={columns.length}>{empty}</Table.Td>
                  </Table.Tr>
                )}
                {records.map((r) => (
                  <Row key={r.id} record={r} columns={columns} onSelect={onSelect} />
                ))}
              </Fragment>
            ))}
          </Table.Tbody>
        </Table>
      </Table.ScrollContainer>
    </div>
  );
}

type RowProps = { record: RequestRecord; columns: Column[]; onSelect: (id: string) => void };

const Row = memo(function Row({ record: r, columns, onSelect }: RowProps) {
  const { t, lang } = useI18n();
  // A new row slides in: the animation is its cells' (pages.css), and theirs only until it has
  // played, so that nothing in the log keeps one.
  const [fresh, setFresh] = useState(true);
  return (
    <Table.Tr
      className="tta-row"
      data-fresh={fresh || undefined}
      onAnimationEnd={(event) => event.animationName === "tta-row-in" && setFresh(false)}
      data-running={r.state === "running" || undefined}
      tabIndex={0}
      onClick={() => onSelect(r.id)}
      onKeyDown={(event) => event.key === "Enter" && onSelect(r.id)}
    >
      {columns.map((c) => (
        <Table.Td
          key={c.header}
          ta={c.right ? "right" : undefined}
          ff={c.mono ? "monospace" : undefined}
          style={c.nowrap ? { whiteSpace: "nowrap" } : c.breakWords ? { wordBreak: "break-word" } : undefined}
        >
          {c.cell(r, t, lang)}
        </Table.Td>
      ))}
    </Table.Tr>
  );
});

/// The systems an MCP call reached, the failed ones in red.
function Systems({ record, t, lang }: { record: RequestRecord; t: Translate; lang: Lang }) {
  const systems = record.mcp?.systems ?? [];
  if (systems.length === 0) return <>{t("common.none")}</>;
  const joints = listJoints(lang, systems.length);
  return (
    <>
      {systems.map((s, i) => (
        <Fragment key={i}>
          {joints[i]}
          <Text span size="sm" c={s.failed ? "red" : undefined} title={s.failed ? systemLabel(s, t) : undefined}>
            {sourceName(s.system, t)}
          </Text>
        </Fragment>
      ))}
    </>
  );
}
