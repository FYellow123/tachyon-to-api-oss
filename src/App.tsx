import { type ComponentType, Fragment, type SVGProps, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Alert, AppShell, Center, Group, Loader, MantineProvider, Text, Title } from "@mantine/core";
import appIcon from "../src-tauri/icons/icon.svg"; // the same picture as the exe and tray icons
import { api, newer, onStatus, type Lang, type Problem, type Status } from "./api";
import { HealthPill } from "./components/HealthDot";
import { CallsIcon, ConnectionsIcon, RequestsIcon, SettingsIcon, StatusIcon, UsageIcon } from "./components/icons";
import { glide } from "./fx";
import { I18nContext, asProblem, browserLanguage, translator, useI18n, wordsFor, type MessageKey } from "./i18n";
import { HomePage } from "./pages/home/HomePage";
import { McpPage } from "./pages/mcp/McpPage";
import { SettingsPage } from "./pages/settings/SettingsPage";
import { glassTheme, glassVariables } from "./theme";
import { useTodayRequests } from "./useTodayRequests";

/// The two pages that scroll, and their parts from top to bottom (2026-11-27): what is about
/// Tachyon as an API (2026-11-20: everything but the settings was one page then), and the company
/// knowledge search (MCP). A part starts at the topmost element marked `data-part` with its name;
/// the first part of a page is the top of that page.
const PARTS = {
  home: ["status", "usage", "requests"],
  mcp: ["connections", "calls"],
} as const;
type LongPage = keyof typeof PARTS;
type Part = (typeof PARTS)[LongPage][number];
/// The settings are a page of their own, with no parts.
type Page = LongPage | "settings";
/// What the navigation offers: the parts (it opens their page, scrolls to them and follows the
/// scrolling) and the settings.
type Place = Part | "settings";
const LONG_PAGES = Object.keys(PARTS) as LongPage[];
const pageOf = (place: Place): Page => LONG_PAGES.find((page) => (PARTS[page] as readonly Place[]).includes(place)) ?? "settings";
/// Between the title bar and the part scrolled to: the title bar's own margin under it.
const UNDER_BAR = 12;
/// macOS: no title bar, the page is dragged instead. Read from what startup.rs injected, not from
/// the mark main.tsx puts on <html>: this module runs before main.tsx's own code (imports first).
const overlayTitleBar = window.__TTA_WINDOW__?.titleBar === "overlay";

let lastScrollTop = 0;

/// macOS (glass.css). The rubber band is allowed at the end of a page and never at its top, which
/// CSS alone cannot say: it is on in the lower half while not going up, in time for a swipe that
/// reaches the end. Going up it is off at once: a short page's top is only a frame or two away.
/// Once the page has moved, what scrolls under the title needs the title's backing.
function markScroll(main: HTMLElement) {
  const top = main.scrollTop;
  const range = main.scrollHeight - main.clientHeight;
  main.toggleAttribute("data-scrolled", top > 0);
  main.toggleAttribute("data-bounce", top > 0 && top >= range / 2 && top >= lastScrollTop);
  lastScrollTop = top;
}

/// How far down the scroller the title bar reaches. It is at the scroller's top wherever the page
/// is scrolled to: sticky from the first pixel (shell.css), or fixed (macOS).
function barBottom(main: HTMLElement): number {
  const bar = main.querySelector<HTMLElement>(".tta-topbar");
  return bar ? bar.getBoundingClientRect().bottom - main.getBoundingClientRect().top : 0;
}

/// Where a part starts, in the scroller's own coordinates.
function partTop(main: HTMLElement, part: Part): number {
  if (LONG_PAGES.some((page) => PARTS[page][0] === part)) return 0;
  const origin = main.getBoundingClientRect().top - main.scrollTop;
  let top = Infinity;
  for (const el of main.querySelectorAll(`[data-part="${part}"]`)) top = Math.min(top, el.getBoundingClientRect().top - origin);
  return top;
}

