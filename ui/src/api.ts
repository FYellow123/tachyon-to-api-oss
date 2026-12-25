// The contract between the window and the Rust side of each app: commands, events and the shapes
// they carry, as far as both apps have them. Field names are the Rust struct fields (snake_case).
//
// An app has more of its own in its src/api.ts, which adds to the interfaces here (`declare
// module "@ui/api"`): Status, Settings, ClientState, HealthStates and AppNotices.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Lang = "ja" | "zh" | "en";
export type ClientId = "claude_code" | "codex" | "opencode";
export const CLIENTS: ClientId[] = ["claude_code", "codex", "opencode"];
export const isClient = (client: string): client is ClientId => (CLIENTS as string[]).includes(client);
/// What the company knowledge search (MCP) is registered in: the clients, and Kiro, which only
/// gets the search (its own agent is not routed). In the order the MCP page's diagram shows them.
export type McpClientId = ClientId | "kiro";
export const MCP_CLIENTS: McpClientId[] = ["claude_code", "codex", "opencode", "kiro"];
/// The company's systems the app keeps a token for (Atlassian's three, and Backlog).
export type ServiceId = "confluence" | "jira" | "bitbucket" | "backlog";
export const SERVICES: ServiceId[] = ["confluence", "jira", "bitbucket", "backlog"];
/// What the user connects by logging in: those, and SharePoint (no token: the app keeps the login
/// session, in memory only).
export type LinkId = ServiceId | "sharepoint";
/// In the order the status page shows them: the first two in its first row, the others below.
export const LINKS: LinkId[] = ["sharepoint", "backlog", "confluence", "jira", "bitbucket"];
/// What the MCP search asks: those, the company file server (searched by file name; nothing
/// to connect, the user's own account reads it), and the messages the Teams app keeps on this computer.
export type SourceId = LinkId | "smb" | "teams";
/// What went wrong (src-tauri/src/problem.rs): a sentence (`key` of src/i18n/problems.json and
/// its `args`) and why. The window words it in its own language (problemText), so the text
/// follows a change of language. `cause`: an error of the system or a library in its own words,
/// `kind` when it is a common one the app words itself; or another problem under this one.
export type Problem = {
  key: string;
  args?: Record<string, string>;
  cause?: { type: "error"; kind?: string; text: string } | { type: "problem"; problem: Problem };
  also?: Problem[]; // other problems of the same thing, after this one
};

/// Something that happened, shown under "recent events". The window turns `key` + `args` into
/// text in its own language (see NOTICE_KEYS); the log file has the English text.
export type Notice = {
  time: string; // "HH:MM:SS", local
  level: "info" | "warn" | "error";
  key: NoticeKey;
  args: Record<string, string>;
  error?: Problem; // what `{error}` in its text says
};

/// The events both apps tell of, with the args they pass. `client` is a ClientId (the "mcp_" ones: a
/// McpClientId), `service` a LinkId.
export const NOTICE_KEYS = {
  listening: ["url"], // the proxy listens on url
  port_changed: ["wanted", "port"], // the wanted port was taken; listens on port instead
  cannot_listen: ["error"], // the proxy could not start
  knowledge_library: ["error"], // the DLL of the company search could not be loaded
  settings_saved: [],
  update_ready: ["version"], // an update was downloaded: installed when the app quits
  knowledge_connected: ["service", "user"], // a login window connected service: the app created a token for user
  knowledge_connect_failed: ["service", "error"],
  knowledge_invalid: ["service"], // the service's token was accepted before and is not any more
  knowledge_login_invalid: ["service"], // SharePoint's login is not accepted any more, and the app could not log in again by itself
  mcp_on: [], // the MCP switch is on: the search is registered in the installed ones of Claude Code, OpenCode and Kiro whose own switch is on
  mcp_off: [], // the MCP switch is off: the search is taken out of all their configs
  mcp_client_on: ["client"], // the client's own switch under the MCP switch is on: the search is registered in it
  mcp_client_off: ["client"], // and off: taken out of its config
  mcp_failed: ["client", "error"], // could not change the client's config for the MCP server
  smb_on: ["server"], // the file server is searched (its box in the diagram was clicked)
  smb_off: ["server"],
  teams_on: [], // the Teams messages on this computer are searched (their box in the diagram was clicked)
  teams_off: [],
  smb_indexed: ["files"], // the index of the file server's file names was made (anew): files in it
} as const;
/// The events only one app tells of.
export interface AppNotices {}
export type NoticeKey = keyof typeof NOTICE_KEYS | keyof AppNotices;

