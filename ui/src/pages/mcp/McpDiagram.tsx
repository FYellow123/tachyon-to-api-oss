import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { isClient, MCP_CLIENTS, onKnowledgeCall, type Link, type LinkId, type McpClientId, type SourceId, type Status } from "../../api";
import { Dot } from "../../components/HealthDot";
import { ortho, sendDot, useOnScreen, type Point } from "../../flow";
import { clientName, linkText, serviceName, useI18n, type MessageKey, type Translate } from "../../i18n";

// The MCP page's diagram (2026-11-27, the user's choice of two layouts): a tree from the top
// down. Claude Code, Codex, OpenCode and Kiro, under them the app's MCP server, and under that the seven
// systems it searches in one row (the user's order; the file server at the right end, 2026-12-01; Teams at the left end, 2026-12-24).
// A system's box says how it is, so the page has no other list of them.
//
// The boxes are HTML over an SVG of the lines, laid out for the width there is, and not one
// drawing scaled to it: seven boxes fill the row at any window size while the text keeps its size
// (a name that does not fit is cut with an ellipsis, which SVG text cannot do).
const SOURCES: SourceId[] = ["teams", "sharepoint", "backlog", "confluence", "jira", "bitbucket", "smb"];
const BOX_W = 148; // a client, the server: as wide as the boxes of the routing diagram
const BOX_H = 40;
const CLIENT_GAP = 18; // between the clients
const SERVER_Y = 68;
const JOIN_Y = 54; // where the clients' lines meet, above the server
const BUS_Y = 128; // the line across, above the systems
const NODE_Y = 148;
const NODE_H = 52; // a name and a state
const HEIGHT = NODE_Y + NODE_H;
const TIGHT = 720; // narrower than this, the systems' boxes stand closer and their text is smaller (status.css)
const TIGHTER = 540; // and once more: at the window's smallest width the longest name still fits
// Whose call it is (isClient), as far as the User-Agent says: Kiro's is not known, so its dots start at the server.

type Box = { x: number; w: number };
type Layout = {
  width: number;
  clients: Record<McpClientId, Box>;
  server: Box;
  sources: Record<SourceId, Box>;
  down: Record<McpClientId, string>; // a client -> the server
  up: Record<McpClientId, string>;
  out: Record<SourceId, string>; // the server -> a system
  back: Record<SourceId, string>;
};

/// Where everything is in a drawing `width` wide. Whole pixels: a box on half a pixel has a
/// blurred border.
function layout(width: number): Layout {
  const mid = Math.round(width / 2);
  // An even width: the server stands on the middle line, not half a pixel off it.
  const count = MCP_CLIENTS.length;
  const box = Math.min(BOX_W, Math.floor((width - CLIENT_GAP * (count - 1)) / count)) & ~1;
  const gap = width < TIGHTER ? 4 : width < TIGHT ? 6 : 12;
  const row = SOURCES.length;
  const node = Math.floor((width - gap * (row - 1)) / row);
  const left = Math.floor((width - (node * row + gap * (row - 1))) / 2);
  const server: Box = { x: mid - box / 2, w: box };
  // Side by side, with the server under the middle of the row.
  const clients = Object.fromEntries(MCP_CLIENTS.map((client, i) => [client, { x: server.x + (i - (count - 1) / 2) * (box + CLIENT_GAP), w: box }])) as Record<McpClientId, Box>;
  const sources = Object.fromEntries(SOURCES.map((source, i) => [source, { x: left + i * (node + gap), w: node }])) as Record<SourceId, Box>;
  const center = (b: Box) => b.x + b.w / 2;
  const clientPoints = (client: McpClientId): Point[] => {
    const x = center(clients[client]);
    if (x === mid) return [[mid, BOX_H], [mid, SERVER_Y]]; // straight down
    return [[x, BOX_H], [x, JOIN_Y], [mid, JOIN_Y], [mid, SERVER_Y]];
  };
  const sourcePoints = (source: SourceId): Point[] => {
    const x = center(sources[source]);
    return [[mid, SERVER_Y + BOX_H], [mid, BUS_Y], [x, BUS_Y], [x, NODE_Y]];
  };
  const paths = <K extends string>(keys: readonly K[], points: (key: K) => Point[], reverse: boolean) =>
    Object.fromEntries(keys.map((key) => [key, ortho(reverse ? points(key).reverse() : points(key))])) as Record<K, string>;
  return {
    width,
    clients,
    server,
    sources,
    down: paths(MCP_CLIENTS, clientPoints, false),
    up: paths(MCP_CLIENTS, clientPoints, true),
    out: paths(SOURCES, sourcePoints, false),
    back: paths(SOURCES, sourcePoints, true),
  };
}

