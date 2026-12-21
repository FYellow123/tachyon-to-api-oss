import type { Health } from "../api";
import { useI18n } from "../i18n";
import { Smooth } from "./Smooth";

/// The same states as the tray icon's status dot.
const COLORS: Record<Health, string> = {
  ok: "var(--tta-ok)",
  routing_off: "var(--tta-idle)",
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

/// The pill at the top right of every page (paused: the master switch is off). Its width follows
/// the text smoothly.
export function HealthPill({ health, paused }: { health: Health; paused: boolean }) {
  const { t } = useI18n();
  return (
    <div className="tta-health" role="status">
      <Dot color={COLORS[health]} live={health === "ok"} />
      <Smooth axis="width">{t(health === "routing_off" && paused ? "health.paused" : `health.${health}`)}</Smooth>
    </div>
  );
}
