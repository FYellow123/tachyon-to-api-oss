# Using the app

English | [日本語](using-the-app.ja.md) | [中文](using-the-app.zh-CN.md) · [Back to README](../README.md)

## The tray icon

The app lives in the tray (Windows: the bottom-right of the taskbar; macOS: the menu bar). **Closing the main window only hides it**: the proxy keeps running. To quit, choose **Quit** in the tray menu (macOS: or press ⌘Q while the main window is in front).

On Windows 11 the app puts its icon on the taskbar next to the clock the first time it runs, not behind **^** (Show hidden icons) where Windows puts new icons. If you hide it later (drag it into **^**, or turn it off in Windows **Settings → Personalization → Taskbar → Other system tray icons**), the app leaves it hidden.

- Windows: left-click the icon to open the main window, right-click it for the menu. macOS: click the icon for the menu. On macOS the app has a Dock icon only while the main window is open; clicking it brings the window to the front.
- The top of the tray menu shows the app's state and the proxy address. Below them: **Open main window**, **Routing (master switch)**, **Route Claude Code through the proxy**, **Route Codex through the proxy**, **Route OpenCode through the proxy** (greyed out while the master switch is off or the client is not installed), **Default model**, **Restart to install <version>** (only while an update is downloaded) and **Quit**. A client that is not installed has "(not installed)" after its item, for example **Route OpenCode through the proxy (not installed)**. While the app is quitting and requests are still running, **Quit** becomes **Quit now (interrupt N request(s))**, which ends them at once.

- The dot on the icon shows the state; hover over the icon for a summary.

  When several rows apply, the higher one wins:

  | Dot | Icon | Meaning |
  |---|---|---|
  | Red | <img src="images/en/tray-icon-red.png" width="40" alt="Red dot"> | Error: the proxy is not listening, or Tachyon refused requests because the credits are used up or a usage limit was reached |
  | Yellow | <img src="images/en/tray-icon-yellow.png" width="40" alt="Yellow dot"> | Not logged in to Tachyon: the login failed, or the login window is open. When not logging in is your own choice (after **Log out**, or after closing the login window), only while a client is routed, because its requests fail |
  | Grey | <img src="images/en/tray-icon-grey.png" width="40" alt="Grey dot"> | No client is routed right now: the switches are off, the master switch has paused routing, the switched-on clients are not installed, or another Tachyon proxy blocks routing |
  | Yellow | <img src="images/en/tray-icon-yellow.png" width="40" alt="Yellow dot"> | The MCP switch is on and a company-knowledge token stopped working |
  | Green | <img src="images/en/tray-icon-green.png" width="40" alt="Green dot"> | Running |

- Only one copy runs per user: starting the app again brings up the window of the running one.
- When you quit, the app first restores the Claude Code, Codex and OpenCode configs and stops taking new requests, then waits for the requests in progress to finish. While it waits, **Quit now** on the status page ends them at once.

## Logging in

1. **The first time**, the app opens a Tachyon login window. Log in there once (company SSO).

2. **After that**, the login is kept in the app's own browser profile, separate from the browser you use every day. When the login expires, the app refreshes it silently in a hidden window (1–2 seconds), and requests in progress are retried after the login.
3. **If the silent refresh fails**, the app opens the login window again and shows a notification.

**Log in again** on the status page tries a silent refresh first and opens the window only if that fails.

The **Tachyon login** card in its different states:

**Log out** (after a confirmation) deletes the chats the app created and clears the cookies and the SSO login in the app's browser profile. While you are logged out, the app does not log in by itself, not even after a restart: requests from Claude Code, Codex and OpenCode fail with a message asking you to log in to Tachyon in the app, and the routing switches stay as they are. **Log in** opens the login window right away and starts from entering the account, so you can also use it to switch accounts.

**Using the app without logging in**: close the login window. The app takes that as "not now" and stops asking: the card says **Not logged in**, the login window does not open again by itself, and requests from Claude Code, Codex and OpenCode fail with a message asking you to log in to Tachyon in the app. Everything that does not need Tachyon keeps working (the company knowledge search, installing the clients, the settings). Each time the app starts it tries once to log in silently and stays logged out if that would need your input. Click **Log in** on the card whenever you want to log in. A login window that closes by itself because nobody logged in in time does not count: the app asks again at the next request.

## The main window

