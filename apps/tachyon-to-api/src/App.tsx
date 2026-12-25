import { useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Alert } from "@mantine/core";
import { Reveal } from "@ui/components/Reveal";
import { CallsIcon, ConnectionsIcon, RequestsIcon, SettingsIcon, StatusIcon, UsageIcon } from "@ui/components/icons";
import { useI18n } from "@ui/i18n";
import { McpPage } from "@ui/pages/mcp/McpPage";
import { Shell, type OnPage, type ShellProps } from "@ui/Shell";
import icon from "../src-tauri/icons/icon.svg";
import { HomePage } from "./pages/home/HomePage";
import { SettingsPage } from "./pages/settings/SettingsPage";

/// The two pages that scroll (2026-11-27): what is about Tachyon as an API (2026-11-20: everything
/// but the settings was one page then), and the company knowledge search (MCP).
const SHELL: Omit<ShellProps, "page" | "follow"> = {
  icon,
  parts: { home: ["status", "usage", "requests"], mcp: ["connections", "calls"] },
  /// Each group under its name (the user's choice, 2026-11-27): a page each.
  groups: { home: "nav.group.tachyon", mcp: "nav.group.mcp" },
  nav: {
    status: { label: "nav.status", icon: StatusIcon },
    usage: { label: "nav.usage", icon: UsageIcon },
    requests: { label: "nav.requests", icon: RequestsIcon },
    connections: { label: "nav.connections", icon: ConnectionsIcon },
    calls: { label: "nav.calls", icon: CallsIcon },
    settings: { label: "nav.settings", icon: SettingsIcon },
  },
  settings: (on) => <SettingsPage {...on} />,
  // The requests running now; the MCP calls are not Tachyon's.
  count: { part: "requests", of: (today) => today.filter((r) => !r.mcp && r.state === "running").length },
  healthText: (status) => (status.health === "routing_off" && !status.master ? "health.paused" : null),
};

export default function App() {
  // Knowledge MCP was started: this app has the search in it, came to the front and says so.
  const [asked, setAsked] = useState(false);
  const page = (of: string, on: OnPage) =>
    of === "home" ? <Home {...on} /> : <McpPage {...on} notice={<AlreadyHere show={asked} onClose={() => setAsked(false)} />} />;
  const follow = (open: (part: string) => void) => {
    const listening = listen("show_mcp", () => {
      setAsked(true);
      open("connections");
    });
    return () => void listening.then((stop) => stop());
  };
  return <Shell {...SHELL} page={page} follow={follow} />;
}

function Home({ todayRequests, open, ...on }: OnPage) {
  return <HomePage {...on} todayRequests={todayRequests} chatToday={todayRequests.filter((r) => !r.mcp)} onOpenMcp={() => open("connections")} />;
}

function AlreadyHere({ show, onClose }: { show: boolean; onClose: () => void }) {
  const { t } = useI18n();
  return (
    <Reveal show={show}>
      <Alert withCloseButton onClose={onClose}>
        {t("mcp.already_here")}
      </Alert>
    </Reveal>
  );
}
