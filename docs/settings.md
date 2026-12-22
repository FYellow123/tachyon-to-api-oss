# Settings, debug mode and logs

English | [日本語](settings.ja.md) | [中文](settings.zh-CN.md) · [Back to README](../README.md)

## The settings page

When you change something, a bar appears at the bottom: **Save** applies the settings at once (including the proxy address and the Tachyon URL), **Revert** discards the changes. The default model and default effort are not here: the default model is on the status page and in the tray menu, the default effort only on the status page's **Default model** card.

From top to bottom:

| Card | What is on it |
|---|---|
| **General** | **Language** of the app (see [below](#language)) |
| **Updates** | The version, the update status and **Check now**, which becomes **Restart to install** once an update is downloaded (see Automatic updates) |
| **Clients** | How Claude Code, Codex and OpenCode are installed, and uninstalling them (see [Installing and uninstalling](clients.md#installing-and-uninstalling-claude-code-codex-and-opencode)) |
| **Confluence · Jira · Bitbucket · Backlog · SharePoint** | The tokens for company knowledge search, and the SharePoint connection (see [Company knowledge search](knowledge-search.md)) |
| **Advanced** | Everything else, listed below |

**Advanced** contains:

- **Proxy server**: the **Proxy address** that Claude Code, Codex and OpenCode connect to (`http://host:port`, default `http://127.0.0.1:8787`; the host is an IPv4 address or a host name, and the port must be between 1024 and 65535). The format is checked as you type, and when the address changes, the app tries listening on it; you can save only once it works. If the port is taken, the app tells you that it will use the next free port (up to +10); the address actually in use is shown below the box. For an address that other computers can reach (they would use your Tachyon account), it recommends setting an **API key**. The **API key** (empty: not checked): once set, requests without it are refused, and routed clients are switched to the new key automatically.

- **Tachyon**: the **Tachyon URL** and **Workspace**, the **Chat section**, whether to **Delete each request's Tachyon chat afterwards**, to **Reuse the Tachyon chat within a conversation (paid models)** and to **Send the system prompt and tools as a first message of their own (Claude models)**, the **Tool namespaces**, the **Time zone**, the **Request timeout (seconds)**, **Chats created ahead**, and the **Login window timeout (seconds)**.

- **Addresses of Confluence, Jira, Bitbucket, Backlog and SharePoint**.

- **Model aliases** (see Model mapping).

- **Context capacity**: each model's limit, with an override for this computer and measuring (see Model data).

- **Effort**: which way to round when the model lacks a tier, and the thinking budget → effort thresholds (see Effort mapping).

- **Debug mode**: **Keep the full prompts and outputs** keeps every request's full prompt and raw output, and the full text each MCP search or read returned, shown in the details on the **Requests** page and in the MCP **Calls** for 7 days. It applies to what comes after you save. The prompts contain your code, so normally leave it off.

- **Trace log**: a switch for finding problems (see [Trace log](#trace-log)).

At the bottom are **Open the log folder** and **Open the data folder**.

The settings are saved in `config.toml` in the data folder (see [where things are](#where-things-are)). You normally do not need to edit it by hand. If the app cannot read the file when it starts (a mistake made while editing it), it starts with the default settings and keeps a copy of the file as `config.toml.invalid` next to it, so nothing you had in it is lost.

### Chat section

Every Tachyon chat the app creates goes into one section of the web chat's list, so these chats stay apart from your own. The section is named **Tachyon to API** unless you change it under **Chat section**.

- The app creates the section when it first needs it. If a section of that name is there already (for example from the app on another of your computers), the app uses that one.
- If you rename the section on Tachyon's page, the app keeps using it. If you delete it there, the app creates it again. Deleting a section on Tachyon's page also deletes the chats in it.
- When you quit the app or log out in it, the app deletes the section if no chat is left in it. A section that still holds a chat stays.
- If you change the name in the settings, the app uses a section of the new name from then on. The old section stays as it is.
- If the section cannot be created, requests fail with an error: the app creates no chat outside it.

### Reusing the chat within a conversation

With **Reuse the Tachyon chat within a conversation (paid models)** on (the default), a conversation in Claude Code, Codex or OpenCode keeps one Tachyon chat, and each request sends only what is new: the tools' results and your next message. Tachyon's models cache what a chat already holds, and reading it from the cache costs about a tenth of the full price. In a test with Claude Code and Sonnet 5.5, the same task of six requests cost 17 yen instead of 57.

- The saving needs the next request within 5 minutes of the last one: that is how long the cache keeps a conversation, and every request starts the 5 minutes anew. After a longer pause, the next request pays the full price for the whole conversation once, as every request does with this setting off.
- While a conversation goes on, its chat is in the app's section of the web chat's list (see [Chat section](#chat-section)). The app deletes it about 6 minutes after the conversation's last request, and deletes all of them when you quit or log out.
- When the app cannot tell that a request continues a chat it kept, it starts a new chat with the whole conversation: after the client compacted or rewound the conversation, when the system prompt, the tools or the model changed, or when the chat would grow past the model's capacity.
- Free models and one-off requests (such as Claude Code's web search) get a new chat every time, and it is deleted afterwards.
- The details of a request on the **Requests** page say what happened (**Tachyon chat**) and how many characters were actually sent (**Chars sent**).

**Send the system prompt and tools as a first message of their own (Claude models)** (on by default) is for the start of a conversation: the client's system prompt and its tools go ahead as a first message of their own. Another new chat with the same system prompt and tools that starts within 5 minutes (a subagent, your next conversation in the same project) then reads them from the cache. In exchange, every new chat's first reply takes a few seconds longer.

### Chats created ahead

While the app runs, it keeps 2 Tachyon chats ready (**Chats created ahead**). Creating a chat takes 1–2 seconds, and in tests this made each request about 1.3 seconds faster. The cost: while the app runs, the app's section of the web chat's list shows these chats (see [Chat section](#chat-section)). Each starts with the app's message `Tachyon API proxy`, and Tachyon titles them from it (for example "Tachyon API Proxy …"). They are deleted when you quit; after an abnormal exit, the watchdog or the next start cleans them up. Set it to 0 to switch this off.

## Language

The main window, the tray menu, notifications and the model descriptions in Claude Code's `/model` list follow the system's display language by default: Japanese for Japanese, Chinese for Chinese, and English for anything else. To fix the language, choose it under **Settings → General → Language**.

- Error messages returned to Claude Code, Codex and OpenCode (login expired, credits used up, cannot reach Tachyon and so on) also use this language, followed by the original error.
- Errors shown by the app itself (in the window, the tray's notifications and the recent events: a system that cannot be reached, a client that cannot be installed, an update check that failed and so on) are in this language too, and change at once when you switch it. Common system errors (access denied, timed out, host name not found and so on) are worded by the app; other ones are shown as the system words them, after "details". What the company search answers to the model stays in English.
- The log file is always in English.

The language of the model's replies is a separate matter: see [The reply language](files-and-web.md#the-reply-language).

## Trace log

When something goes wrong and the usual log does not say why, switch on **Write a trace log** under **Advanced** → **Trace log**, reproduce the problem, and look at (or hand over) the folder of the day. **Open today's folder** opens it; it is `%LOCALAPPDATA%\io.github.fyellow123.tachyon-to-api\logs\tracelog\<date>\` (macOS: `~/Library/Logs/io.github.fyellow123.tachyon-to-api/tracelog/<date>/`).

| In the day's folder | What |
|---|---|
| `app/tachyon-to-api-trace.log` | The app's log at trace level: besides the usual lines, every request the app sends (address without its query string, result, time taken) and every reply event from Tachyon by type |
| `app/dumps/`, `app/requests/` | Every request's full prompt and raw output (kept while the trace log is on, as in debug mode), and the request log |
| `claude-code/` | Claude Code's files written today: `debug/` (only `claude --debug` writes these), the session transcripts in `projects/`, and its MCP servers' logs in `mcp-logs/` |
| `codex/` | Codex's files written today: `log/`, and the conversations in `sessions/` |
| `opencode/` | OpenCode's files written today: `log/`, and the desktop app's `desktop-logs/` |

- The switch takes effect at once and is **not saved**: it lasts until you quit the app, and after a restart it is off again.
- The clients' files are copied when you switch it on, every minute after that, when you switch it off and when you quit. Files from earlier days are not copied. The clients' settings, credentials and databases are never copied.
- The app does not change how much Claude Code, Codex and OpenCode log. For more detail from them, start them yourself with `claude --debug`, or with the environment variable `OPENCODE_LOG_LEVEL=DEBUG` for OpenCode; what they write is copied in like the rest.
- The folder holds your conversations and your code. It stays on this computer; cookies and tokens are not written into the app's log at any level.
- Folders older than 7 days are deleted the next time the trace log is switched on.
- **Debug mode** (**Advanced** → **Debug mode**) keeps the full prompts and outputs without the trace log, and is saved with the settings; while both are off, the details on the **Requests** page and in the MCP **Calls** show no full text.

## Logs

The log file is `tachyon-to-api.log` in the log folder (2 MB × 3 files, in English). **Open the log folder** on the settings page opens it.

## Where things are

The app's identifier is `io.github.fyellow123.tachyon-to-api`.

| Windows | macOS | Contents |
|---|---|---|
| `%APPDATA%\io.github.fyellow123.tachyon-to-api\` | `~/Library/Application Support/io.github.fyellow123.tachyon-to-api/` | The data folder: the settings `config.toml`, the request logs, the file server's index and other data the app keeps |
| `%LOCALAPPDATA%\io.github.fyellow123.tachyon-to-api\logs\` | `~/Library/Logs/io.github.fyellow123.tachyon-to-api/` | The log folder |
| `%LOCALAPPDATA%\io.github.fyellow123.tachyon-to-api\EBWebView\` | WebKit's own storage under `~/Library` | The login windows' browser profile (including the company SSO session) |
| `%LOCALAPPDATA%\io.github.fyellow123.tachyon-to-api\originals\` | `~/Library/Application Support/io.github.fyellow123.tachyon-to-api/originals/` | The files the company knowledge search handed over as they are (see [Company knowledge search](knowledge-search.md#the-tools)); deleted after a day, and when the app starts or quits |
