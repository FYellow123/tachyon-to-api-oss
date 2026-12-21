import { useEffect, useId, useRef, type KeyboardEvent } from "react";
import { CLIENTS, onKnowledgeCall, onRequest, type ClientId, type Status } from "../../api";
import { ortho, sendDot, useOnScreen, type Point } from "../../flow";
import { clientName, useI18n, type MessageKey } from "../../i18n";

// Geometry of the 480x92 drawing (2026-11-27, the user's choice of two places for the MCP box):
// three columns of boxes, all as wide as each other. The two clients on the left, the proxy in
// the middle, and on the right what the proxy reaches for them: Tachyon, and under it the
// company knowledge search (MCP) as one box. The six systems behind that box are on the MCP
// page, in a diagram of their own (McpDiagram). The lines are orthogonal with rounded corners,
// the right side the mirror image of the left.
const BOX_W = 148;
const BOX_H = 40;
const GAP = 18; // between the columns
const PROXY_X = BOX_W + GAP;
const RIGHT_X = 2 * (BOX_W + GAP);
const CLIENT_Y: Record<ClientId, number> = { claude_code: 0, opencode: 52 };
type Target = "tachyon" | "mcp";
const TARGET_Y: Record<Target, number> = { tachyon: 0, mcp: 52 };
const CORE_Y = 26;
const MID_Y = CORE_Y + BOX_H / 2; // where the lines meet the proxy
const JOIN_X = BOX_W + GAP / 2; // where the clients' lines turn
const FORK_X = PROXY_X + BOX_W + GAP / 2; // and the lines to the right
const WIDTH = RIGHT_X + BOX_W;
const HEIGHT = 92;

const clientPoints = (client: ClientId): Point[] => {
  const y = CLIENT_Y[client] + BOX_H / 2;
  return [[BOX_W, y], [JOIN_X, y], [JOIN_X, MID_Y], [PROXY_X, MID_Y]];
};
const targetPoints = (target: Target): Point[] => {
  const y = TARGET_Y[target] + BOX_H / 2;
  return [[PROXY_X + BOX_W, MID_Y], [FORK_X, MID_Y], [FORK_X, y], [RIGHT_X, y]];
};
const both = <K extends string>(keys: readonly K[], points: (key: K) => Point[]) => ({
  to: Object.fromEntries(keys.map((key) => [key, ortho(points(key))])) as Record<K, string>,
  from: Object.fromEntries(keys.map((key) => [key, ortho(points(key).reverse())])) as Record<K, string>,
});
const CLIENT = both(CLIENTS, clientPoints); // to the proxy, and back from it
const TARGET = both(["tachyon", "mcp"] as const, targetPoints); // from the proxy, and back to it
const isClient = (client: string): client is ClientId => client === "claude_code" || client === "opencode";

type Props = {
  status: Status;
  busy: ReadonlySet<string>; // what the status page is switching now
  onSwitch: (client: ClientId, enabled: boolean) => void;
  onInstall: (client: ClientId) => void;
  onOpenMcp: () => void; // the MCP box clicked: its page
};

