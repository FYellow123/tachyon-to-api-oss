import { useEffect, useMemo, useRef, useState } from "react";
import { Alert, Center, Drawer, Group, Loader, SegmentedControl, Select, Stack, Text } from "@mantine/core";
import { api, onRequest, type ClientId, type Problem, type RequestRecord, type Status } from "../../api";
import { Dot } from "../../components/HealthDot";
import { Reveal } from "../../components/Reveal";
import { dayOf, today } from "../../format";
import { asProblem, clientName, useI18n } from "../../i18n";
import { byStart, upsert } from "../../useTodayRequests";
import { RequestDetail } from "./RequestDetail";
import { McpTable, RequestTable, type DayRecords } from "./RequestTable";

type Filter = "all" | ClientId;
/// Chat requests (/v1/messages) or the MCP tools' calls: never in one list, and each on its own
/// page (2026-11-27): the chat requests end the Tachyon page, the MCP calls the MCP page.
type Kind = "chat" | "mcp";
type Props = { kind: Kind; status: Status; todayRequests: RequestRecord[] };
/// The part of its page a log is (App.tsx).
const PART: Record<Kind, string> = { chat: "requests", mcp: "calls" };
/// How many rows a log draws, and how many more each time its end comes near (the user's choice,
/// 2026-12-01). A row is some 25 elements: a day of several thousand requests drawn whole made
/// every frame slow and the window's memory grow all day.
const PAGE = 100;

