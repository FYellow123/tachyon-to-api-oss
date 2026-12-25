import { useEffect, useRef } from "react";
import { CLIENTS, type RequestRecord, type Status } from "../../api";
import { RequestsPage } from "@ui/pages/requests/RequestsPage";
import { StatusPage } from "../status/StatusPage";
import { UsageTile, useUsage } from "../usage/UsageTiles";

type Props = {
  status: Status;
  onStatus: (status: Status) => void;
  todayRequests: RequestRecord[]; // with the MCP calls: the request log leaves them out itself
  chatToday: RequestRecord[]; // without them: the status tiles'
  onOpenMcp: () => void; // the MCP box in the routing diagram
};

/// Everything about Tachyon as an API, as one page that scrolls (the user's choice, 2026-11-20;
/// the company knowledge search has a page of its own since 2026-11-27, McpPage): the status
/// tiles and the usage tile in two columns, then the request log, which goes on into the earlier days. The navigation scrolls to the parts marked `data-part` and follows the
/// scrolling (App.tsx). No headings between the parts: the title bar says which one is on top.
export function HomePage({ status, onStatus, todayRequests, chatToday, onOpenMcp }: Props) {
  const usage = useUsage(status.login);
  const root = useRef<HTMLDivElement>(null);
  const { see } = usage;

  // Tachyon is asked for the usage only once it is looked at: when its tile first comes into (or
  // near) view (and then only while somebody is logged in, useUsage).
  useEffect(() => {
    const tile = root.current?.querySelector('[data-part="usage"]');
    if (!tile) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (!entries.some((entry) => entry.isIntersecting)) return;
        observer.disconnect();
        see();
      },
      // The page's scroller is the root: a margin around the window does not reach into it.
      { root: tile.closest(".mantine-AppShell-main"), rootMargin: "200px" },
    );
    observer.observe(tile);
    return () => observer.disconnect();
  }, [see]);

  return (
    <div ref={root} className="tta-home">
      <StatusPage
        status={status}
        onStatus={onStatus}
        todayRequests={chatToday}
        onOpenMcp={onOpenMcp}
        right={<UsageTile state={usage} />}
      />
      <RequestsPage
        kind="chat"
        live={status.login.state === "logged_in" && CLIENTS.some((client) => status.routed[client])}
        todayRequests={todayRequests}
      />
    </div>
  );
}