/// How the app is, for the pill at the top right and the tray icon's dot. An app adds its own;
/// which one counts when there are several is the Rust side's to say (compute_health).
export interface HealthStates {
  ok: true;
  error: true; // it does not listen, or cannot do its work
  knowledge: true; // the MCP switch is on and a company system does not take its token any more
}
export type Health = keyof HealthStates;

/// Automatic updates (checked at startup and every 24 hours; installed when the app quits, or at
/// once with "restart to install").
export type UpdateState =
  | { state: "off" } // a development build (it has no update source)
  | { state: "checking" }
  | { state: "latest"; checked: string } // nothing newer; checked: local "YYYY-MM-DD HH:MM"
  | { state: "downloading"; version: string }
  | { state: "ready"; version: string } // downloaded and verified: installed when the app quits
  | { state: "failed"; error: Problem };

/// How a client is installed. The app installs and uninstalls "native" (Claude Code's and
/// Codex's command lines, as their own installers put them) and "desktop" (the OpenCode desktop
/// app, and OpenAI's ChatGPT app with Codex in it);
/// the others count as installed and come with the command that uninstalls them, if any.
export type InstallKind =
  | "native"
  | "desktop"
  | "npm"
  | "winget"
  | "homebrew"
  | "scoop"
  | "chocolatey"
  | "script" // OpenCode's install script (~/.opencode/bin)
  | "extension" // Claude Code's or Codex's extension in an editor (`editor`)
  | "other"; // found on PATH, origin unknown

export type Installation = {
  kind: InstallKind;
  path: string; // the program, or the folder it is installed in
  version: string | null;
  editor: string | null; // "extension": "VS Code", "Cursor", ...
  removable: boolean; // uninstall_client removes it
  removes: string[]; // what uninstalling it deletes (removable ones)
  command: string | null; // otherwise, the command that uninstalls it (when there is one)
};

/// One client as it was found on this computer.
export interface ClientState {
  installations: Installation[]; // empty: not installed
}

export interface Status {
  seq: number; // higher in every status the app sends than in the one before: of two, the newer (see newer)
  language: Lang; // the UI language in effect ([ui] language, or the OS display language)
  version: string; // the running app's version
  url: string | null; // the app's address once it listens
  server_error: Problem | null; // why it does not listen
  quitting: number | null; // set while the app quits: requests still running (null: not quitting)
  health: Health;
  notices: Notice[]; // the last 50, oldest first
  update: UpdateState;
  clients: Record<ClientId, ClientState>;
  knowledge: KnowledgeStatus;
}

/// none: no token; invalid: the server takes the token as anonymous (revoked, expired, wrong);
/// unreachable: the server could not be asked; connecting: a login window is open for it.
/// SharePoint has a login session in place of a token: none = not connected, invalid = the
/// session is not accepted and the app could not log in again by itself.
export type LinkState = "none" | "checking" | "connected" | "invalid" | "unreachable" | "connecting";

export type Link = {
  state: LinkState;
  user: string | null; // who the token belongs to (connected)
  error: Problem | null; // why it is unreachable, or why the last connect failed
};

/// The company file server: searched by file name, from an index of the names the app keeps.
/// unknown: not asked yet, or switched off (it is not asked then).
export type SmbStatus = {
  enabled: boolean; // the user's switch ([knowledge.smb] enabled): a click on its box in the diagram
  server: string; // "fileserver"
  state: "unknown" | "checking" | "connected" | "unreachable";
  error: Problem | null; // why it is unreachable
  shares: number; // shares the user can read
  files: number; // files in the index
  indexed_at: number | null; // when the index was made, seconds since 1970 (null: there is none yet)
  indexing: boolean; // the index is being made or refreshed now
  progress: number; // folders and files gone through so far
  total: number; // about how many there are (what the index before held); 0: not known (the first index)
};

/// The messages the Teams app keeps on this computer.
export type TeamsStatus = {
  enabled: boolean; // the user's switch ([knowledge.teams] enabled): a click on its box in the diagram
  found: boolean; // the Teams app has data on this computer
  blocked: boolean; // macOS does not let the app read it: the user has to allow it in the system settings
  chats: number | null; // chats there are; null: not read yet
  excluded: number; // those of them the user left out
};

/// A chat, channel or meeting the Teams app keeps messages of.
export type TeamsChat = {
  id: string;
  name: string; // "Team > Channel", the chat's name, or who it is with; empty: it has none
  kind: "channel" | "group" | "meeting" | "one_to_one";
  team: { id: string; name: string; channel: string } | null; // of a channel; channel empty: the team's first one ("General")
  last: number; // when its last message was written, ms since 1970
};

/// `excluded`: what is left out, by level: chats (their id), teams (their id, "team:…") and kinds
/// ("kind:one_to_one"). A team's or kind's own word counts for the chats that come later.
export type TeamsList = { chats: TeamsChat[]; excluded: string[] };