type Props = {
  status: Status;
  busy: ReadonlySet<string>; // what the page is switching now
  canConnect: boolean; // no connect running, not quitting
  onConnect: (service: LinkId) => void;
  onClient: (client: McpClientId, enabled: boolean) => void; // a client's own switch under the MCP switch
  onSmb: (enabled: boolean) => void; // the file server's switch
  onTeams: (enabled: boolean) => void; // the Teams messages' switch
  onTeamsPermission: () => void; // to the system settings, while macOS refuses the Teams app's data
};

/// Claude Code, Codex, OpenCode and Kiro -> the app's MCP server -> SharePoint, Backlog, Confluence, Jira,
/// Bitbucket, Teams and the file server. A client lights up while the search is registered in it, a
/// system while the clients can search it (the MCP switch is on and it is connected). Every
/// search or read sends a dot to each system it asks, and one back when that system has answered.
/// A client's box is its switch (the user's choice, 2026-11-27): the search is registered in it
/// or not, under the MCP switch as the routing switches are under the master switch. One that is
/// not installed is only shown (dashed): the app installs the clients on the Tachyon page, and
/// Kiro not at all.
/// A system that is not connected (or whose token was rejected) is the button that connects it.
/// The file server has nothing to connect (the user's own account reads it): its box is its
/// switch (2026-11-10). So is the box of the Teams messages, which the Teams app keeps on this computer.
export function McpDiagram({ status, busy, canConnect, onConnect, onClient, onSmb, onTeams, onTeamsPermission }: Props) {
  const { t, words } = useI18n();
  const cutId = `tta-mcp-cut-${useId().replace(/[^a-zA-Z0-9]/g, "")}`;
  const boxRef = useRef<HTMLDivElement>(null);
  const seen = useOnScreen(boxRef);
  const packetsRef = useRef<SVGGElement>(null);
  const clientRefs = useRef<Partial<Record<McpClientId, HTMLElement | null>>>({});
  const serverRef = useRef<HTMLDivElement>(null);
  const sourceRefs = useRef<Partial<Record<SourceId, HTMLElement | null>>>({});

  // The width there is. Hidden (another page is open) there is none: the last one stays.
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const el = boxRef.current;
    if (!el) return;
    const measure = () => el.clientWidth > 0 && setWidth(el.clientWidth);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const at = useMemo(() => (width > 0 ? layout(width) : null), [width]);
  const latest = useRef(at);
  latest.current = at;

  useEffect(() => {
    const send = (path: string, back: boolean, flashes: [Element | null | undefined, number][]) =>
      sendDot(seen.current, packetsRef.current, path, back, flashes);
    // From the calling client when it is known, else from the server. The jump ("M") across
    // the server's box makes the dot pass through it.
    const off = onKnowledgeCall(({ client, service, done }) => {
      const now = latest.current;
      if (!now) return;
      const box = sourceRefs.current[service];
      if (!done) {
        if (isClient(client)) send(`${now.down[client]} ${now.out[service]}`, false, [[serverRef.current, 480], [box, 960]]);
        else send(now.out[service], false, [[box, 960]]);
      } else if (isClient(client)) {
        send(`${now.back[service]} ${now.up[client]}`, true, [[serverRef.current, 480], [clientRefs.current[client], 960]]);
      } else {
        send(now.back[service], true, [[serverRef.current, 960]]);
      }
    });
    return () => {
      off.then((stop) => stop());
    };
  }, []);

  const knowledge = status.knowledge;
  const smb = knowledge.smb;
  const quitting = status.quitting !== null;
  const mcpOn = status.url !== null && knowledge.mcp;
  const teams = knowledge.teams;
  const ready = (source: SourceId) => {
    if (source === "smb") return smb.enabled && smb.state === "connected";
    if (source === "teams") return teams.enabled && teams.found && !teams.blocked;
    return knowledge[source].state === "connected";
  };
  const searchable = (source: SourceId) => mcpOn && ready(source);
  const registered = (client: McpClientId) => mcpOn && knowledge.registered.includes(client);
  const on = (value: boolean) => (value ? " on" : "");
  const place = (box: Box, y: number, h: number) => ({ left: box.x, top: y, width: box.w, height: h });

  /// A client's box: its own switch under the MCP switch. Not installed, it is only shown.
  function clientNode(now: Layout, client: McpClientId) {
    const name = clientName(client, t);
    const installed = client === "kiro" ? knowledge.kiro : status.clients[client].installations.length > 0;
    const enabled = knowledge.clients[client];
    const lit = registered(client);
    const common = { className: `tta-mcp-node${on(lit)}`, style: place(now.clients[client], 0, BOX_H) };
    const ref = (el: HTMLElement | null) => {
      clientRefs.current[client] = el;
    };
    const content = <span className="tta-mcp-name">{name}</span>;
    if (!installed) {
      return (
        <div key={client} ref={ref} {...common} data-state="missing" title={t("mcp.flow.client.missing", { client: name })}>
          {content}
        </div>
      );
    }
    let tip: MessageKey;
    if (!knowledge.mcp) tip = "mcp.flow.client.paused";
    else if (!enabled) tip = "mcp.flow.client.off";
    else tip = lit ? "mcp.flow.client.on" : "mcp.flow.client.waiting";
    return (
      <button
        key={client}
        ref={ref}
        type="button"
        role="switch"
        aria-checked={enabled}
        {...common}
        title={t(tip, { client: name })}
        // The MCP switch off: paused, its own switch kept (as a client's routing under the master switch).
        disabled={quitting || !knowledge.mcp || busy.has(`mcp:${client}`)}
        onClick={() => onClient(client, !enabled)}
      >
        {content}
      </button>
    );
  }

  /// The file server's box: its switch. What it says: how it is, then what a click does. While the
  /// index is made or refreshed the box itself is the progress bar (the user's choice among four
  /// designs, 2026-12-01): a refresh fills it as far as it has got, measured against what the
  /// index held before; the first index has nothing to be measured against, so it runs stripes
  /// across the whole box and counts up.
  function smbNode(now: Layout) {
    const count = (n: number) => n.toLocaleString();
    const args = { server: smb.server, shares: count(smb.shares), files: count(smb.files), count: count(smb.progress), error: words(smb.error) };
    let how: MessageKey;
    if (!smb.enabled) how = "status.flow.smb.off";
    else if (smb.state === "unreachable") how = "status.flow.smb.unreachable";
    else if (smb.state !== "connected") how = "status.flow.smb.checking";
    else if (!mcpOn) how = "status.flow.smb.mcp_off";
    else if (smb.indexing) how = smb.indexed_at === null ? "status.flow.smb.indexing" : "status.flow.smb.refreshing";
    else how = smb.indexed_at === null ? "status.flow.smb.connected" : "status.flow.smb.on";
    let state: ReactNode;
    let look: string | undefined;
    const indexing = smb.enabled && smb.indexing;
    const known = smb.total > 0;
    if (indexing) {
      const percent = Math.min(99, Math.floor((smb.progress / smb.total) * 100));
      state = <b>{known ? t("mcp.smb.updating", { percent: String(percent) }) : t("mcp.smb.building", { count: count(smb.progress) })}</b>;
    } else if (!smb.enabled) {
      state = t("mcp.smb.off");
    } else if (smb.state === "unreachable") {
      look = "unreachable";
      state = withDot("var(--tta-warn)", t("status.knowledge.short.unreachable"));
    } else if (smb.state !== "connected") {
      state = withDot("var(--tta-accent)", t("status.knowledge.short.checking"), true);
    } else {
      state = withDot("var(--tta-ok)", t("mcp.smb.on"));
    }
    return (
      <button
        key="smb"
        ref={(el) => {
          sourceRefs.current.smb = el;
        }}
        type="button"
        role="switch"
        aria-checked={smb.enabled}
        className={`tta-mcp-node${on(searchable("smb"))}`}
        data-state={look}
        data-fill={indexing ? (known ? "known" : "unknown") : undefined}
        style={place(now.sources.smb, NODE_Y, NODE_H)}
        title={`${t(how, args)} (${t(smb.enabled ? "status.flow.smb.click.off" : "status.flow.smb.click.on", args)})`}
        disabled={quitting || busy.has("smb")}
        onClick={() => onSmb(!smb.enabled)}
      >
        {indexing && <span className="tta-mcp-fill" style={known ? { width: `${Math.min(100, (smb.progress / smb.total) * 100)}%` } : undefined} />}
        <span className="tta-mcp-name">{smb.server}</span>
        <span className="tta-mcp-state">{state}</span>
      </button>
    );
  }

  /// The Teams messages' box: their switch, off until the user switches it on. Without the Teams app
  /// there is nothing to switch on. While macOS refuses its data, a click opens the system settings.
  function teamsNode(now: Layout) {
    const blocked = teams.found && teams.enabled && teams.blocked;
    let how: MessageKey = "mcp.teams.how.off";
    if (!teams.found) how = "mcp.teams.how.missing";
    else if (blocked) how = "mcp.teams.how.blocked";
    else if (teams.enabled) how = mcpOn ? "mcp.teams.how.on" : "mcp.teams.how.mcp_off";
    return (
      <button
        key="teams"
        ref={(el) => {
          sourceRefs.current.teams = el;
        }}
        type="button"
        role="switch"
        aria-checked={teams.enabled}
        className={`tta-mcp-node${on(searchable("teams"))}`}
        data-state={blocked ? "unreachable" : teams.found ? undefined : "missing"}
        style={place(now.sources.teams, NODE_Y, NODE_H)}
        title={t(how)}
        disabled={quitting || busy.has("teams") || (!teams.found && !teams.enabled)}
        onClick={() => (blocked ? onTeamsPermission() : onTeams(!teams.enabled))}
      >
        <span className="tta-mcp-name">Teams</span>
        <span className="tta-mcp-state">
          {!teams.found ? <span>{t("mcp.teams.missing")}</span> : blocked ? <span>{t("mcp.teams.blocked")}</span> : teams.enabled ? withDot("var(--tta-ok)", t("mcp.smb.on")) : <span>{t("mcp.smb.off")}</span>}
        </span>
      </button>
    );
  }

  /// A system that is connected by logging in: its name and state; a button while it needs connecting.
  function linkNode(now: Layout, service: LinkId) {
    const link = knowledge[service];
    const name = serviceName(service);
    // SharePoint has a login where the others have a token.
    const login = service === "sharepoint";
    const common = {
      className: `tta-mcp-node${on(searchable(service))}`,
      "data-state": link.state,
      style: place(now.sources[service], NODE_Y, NODE_H),
    };
    const content = (
      <>
        <span className="tta-mcp-name">{name}</span>
        <span className="tta-mcp-state">{stateOf(link, t, login)}</span>
      </>
    );
    const title = `${name}: ${linkText(link, t, words, service)}`;
    if (!needsConnect(link)) {
      return (
        <div
          key={service}
          ref={(el) => {
            sourceRefs.current[service] = el;
          }}
          {...common}
          title={title}
        >
          {content}
        </div>
      );
    }
    return (
      <button
        key={service}
        ref={(el) => {
          sourceRefs.current[service] = el;
        }}
        type="button"
        {...common}
        title={`${title}\n${t(login ? "status.knowledge.hint.sharepoint" : "status.knowledge.hint")}`}
        disabled={!canConnect}
        onClick={() => onConnect(service)}
      >
        {content}
      </button>
    );
  }

  // The lines share stretches: the clients' the way into the server, the systems' the way out of
  // it and along the line across. Each stretch is painted once however many lines run through it:
  // the lit lines, and the others in one path, which is not drawn where a lit one runs (the mask;
  // see FlowDiagram). Lines that share a stretch must be as long up to it, or their dashes do not
  // agree there. The systems' are: they share from the server on. The clients' share the end, and
  // the inner ones' way there is shorter than the outer ones': so they are drawn from the server up,
  // sharing from the start, and the lit ones are a path of their own whose dashes run backwards
  // (".rev"), which is down, into the server.
  let lines: ReactNode = null;
  if (at) {
    const clientLines = MCP_CLIENTS.map((client) => ({ d: at.up[client], lit: registered(client) }));
    const sourceLines = SOURCES.map((source) => ({ d: at.out[source], lit: searchable(source) }));
    const drawn = (links: { d: string; lit: boolean }[], lit: boolean) => links.filter((link) => link.lit === lit).map((link) => link.d).join(" ");
    const litUp = drawn(clientLines, true);
    const litOut = drawn(sourceLines, true);
    lines = (
      <svg viewBox={`0 0 ${at.width} ${HEIGHT}`} aria-hidden="true">
        <defs>
          <mask id={cutId} maskUnits="userSpaceOnUse" x={0} y={0} width={at.width} height={HEIGHT}>
            <rect x={0} y={0} width={at.width} height={HEIGHT} fill="#fff" />
            <path className="cut" d={`${litUp} ${litOut}`} />
          </mask>
        </defs>
        <path className="link" d={`${drawn(clientLines, false)} ${drawn(sourceLines, false)}`} mask={`url(#${cutId})`} />
        <path className="link on rev" d={litUp} />
        <path className="link on" d={litOut} />
        <g ref={packetsRef} />
      </svg>
    );
  }

  return (
    <div ref={boxRef} className="tta-mcp" style={{ height: HEIGHT }} data-tight={at && at.width < TIGHT ? (at.width < TIGHTER ? "more" : "some") : undefined} role="group" aria-label={t("mcp.flow.label")}>
      {lines}
      {at && MCP_CLIENTS.map((client) => clientNode(at, client))}
      {at && (
        <div ref={serverRef} className={`tta-mcp-node${on(mcpOn)}`} style={place(at.server, SERVER_Y, BOX_H)}>
          <span className="tta-mcp-name">{t("mcp.flow.server")}</span>
        </div>
      )}
      {at && SOURCES.map((source) => (source === "smb" ? smbNode(at) : source === "teams" ? teamsNode(at) : linkNode(at, source)))}
    </div>
  );
}

/// What a "connect" fixes: no token, or one the server no longer takes.
export function needsConnect(link: Link): boolean {
  return link.state === "none" || link.state === "invalid";
}

function withDot(color: string, text: string, live?: boolean): ReactNode {
  return (
    <>
      <Dot color={color} size={7} live={live} />
      <span>{text}</span>
    </>
  );
}

function stateOf(link: Link, t: Translate, login: boolean): ReactNode {
  switch (link.state) {
    case "connected":
      return withDot("var(--tta-ok)", link.user ?? "");
    case "none":
      return <span>{`＋ ${t("status.knowledge.connect")}`}</span>;
    case "invalid":
      return withDot("var(--tta-err)", t(login ? "status.knowledge.short.login_invalid" : "status.knowledge.short.invalid"));
    case "unreachable":
      return withDot("var(--tta-warn)", t("status.knowledge.short.unreachable"));
    default: // checking, connecting
      return withDot("var(--tta-accent)", t(link.state === "connecting" ? "status.knowledge.short.connecting" : "status.knowledge.short.checking"), true);
  }
}
