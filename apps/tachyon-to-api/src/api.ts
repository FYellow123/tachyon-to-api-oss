// What only Tachyon to API's window and its Rust side say to each other, on top of what both apps
// have (@ui/api). Tachyon's usage records are passed through as Tachyon sends them.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { api as common, type ClientId, type InstallKind, type Problem, type Status } from "@ui/api";

export * from "@ui/api";

export type Effort = "LIGHT" | "MEDIUM" | "HIGH" | "VERY_HIGH" | "MAX";
export const EFFORTS: Effort[] = ["LIGHT", "MEDIUM", "HIGH", "VERY_HIGH", "MAX"];

export type LoginState =
  | { state: "checking" } // the startup has not tried yet / is trying
  | { state: "logging_in"; visible: boolean } // visible: the login window is open for the user
  | { state: "logged_in"; name: string; email: string }
  | { state: "failed"; error: Problem }
  | { state: "logged_out" } // the user logged out: nothing logs in until they log in again
  // The user closed the login window: nothing asks again until they log in (a start still logs
  // in when that takes no input).
  | { state: "declined" };

/// A choice for the default model: "latest:CLAUDE_OPUS" style families first, then every
/// Tachyon chat model.
export type ModelChoice = {
  id: string; // what set_default_model takes, e.g. "latest:CLAUDE_OPUS" or "GPT_6_LUNA"
  family: string | null; // "CLAUDE_OPUS" for "latest:CLAUDE_OPUS", else null
  resolved: string; // the Tachyon model it means now, e.g. "CLAUDE_OPUS_5_5"
  label: string; // display name of `resolved`, e.g. "Claude Opus 5.5"
  efforts: Effort[]; // the tiers `resolved` takes (a request with another is moved onto one of these); empty: none
};

export type Usage = {
  summary: { fromFixed: number; totalConsumed: number }; // this month, as Tachyon gives it (it has more: fromExcess, fromTrial)
  months: { month: string; total: number }[]; // the last 6, oldest first
  restriction: { restricted: boolean; reason: string | null };
};

/// Where a model's capacity comes from: this computer's value ([models] capacity), the
/// catalog/models.json fetched from the repository or built into the app, or the file's default
/// (not measured yet).
export type CapacitySource = "override" | "remote" | "builtin" | "default";
/// Bytes of one message Tachyon passes on intact; past it Tachyon silently cuts the middle.
export type Capacity = { bytes: number; source: CapacitySource };

/// A model on the settings page's capacity list.
export type CapacityRow = {
  id: string;
  name: string;
  capacity: Capacity; // in effect
  file: Capacity; // what catalog/models.json says (or its default), without this computer's value
  window: number;
  usable: boolean;
  free: boolean;
  price: number | null;
  estimate: [number, number] | null; // credits a measurement usually takes, and at most; null: price unknown
};

export type Capacities = {
  revision: number; // of the catalog/models.json in effect
  updated: string; // its date, "YYYY-MM-DD"
  remote: boolean; // fetched from the repository (else built in)
  models: CapacityRow[];
};

/// What a measurement found; `capacity` is now this computer's value for the model.
export type Measured = { model: string; capacity: number; cut: number | null; probes: number; measured: string };

/// One request of a measurement in progress ("measure" event).
export type MeasureStep = {
  model: string;
  step: number; // 1, 2, ...
  bytes: number; // size of the message sent
  verdict: "kept" | "cut" | "unclear" | null; // null: the request failed (error)
  error: Problem | null;
};

export type ClientBusy = "downloading" | "installing" | "uninstalling";

/// Download progress of an install ("client_progress" event).
export type ClientProgress = { client: ClientId; received: number; total: number | null };

/// The events only this app tells of.
export const TACHYON_NOTICE_KEYS = {
  other_proxy: ["port"], // another Tachyon proxy runs on port: routing stays off until it is closed
  knowledge_app_closed: [], // Knowledge MCP was running and has quit: this app goes on with the search
  logged_in: ["models"], // logged in; number of chat models
  login_window: [], // the silent login failed: the user must log in in the window that opened
  login_failed: ["error"],
  logged_out: [], // the user logged out in the app
  login_declined: [], // the user closed the login window: nothing asks again until they log in
  routed: ["client", "path"], // client's config file path now points at the proxy
  routing_off: ["client"],
  routing_waiting: ["client", "sessions"], // client is not routed yet: it waits for sessions of it that are running to end
  routing_failed: ["client", "error"],
  models_kept: ["client", "error"], // the routed client's model list could not be brought up to date: it keeps the one it has
  routing_paused: [], // the master switch is off: every client's config is restored, the switches kept
  routing_resumed: [], // the master switch is on again: the clients whose switch is on are routed
  restore_failed: ["client", "error"], // could not put the client's config back
  opencode_restarted: [], // OpenCode's background service was restarted for the proxy it is given (another network, or routing switched on)
  opencode_restart_failed: ["error"], // it could not be: the user has to restart OpenCode
  default_model: ["model"], // the default model is now model (an id or "latest:FAMILY")
  default_effort: ["effort"], // the default effort is now effort (LIGHT ... MAX)
  tachyon_changed: [], // Tachyon address/workspace/connection settings changed: new connection
  quitting_wait: ["count"], // quitting once count request(s) finish; quit again to interrupt them
  quitting_force: [], // quitting without waiting
  credits: ["code"], // Tachyon refused a request: credits used up / usage limit (errorCode)
  catalog_updated: ["revision"], // a newer catalog/models.json (model capacities, tiers) was fetched and applied
  capacity_measured: ["model", "bytes"], // a measured capacity was saved as this computer's value
  client_installed: ["client", "version"], // the app installed the client
  client_install_failed: ["client", "error"],
  client_uninstalled: ["client"],
  client_uninstall_failed: ["client", "error"],
  routing_suspended: ["client"], // the client is not installed any more: not routed until it is again (its switch kept)
} as const;