/// A level to leave out or take back in; `above`: the levels it is in, the nearest first; `below`:
/// those in it, which follow it.
export type TeamsChoice = { level: string; above: string[]; below: string[] };

/// Confluence / Jira / Bitbucket / Backlog / SharePoint, the file server, Teams, and the MCP server (/mcp) that searches them.
export type KnowledgeStatus = {
  mcp: boolean; // the switch ([knowledge] mcp): registered in the user configs of the installed ones of `clients` while on
  clients: Record<McpClientId, boolean>; // each one's own switch under it ([knowledge.clients]): a click on its box in the diagram
  kiro: boolean; // Kiro (the IDE or the CLI) is installed; the others: Status.clients
  registered: McpClientId[]; // the ones whose config has the MCP server now
  smb: SmbStatus;
  teams: TeamsStatus;
  revision: number; // bumped when the app changes [knowledge] itself (a connect, the switch): reload the settings
} & Record<LinkId, Link>;

export type RequestState = "running" | "done" | "error" | "disconnected" | "interrupted";

/// One /v1/messages request, or one call of the MCP tools (`mcp` set). Pushed as a "request" event
/// when it starts, each time its record changes while it runs (the model and the chat it got, the
/// systems an MCP call reached), and when it ends. Whatever is about Tachyon skips the MCP calls.
export type RequestRecord = {
  id: string; // 8 hex chars, as in the log file
  started: string; // local time, "2026-10-30T10:01:02.345+09:00"
  client: ClientId | "other"; // from the User-Agent
  user_agent: string;
  client_model: string; // the model the client asked for
  model: string | null; // the Tachyon model (null: failed before it was resolved)
  effort: string | null;
  stream: boolean;
  thinking: boolean; // thinking shown to the client
  tools: number; // tools the client offered
  files: number; // attachments
  prompt_chars: number; // the whole conversation as one prompt
  /// How the request's Tachyon chat came about: "continued" / "resumed" went on in the chat kept
  /// for the conversation; "first", "unmatched", "full", "unusable", "off", "free" and "single"
  /// started a new one. null: a record from before session reuse.
  chat: string | null;
  sent_chars: number; // what Tachyon was actually sent: all of it, or only what is new
  state: RequestState;
  duration_ms: number | null; // set when it ends
  stop_reason: string | null; // end_turn / tool_use / stop_sequence
  tool_calls: number; // tool calls returned to the client
  bridge_rounds: number; // continuations the proxy ran itself
  output_chars: number;
  thinking_chars: number;
  web_sources: number;
  /// message: what the client (an MCP call: the model) was answered, English; problem: what went
  /// wrong for the window (none for an MCP call, and in the records from before 2026-12).
  error: { status: number; message: string; problem?: Problem } | null;
  dumped: boolean; // debug mode was on: request_dump has its prompt/output (an MCP call: its output)
  /// Set for a call of the MCP tools instead of a /v1/messages request: its answer's characters
  /// are in output_chars, an error's message is the answer; the Tachyon fields stay empty.
  mcp: McpCall | null;
};

export type McpCall = {
  tool: "search" | "read";
  arguments: unknown; // as the client sent them (an object of query, sources, cql, jql, limit / id, offset; or not)
  systems: { system: SourceId; failed: boolean }[]; // talked to, in the order they finished
};

/// server::AddressCheck. taken / other_proxy: the proxy would take the next free port (up to +10);
/// not_here / failed: it cannot listen there at all.
export type AddressCheck =
  | { state: "free" }
  | { state: "taken" }
  | { state: "other_proxy" }
  | { state: "not_here"; error: Problem }
  | { state: "failed"; error: Problem };

/// config.toml, which both apps share: each shows and saves its own part of it.
export interface Settings {
  server: { host: string; port: number; api_key: string };
  login: { timeout_seconds: number };
  ui: { language: "auto" | Lang };
  debug: { enabled: boolean };
  /// Tokens are kept in plain text in config.toml. token_id: a token the app created (revoked at
  /// the next connect); empty for a token typed in. `mcp` is changed by setKnowledgeMcp only,
  /// `clients` by setKnowledgeMcpClient, `smb.enabled` by setKnowledgeSmb, `teams` by setKnowledgeTeams and
  /// chooseKnowledgeTeams. `sharepoint.connected`
  /// is set by a connect; saving the settings can only clear it (disconnect).
  knowledge: {
    mcp: boolean;
    clients: Record<McpClientId, boolean>;
    smb: { enabled: boolean; server: string };
    teams: { enabled: boolean; excluded: string[]; included: string[] };
    sharepoint: { url: string; connected: boolean };
  } & Record<ServiceId, { url: string; token: string; token_id: string }>;
}

