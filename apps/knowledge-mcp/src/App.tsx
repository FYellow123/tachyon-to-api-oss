import { CallsIcon, ConnectionsIcon, SettingsIcon } from "@ui/components/icons";
import { McpPage } from "@ui/pages/mcp/McpPage";
import { NoticesTile } from "@ui/pages/notices/NoticesTile";
import { Shell, type ShellProps } from "@ui/Shell";
import icon from "../src-tauri/icons/icon.svg";
import { SettingsPage } from "./SettingsPage";

/// One page that scrolls (the connections, the recent events, the log of the calls), and the
/// settings.
const SHELL: ShellProps = {
  icon,
  parts: { mcp: ["connections", "calls"] },
  groups: { mcp: "nav.group.mcp" },
  nav: {
    connections: { label: "nav.connections", icon: ConnectionsIcon },
    calls: { label: "nav.calls", icon: CallsIcon },
    settings: { label: "nav.settings", icon: SettingsIcon },
  },
  page: (_, { status, ...on }) => (
    <McpPage status={status} {...on}>
      <NoticesTile notices={status.notices} />
    </McpPage>
  ),
  settings: (on) => <SettingsPage {...on} />,
  count: { part: "calls", of: (today) => today.filter((r) => r.mcp && r.state === "running").length },
};

export default function App() {
  return <Shell {...SHELL} />;
}
