// English window text only this app has: the reference, the other languages have exactly the same
// keys. The rest is in ui/src/i18n.

export const en = {
  "app.title": "Knowledge MCP",
  "nav.group.mcp": "Company knowledge",
  "health.mcp_off": "MCP off",
  "settings.advanced": "Advanced",
  "settings.section.server": "MCP server",
  "settings.address": "Address",
  "settings.address.hint": "Claude Code, Codex, OpenCode and Kiro connect here; Tachyon to API uses the same address. If the port is taken, the next free one is used (up to +10).",
  "settings.address.https": "Only http works (the app does not support https).",
  "settings.address.remote": "Other computers can reach this address too, and search with your permissions.",
  "settings.address.other_proxy": "Tachyon to API is running on port {port}: after saving, the next free port is used.",
  "settings.address.not_here": "This computer has no address {host}: the app cannot listen there.",
  "settings.api_key.hint": "Empty: not checked. The registered clients get a new key by themselves.",
  "settings.debug.hint": "When on, the full text of every MCP search and read is kept and shown in the details of the calls, for 7 days. It holds company content and stays on this computer.",
  "settings.debug.switch": "Keep the full answers",
  "notice.listening": "Listening on {url}",
  "notice.cannot_listen": "The app cannot listen: {error}",
};

type Texts = Record<keyof typeof en, string>;
export type Messages = Texts;

declare module "@ui/i18n" {
  interface AppTexts extends Texts {}
}
