// Window text in Japanese, Chinese and English. The language comes from the Rust side
// (Status.language: [ui] language, or the OS display language).

import { createContext, useContext } from "react";
import type { ClientId, Lang, Link, Notice, Problem } from "../api";
import { en, type MessageKey, type Messages } from "./en";
import { ja } from "./ja";
import { problemText } from "./problems";
import { zh } from "./zh";

export type { MessageKey };
export { asProblem, problemText } from "./problems";

const MESSAGES: Record<Lang, Messages> = { en, ja, zh };

export type Translate = (key: MessageKey, args?: Record<string, string | number>) => string;

export function translator(lang: Lang): Translate {
  const messages = MESSAGES[lang] ?? en;
  return (key, args) => fill(messages[key] ?? en[key] ?? key, args);
}

function fill(template: string, args?: Record<string, string | number>): string {
  if (!args) return template;
  return template.replace(/\{(\w+)\}/g, (whole, name: string) =>
    name in args ? String(args[name]) : whole,
  );
}

/// The language to use before the Rust side has answered.
export function browserLanguage(): Lang {
  const primary = (navigator.language || "en").split("-")[0].toLowerCase();
  return primary === "ja" || primary === "zh" ? primary : "en";
}

export function clientName(client: string, t: Translate): string {
  if (client === "claude_code") return "Claude Code";
  if (client === "codex") return "Codex";
  if (client === "opencode") return "OpenCode";
  if (client === "kiro") return "Kiro"; // only in "mcp_failed": Kiro gets the MCP server, not the routing
  return t("requests.client.other");
}

/// "confluence" -> "Confluence".
export function serviceName(service: string): string {
  if (service === "sharepoint") return "SharePoint";
  return service.charAt(0).toUpperCase() + service.slice(1);
}

/// A system the company search reaches (SourceId): a service by its name, "smb" as the file server.
export function sourceName(source: string, t: Translate): string {
  return source === "smb" ? t("requests.mcp.smb") : serviceName(source);
}

/// The state of a Confluence / Jira / Bitbucket / Backlog / SharePoint connection in a sentence
/// (`service`: whose; SharePoint has a login where the others have a token).
export function linkText(link: Link, t: Translate, words: Words, service?: string): string {
  switch (link.state) {
    case "connected":
      return t("status.knowledge.state.connected", { user: link.user ?? "" });
    case "invalid":
      return t(service === "sharepoint" ? "status.knowledge.state.login_invalid" : "status.knowledge.state.invalid");
    case "unreachable":
      return t("status.knowledge.state.unreachable", { error: words(link.error) });
    case "checking":
      return t("status.knowledge.state.checking");
    case "connecting":
      return t("status.knowledge.state.connecting");
    default:
      return t("status.knowledge.state.none");
  }
}

export function noticeText(notice: Notice, t: Translate, words: Words): string {
  const args: Record<string, string> = { ...notice.args };
  if (notice.error) args.error = words(notice.error);
  if (args.client) args.client = clientName(args.client as ClientId, t);
  if (args.service) args.service = serviceName(args.service);
  return t(`notice.${notice.key}` as MessageKey, args);
}

/// "CLAUDE_OPUS" -> "Opus", "GPT" -> "GPT".
export function familyName(family: string): string {
  const name = family.replace(/^CLAUDE_/, "");
  return name.length <= 3 ? name : name.charAt(0) + name.slice(1).toLowerCase();
}

/// A problem in the window's language ("" for none).
export type Words = (problem: Problem | null | undefined) => string;

export function wordsFor(lang: Lang): Words {
  return (problem) => (problem ? problemText(problem, lang) : "");
}

export const I18nContext = createContext<{ lang: Lang; t: Translate; words: Words }>({
  lang: "en",
  t: translator("en"),
  words: wordsFor("en"),
});

export function useI18n() {
  return useContext(I18nContext);
}
