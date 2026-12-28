# Common questions

English | [日本語](faq.ja.md) | [中文](faq.zh-CN.md) · [Back to README](../README.md)

Look things up by symptom. Start with the state at the top right of the main window (it means the same as the dot on the tray icon): most problems show there.

**Tachyon to API**

| Top right | Dot | Meaning | Section |
|---|---|---|---|
| **Running** | Green | All is well | — |
| **Not logged in** | Yellow | Not logged in to Tachyon | [It says "Not logged in"](#it-says-not-logged-in) |
| **Routing off**, **Routing paused** | Grey | No client goes through the proxy | [It says "Routing off" or "Routing paused"](#it-says-routing-off-or-routing-paused) |
| **Error** | Red | The proxy is not running, or Tachyon refused a request | [It says "Error"](#it-says-error) |

**Knowledge MCP**

| Top right | Dot | Meaning | What to do |
|---|---|---|---|
| **Running** | Green | All is well | — |
| **MCP off** | Grey | The MCP switch is off | Switch on **MCP** on the **Connections** page |
| **Reconnect company knowledge** | Yellow | The token or login of a system stopped working | [A system's box turned red](#a-systems-box-turned-red) |
| **Error** | Red | The app could not listen on its address | Quit the program that uses the port, or choose another one in **Settings → Advanced → MCP server** |

## Installing and starting

### Windows stopped the installer

When "Windows protected your PC" appears, click **More info** → **Run anyway** (screenshots in Installation). You can also install with one command, which does not trigger this warning.

### I cannot find the tray icon

The app shows its icon on the taskbar next to the clock. If it was hidden (by you, or on Windows 10), it is behind **^** at the bottom-right of the taskbar: click **^** to see it; drag the icon onto the taskbar and it stays visible. On macOS the icon is in the menu bar.

### Is the app still running after I close the window?

Yes. Closing the main window only hides it; the app keeps running. Left-click the tray icon to open the window again (macOS: click the icon for the menu and choose **Open main window**). To really stop it, choose **Quit** in the tray menu.

### Starting the app again does nothing

Only one copy runs per user. Starting it again just brings up the window of the one that is running.

## The state is not "Running"

### It says "Not logged in"

The app is not logged in to Tachyon, and requests from Claude Code, Codex and OpenCode fail. Click **Log in again** on the **Tachyon login** card of the status page (**Log in** after logging out or after closing the login window) and log in in the window that opens.

- If you closed the login window without logging in, the app takes it that you do not want to log in for now and does not open the window again by itself (see [Logging in](using-the-app.md#logging-in)): click **Log in** on the card when you want to log in.
- If the login window never opens, or the login keeps failing: check that this computer can open <https://gen-ai.mcd-tachyon.com> in a browser; behind a company proxy, see [Behind a company proxy](company-proxy.md).
- If the card says `cannot check the login (…)` and no login window opened: the login itself got to Tachyon, but the app's own requests did not, so logging in again in a window would not help. The reason is in the brackets. Check the system's proxy settings and the `HTTPS_PROXY` variable, if one is set (see [Behind a company proxy](company-proxy.md)), then click **Log in again**.

### It says "Routing off" or "Routing paused"

The app is running, but no client goes through it.

- **Routing off**: the Claude Code, Codex and OpenCode switches are all off, or the client whose switch is on is not installed. Turn a switch on in the **Routing** card of the status page (a client that is not installed has an **Install** button).
- **Routing paused**: the master switch at the top right of the **Routing** card is off. Turn it on: the clients whose switches were on are routed again.

- When a banner at the top says another Tachyon proxy holds the port, the app starts as usual but does not route: quit that other proxy first.

### It says "Error"

The banner at the top gives the reason.

- **The proxy is not running**: the app could not listen on the address in the settings. When the port is in use the app moves to the next ports by itself (up to +10); this happens only when all of them are taken. Quit the program that holds these ports, or choose another port in **Settings → Advanced → Proxy server**.
- **The credits are used up or a usage limit was reached**: Tachyon refused the request. The usage is on the **Usage** page; ask the person who looks after Tachyon in the company about the allowance.

## Claude Code, Codex and OpenCode

### The switch is on, but `claude` still talks to Anthropic

Look at the Claude Code row on the **Status** page. If it says that it is waiting for running sessions to close, Claude Code is not routed yet: sessions that are running would be switched to Tachyon in the middle of their conversation, so the app waits for them. Close them (routing then starts by itself), or click **Switch now**. Once Claude Code is routed, **open a new terminal window** and run `claude` again. Claude Code inside another program (VS Code, for example) also needs a new session.

### `/model` does not list Tachyon's models

- Make sure the Claude Code switch is on and the top right says **Running**, then open a new session.
- The list needs Claude Code v2.1.257 or later.
- The list follows Tachyon every 10 minutes; models marked unusable in the model data are not listed.

### Codex does not list Tachyon's models

- Make sure the Codex switch is on and the top right says **Running**.
- A Codex that was already open lists them only after a restart: quit the desktop app or the editor and start it again, or run `codex` in a new terminal window.
- When the Codex row on the **Status** page names a Codex that cannot read the model list, update that one: Codex 0.142 or later is recommended (see [Codex](clients.md#codex)).

### OpenCode's model list does not show Tachyon's models

- Make sure the OpenCode switch is on and the top right says **Running**.
- Open the model list and type `Tachyon` in the search box: the models the app provides come after OpenCode's own, so without searching you have to scroll down.
- OpenCode's background service reads the config again by itself; if the list has not changed right after flipping the switch, wait a moment and open the list again.

### There is an "Install" button where the switch should be

The client was not found on this computer. Click **Install**: the app downloads and installs it (see [Installing and uninstalling](clients.md#installing-and-uninstalling-claude-code-codex-and-opencode)). A client installed any other way counts too: the app notices it within a minute, and also checks when the main window comes to the front.

### Are Claude Code's settings restored when I quit the app?

Yes. When you turn a switch off or quit the app, it takes out only the keys it added; other changes you made in the meantime are kept. If the app crashes or is ended by force, a watchdog process in the background restores the settings; if even that is too late (a power cut, for example), the app restores them first thing at its next start (see [Routing switches](clients.md#routing-switches)).

### The answers are always in Japanese

The app does not interfere with the reply language. Tachyon's own system prompt leans towards Japanese, so without a language set in the client the answers often come in Japanese. To fix the language, set `"language"` in Claude Code's `settings.json` (for example `"English"`), or add a line to CLAUDE.md or AGENTS.md (see [The reply language](files-and-web.md#the-reply-language)).

### The chat hangs or reports 407

Most likely the company proxy: see [Behind a company proxy](company-proxy.md). While the company proxy returns 407, every request of the app is retried for about a minute; if it keeps failing, the client gets a 502.

### The model cannot read the file I gave it

The supported formats are png, jpg, jpeg, gif, webp, pdf, pptx, xlsx, docx, md, txt and csv (images up to 20 MB, other files up to 50 MB). When the app attaches a file, the reply has a line `📎 Attached for Tachyon: <path>` (see [Attaching files](files-and-web.md#attaching-files)). Not every model supports images (in Claude Code, the description of each row of `/model` says whether it does): choose another model.

## Company knowledge search

### The model cannot find company content

- The **MCP** switch at the top right of the **Company knowledge** card on the **Connections** page must be on, and the box of the system you want to search must show it as connected.
- MCP only takes effect in **newly opened** sessions.
- For a system that is not connected, click its box on that page (or **Connect all**) and log in once (see [Connecting](knowledge-search.md#connecting)).

### A system's box turned red

Its token stopped working (it expired or was revoked), or for SharePoint, its login expired. Click its box on the **Connections** page to connect again (see [When a token stops working](knowledge-search.md#when-a-token-stops-working)).

### fileserver says "Cannot be reached"

The file server can only be reached inside the company network; the other systems are not affected. On macOS, connect the shared folders in Finder first (see [The file server](knowledge-search.md#the-file-server)).

### I started Knowledge MCP, but Tachyon to API opened

Only one of the two apps runs at a time. Tachyon to API was running and has the search in it, so it comes to the front instead. If you want to use Knowledge MCP, quit Tachyon to API first (see [the two together](knowledge-mcp.md#with-tachyon-to-api-on-the-same-computer)).

### The search stopped working after I quit Tachyon to API

The search works only while one of the two apps runs, and Knowledge MCP does not start again by itself: start it, or Tachyon to API. Nothing has to be set up again.

## Updating and uninstalling

### How do I update?

You do not have to do anything: the app checks at startup and every 24 hours, downloads the new version in the background and installs it when you quit the app. To install it right away, click **Restart to install** in **Settings → Updates** (see Automatic updates).

### How do I uninstall?

First **Quit** the app from the tray menu (this restores the Claude Code, Codex and OpenCode settings), then uninstall it in Windows' **Settings → Apps**; on macOS move the app to the Trash. If you do not want the search in your tools any more either, switch off **MCP** on the **Connections** page before you quit: that takes the registration out of them.

## Still stuck

Give the maintainer:

1. When it happened, and the state at the top right of the main window and the text of the banner.
2. The details of that request on the **Requests** page, or of the search under **Calls** (click its row).
3. The log: **Open the log folder** at the bottom of the **Settings** page, the file `tachyon-to-api.log` (Knowledge MCP: `knowledge-mcp.log`) in it.

4. If the problem can be reproduced: turn on **Write a trace log** in **Settings → Advanced → Trace log** first, reproduce it, then hand over the folder of that day (it contains your conversations and code, see [Trace log](settings.md#trace-log)).

4. If the problem can be reproduced: turn on **Settings → Advanced → Debug mode** first, reproduce it, then hand over the details of that row under **Calls** (they contain company content).

