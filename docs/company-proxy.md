# Behind a company proxy

English | [日本語](company-proxy.ja.md) | [中文](company-proxy.zh-CN.md) · [Back to README](../README.md)

What to know when this computer reaches the internet through the company proxy.

## How the app finds the proxy

- **The app finds the company proxy by itself.** It uses the proxy in the `HTTPS_PROXY` / `HTTP_PROXY` environment variables if they are set, and otherwise the system's proxy settings. That includes a proxy the system finds by itself: on Windows with **Automatically detect settings** or a setup script, on macOS with **Auto proxy discovery** or **Automatic proxy configuration**.
- **The company proxy sometimes answers 407.** Every request the app sends is retried for about a minute while the proxy answers 407; if it keeps failing, the client gets a 502.

Claude Code and OpenCode do not do this by themselves, and Codex does so only in part: see [Claude Code](#claude-code), [Codex](#codex) and [OpenCode](#opencode) for what the app sets for them.

## Claude Code

Claude Code and OpenCode look for a proxy only in the `HTTPS_PROXY` / `HTTP_PROXY` environment variables. They do not use the system's proxy settings (on Windows: **Automatically detect settings**, a setup script or the manual proxy), and Claude Code does not leave this computer out of the proxy by itself. The app covers this for Claude Code:

- **Requests to the app never go to the proxy.** While Claude Code is routed, the app sets `NO_PROXY` and `no_proxy` in the `env` of `settings.json`: the entries you already have (in `settings.json` and in the computer's environment variables) plus `localhost,127.0.0.1`. Without this, in a terminal that sets `HTTPS_PROXY` but no `NO_PROXY` for this computer, Claude Code would send its requests for the app to the company proxy: the chat hangs or fails with `407`, and the app's MCP server times out. While only the [MCP switch](knowledge-search.md#the-mcp-switch) is on and Claude Code is not routed, the app sets just these two keys while it is running.
- The value in `settings.json` replaces a `NO_PROXY` that you set only inside one terminal. Entries that should apply in Claude Code belong in the computer's environment variables or in `settings.json`; the app keeps those.
- **Claude Code is told the proxy the system finds.** If no proxy variable is set, neither in `settings.json` nor in the computer's environment variables (on macOS: the environment the app was started with; a variable set only in a shell profile such as `~/.zshrc` is not seen, and the value in `settings.json` replaces it), the app also writes `HTTPS_PROXY` and `HTTP_PROXY` with the proxy from the system's settings. Claude Code's `WebFetch`, its own updates and commands such as `git` or `curl` in its shell then reach the internet. A proxy you set yourself in `settings.json` is left alone.
- The app looks again every 10 minutes, so after moving to another network, new sessions get that network's proxy (or none). Sessions that are already open keep the proxy they started with: start a new session after changing networks.

## Codex

- Chats, and the requests for Codex's own models, go through this app and need no proxy; Codex always reaches this computer directly.
- **Codex is told the proxy the system finds**, for what it sends by itself (its login, plugins) and for commands such as `git` or `curl` in its shell. While Codex is routed or has the app's [MCP server](knowledge-search.md#the-mcp-switch), the app writes `HTTPS_PROXY` and `HTTP_PROXY` into `~/.codex/.env`. It looks again every 10 minutes, and takes them out when the network needs no proxy, when both switches are off and when the app quits. Your other lines in the file stay as they are.
- **Codex reads that file only when it starts**: after changing networks, restart a Codex that is open.
- **A proxy of your own is left alone**: one in `.env`, or one in the computer's environment variables.

## OpenCode

- **OpenCode is told the proxy the system finds.** Chats go through this app and need no proxy, but OpenCode's `webfetch` and `websearch` tools and commands such as `curl` in its shell do. While OpenCode is routed or has the app's [MCP server](knowledge-search.md#the-mcp-switch), the app writes `HTTPS_PROXY` and `HTTP_PROXY` into the settings of OpenCode's background service (`env` in `~/.config/opencode/service.json`, the same as `opencode service set env`). It looks again every 10 minutes, and takes them out when the network needs no proxy, when both switches are off and when the app quits.
- **The app restarts OpenCode's background service when the proxy changes**, because the service reads these settings only when it starts. An open OpenCode window loses its connection for a few seconds, and an answer or a command that is running at that moment is cut off: send the message again. While no OpenCode is open the app waits until you open it. Switching the routing off or quitting the app does not restart the service.
- **A proxy of your own is left alone**: one in `service.json`, or one in the computer's environment variables. On macOS the app does not see a variable that is set only in a shell profile such as `~/.zshrc`; the value in `service.json` replaces it.
- **If "Recent events" says that OpenCode does not use the new proxy yet**, restart the service yourself: run `opencode service restart`, or quit OpenCode, end the `opencode-cli` process (command-line version: `opencode`) in Task Manager or Activity Monitor, and start OpenCode again. The service keeps running after the window is closed.
- **Older OpenCode versions** can stop with `UnexpectedStatus: 503` when `HTTP_PROXY` is set: update OpenCode.

## Installing with one command on macOS

`curl` in Terminal uses a proxy only from the `HTTPS_PROXY` environment variable: if the Mac reaches the internet through the company proxy, set it first (`export HTTPS_PROXY=http://<proxy>:<port>`), then paste the install command.

## Company knowledge search

When the app checks the [company knowledge tokens](knowledge-search.md#when-a-token-stops-working), a system that cannot be reached, for example while the company proxy is answering 407, is asked again by itself: after a few seconds at first, then once a minute, until it answers.

**What Knowledge MCP sets for your tools.** Claude Code sends its requests to the app through the proxy its environment names, and that proxy does not reach your computer. While the search is registered in Claude Code, the app therefore adds this computer to `NO_PROXY` in `~/.claude/settings.json`, and takes it back when the registration goes. For everything else, such as Claude Code reaching Anthropic or OpenCode loading web pages, your tools use the proxy settings of their own: this app does not change those (Tachyon to API does it for the clients it routes).