type OwnNotices = Record<keyof typeof TACHYON_NOTICE_KEYS, true>;

declare module "@ui/api" {
  interface AppNotices extends OwnNotices {}

  /// Drives the tray icon too. Order of precedence: error > login > routing_off > knowledge > ok.
  /// error: the proxy is not listening, or Tachyon refused for credits/usage limits;
  /// login: not logged in (when that is the user's choice, logged_out or declined, only while a
  /// client is routed); routing_off: no client is routed (or another proxy blocks routing, or
  /// the master switch pauses routing).
  /// knowledge: the MCP switch is on and a company search token is not accepted any more.
  interface HealthStates {
    routing_off: true;
    login: true;
  }

  interface ClientState {
    data: string[]; // the config / history folders and files that exist: what uninstalling with delete_data removes
    installs: InstallKind[]; // what install_client can install of it on this system, the usual one first; empty: nothing
    busy: ClientBusy | null;
    error: Problem | null; // why the last install / uninstall failed
  }

  interface Status {
    login: LoginState;
    master: boolean; // the master switch ([routing] enabled): false = routing paused, `switches` kept
    switches: Record<ClientId, boolean>; // the routing switches (remembered across starts)
    routed: Record<ClientId, boolean>; // routed right now (a switch can be on but not routed yet)
    // Claude Code is to be routed, but this many sessions of it are running that routing would move
    // over to the proxy: it is routed once they have ended (or with api.routeNow).
    waiting: number | null;
    // The clients that are routed and keep their own models, with their own login: only Tachyon's
    // models are added to their lists (Claude Code, Codex).
    own_models: Record<ClientId, boolean>;
    blocked_by: number | null; // port of another Tachyon proxy: routing cannot be switched on
    default_model: string; // a ModelChoice id
    default_effort: Effort; // [effort] default: the fallback, and Claude Code's and Codex's default effort while routed
    model_choices: ModelChoice[];
    credit_error: string | null; // errorCode of the last credits/usage-limit refusal, cleared by a success
    /// The trace log (Settings, advanced): on for this run of the app only; `folder` is the day's folder while it is on.
    trace: { enabled: boolean; folder: string | null };
  }

  interface Settings {
    tachyon: {
      base_url: string;
      workspace: string;
      delete_sessions: boolean;
      /// Keep a conversation's Tachyon chat between its turns and send it only what is new.
      reuse_sessions: boolean;
      /// Send a new chat the system prompt and tools as a message of their own first.
      shared_prefix: boolean;
      tool_namespaces: string[];
      time_zone: string;
      timeout_seconds: number;
      session_pool: number;
      /// The section of Tachyon's chat list that holds the app's chats (empty: the default name).
      section: string;
    };
    models: {
      default: string;
      aliases: { pattern: string; target: string }[];
      capacity: Record<string, number>; // this computer's capacities by Tachyon model id, in bytes
    };
    effort: {
      default: Effort;
      rounding: "up" | "down";
      budget_thresholds: { below: number; effort: Effort }[];
    };
    /// The switches: shown and changed on the status page, never by saving the settings.
    routing: { enabled: boolean } & Record<ClientId, boolean>;
  }
}

export const api = {
  ...common,
  setRouting: (client: ClientId, enabled: boolean) => invoke<Status>("set_routing", { client, enabled }),
  /// The master switch: off restores every client's config and keeps the switches; on routes
  /// the clients whose switch is on.
  setMaster: (enabled: boolean) => invoke<Status>("set_master", { enabled }),
  /// Route Claude Code now, though sessions of it are running (`Status.waiting`): they go over
  /// to the proxy with it.
  routeNow: () => invoke<Status>("route_now"),
  setDefaultModel: (model: string) => invoke<Status>("set_default_model", { model }),
  setDefaultEffort: (effort: Effort) => invoke<Status>("set_default_effort", { effort }),
  /// Log in again (silently, else in a window); progress arrives as status events.
  relogin: () => invoke<void>("relogin"),
  /// Delete this account's chats, forget the session and the login windows' SSO session; stays
  /// logged out (also after a restart) until relogin.
  logout: () => invoke<Status>("logout"),
  usage: () => invoke<Usage>("usage"),
  /// Every chat model's capacity and where it comes from (works without Tachyon's /models).
  capacities: () => invoke<Capacities>("capacities"),
  /// Measure a capacity with real requests (they cost credits, up to 8 of them); the result is
  /// saved as this computer's value. Progress arrives as "measure" events.
  measureCapacity: (model: string) => invoke<Measured>("measure_capacity", { model }),
  /// Install Claude Code (Anthropic's native CLI) or the OpenCode desktop app, then switch its
  /// routing on. Resolves once installed; progress arrives as "client_progress" events and
  /// Status.clients[client].busy.
  installClient: (client: ClientId, kind?: InstallKind) => invoke<Status>("install_client", { client, kind: kind ?? null }),
  /// Uninstall what the app can remove (removable installations); deleteData: the config and
  /// history (Status.clients[client].data) too.
  uninstallClient: (client: ClientId, deleteData: boolean) => invoke<Status>("uninstall_client", { client, deleteData }),
  setTrace: (enabled: boolean) => invoke<Status>("set_trace", { enabled }),
};

export function onClientProgress(handler: (progress: ClientProgress) => void): Promise<UnlistenFn> {
  return listen<ClientProgress>("client_progress", (event) => handler(event.payload));
}

export function onMeasure(handler: (step: MeasureStep) => void): Promise<UnlistenFn> {
  return listen<MeasureStep>("measure", (event) => handler(event.payload));
}