/// The scroll position that puts a part right under the title bar.
function partScroll(main: HTMLElement, part: Part): number {
  const top = partTop(main, part);
  return Number.isFinite(top) ? Math.max(0, top - barBottom(main) - UNDER_BAR) : 0;
}

/// The part of the open page under the title bar: the last one that starts at or above it. At
/// the very end of the page it is the last part, however short that is.
function partAt(main: HTMLElement, page: LongPage): Part {
  const parts: readonly Part[] = PARTS[page];
  if (main.scrollTop > 0 && main.scrollTop + main.clientHeight >= main.scrollHeight - 2) return parts[parts.length - 1];
  const line = main.scrollTop + barBottom(main) + UNDER_BAR + 2;
  let at = parts[0];
  for (const part of parts) if (partTop(main, part) <= line) at = part;
  return at;
}

const NAV: Record<Place, { label: MessageKey; icon: ComponentType<SVGProps<SVGSVGElement>> }> = {
  status: { label: "nav.status", icon: StatusIcon },
  usage: { label: "nav.usage", icon: UsageIcon },
  requests: { label: "nav.requests", icon: RequestsIcon },
  connections: { label: "nav.connections", icon: ConnectionsIcon },
  calls: { label: "nav.calls", icon: CallsIcon },
  settings: { label: "nav.settings", icon: SettingsIcon },
};
/// The navigation's two groups, each under its name (the user's choice, 2026-11-27): a page each.
/// The settings are at the foot, above the version.
const GROUPS: Record<LongPage, MessageKey> = { home: "nav.group.tachyon", mcp: "nav.group.mcp" };

/// The providers, around everything that changes. Kept apart from the app's state on purpose:
/// MantineProvider hands its context a new object every time it renders, and every Mantine
/// component reads that context, so one that renders with each event renders the whole window
/// with it, `memo` or not (a log of 400 rows took 100 ms an event, and the diagrams' dots and
/// dashes stood still meanwhile). This renders when the language changes and never else.
function App() {
  const [lang, setLang] = useState<Lang>(browserLanguage);
  const i18n = useMemo(() => ({ lang, t: translator(lang), words: wordsFor(lang) }), [lang]);
  const theme = useMemo(() => glassTheme(lang), [lang]);
  useEffect(() => {
    document.documentElement.lang = lang === "zh" ? "zh-CN" : lang;
  }, [lang]);
  return (
    <MantineProvider theme={theme} cssVariablesResolver={glassVariables} defaultColorScheme="auto">
      <I18nContext.Provider value={i18n}>
        <Shell onLanguage={setLang} />
      </I18nContext.Provider>
    </MantineProvider>
  );
}