/// A log, the last part of its page: the day picked (today unless another is), and under it the
/// days before, one more whenever the end of the page comes near (2026-11-20). The day picker
/// jumps to a day; the list goes on from there. Only the newest rows are drawn, `PAGE` of them and
/// as many again whenever the end comes near; back at its top, on another page or in the tray the
/// log is those first rows again, and the days it went on into are let go.
export function RequestsPage({ kind, status, todayRequests }: Props) {
  const { t, words } = useI18n();
  const [logDays, setLogDays] = useState<string[]>([]);
  // null: today, whichever day that is by now (the page stays open for days).
  const [picked, setPicked] = useState<string | null>(null);
  // How many of the days before the picked one are shown under it.
  const [more, setMore] = useState(0);
  // How many rows are drawn, counted from the newest.
  const [limit, setLimit] = useState(PAGE);
  // The earlier days that were loaded, with their requests. They change no more, but for a
  // request that was still running when its day ended (see below).
  const [past, setPast] = useState<Record<string, RequestRecord[]>>({});
  const [error, setError] = useState<Problem | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [filter, setFilter] = useState<Filter>("all");
  const root = useRef<HTMLDivElement>(null);
  const top = useRef<HTMLDivElement>(null);
  const end = useRef<HTMLDivElement>(null);

  const now = today();
  const first = picked ?? now;
  // A new day has another list: yesterday's log is in it, the oldest one is gone.
  useEffect(() => {
    api
      .requestDays()
      .then(setLogDays)
      .catch((e) => setError(asProblem(e)));
  }, [now]);

  // Newest first: the picked day, then as many of the days before it as were asked for.
  const earlier = useMemo(() => logDays.filter((d) => d < first).sort().reverse(), [logDays, first]);
  const days = useMemo(() => [first, ...earlier.slice(0, more)], [first, earlier, more]);
  // Today comes from the shared live list; the other days are loaded one after another.
  const missing = days.find((d) => d !== now && !(d in past)) ?? null;
  useEffect(() => {
    if (missing === null) return;
    let current = true;
    api
      .requestLog(missing)
      .then((list) => current && setPast((loaded) => ({ ...loaded, [missing]: [...list].sort(byStart) })))
      .catch((e) => current && setError(asProblem(e)));
    return () => {
      current = false;
    };
  }, [missing]);

  // A request that began before midnight ends in a day that is loaded already: its row follows.
  useEffect(() => {
    const unlisten = onRequest((record) => {
      const day = dayOf(record.started);
      setPast((loaded) => (day in loaded ? { ...loaded, [day]: upsert(loaded[day], record) } : loaded));
    });
    return () => {
      unlisten.then((stop) => stop());
    };
  }, []);

  // What is drawn: the days' rows from the newest on, as many as `limit`. `cut`: there are more
  // in the days that are loaded. `keep`: how many of the earlier days the first `PAGE` rows reach
  // into, which is what stays when the log is drawn short again.
  const { shown, cut, keep } = useMemo(() => {
    const shown: DayRecords[] = [];
    let cut = false;
    let keep = 0;
    let rows = 0;
    for (const [i, day] of days.entries()) {
      const all = day === now ? todayRequests : past[day];
      if (!all) break; // being loaded
      const records = all.filter((r) => !!r.mcp === (kind === "mcp") && (filter === "all" || r.client === filter));
      if (rows < PAGE) keep = i;
      // A day before the picked one with nothing to show is left out.
      if (records.length === 0 && day !== first) continue;
      const left = limit - rows;
      rows += records.length;
      if (left <= 0) {
        cut = true;
        continue;
      }
      if (records.length > left) cut = true;
      shown.push({ day, label: day === now ? t("requests.today", { day }) : day, records: records.length > left ? records.slice(0, left) : records });
    }
    return { shown, cut, keep };
  }, [days, now, first, todayRequests, past, kind, filter, limit, t]);

  // More when the end of what is shown comes near (or is in view already): the rows that were
  // left out, then the next earlier day.
  const waiting = missing !== null && !error;
  const canGoOn = missing === null && !error && (cut || more < earlier.length);
  useEffect(() => {
    const el = end.current;
    if (!el || !canGoOn) return;
    // The page's scroller is the root: a margin around the window does not reach into it, and the
    // next day would only be loaded once the end is on the screen.
    const observer = new IntersectionObserver(
      (entries) => {
        if (!entries.some((entry) => entry.isIntersecting)) return;
        if (cut) setLimit((n) => n + PAGE);
        else setMore((n) => n + 1);
      },
      { root: el.closest(".mantine-AppShell-main"), rootMargin: "400px" },
    );
    observer.observe(el);
    return () => observer.disconnect();
  }, [canGoOn, cut, more, limit]);

  // Short again, once nobody is reading what it went on into: the page was scrolled back to the
  // log's top, another page was opened, or the window went to the tray. Not while a request is
  // open: it may be one of those rows.
  const grown = limit > PAGE || more > keep;
  const kept = useRef(keep);
  kept.current = keep;
  useEffect(() => {
    const [log, head] = [root.current, top.current];
    if (!log || !head || !grown || selected !== null) return;
    const shorten = () => {
      const stay = new Set(days.slice(0, kept.current + 1));
      setLimit(PAGE);
      setMore((n) => Math.min(n, kept.current));
      setPast((loaded) => Object.fromEntries(Object.entries(loaded).filter(([day]) => stay.has(day))));
    };
    // The top comes into view after it was out of it: not when it never left (a short log).
    let away = false;
    const back = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (!entry.isIntersecting) away = true;
          else if (away) shorten();
        }
      },
      { root: head.closest(".mantine-AppShell-main") },
    );
    back.observe(head);
    // Its page closed: it is out of the layout.
    const closed = new ResizeObserver(() => log.getClientRects().length === 0 && shorten());
    closed.observe(log);
    const hidden = () => document.hidden && shorten();
    document.addEventListener("visibilitychange", hidden);
    return () => {
      back.disconnect();
      closed.disconnect();
      document.removeEventListener("visibilitychange", hidden);
    };
  }, [grown, selected, days]);

  const record = selected === null ? null : (days.flatMap((day) => (day === now ? todayRequests : (past[day] ?? []))).find((r) => r.id === selected) ?? null);
  const loadingFirst = first !== now && !(first in past) && !error;
  const live = status.login.state === "logged_in" && (status.routed.claude_code || status.routed.opencode);
  return (
    <Stack ref={root} gap="md" data-part={PART[kind]}>
      <Group ref={top} justify="space-between" align="center" gap="sm">
        <Group gap="sm">
          <Select
            aria-label={t("requests.day")}
            data={withToday(logDays, now).map((d) => ({ value: d, label: d === now ? t("requests.today", { day: d }) : d }))}
            value={first}
            onChange={(value) => {
              if (!value) return;
              setError(null);
              setMore(0);
              setLimit(PAGE);
              setPicked(value === now ? null : value);
            }}
            allowDeselect={false}
            w={200}
          />
          <SegmentedControl
            aria-label={t("requests.filter")}
            value={filter}
            onChange={(value) => setFilter(value as Filter)}
            data={[
              { value: "all", label: t("requests.filter.all") },
              { value: "claude_code", label: clientName("claude_code", t) },
              { value: "opencode", label: clientName("opencode", t) },
            ]}
          />
        </Group>
        {loadingFirst ? (
          <Loader size="sm" />
        ) : (
          // Whether requests can come in now is about the routing to Tachyon: not the MCP calls'.
          kind === "chat" &&
          first === now && (
            <Group gap={8}>
              <Dot color={live ? "var(--tta-ok)" : "var(--tta-idle)"} live={live} />
              <Text size="sm" c="dimmed">
                {t(live ? "requests.live" : "requests.live_off")}
              </Text>
            </Group>
          )
        )}
      </Group>
      <Reveal show={!!error} gap="md">
        <Alert color="red">{words(error)}</Alert>
      </Reveal>
      {shown.length > 0 &&
        (kind === "mcp" ? (
          <McpTable days={shown} empty={t("requests.empty_mcp")} onSelect={setSelected} />
        ) : (
          <RequestTable days={shown} empty={t("requests.empty")} onSelect={setSelected} />
        ))}
      {/* Where the list ends for now: the next day is loaded when this comes near. */}
      <div ref={end}>
        {waiting && !loadingFirst ? (
          <Center>
            <Loader size="sm" />
          </Center>
        ) : (
          !waiting &&
          !canGoOn &&
          !error && (
            <Text size="xs" c="dimmed" ta="center">
              {t(kind === "mcp" ? "requests.end_mcp" : "requests.end")}
            </Text>
          )
        )}
      </div>
      <Drawer
        opened={record !== null}
        onClose={() => setSelected(null)}
        position="right"
        size="xl"
        title={
          record ? (
            <span className="tta-display" style={{ fontWeight: 750, fontSize: 18 }}>
              {t(record.mcp ? "requests.mcp.detail" : "requests.detail", { id: record.id })}
            </span>
          ) : (
            ""
          )
        }
      >
        {record && <RequestDetail key={record.id} record={record} />}
      </Drawer>
    </Stack>
  );
}

/// The days to offer: those with a log, plus today (so live requests have somewhere to go).
function withToday(days: string[], now: string): string[] {
  return [...new Set([now, ...days])].sort().reverse();
}
