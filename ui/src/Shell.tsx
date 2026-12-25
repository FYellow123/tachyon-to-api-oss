import { type ComponentType, Fragment, type ReactNode, type SVGProps, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Alert, AppShell, Center, Group, Loader, MantineProvider, Text, Title } from "@mantine/core";
import { api, newer, onStatus, type Lang, type Problem, type RequestRecord, type Status } from "./api";
import { HealthPill } from "./components/HealthDot";
import { glide } from "./fx";
import { I18nContext, asProblem, browserLanguage, translator, useI18n, wordsFor, type MessageKey } from "./i18n";
import { glassTheme, glassVariables } from "./theme";
import { useTodayRequests } from "./useTodayRequests";

/// What an app puts into the shell. Its pages are long ones that scroll, each with parts from top
/// to bottom, and the settings. A part starts at the topmost element marked `data-part` with its
/// name; the first part of a page is the top of that page.
export type ShellProps = {
  icon: string; // the brand mark, the same picture as the exe and tray icons
  parts: Record<string, readonly string[]>; // the long pages, the one that opens first first
  /// The navigation's name of each page: a group of its parts.
  groups: Record<string, MessageKey>;
  /// What the navigation offers: the parts (it opens their page, scrolls to them and follows the
  /// scrolling) and the settings.
  nav: Record<string, { label: MessageKey; icon: ComponentType<SVGProps<SVGSVGElement>> }>;
  page: (page: string, on: OnPage) => ReactNode;
  settings: (on: Pick<OnPage, "status" | "onStatus">) => ReactNode;
  /// The number beside a part's name (0: none), e.g. of the requests running now.
  count?: { part: string; of: (today: RequestRecord[]) => number };
  /// The words of the pill at the top right, where they are not the health's own.
  healthText?: (status: Status) => MessageKey | null;
  /// Called once, with what opens a part: for an event that shows one. Returns what undoes it.
  follow?: (open: (part: string) => void) => () => void;
};
export type OnPage = {
  status: Status;
  onStatus: (status: Status) => void;
  todayRequests: RequestRecord[];
  open: (part: string) => void;
};
const SETTINGS = "settings";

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
function partTop(main: HTMLElement, part: string, first: boolean): number {
  if (first) return 0;
  const origin = main.getBoundingClientRect().top - main.scrollTop;
  let top = Infinity;
  for (const el of main.querySelectorAll(`[data-part="${part}"]`)) top = Math.min(top, el.getBoundingClientRect().top - origin);
  return top;
}

/// The scroll position that puts a part right under the title bar.
function partScroll(main: HTMLElement, part: string, first: boolean): number {
  const top = partTop(main, part, first);
  return Number.isFinite(top) ? Math.max(0, top - barBottom(main) - UNDER_BAR) : 0;
}

/// The part of the open page under the title bar: the last one that starts at or above it. At
/// the very end of the page it is the last part, however short that is.
function partAt(main: HTMLElement, parts: readonly string[]): string {
  if (main.scrollTop > 0 && main.scrollTop + main.clientHeight >= main.scrollHeight - 2) return parts[parts.length - 1];
  const line = main.scrollTop + barBottom(main) + UNDER_BAR + 2;
  let at = parts[0];
  for (const part of parts) if (partTop(main, part, part === parts[0]) <= line) at = part;
  return at;
}

/// The providers, around everything that changes. Kept apart from the app's state on purpose:
/// MantineProvider hands its context a new object every time it renders, and every Mantine
/// component reads that context, so one that renders with each event renders the whole window
/// with it, `memo` or not (a log of 400 rows took 100 ms an event, and the diagrams' dots and
/// dashes stood still meanwhile). This renders when the language changes and never else.
export function Shell(props: ShellProps) {
  const [lang, setLang] = useState<Lang>(browserLanguage);
  const i18n = useMemo(() => ({ lang, t: translator(lang), words: wordsFor(lang) }), [lang]);
  const theme = useMemo(() => glassTheme(lang), [lang]);
  useEffect(() => {
    document.documentElement.lang = lang === "zh" ? "zh-CN" : lang;
  }, [lang]);
  return (
    <MantineProvider theme={theme} cssVariablesResolver={glassVariables} defaultColorScheme="auto">
      <I18nContext.Provider value={i18n}>
        <Window {...props} onLanguage={setLang} />
      </I18nContext.Provider>
    </MantineProvider>
  );
}

