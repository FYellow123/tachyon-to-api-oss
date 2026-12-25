// Calls of the MCP tools (search / read) in the request log: what they asked and whom.

import type { Lang, McpCall } from "../../api";
import { listText } from "../../format";
import { sourceName, type Translate } from "../../i18n";

/// The arguments by name: none when the client sent no object (they are optional in MCP).
export function argumentsOf(call: McpCall): Record<string, unknown> {
  const a = call.arguments;
  return a !== null && typeof a === "object" && !Array.isArray(a) ? (a as Record<string, unknown>) : {};
}

/// What a call asked for: a search's query (or its CQL / JQL), a read's id.
export function mcpSubject(call: McpCall): string {
  const text = (value: unknown) => (typeof value === "string" ? value : "");
  const a = argumentsOf(call);
  return call.tool === "read" ? text(a.id) : text(a.query) || text(a.cql) || text(a.jql);
}

/// An argument as shown: text as it is, anything else as JSON.
export function argumentText(value: unknown): string {
  return typeof value === "string" ? value : JSON.stringify(value);
}

type SystemCall = McpCall["systems"][number];

/// A system a call reached: "Jira", or "Jira (failed)".
export function systemLabel({ system, failed }: SystemCall, t: Translate): string {
  const name = sourceName(system, t);
  return failed ? t("requests.mcp.system_failed", { name }) : name;
}

/// The systems a call reached: "Confluence and Jira (failed)" / "Confluence、Jira（失敗）".
export function systemsText(systems: SystemCall[], t: Translate, lang: Lang): string {
  return systems.length === 0 ? t("common.none") : listText(lang, systems.map((s) => systemLabel(s, t)));
}
