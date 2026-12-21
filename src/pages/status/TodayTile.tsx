import { useEffect, useRef, useState } from "react";
import { Group, SimpleGrid, Text } from "@mantine/core";
import type { RequestRecord } from "../../api";
import { clock, integer, seconds } from "../../format";
import { replay, useNow } from "../../fx";
import { useI18n, type Translate } from "../../i18n";
import type { Lang } from "../../api";
import { Tile } from "../../components/Tile";

const BUCKETS = 12; // the last 2 hours
const BUCKET_MS = 10 * 60 * 1000;
const TIP_WIDTH = 132; // .tta-spark-tip in status.css

/// Today's chat requests at a glance, from the request log.
export function TodayTile({ records }: { records: RequestRecord[] }) {
  const { t, lang } = useI18n();
  const now = useNow(60_000);
  const finished = records.filter((r) => r.duration_ms !== null);
  const average = finished.length ? finished.reduce((sum, r) => sum + (r.duration_ms ?? 0), 0) / finished.length : 0;
  const toolCalls = records.reduce((sum, r) => sum + r.tool_calls, 0);

  const counts = new Array<number>(BUCKETS).fill(0);
  for (const r of records) {
    // `now` ticks once a minute: a request started since then is in the newest bucket.
    const k = BUCKETS - 1 - Math.max(0, Math.floor((now - Date.parse(r.started)) / BUCKET_MS));
    if (k >= 0 && k < BUCKETS) counts[k]++;
  }

  return (
    <Tile
      title={t("status.today")}
      extra={
        <Text size="xs" c="dimmed">
          {t("status.today.window")}
        </Text>
      }
    >
      <SimpleGrid cols={3} spacing="xs">
        <Figure value={integer(lang, records.length)} label={t("status.today.requests")} />
        <Figure value={finished.length ? seconds(lang, average) : t("common.none")} label={t("status.today.average")} />
        <Figure value={integer(lang, toolCalls)} label={t("status.today.tool_calls")} />
      </SimpleGrid>
      <Sparkline counts={counts} now={now} lang={lang} t={t} />
      <Group justify="space-between" mt={4}>
        <Text size="xs" c="dimmed">
          {t("status.today.ago")}
        </Text>
        <Text size="xs" c="dimmed">
          {t("status.today.now")}
        </Text>
      </Group>
    </Tile>
  );
}

/// A big number that bounces when it changes.
function Figure({ value, label }: { value: string; label: string }) {
  const ref = useRef<HTMLSpanElement>(null);
  const first = useRef(true);
  useEffect(() => {
    if (first.current) first.current = false;
    else replay(ref.current, "tta-bump");
  }, [value]);
  return (
    <div>
      <span ref={ref} className="tta-big" style={{ display: "block", fontSize: 38 }}>
        {value}
      </span>
      <Text size="xs" c="dimmed">
        {label}
      </Text>
    </div>
  );
}

/// A curve through the points with no corner at any of them. Between two points it stays between
/// their heights (monotone cubic interpolation), so a quiet stretch lies flat on the base line and
/// a peak is as high as its count.
function smoothLine(points: number[][]): string {
  const slopes = points.slice(1).map(([x, y], i) => (y - points[i][1]) / (x - points[i][0]));
  // The direction at each point: level at a peak, a dip or the end of a flat stretch, else between
  // the slopes on its two sides (their harmonic mean).
  const tangent = (i: number) => {
    const [before, after] = [slopes[i - 1] ?? slopes[i], slopes[i] ?? slopes[i - 1]];
    return before * after <= 0 ? 0 : (2 * before * after) / (before + after);
  };
  let path = `M${points[0][0].toFixed(1)} ${points[0][1].toFixed(1)}`;
  for (let i = 1; i < points.length; i++) {
    const [[x0, y0], [x1, y1]] = [points[i - 1], points[i]];
    const third = (x1 - x0) / 3;
    const [c0, c1] = [y0 + tangent(i - 1) * third, y1 - tangent(i) * third];
    path += ` C${(x0 + third).toFixed(1)} ${c0.toFixed(1)} ${(x1 - third).toFixed(1)} ${c1.toFixed(1)} ${x1.toFixed(1)} ${y1.toFixed(1)}`;
  }
  return path;
}

/// The requests of each 10 minutes as a curve. Under the pointer, the nearest of them is marked
/// and a label above it says which 10 minutes and how many requests.
function Sparkline({ counts, now, lang, t }: { counts: number[]; now: number; lang: Lang; t: Translate }) {
  const ref = useRef<SVGSVGElement>(null);
  const [width, setWidth] = useState(0);
  const [pointed, setPointed] = useState<number | null>(null);
  // The label fades out where it was, with what it said.
  const last = useRef(counts.length - 1);
  if (pointed !== null) last.current = pointed;
  const shown = last.current;
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const observer = new ResizeObserver(() => setWidth(el.clientWidth));
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const H = 80;
  const max = Math.max(4, ...counts);
  const points = counts.map((v, i) => [4 + (i * (width - 8)) / (counts.length - 1), H - 6 - (v / max) * (H - 16)]);
  const line = smoothLine(points);
  const [lastX, lastY] = points[points.length - 1];
  const [shownX, shownY] = points[shown];
  const from = now - (counts.length - shown) * BUCKET_MS;
  const point = (clientX: number) => {
    const el = ref.current;
    if (!el || width <= 0) return;
    const step = (width - 8) / (counts.length - 1);
    const i = Math.round((clientX - el.getBoundingClientRect().left - 4) / step);
    setPointed(Math.min(counts.length - 1, Math.max(0, i)));
  };
  return (
    <div className="tta-spark-box" onPointerMove={(e) => point(e.clientX)} onPointerLeave={() => setPointed(null)}>
      <svg ref={ref} className="tta-spark" viewBox={`0 0 ${width || 1} ${H}`} aria-hidden="true">
        {width > 0 && (
          <>
            <defs>
              {/* One today tile, so a fixed id. */}
              <linearGradient id="tta-spark-fill" x1="0" y1="0" x2="0" y2="1">
                <stop offset="0" stopColor="var(--tta-accent)" stopOpacity="0.32" />
                <stop offset="1" stopColor="var(--tta-accent)" stopOpacity="0" />
              </linearGradient>
            </defs>
            <line className="base" x1={0} x2={width} y1={H - 6} y2={H - 6} />
            <path className="area" d={`${line} L${lastX.toFixed(1)} ${H - 6} L4 ${H - 6} Z`} />
            <path className="line" d={line} />
            <circle className="end" cx={lastX} cy={lastY} r={4.5} />
            {pointed !== null && (
              <>
                <line className="guide" x1={shownX} x2={shownX} y1={shownY} y2={H - 6} />
                <circle className="at" cx={shownX} cy={shownY} r={4.5} />
              </>
            )}
          </>
        )}
      </svg>
      {/* A fixed width, so it can be kept inside the tile without measuring it. */}
      {width > 0 && (
        <div
          className="tta-spark-tip"
          data-on={pointed !== null || undefined}
          style={{ left: Math.min(Math.max(shownX - TIP_WIDTH / 2, 0), Math.max(width - TIP_WIDTH, 0)), bottom: H - shownY + 12 }}
        >
          <span>{`${clock(from)} – ${clock(from + BUCKET_MS)}`}</span>
          <b>{t("status.today.point", { count: integer(lang, counts[shown]) })}</b>
        </div>
      )}
    </div>
  );
}