/// The window: the status and today's requests, the navigation and the pages.
function Shell({ onLanguage }: { onLanguage: (lang: Lang) => void }) {
  const [status, setStatus] = useState<Status | null>(null);
  // An event and a command's answer may arrive in either order: the newer one stays.
  const take = useCallback((next: Status) => setStatus((current) => newer(current, next)), []);
  const [error, setError] = useState<Problem | null>(null);
  const [page, setPage] = useState<Page>("home");
  // The settings stay mounted once opened, so what is not saved yet survives a look at the rest.
  const [settingsOpened, setSettingsOpened] = useState(false);
  // The part each of the two long pages is at.
  const [parts, setParts] = useState<Record<LongPage, Part>>({ home: "status", mcp: "connections" });
  const setPart = useCallback((part: Part) => {
    const of = pageOf(part) as LongPage;
    setParts((current) => (current[of] === part ? current : { ...current, [of]: part }));
  }, []);
  const todayRequests = useTodayRequests();
  // What is about Tachyon (the status tiles, the running count) leaves the MCP calls out.
  const chatToday = useMemo(() => todayRequests.filter((r) => !r.mcp), [todayRequests]);
  const main = useRef<HTMLElement>(null);
  const loaded = status !== null;
  // A part chosen in the navigation stays the current one until the user scrolls: on the way
  // there the page passes the others, and a part near the end of the page cannot be scrolled
  // all the way up to the title bar.
  const chosen = useRef(false);
  const stopGlide = useRef<(() => void) | null>(null);
  // The part to show once its page is laid out again (coming from another page).
  const pending = useRef<Part | null>(null);

  // PageDown, space and the arrows scroll what has the focus, and only the right side scrolls.
  useEffect(() => {
    main.current?.focus({ preventScroll: true });
    if (overlayTitleBar && main.current) markScroll(main.current);
  }, [page, loaded]);

  // The pages share the scroller: the settings open at their top, and a long page at the part
  // that was asked for.
  useLayoutEffect(() => {
    const el = main.current;
    if (!el) return;
    el.scrollTop = pending.current ? partScroll(el, pending.current) : 0;
    pending.current = null;
  }, [page]);

  useEffect(() => {
    const unlisten = onStatus(take);
    api
      .status()
      .then(take)
      .catch((e) => setError(asProblem(e)));
    return () => {
      unlisten.then((stop) => stop());
    };
  }, []);

  // The language the app is set to, once it is known: before the paint, so nothing is shown in
  // the browser's first.
  const language = status?.language;
  useLayoutEffect(() => {
    if (language) onLanguage(language);
  }, [language, onLanguage]);

  /// The user scrolls: the navigation follows the page again.
  function release() {
    chosen.current = false;
    stopGlide.current?.();
    stopGlide.current = null;
  }

  function open(place: Place) {
    release();
    const next = pageOf(place);
    if (place === "settings") {
      setSettingsOpened(true);
    } else {
      chosen.current = true;
      setPart(place);
      // Another page: straight to the part. The same one: the page glides there.
      if (next !== page) pending.current = place;
      else if (main.current) stopGlide.current = glide(main.current, partScroll(main.current, place));
    }
    setPage(next);
  }

  function scrolled(el: HTMLElement) {
    if (overlayTitleBar) markScroll(el);
    if (page !== "settings" && !chosen.current) setPart(partAt(el, page));
  }

  const { t, words } = useI18n();
  const place: Place = page === "settings" ? "settings" : parts[page];
  // A page that is not open stays mounted, out of the layout.
  const shown = (of: Page) => ({ className: page === of ? "tta-page" : undefined, style: { display: page === of ? undefined : "none" } });
  const running = chatToday.filter((r) => r.state === "running").length;
  if (!status) {
    return error ? (
      <Alert color="red" m="md" title={t("common.error")}>
        {t("app.unavailable", { error: words(error) })}
      </Alert>
    ) : (
      <Center h="100vh">
        <Group>
          <Loader size="sm" />
          <Text>{t("app.loading")}</Text>
        </Group>
      </Center>
    );
  }
  return (
    <AppShell className="tta-shell" navbar={{ width: 216, breakpoint: 0 }} padding="lg">
      <AppShell.Navbar>
        <Nav place={place} onOpen={open} running={running} version={status.version} />
      </AppShell.Navbar>
      <AppShell.Main
        ref={main}
        tabIndex={-1}
        onScroll={(e) => scrolled(e.currentTarget)}
        onWheel={release}
        onTouchMove={release}
        onPointerDown={release}
        onKeyDown={release}
      >
        {/* data-tauri-drag-region: drags the window where there is no title bar (macOS). */}
        <div className="tta-topbar" data-tauri-drag-region={overlayTitleBar || undefined}>
          <Title order={2} fz={24} data-tauri-drag-region={overlayTitleBar || undefined}>
            <Swap text={t(NAV[place].label)} />
          </Title>
          <HealthPill health={status.health} paused={!status.master} />
        </div>
        <div {...shown("home")}>
          <HomePage status={status} onStatus={take} todayRequests={todayRequests} chatToday={chatToday} onOpenMcp={() => open("connections")} />
        </div>
        <div {...shown("mcp")}>
          <McpPage status={status} onStatus={take} todayRequests={todayRequests} />
        </div>
        {settingsOpened && (
          <div {...shown("settings")}>
            <SettingsPage status={status} onStatus={take} />
          </div>
        )}
      </AppShell.Main>
    </AppShell>
  );
}

