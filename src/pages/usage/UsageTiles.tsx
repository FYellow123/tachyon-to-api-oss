import { memo, useCallback, useEffect, useRef, useState } from "react";
import { Alert, Badge, Button, Center, Group, Loader, SimpleGrid, Text } from "@mantine/core";
import { BarChart } from "@mantine/charts";
import { api, type LoginState, type Problem, type Usage } from "../../api";
import { RefreshIcon } from "../../components/icons";
import { Reveal } from "../../components/Reveal";
import { Tile } from "../../components/Tile";
import { yen } from "../../format";
import { replay, useCountUp } from "../../fx";
import { asProblem, useI18n, type MessageKey } from "../../i18n";

/// What Tachyon says about this month's usage, and how the asking went.
export type UsageState = {
  usage: Usage | null;
  usageError: Problem | null;
  loading: boolean; // asking now, or about to (the app's first login is not through yet)
  signedOut: boolean; // nobody is logged in: there is no usage to show, and none is asked for
  load: () => void; // asks (again)
  see: () => void; // the tile came into view: from now on the usage is asked for
};

/// Whose usage there is to show: an account's while logged in; null while nobody is (logged out,
/// the login window closed, a login that failed); undefined until the app's first login has
/// come to one or the other. A login under way keeps what was before it: a silent refresh keeps
/// the account, and logging in again after logging out is still "nobody" until it worked.
function useAccount(login: LoginState): string | null | undefined {
  const last = useRef<string | null | undefined>(undefined);
  if (login.state === "logged_in") last.current = `${login.email} ${login.name}`;
  else if (login.state !== "checking" && login.state !== "logging_in") last.current = null;
  return last.current;
}

/// The usage follows the login (2026-11-27; before, it was asked for once and then stayed whatever
/// happened: logged out, the last account's figures were still there, and after another login
/// too). It is the logged-in account's: asked for once the tile was seen and whenever an account
/// logs in, and gone when nobody is logged in. Nothing is asked without a login: that could only
/// fail.
export function useUsage(login: LoginState): UsageState {
  const account = useAccount(login);
  const [usage, setUsage] = useState<Usage | null>(null);
  const [usageError, setUsageError] = useState<Problem | null>(null);
  const [asking, setAsking] = useState(false);
  const [seen, setSeen] = useState(false);
  const asked = useRef(0); // the last request: an answer to one before it is another account's
  const load = useCallback(() => {
    const mine = ++asked.current;
    const latest = (then: () => void) => () => {
      if (asked.current === mine) then();
    };
    setAsking(true);
    setUsageError(null);
    api
      .usage()
      .then((answer) => latest(() => setUsage(answer))())
      .catch((e) => latest(() => setUsageError(asProblem(e)))())
      .finally(latest(() => setAsking(false)));
  }, []);
  // Another account, or nobody: what there is (and what is on its way) is not theirs.
  useEffect(() => {
    if (account === undefined) return;
    asked.current += 1;
    setUsage(null);
    setUsageError(null);
    setAsking(false);
  }, [account]);
  useEffect(() => {
    if (seen && typeof account === "string") load();
  }, [seen, account, load]);
  const see = useCallback(() => setSeen(true), []);
  return { usage, usageError, loading: asking || account === undefined, signedOut: account === null, load, see };
}

