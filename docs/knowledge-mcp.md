# Knowledge MCP

English | [日本語](knowledge-mcp.ja.md) | [中文](knowledge-mcp.zh-CN.md) · [Back to README](../README.md)

Knowledge MCP is the light edition of Tachyon to API: only its [company knowledge search](knowledge-search.md), as an app of its own. It lets Claude Code, Codex, OpenCode and Kiro search and read Confluence, Jira, Bitbucket, Backlog, SharePoint, the file server and Teams messages with your own permissions. It does not route anything to Tachyon and needs no Tachyon login.

| You want | Install |
|---|---|
| Only the company knowledge search | Knowledge MCP |
| Tachyon's models in Claude Code, Codex or OpenCode (the search is included) | Tachyon to API |

If you have Tachyon to API, you do not need this app: everything it does is on Tachyon to API's **Connections** and **Calls** pages.

To install it and use it for the first time, see the [quick start of Knowledge MCP](quick-start-mcp.md).

## The main window

The navigation has three entries: **Connections** and **Calls** are two parts of one long page, and **Settings** is at the bottom.

| Part | What it shows |
|---|---|
| **Connections** | The MCP switch, the clients and the systems. Click a system's box to connect it, and a client's box to choose whether the search is available in it (see [Company knowledge search](knowledge-search.md#connecting)) |
| **Recent events** | What the app did lately: connections, disconnections, updates and so on |
| **Calls** | Every search and read of the models: the time, the client, the query or what was read, the systems it reached, how long it took, the result and the length of the answer. Choose a day or a client; kept for 7 days. Click a row for the details |
| **Settings** | See [Settings](#settings) below |

At the top right is the state of the app, the same as the dot on the tray icon:

| State | Dot | Meaning |
|---|---|---|
| **Running** | Green | All is well |
| **MCP off** | Grey | The MCP switch is off: the models cannot search |
| **Reconnect company knowledge** | Yellow | The token or login of a system stopped working: click its box to connect again |
| **Error** | Red | The app could not listen on the address in the settings |

## The tray icon

The app sits in the tray (Windows: the bottom-right of the taskbar; macOS: the menu bar). **Closing the main window only hides it**; the search goes on working. On Windows a left click on the icon opens the main window and a right click the menu; on macOS a click opens the menu. The menu has the state and the address, **Open main window**, the switch **Company knowledge search (MCP)** and **Quit**, and **Restart to install version <version>** once an update is downloaded.

After you quit, the clients stay registered, but the search does not work until the app is started again.

## Settings

| Card | Contents |
|---|---|
| **General** | The app's language |
| **Updates** | The version, the update status and **Check now** (see Automatic updates) |
| **Confluence · Jira · Bitbucket · Backlog · SharePoint** | The tokens, and the connection to SharePoint |
| **Advanced** | The address of the **MCP server** (`http://127.0.0.1:8787` by default; while the port is taken, the app uses the next free one) and its API key, the addresses of the systems, and **Debug mode**: it keeps the full text of every search and read for 7 days, shown in the details of **Calls** |

At the bottom are **Open the log folder** and **Open the data folder**.

## With Tachyon to API on the same computer

Only one of the two runs at a time:

- **Tachyon to API is started while Knowledge MCP runs**: Knowledge MCP quits, and Tachyon to API goes on with the search. A search that is running at that moment can be cut off.
- **Knowledge MCP is started while Tachyon to API runs**: Tachyon to API comes to the front with its **Connections** page and says that the search is there already. Knowledge MCP does not stay open.

Both use the same settings file, so your tokens, switches, address and language are the same in both, and nothing has to be set up again in Claude Code or the other clients. On Windows the logins of the app's own windows (SharePoint) are shared too; on a Mac, SharePoint may ask you to log in once in each app.

After you quit Tachyon to API, Knowledge MCP does not start again by itself.

## Where things are

| What | Windows | macOS |
|---|---|---|
| Settings (shared with Tachyon to API) | `%APPDATA%\io.github.fyellow123.tachyon-to-api\config.toml` | `~/Library/Application Support/io.github.fyellow123.tachyon-to-api/config.toml` |
| Program | `%LOCALAPPDATA%\Tachyon to API\` (shared) | `Knowledge MCP.app` |
| Log (`knowledge-mcp.log`) | `%LOCALAPPDATA%\io.github.fyellow123.tachyon-to-api\logs\` | `~/Library/Logs/io.github.fyellow123.tachyon-to-api/` |

On Windows, uninstalling one of the two never deletes these settings while the other is installed. Uninstalling the last one with **Delete the application data** does.

What changed in each version: CHANGELOG. Both apps always have the same version number.
