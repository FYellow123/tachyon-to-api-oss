import { Text } from "@mantine/core";
import type { Status } from "../../api";
import { Reveal } from "../../components/Reveal";
import { integer, locale } from "../../format";
import { useI18n } from "../../i18n";

/// The file server's line under the diagram, at the right edge under its box (the user's choice
/// among four designs, 2026-12-01): what it is doing in bold, then the numbers. The progress bar
/// is the box itself (McpDiagram), so the line has none. Its box already says "checking", so the
/// line closes then.
export function SmbLine({ status }: { status: Status }) {
  const { lang, t, words } = useI18n();
  const smb = status.knowledge.smb;
  const mcpOn = status.url !== null && status.knowledge.mcp;
  const count = (n: number) => integer(lang, n);

  let what: string | null = null;
  let detail: string | null = null;
  let warn = false;
  if (smb.enabled && smb.indexing) {
    if (smb.total > 0) {
      const percent = Math.min(99, Math.floor((smb.progress / smb.total) * 100));
      what = t("status.smb.updating");
      detail = t("status.smb.progress", { percent: String(percent), done: count(smb.progress), total: count(smb.total) });
    } else {
      what = t("status.smb.building");
      detail = t("status.smb.so_far", { count: count(smb.progress) });
    }
  } else if (!smb.enabled) {
    what = t("status.smb.off", { server: smb.server });
    detail = t("status.smb.off.hint");
  } else if (smb.state === "unreachable") {
    what = t("status.smb.unreachable");
    detail = words(smb.error) || null;
    warn = true;
  } else if (smb.state === "connected") {
    if (smb.indexed_at !== null) {
      const when = new Date(smb.indexed_at * 1000).toLocaleString(locale(lang), { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });
      what = t("status.smb.indexed", { files: count(smb.files) });
      detail = t("status.smb.indexed_at", { when });
    } else {
      what = t("status.smb.connected");
      detail = mcpOn ? null : t("status.smb.mcp_off");
    }
  }
  const line = what && [what, detail].filter(Boolean).join(" · ");
  return (
    <Reveal show={what !== null}>
      <Text size="xs" c="dimmed" className="tta-smb-line" title={line ?? undefined}>
        <Text span inherit fw={600} c={warn ? "var(--tta-warn)" : "var(--mantine-color-text)"}>
          {what}
        </Text>
        {detail && ` · ${detail}`}
      </Text>
    </Reveal>
  );
}
