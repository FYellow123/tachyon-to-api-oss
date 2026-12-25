import type { Health } from "../api";
import { useI18n, type MessageKey } from "../i18n";
import { Smooth } from "./Smooth";

/// The same states as the tray icon's status dot.
const COLORS: Record<string, string> = {
  ok: "var(--tta-ok)",
  routing_off: "var(--tta-idle)",
  mcp_off: "var(--tta-idle)",
  login: "var(--tta-warn)",
  knowledge: "var(--tta-warn)",
  error: "var(--tta-err)",
};

/// A status dot; `live` adds a ping ring (the proxy is serving).
export function Dot({ color, live, size }: { color: string; live?: boolean; size?: number }) {
  return (
    <span
      className="tta-dot"
      data-live={live || undefined}
      style={{ ["--tta-dot" as string]: color, ...(size ? { width: size, height: size } : {}) }}
    />
  );
}

/// The pill at the top right of every page; `text`: other words than the health's own. Its width
/// follows the text smoothly.
export function HealthPill({ health, text }: { health: Health; text?: MessageKey | null }) {
  const { t } = useI18n();
  return (
    <div className="tta-health" role="status">
      <Dot color={COLORS[health]} live={health === "ok"} />
      <Smooth axis="width">{t(text ?? (`health.${health}` as MessageKey))}</Smooth>
    </div>
  );
}