/// Tachyon's usage, one tile (the user's choice, 2026-11-27; two before): this month's total and
/// how much of it the plan covers (no excess, no trial: the user's choice, 2026-11-27), and under
/// them the totals by month. Whether the account is restricted and the refresh
/// are in its title row (the usage has no heading of its own on the long page, 2026-11-20).
/// The last tile of the right column, and the one that takes the height its column has left
/// (status.css): the chart is as good tall as short, so it is what evens the two columns out.
/// While nobody is logged in it is its title and one line that says so (the user's choice,
/// 2026-11-27): no amounts, no chart, no refresh. It still goes on to where the left column
/// ends, the line in the middle of what that leaves. The parts open and close (a Reveal each,
/// and the chart's box by itself, status.css), so logging in or out moves the page over a moment.
export function UsageTile({ state }: { state: UsageState }) {
  const { t, lang, words } = useI18n();
  const { usage, usageError, loading, signedOut, load } = state;
  const refreshIcon = useRef<SVGSVGElement>(null);
  // The chart has a place while there is one, or one may come: not after a failed request.
  const charted = !signedOut && (usage !== null || loading);
  const summary = usage?.summary;
  const stats: [MessageKey, number | undefined][] = [
    ["usage.total", summary?.totalConsumed],
    ["usage.fixed", summary?.fromFixed],
  ];
  const extra = (
    <Group gap="xs" wrap="nowrap" style={{ flexShrink: 0 }}>
      {usage &&
        (usage.restriction.restricted ? (
          <Badge color="red">{t("usage.restricted", { reason: usage.restriction.reason ?? "" })}</Badge>
        ) : (
          <Badge color="green">{t("usage.unrestricted")}</Badge>
        ))}
      <Button
        variant="default"
        size="compact-sm"
        leftSection={<RefreshIcon ref={refreshIcon} width={13} height={13} />}
        onClick={() => {
          replay(refreshIcon.current, "tta-spin-once");
          load();
        }}
        loading={loading}
      >
        {t("common.refresh")}
      </Button>
    </Group>
  );
  return (
    <Tile data-part="usage" className="tta-fill-tile" title={t("usage.title")} extra={signedOut ? undefined : extra}>
      <Reveal show={!signedOut && !!usageError}>
        <Alert color="red" mb="sm">
          {t("usage.error", { error: words(usageError) })}
        </Alert>
      </Reveal>
      <Reveal show={!signedOut}>
      <SimpleGrid cols={2} spacing="sm" verticalSpacing="sm">
        {stats.map(([key, value], i) => (
          <div key={key}>
            <Text size="xs" c="dimmed">
              {t(key)}
            </Text>
            {/* Before the first answer: a dash where the amount will be, so the tile keeps its height. */}
            {value === undefined ? (
              <Amount size={i === 0 ? 30 : 24}>{t("common.none")}</Amount>
            ) : (
              <CountUp value={value} run={usage} format={(v) => yen(lang, v)} size={i === 0 ? 30 : 24} />
            )}
            <Text size="xs" c="dimmed">
              {t("usage.unit")}
            </Text>
          </div>
        ))}
      </SimpleGrid>
      </Reveal>
      <Reveal show={charted}>
        <Text size="xs" c="dimmed" mt="md" mb={6}>
          {t("usage.months")}
        </Text>
      </Reveal>
      {/* The chart is laid over a box that only has a height: its own size never sets the tile's. */}
      <div className="tta-chart-fill" data-closed={!charted || undefined}>
        <div>{charted && <Months usage={usage} loading={loading} />}</div>
      </div>
      <Reveal show={!signedOut}>
        <Text size="xs" c="dimmed" mt="sm">
          {t("usage.note")}
        </Text>
      </Reveal>
      <div className="tta-usage-out" data-closed={!signedOut || undefined} aria-hidden={!signedOut}>
        {t("usage.signed_out")}
      </div>
    </Tile>
  );
}

function Amount({ size, children }: { size: number; children: string }) {
  return (
    <span className="tta-big" style={{ display: "block", fontSize: size, margin: "4px 0 2px" }}>
      {children}
    </span>
  );
}

function CountUp({ value, run, format, size }: { value: number; run: unknown; format: (v: number) => string; size: number }) {
  return <Amount size={size}>{format(useCountUp(value, run))}</Amount>;
}

/// Each month's total, as far back as Tachyon gives it: one bar a month, not split by feature
/// (the user's choice, 2026-11-27). Drawn anew only when the usage is: the page around it
/// re-renders with every status and request event.
/// The bars grow in CSS (status.css), not with the chart's own animation: that one starts over
/// with every change of the chart's size, so while the tile was still settling (the page coming
/// in, a card of the other column opening) the bars stood still, off the axis, and only grew
/// once everything else had come to rest.
const Months = memo(function Months({ usage, loading }: { usage: Usage | null; loading: boolean }) {
  const { t, lang } = useI18n();
  const chart = useRef<HTMLDivElement>(null);
  // A refresh: the bars grow again, as the amounts count up again. (The first time there are no
  // bars here yet: they grow as they are drawn.)
  useEffect(() => {
    for (const bars of chart.current?.querySelectorAll<SVGGElement>(".recharts-bar-rectangles") ?? []) {
      bars.style.animation = "none";
      void bars.getBoundingClientRect(); // the style is worked out in between (fx.ts, replay)
      bars.style.animation = "";
    }
  }, [usage]);
  if (!usage) {
    return loading ? (
      <Center h="100%">
        <Loader size="sm" />
      </Center>
    ) : null;
  }
  const months = usage.months;
  if (!months.some((m) => m.total > 0)) {
    return (
      <Text size="sm" c="dimmed">
        {t("usage.months.empty")}
      </Text>
    );
  }
  return (
    <BarChart
      ref={chart}
      h="100%"
      data={months}
      dataKey="month"
      series={[{ name: "total", label: t("usage.total"), color: "var(--tta-accent)" }]}
      maxBarWidth={56}
      valueFormatter={(value) => yen(lang, value)}
      barProps={{ radius: 4 }}
    />
  );
});