/// The window: the status and today's requests, the navigation and the pages.
function Window({ onLanguage, ...app }: ShellProps & { onLanguage: (lang: Lang) => void }) {
  const pages = Object.keys(app.parts);
  const pageOf = (place: string) => pages.find((page) => app.parts[page].includes(place)) ?? SETTINGS;
  const isFirst = (part: string) => pages.some((page) => app.parts[page][0] === part);
  const [status, setStatus] = useState<Status | null>(null);
  // An event and a command's answer may arrive in either order: the newer one stays.
  const take = useCallback((next: Status) => setStatus((current) => newer(current, next)), []);
  const [error, setError] = useState<Problem | null>(null);
  const [page, setPage] = useState(pages[0]);
  // The settings stay mounted once opened, so what is not saved yet survives a look at the rest.
  const [settingsOpened, setSettingsOpened] = useState(false);
  // The part each of the long pages is at.
  const [parts, setParts] = useState<Record<string, string>>(() => Object.fromEntries(pages.map((page) => [page, app.parts[page][0]])));
  const setPart = useCallback((part: string) => {
    const of = pageOf(part);
    setParts((current) => (current[of] === part ? current : { ...current, [of]: part }));
  }, []);
  const todayRequests = useTodayRequests();
  const main = useRef<HTMLElement>(null);
  const loaded = status !== null;
  // A part chosen in the navigation stays the current one until the user scrolls: on the way
  // there the page passes the others, and a part near the end of the page cannot be scrolled
  // all the way up to the title bar.
  const chosen = useRef(false);
  const stopGlide = useRef<(() => void) | null>(null);
  // The part to show once its page is laid out again (coming from another page).
  const pending = useRef<string | null>(null);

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
    el.scrollTop = pending.current ? partScroll(el, pending.current, isFirst(pending.current)) : 0;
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

  function open(place: string) {
    release();
    const next = pageOf(place);
    if (place === SETTINGS) {
      setSettingsOpened(true);
    } else {
      chosen.current = true;
      setPart(place);
      // Another page: straight to the part. The same one: the page glides there.
      if (next !== page) pending.current = place;
      else if (main.current) stopGlide.current = glide(main.current, partScroll(main.current, place, isFirst(place)));
    }
    setPage(next);
  }

  function scrolled(el: HTMLElement) {
    if (overlayTitleBar) markScroll(el);
    if (page !== SETTINGS && !chosen.current) setPart(partAt(el, app.parts[page]));
  }

  const opener = useRef(open);
  opener.current = open;
  useEffect(() => app.follow?.((part) => opener.current(part)), []);

  const { t, words } = useI18n();
  const place = page === SETTINGS ? SETTINGS : parts[page];
  // A page that is not open stays mounted, out of the layout.
  const shown = (of: string) => ({ className: page === of ? "tta-page" : undefined, style: { display: page === of ? undefined : "none" } });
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
        <Nav app={app} place={place} onOpen={open} count={app.count?.of(todayRequests) ?? 0} version={status.version} />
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
            <Swap text={t(app.nav[place].label)} />
          </Title>
          <HealthPill health={status.health} text={app.healthText?.(status)} />
        </div>
        {pages.map((of) => (
          <div key={of} {...shown(of)}>
            {app.page(of, { status, onStatus: take, todayRequests, open })}
          </div>
        ))}
        {settingsOpened && <div {...shown(SETTINGS)}>{app.settings({ status, onStatus: take })}</div>}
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

type NavProps = { app: ShellProps; place: string; onOpen: (place: string) => void; count: number; version: string };

/// The left navigation, a glass panel; the current place's glass pill slides to it.
function Nav({ app, place, onOpen, count, version }: NavProps) {
  const { t } = useI18n();
  const nav = useRef<HTMLElement>(null);
  const items = useRef<Record<string, HTMLButtonElement | null>>({});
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
  const item = (p: string) => {
    const Icon = app.nav[p].icon;
    return (
      <button
        key={p}
        ref={(el) => {
          items.current[p] = el;
        }}
        type="button"
        // The settings: at the foot of the navigation.
        className={p === SETTINGS ? "tta-nav-item tta-nav-bottom" : "tta-nav-item"}
        aria-current={place === p ? "page" : undefined}
        onClick={() => onOpen(p)}
      >
        <Icon />
        <span>{t(app.nav[p].label)}</span>
        {p === app.count?.part && count > 0 && (
          <span key={count} className="tta-nav-count" aria-label={t("nav.running", { count })}>
            {count}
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
        <img className="tta-brand-mark" src={app.icon} alt="" />
        {t("app.title")}
      </div>
      {pill && (
        <span
          className="tta-nav-pill"
          style={{ transform: `translateY(${pill.y}px)`, transition: pill.instant ? "none" : undefined }}
          aria-hidden="true"
        />
      )}
      {Object.keys(app.parts).map((page) => (
        <Fragment key={page}>
          <div className="tta-nav-group">{t(app.groups[page])}</div>
          {app.parts[page].map(item)}
        </Fragment>
      ))}
      {item(SETTINGS)}
      <div className="tta-nav-foot">{t("settings.update.version", { version })}</div>
    </nav>
  );
}