/// Clients -> proxy -> Tachyon, and proxy -> the company knowledge search (MCP). A client lights
/// up while it is routed, the MCP box while its switch is on. Every request sends a dot to Tachyon
/// when it starts and one back when it ends, and every search or read one to the MCP box and back.
/// A client's box does what its row under the diagram does (2026-11-06): flips its routing switch,
/// or installs it. The MCP box opens the MCP page (the user's choice, 2026-11-27), where the
/// systems are connected and the MCP switch is.
export function FlowDiagram({ status, busy, onSwitch, onInstall, onOpenMcp }: Props) {
  const { t } = useI18n();
  const cutId = `tta-flow-cut-${useId().replace(/[^a-zA-Z0-9]/g, "")}`;
  const svgRef = useRef<SVGSVGElement>(null);
  const seen = useOnScreen(svgRef);
  const packetsRef = useRef<SVGGElement>(null);
  const clientRefs = { claude_code: useRef<SVGGElement>(null), opencode: useRef<SVGGElement>(null) };
  const proxyRef = useRef<SVGGElement>(null);
  const targetRefs = { tachyon: useRef<SVGGElement>(null), mcp: useRef<SVGGElement>(null) };

  useEffect(() => {
    const send = (path: string, back: boolean, flashes: [Element | null | undefined, number][]) =>
      sendDot(seen.current, packetsRef.current, path, back, flashes);
    /// There from a client (the jump, "M", across the proxy box makes the dot pass through it),
    /// or from the proxy when the caller is not one of the two; and the same way back.
    function go(client: string, target: Target, back: boolean) {
      const there = targetRefs[target].current;
      if (!isClient(client)) send(back ? TARGET.from[target] : TARGET.to[target], back, [[back ? proxyRef.current : there, 960]]);
      else if (back) send(`${TARGET.from[target]} ${CLIENT.from[client]}`, true, [[proxyRef.current, 480], [clientRefs[client].current, 960]]);
      else send(`${CLIENT.to[client]} ${TARGET.to[target]}`, false, [[proxyRef.current, 480], [there, 960]]);
    }
    // A running request's record is sent again whenever it changes: the dot goes out once.
    const out = new Set<string>();
    const offRequest = onRequest((record) => {
      // An MCP call goes to the company's systems, not Tachyon: its dots come from onKnowledgeCall.
      if (record.mcp || !isClient(record.client)) return;
      if (record.state === "running") {
        if (out.has(record.id)) return;
        out.add(record.id);
        go(record.client, "tachyon", false);
      } else {
        out.delete(record.id);
        go(record.client, "tachyon", true);
      }
    });
    // A search asks several systems at once, and each of them reports when it starts and ends:
    // one dot out when a client's first one starts, one back when its last one has ended.
    const asking = new Map<string, number>();
    const offCall = onKnowledgeCall(({ client, done }) => {
      const before = asking.get(client) ?? 0;
      const now = Math.max(0, before + (done ? -1 : 1));
      asking.set(client, now);
      if (!done && before === 0) go(client, "mcp", false);
      else if (done && now === 0) go(client, "mcp", true);
    });
    return () => {
      offRequest.then((stop) => stop());
      offCall.then((stop) => stop());
    };
  }, []); // the refs are stable

  const quitting = status.quitting !== null;
  const tachyonOn = status.login.state === "logged_in";
  const proxyOn = status.url !== null;
  const anyRouted = status.routed.claude_code || status.routed.opencode;
  const mcpOn = proxyOn && status.knowledge.mcp;
  const on = (value: boolean) => (value ? "on" : "");
  // The lines share stretches: the clients' the way into the proxy, the other two the way out of
  // it. Drawn one by one, they would lie on top of each other there: the grey of the ones that
  // are not lit would add up to a darker grey, and its still dashes would show between the moving
  // dashes of a lit one. So there are two paths only, each painted once however many lines run
  // through a place: the lit lines, and the others, which are not drawn where a lit one runs (the
  // mask). Lines that share a stretch are as long up to it, so their dashes agree.
  const links = [
    ...CLIENTS.map((client) => ({ d: CLIENT.to[client], lit: status.routed[client] })),
    { d: TARGET.to.tachyon, lit: proxyOn && tachyonOn && anyRouted },
    { d: TARGET.to.mcp, lit: mcpOn },
  ];
  const drawn = (lit: boolean) => links.filter((link) => link.lit === lit).map((link) => link.d).join(" ");
  const lit = drawn(true);
  const unlit = drawn(false);
  /// Enter and Space click a box that is a button.
  const keys = (action: (() => void) | undefined) => (event: KeyboardEvent) => {
    if (action && (event.key === "Enter" || event.key === " ")) {
      event.preventDefault();
      action();
    }
  };

  /// What a client's box does and says; the same rules as its row (RoutingTile).
  function clientBox(client: ClientId) {
    const state = status.clients[client];
    const installed = state.installations.length > 0;
    const installing = state.busy === "downloading" || state.busy === "installing";
    const enabled = status.switches[client];
    let look: string;
    let tip: MessageKey;
    let action: (() => void) | undefined;
    let role: "switch" | "button" = "button";
    if (installed && !installing) {
      look = `${on(status.routed[client])} ${status.master ? "" : "paused"}`;
      const waiting = client === "claude_code" && enabled && !status.routed[client] && status.waiting !== null;
      tip = !status.master
        ? "status.flow.client.paused"
        : waiting
          ? "status.flow.client.waiting"
          : enabled
            ? "status.flow.client.on"
            : "status.flow.client.off";
      if (!quitting && status.master && !busy.has(client)) action = () => onSwitch(client, !enabled);
      role = "switch";
    } else if (installing) {
      look = "busy";
      tip = "status.flow.client.busy";
    } else if (!state.installable) {
      look = "dashed";
      tip = "status.flow.client.unavailable";
    } else {
      look = state.error ? "bad" : "dashed";
      tip = state.error ? "status.flow.client.retry" : "status.flow.client.install";
      if (!quitting && state.busy === null) action = () => onInstall(client);
    }
    const y = CLIENT_Y[client];
    return (
      <g
        key={client}
        ref={clientRefs[client]}
        className={`node ${look} ${action ? "click" : ""}`}
        role={action ? role : undefined}
        aria-checked={action && role === "switch" ? enabled : undefined}
        aria-label={action ? clientName(client, t) : undefined}
        tabIndex={action ? 0 : undefined}
        onClick={action}
        onKeyDown={keys(action)}
      >
        <title>{t(tip, { client: clientName(client, t) })}</title>
        <rect x={0} y={y} width={BOX_W} height={BOX_H} rx="12" />
        <text x={BOX_W / 2} y={y + BOX_H / 2}>
          {clientName(client, t)}
        </text>
      </g>
    );
  }

  return (
    <svg ref={svgRef} className="tta-flow" viewBox={`0 0 ${WIDTH} ${HEIGHT}`} role="group" aria-label={t("status.flow.label")}>
      <defs>
        <mask id={cutId} maskUnits="userSpaceOnUse" x={0} y={0} width={WIDTH} height={HEIGHT}>
          <rect x={0} y={0} width={WIDTH} height={HEIGHT} fill="#fff" />
          <path className="cut" d={lit} />
        </mask>
      </defs>
      <path className="link" d={unlit} mask={`url(#${cutId})`} />
      <path className="link on" d={lit} />
      <g ref={packetsRef} />
      {CLIENTS.map(clientBox)}
      <g ref={proxyRef} className={`node ${on(proxyOn)}`}>
        <rect x={PROXY_X} y={CORE_Y} width={BOX_W} height={BOX_H} rx="12" />
        <text x={PROXY_X + BOX_W / 2} y={MID_Y}>
          {t("status.flow.proxy")}
        </text>
      </g>
      <g ref={targetRefs.tachyon} className={`node ${on(tachyonOn)}`}>
        <rect x={RIGHT_X} y={TARGET_Y.tachyon} width={BOX_W} height={BOX_H} rx="12" />
        <text x={RIGHT_X + BOX_W / 2} y={TARGET_Y.tachyon + BOX_H / 2}>
          Tachyon
        </text>
      </g>
      <g
        ref={targetRefs.mcp}
        className={`node ${on(mcpOn)} click`}
        role="button"
        aria-label={t("status.flow.mcp")}
        tabIndex={0}
        onClick={onOpenMcp}
        onKeyDown={keys(onOpenMcp)}
      >
        <title>{t(status.knowledge.mcp ? "status.flow.mcp.on" : "status.flow.mcp.off")}</title>
        <rect x={RIGHT_X} y={TARGET_Y.mcp} width={BOX_W} height={BOX_H} rx="12" />
        <text x={RIGHT_X + BOX_W / 2} y={TARGET_Y.mcp + BOX_H / 2}>
          {t("status.flow.mcp")}
        </text>
      </g>
    </svg>
  );
}
