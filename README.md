# Tachyon to API (open-source edition)

English | [日本語](README.ja.md) | [中文](README.zh-CN.md)

Tachyon to API lets **Claude Code**, **Codex** and **OpenCode** use a Tachyon GenAI workspace's web chat as their model. It is a tray app for Windows and macOS (Rust + Tauri 2, React UI) that runs an **Anthropic Messages API** (`/v1/messages`), and the Responses API for Codex, on your computer and passes each request to Tachyon with your own login. One switch points Claude Code, Codex or OpenCode at it, and switching off puts their settings back as they were.

```
Claude Code / Codex / OpenCode ──▶ Tachyon to API (127.0.0.1:8787) ──▶ Tachyon
```

> **Unofficial.** This project is not made, endorsed or supported by Tachyon's provider. It talks to the same web API the Tachyon web app uses, which can change at any time. Use it only if your organization's rules and Tachyon's terms allow it.

## What it does

- The Tachyon chat models in the `/model` of Claude Code and Codex and in OpenCode's model list, with effort levels
- Claude Code and Codex work without a login of their own; if they are logged in, they keep the login and their own models, and Tachyon's are added to the list ([Codex](docs/clients.md#codex): command line, desktop app and editor extension)
- Tool calls (emulated over plain chat), file attachments (images, PDF, Office files), web search, `stop_sequences`, streaming and non-streaming replies
- Reuse of the same Tachyon chat across the turns of one conversation, so each turn sends only what is new
- Routing switches that edit and restore the settings of Claude Code, Codex and OpenCode; a watchdog restores them if the app disappears
- Company proxies: WPAD / PAC discovery on Windows and macOS, retries while the proxy answers 407
- An MCP server (`/mcp`) that searches and reads Confluence, Jira, Bitbucket (Data Center), Backlog, SharePoint and an SMB file server
- Login through the system WebView (company SSO), request log, usage page, trace log, English / Japanese / Chinese UI

## Knowledge MCP

`apps/knowledge-mcp` is the company knowledge search as an app of its own, without the routing: build it with `npm run installer -- knowledge-mcp`. Both apps load the search as a library (`crates/knowledge`), share their settings, and only one of them runs at a time: Tachyon to API takes over from Knowledge MCP.

## What this edition leaves out

This repository is generated from a private repository. Compared with it, this edition has:

- **No installers, releases or automatic updates**: build it yourself (below). The update check is off.
- **No capacity measurement**: the per-model message capacities and the in-app measuring tool are not included. Every model uses the default capacity in `catalog/models.json` until you enter your own value in **Settings → Advanced → Context capacity**.
- **No company defaults**: addresses of the knowledge systems are placeholders (`example.com`). Enter yours in the settings.

The pages in [`docs/`](docs/) are the private edition's user manual with the pictures and the installation page removed, so some of them mention installers and updates this edition does not have.

## Building and running

You need Node.js 20.19+ or 22.12+ and Rust (stable, edition 2024). On Windows you also need the C++ tools of Visual Studio Build Tools and WebView2; on macOS the Xcode Command Line Tools.

```sh
npm install
npm run dev                            # run a development build (dev:mcp: Knowledge MCP)
npm run installer                      # build an installer of your own (target/release/bundle/)
cargo test              # the tests run offline, against a fake Tachyon
```

## First start

1. Open **Settings → Advanced → Tachyon** and set the **Workspace** to your Tachyon workspace's ID (the default `your_workspace` is a placeholder). Change the address too if your Tachyon is not at the default one.
2. Log in to Tachyon in the login window (the app opens it when it is not logged in; the **Status** page has a login button too).
3. On the **Status** page, switch on Claude Code, Codex or OpenCode, then start a new `claude`, `codex` or `opencode` session.
4. Optional: to search company knowledge, set the addresses under **Settings → Advanced → Addresses of Confluence, Jira, Bitbucket, Backlog and SharePoint**, then connect each system on the **Connections** page.

Settings are stored in `config.toml` in the app's config folder (`io.github.fyellow123.tachyon-to-api`); the proxy listens on `127.0.0.1:8787` by default.

## Documentation

| Page | Contents |
|---|---|
| [Quick start](docs/quick-start.md) | From the first start to choosing a model in Claude Code, Codex or OpenCode |
| [Using the app](docs/using-the-app.md) | The tray icon, logging in, the main window, notifications |
| [Claude Code, Codex and OpenCode](docs/clients.md) | Routing switches, installing the clients, default model and effort |
| [Behind a company proxy](docs/company-proxy.md) | How the app finds the proxy, 407 errors |
| [Files, the web and the reply language](docs/files-and-web.md) | Attachments, web search and fetching |
| [Company knowledge search](docs/knowledge-search.md) | Confluence, Jira, Bitbucket, Backlog, SharePoint and the file server through MCP |
| [Settings, debug mode and logs](docs/settings.md) | Every setting, the trace log, where files are |
| [Common questions](docs/faq.md) | By symptom |
| [How it works](docs/how-it-works.md) | The architecture, known limitations |

## License

[MIT](LICENSE)