export type Folder = "logs" | "data" | "trace";

/// Of two statuses, the one the app sent later. They reach the window by two ways, the events
/// and what a command returns, in no order.
export function newer(current: Status | null, next: Status): Status {
  return current && current.seq > next.seq ? current : next;
}

/// The commands both apps have.
export const api = {
  status: () => invoke<Status>("status"),
  /// Days that have a request log, newest first ("2026-10-30"); kept 7 days.
  requestDays: () => invoke<string[]>("request_days"),
  /// A day's requests, newest first (today's include the running ones).
  requestLog: (day: string) => invoke<RequestRecord[]>("request_log", { day }),
  /// The full prompt and raw output of a request made in debug mode (null: not kept / deleted).
  requestDump: (id: string) => invoke<{ prompt: string | null; output: string | null }>("request_dump", { id }),
  getSettings: () => invoke<Settings>("get_settings"),
  /// Applies everything right away (a new port re-listens and re-routes). Rejects with a message
  /// when a value is invalid.
  saveSettings: (settings: Settings) => invoke<Status>("save_settings", { settings }),
  /// What listening on a new proxy address would meet (asked before it is saved).
  checkAddress: (host: string, port: number) => invoke<AddressCheck>("check_address", { host, port }),
  openFolder: (folder: Folder) => invoke<void>("open_folder", { folder }),
  /// Look for an update now; the progress arrives as status events (Status.update).
  checkUpdate: () => invoke<void>("check_update"),
  /// "Restart to install": quit, install the downloaded update behind the progress window
  /// (UpdateWindow.tsx), and start the app again.
  installUpdate: () => invoke<void>("install_update"),
  /// Connect Confluence / Jira / Bitbucket / Backlog / SharePoint in one login window, in turn; the app creates a token (Backlog: an API key) for
  /// each (never expiring; Bitbucket read-only), and keeps SharePoint's login session. Resolves when the window is done; progress arrives
  /// as Status.knowledge.
  knowledgeConnect: (services: LinkId[]) => invoke<Status>("knowledge_connect", { services }),
  /// The MCP switch: register the search in Claude Code, OpenCode and Kiro (kept while on), or take it out.
  setKnowledgeMcp: (enabled: boolean) => invoke<Status>("set_knowledge_mcp", { enabled }),
  /// One of the three's own switch under it: applied right away while the MCP switch is on, else remembered.
  setKnowledgeMcpClient: (client: McpClientId, enabled: boolean) => invoke<Status>("set_knowledge_mcp_client", { client, enabled }),
  /// The file server's switch: search it with the others (while the MCP switch is on), or not.
  setKnowledgeSmb: (enabled: boolean) => invoke<Status>("set_knowledge_smb", { enabled }),
  /// The Teams messages' switch: search them with the others (while the MCP switch is on), or not.
  setKnowledgeTeams: (enabled: boolean) => invoke<Status>("set_knowledge_teams", { enabled }),
  /// The page of the system settings where the user lets the app read the Teams app's data (macOS). The app sees by
  /// itself when that is done.
  openTeamsPermission: () => invoke<void>("open_teams_permission"),
  /// Every chat there is, the ones used last first: as last read (at once), or as they are now.
  knowledgeTeamsChats: (fresh: boolean) => invoke<TeamsList>("knowledge_teams_chats", { fresh }),
  /// Leave chats, teams or whole kinds of chats out of the search, or take them back in.
  chooseKnowledgeTeams: (choices: TeamsChoice[], excluded: boolean) => invoke<Status>("choose_knowledge_teams", { choices, excluded }),
  /// Same as the tray's quit: the second call interrupts the requests still running.
  quit: () => invoke<void>("quit"),
};

export function onStatus(handler: (status: Status) => void): Promise<UnlistenFn> {
  return listen<Status>("status", (event) => handler(event.payload));
}

export function onRequest(handler: (record: RequestRecord) => void): Promise<UnlistenFn> {
  return listen<RequestRecord>("request", (event) => handler(event.payload));
}

/// An MCP tool call (search / read) starting or stopping to talk to one of the company's systems.
export type KnowledgeCall = {
  client: ClientId | "other"; // from the caller's User-Agent
  service: SourceId;
  done: boolean; // false: it starts; true: that system answered, failed or was given up
  failed: boolean; // done with an error or given up (the app checks the token again)
};

export function onKnowledgeCall(handler: (call: KnowledgeCall) => void): Promise<UnlistenFn> {
  return listen<KnowledgeCall>("knowledge_call", (event) => handler(event.payload));
}
