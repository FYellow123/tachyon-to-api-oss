import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Button, Text } from "@mantine/core";
import type { Notice } from "../../api";
import { Dot } from "../../components/HealthDot";
import { Reveal } from "../../components/Reveal";
import { Tile } from "../../components/Tile";
import { noticeText, useI18n } from "../../i18n";

const LEVEL_COLORS: Record<Notice["level"], string> = { info: "var(--tta-accent)", warn: "var(--tta-warn)", error: "var(--tta-err)" };

/// The fewest recent events the tile shows (the status keeps up to 50): it is never shorter than
/// these take. Three since the tile is in a column of the long page (2026-11-20; five before).
const FIRST = 3;

/// The recent events, newest first: the last tile of the left column. It and the last tile of the
/// right column (the usage, whose chart can be taller) make up for each other, so the two columns
/// end on one line with no room left over in either (the user's choice, 2026-11-27).
/// The list is a window onto all the events. Its height is that of whole events: as many as it
/// takes to reach where the right column ends when its chart is at its shortest (at least FIRST;
/// the chart grows by what the last of them goes past that). With no chart there (nobody is
/// logged in, the usage could not be read, a narrow window puts the columns one under the other),
/// nothing beside it can make up for anything: the window is as tall as FIRST events, or as the
/// tile is made by a longer right column, and shows the events that fit whole in that.
/// "Show all" lets the window scroll to the others, in the tile, which keeps its height: nothing
/// around it moves when it opens or closes.
export function NoticesTile({ notices }: { notices: Notice[] }) {
  const { t, words } = useI18n();
  const [all, setAll] = useState(false);
  const windowRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLOListElement>(null);
  // How many events the window shows while it is closed, and how tall they are: its height.
  const [shown, setShown] = useState({ count: FIRST, height: 0 });
  const count = useRef(FIRST);
  const newestFirst = useMemo(() => noticeKeys(notices).reverse(), [notices]);

  useLayoutEffect(() => {
    const view = windowRef.current;
    const list = listRef.current;
    if (!view || !list || list.children.length === 0) return;
    // The chart of the tile that ends the other column (the usage, UsageTiles.tsx): what that
    // column has left over goes into it.
    const column = view.closest<HTMLElement>(".tta-column");
    const chart = view.closest(".tta-columns")?.querySelector<HTMLElement>(".tta-chart-fill") ?? null;
    const other = chart?.closest<HTMLElement>(".tta-column");
    const measure = () => {
      if (view.clientWidth === 0) return; // another page is open: nothing has a size
      // Each event's lower edge, from the top of the list (the window is their offset parent).
      const ends = Array.from(list.children, (item) => (item as HTMLElement).offsetTop + (item as HTMLElement).offsetHeight);
      const least = Math.min(FIRST, ends.length);
      // How many events it takes to fill `room` (all of them, if they do not).
      const filling = (room: number) => {
        const last = ends.findIndex((end) => end >= room);
        return Math.max(least, last < 0 ? ends.length : last + 1);
      };
      // The chart is beside the events (not under them, a narrow window) and open.
      const beside = chart && column && other && other !== column && other.offsetTop === column.offsetTop && !chart.hasAttribute("data-closed");
      let next;
      if (beside) {
        // Where the other column ends with its chart at its shortest: the window's height now,
        // less what the chart has above that. Heights are whole pixels here, so the room is right
        // within one: a count that is right for a room one pixel either way stays (or the two
        // tiles would push each other back and forth for ever).
        const room = view.offsetHeight - Math.max(0, chart.offsetHeight - parseFloat(getComputedStyle(chart).minHeight));
        const [low, high] = [filling(room - 1), filling(room + 1)];
        if (count.current < low || count.current > high) count.current = low;
        next = { count: count.current, height: ends[count.current - 1] };
      } else {
        // The window's height is the fewest events', or what a longer right column makes of it:
        // never this count's, or it could only ever grow.
        count.current = Math.max(least, ends.filter((end) => end <= view.offsetHeight).length);
        next = { count: count.current, height: ends[least - 1] };
      }
      setShown((now) => (now.count === next.count && now.height === next.height ? now : next));
    };
    measure();
    // The window: the columns' height changed. The list: an event came, or the text wraps anew.
    // The chart: the other column changed while this one was the taller.
    const observer = new ResizeObserver(measure);
    observer.observe(view);
    observer.observe(list);
    if (chart) observer.observe(chart);
    return () => observer.disconnect();
  }, [newestFirst]);

  const more = shown.count < newestFirst.length;
  // Everything is shown now (the events were few): there is nothing to open.
  useEffect(() => {
    if (!more) setAll(false);
  }, [more]);
  // Closed, it shows the newest again.
  useEffect(() => {
    if (!all) windowRef.current?.scrollTo({ top: 0 });
  }, [all]);

  return (
    <Tile className="tta-fill-tile" title={t("status.notices")}>
      {notices.length === 0 ? (
        <Text size="sm" c="dimmed">
          {t("status.notices.empty")}
        </Text>
      ) : (
        <div ref={windowRef} className="tta-events-window" data-all={all || undefined} style={{ minHeight: shown.height }}>
          <ol ref={listRef} className="tta-events">
            {newestFirst.map(([key, notice], i) => (
              <li key={key} className="tta-event" data-over={(!all && i >= shown.count) || undefined}>
                <Text size="xs" c="dimmed" ff="monospace">
                  {notice.time}
                </Text>
                <Dot color={LEVEL_COLORS[notice.level]} />
                <Text size="sm" c={notice.level === "info" ? undefined : LEVEL_COLORS[notice.level]} style={{ wordBreak: "break-word" }}>
                  {noticeText(notice, t, words)}
                </Text>
              </li>
            ))}
          </ol>
        </div>
      )}
      <Reveal show={more || all}>
        <Button variant="subtle" size="compact-sm" mt="xs" onClick={() => setAll(!all)}>
          {all ? t("status.notices.less") : t("status.notices.all", { count: notices.length })}
        </Button>
      </Reveal>
    </Tile>
  );
}

/// Keys that stay the same when older notices drop off the list (so only new rows animate in).
function noticeKeys(notices: Notice[]): [string, Notice][] {
  const seen = new Map<string, number>();
  return notices.map((notice) => {
    const base = `${notice.time}|${notice.key}|${JSON.stringify(notice.args)}`;
    const n = seen.get(base) ?? 0;
    seen.set(base, n + 1);
    return [`${base}|${n}`, notice];
  });
}
