// How a request turned out: its duration (ticking while it runs) and a result badge.

import type { ReactNode } from "react";
import { Badge, Loader } from "@mantine/core";
import type { RequestRecord } from "../../api";
import { seconds } from "../../format";
import { useNow } from "../../fx";
import { useI18n, type Translate } from "../../i18n";

// Mantine clips a badge label, which leaves the result column too narrow for it.
const BADGE = { label: { overflow: "visible" } } as const;

/// The duration of a finished request, or the time so far of a running one (ticking). In a box of
/// its own (pages.css): the digits are all as wide as each other, and in the log the box is wide
/// enough for any time, so a time that ticks ten times a second moves nothing around it. Without
/// that the column was as wide as the digits shown ("1" is narrower than "4"), and every cell of
/// the row went left and right with it.
export function Duration({ record }: { record: RequestRecord }) {
  const { t, lang } = useI18n();
  let text: ReactNode = t("common.none");
  if (record.duration_ms !== null) text = t("requests.seconds", { value: seconds(lang, record.duration_ms) });
  else if (record.state === "running") text = <Elapsed started={record.started} />;
  return <span className="tta-duration">{text}</span>;
}

function Elapsed({ started }: { started: string }) {
  const { t, lang } = useI18n();
  const now = useNow(100);
  return <>{t("requests.seconds", { value: seconds(lang, Math.max(0, now - Date.parse(started))) })}</>;
}

/// Keyed by state where it is used, so it pops in again when the request ends.
export function ResultBadge({ record, t }: { record: RequestRecord; t: Translate }) {
  switch (record.state) {
    case "running":
      return (
        <Badge color="brand" styles={BADGE} leftSection={<Loader size={10} color="brand" />}>
          {t("requests.state.running")}
        </Badge>
      );
    case "error":
      return (
        <Badge className="tta-pop" color="red" styles={BADGE}>
          {/* status 0: no HTTP status (an MCP call) */}
          {record.error?.status ? t("requests.state.error", { status: record.error.status }) : t("requests.state.failed")}
        </Badge>
      );
    case "disconnected":
      return (
        <Badge className="tta-pop" color="gray" styles={BADGE}>
          {t("requests.state.disconnected")}
        </Badge>
      );
    case "interrupted":
      return (
        <Badge className="tta-pop" color="orange" styles={BADGE}>
          {t("requests.state.interrupted")}
        </Badge>
      );
    case "done":
      return (
        <Badge className="tta-pop" color={record.stop_reason === "tool_use" ? "violet" : "green"} styles={BADGE}>
          {record.mcp ? t("requests.state.done") : stopReason(record.stop_reason, t)}
        </Badge>
      );
  }
}

export function stopReason(reason: string | null, t: Translate): string {
  switch (reason) {
    case "end_turn":
    case "tool_use":
    case "stop_sequence":
      return t(`requests.stop.${reason}`);
    default:
      return reason ?? t("common.none");
  }
}