The top of the window shows the app's state (the same as the tray dot), and **Requests** in the navigation shows how many requests are running. The navigation has two groups, **Tachyon API** and **Company knowledge MCP**, with **Settings** at the bottom. **Status**, **Usage** and **Requests** are parts of one long page, **Connections** and **Calls** of another: clicking one scrolls the page to it.

| Page | What it shows |
|---|---|
| **Status** | The state of everything at a glance (see [The status page](#the-status-page) below) |
| **Usage** | This month's Tachyon usage (see [The usage page](#the-usage-page) below) |
| **Requests** | Every request by day (see [The requests page](#the-requests-page) below) |
| **Connections**, **Calls** | The company knowledge search (MCP): the systems and their connections, and every search or read the models made (see [Company knowledge search](knowledge-search.md)) |
| **Settings** | Every setting except the default model and default effort (the default model is on the status page and in the tray menu; the default effort only on the status page's **Default model** card). See [Settings](settings.md) |

### The status page

- Banners at the top when something needs attention: the proxy is not running, another Tachyon proxy holds the port, the credits are used up, or a new version has been downloaded.

- **Tachyon login**: the login state, with **Log in again** and **Log out** (see [Logging in](#logging-in) above).
- **Routing**: the master switch and the three routing switches, with a route map: a dot runs along it for every request. Clicking Claude Code, Codex or OpenCode in the map works like its switch, or installs it if it is missing (see [Installing and uninstalling](clients.md#installing-and-uninstalling-claude-code-codex-and-opencode)).

- **Default model**: the default model and default effort.

- **Today**: requests, average seconds, tool calls, and a chart of the last 2 hours. Point at the chart to see the time and the number of requests of each 10 minutes.

- **Knowledge MCP** in the route map: one box for the company knowledge search, lit while the MCP switch is on; a dot runs to it for every search or read. Click it to open the **Connections** page, which has the MCP switch and every system with its connection (see [Connecting](knowledge-search.md#connecting)).

- The file server (`fileserver`) is among the systems on the **Connections** page: its box is its switch, and the line under the diagram shows its index (see [The file server](knowledge-search.md#the-file-server)).
- **Recent events**: the latest ones, as many as the card has room for (at least 3). **Show all** lets you scroll through the rest inside the card (up to 50 are kept).

The state at the top right is the same as the tray dot. A few common ones:

### The requests page

Every request by day: time, client, model (the model the client asked for → the Tachyon model used), effort, duration, result, tool calls and output characters. Today's list updates live. The list shows the newest 100 rows; the rest follow as you scroll down, and after them the days before. Choose the day above the list to start from another day. You can also filter by client. Kept for 7 days.

Click a row for the details: the model the client asked for and the Tachyon model used, the User-Agent, attachments, prompt and thinking characters, whether the request continued the conversation's Tachyon chat and how many characters were actually sent, web sources, the stop reason and more. While the [trace log](settings.md#trace-log) or debug mode is on, you can also see the full prompt and the model's raw output.

**Calls**, in the **Company knowledge MCP** group of the navigation, lists each time a model searched or read the company's systems ([company knowledge search](knowledge-search.md)) in the same way (they are not among the requests): the table shows the time, the client, the tool (`search` or `read`), the search words or what was read, the systems it reached (those that failed in red), the duration, the result (**Done** or **Failed**) and how many characters came back. Its details show the arguments the model passed, the systems it reached (and which of them failed), the duration and how many characters came back; while the trace log or debug mode is on, also the full text the model got. These calls are not counted on the status page's **Today** card.

### The usage page

This month's Tachyon usage: the total and how much of it the plan allowance covers (in whole yen), whether usage is restricted, and a chart of the total for each month (the last 6 months, or as far back as Tachyon allows). The numbers come from Tachyon; they lag behind and cannot be matched to single requests. The usage is the logged-in account's: while you are not logged in the card only says so, and it loads by itself once you log in.

The models you can chat with are in the list of the **Default model** card on the status page.

## Notifications

The app shows a system notification when:

- the silent login failed (the login window opens);
- another Tachyon proxy holds the port, or the proxy cannot listen;
- Tachyon refused a request because the credits are used up or a usage limit was reached;
- a client config could not be restored;
- Claude Code, Codex or OpenCode has been installed from the app, or its installation failed;
- a company-knowledge token or the SharePoint login stopped working while the MCP switch is on (see [Company knowledge search](knowledge-search.md#when-a-token-stops-working)).