const SWAP_MS = 175; // .tta-swap in shell.css: out, then in

/// The title bar's text. When it changes (the page scrolls into another part, another page opens)
/// the old one fades out and the new one fades in (the user's choice, 2026-11-20).
function Swap({ text }: { text: string }) {
  const [shown, setShown] = useState(text);
  const [out, setOut] = useState(false);
  useEffect(() => {
    if (text === shown) {
      setOut(false);
      return;
    }
    setOut(true);
    const timer = setTimeout(() => setShown(text), SWAP_MS);
    return () => clearTimeout(timer);
  }, [text, shown]);
  return (
    <span className="tta-swap" data-out={out || undefined} data-tauri-drag-region={overlayTitleBar || undefined}>
      {shown}
    </span>
  );
}

type NavProps = { place: Place; onOpen: (place: Place) => void; running: number; version: string };

/// The left navigation, a glass panel; the current place's glass pill slides to it.
function Nav({ place, onOpen, running, version }: NavProps) {
  const { t } = useI18n();
  const nav = useRef<HTMLElement>(null);
  const items = useRef<Partial<Record<Place, HTMLButtonElement | null>>>({});
  const open = useRef(place);
  // instant: follow a layout change (window height, font) without sliding.
  const [pill, setPill] = useState<{ y: number; instant: boolean } | null>(null);
  const put = useCallback((instant: boolean) => {
    const item = items.current[open.current];
    if (item) setPill({ y: item.offsetTop, instant });
  }, []);
  useLayoutEffect(() => {
    open.current = place;
    put(false);
  }, [place, put]);
  useEffect(() => {
    document.fonts?.ready.then(() => put(true)); // the brand line's height changes once its font loads
    // The bottom items move with the window's height.
    const observer = new ResizeObserver(() => put(true));
    if (nav.current) observer.observe(nav.current);
    return () => observer.disconnect();
  }, [put]);
  const item = (p: Place) => {
    const Icon = NAV[p].icon;
    return (
      <button
        key={p}
        ref={(el) => {
          items.current[p] = el;
        }}
        type="button"
        // The settings: at the foot of the navigation.
        className={p === "settings" ? "tta-nav-item tta-nav-bottom" : "tta-nav-item"}
        aria-current={place === p ? "page" : undefined}
        onClick={() => onOpen(p)}
      >
        <Icon />
        <span>{t(NAV[p].label)}</span>
        {p === "requests" && running > 0 && (
          <span key={running} className="tta-nav-count" aria-label={t("nav.running", { count: running })}>
            {running}
          </span>
        )}
      </button>
    );
  };
  return (
    <nav ref={nav} className="tta-nav" aria-label={t("nav.label")}>
      {/* macOS: the strip with the traffic lights drags the window (shown by glass.css). */}
      <div className="tta-drag" data-tauri-drag-region={overlayTitleBar || undefined} />
      <div className="tta-brand tta-display">
        <img className="tta-brand-mark" src={appIcon} alt="" />
        {t("app.title")}
      </div>
      {pill && (
        <span
          className="tta-nav-pill"
          style={{ transform: `translateY(${pill.y}px)`, transition: pill.instant ? "none" : undefined }}
          aria-hidden="true"
        />
      )}
      {LONG_PAGES.map((page) => (
        <Fragment key={page}>
          <div className="tta-nav-group">{t(GROUPS[page])}</div>
          {PARTS[page].map(item)}
        </Fragment>
      ))}
      {item("settings")}
      <div className="tta-nav-foot">{t("settings.update.version", { version })}</div>
    </nav>
  );
}

export default App;
