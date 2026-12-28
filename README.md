# Tachyon to API and Knowledge MCP (open-source edition)

English | [日本語](README.ja.md) | [中文](README.zh-CN.md)

This repository has two tray apps for Windows and macOS (Rust + Tauri 2, React UI) and the library they share:

| | What it is | Source | Start here |
|---|---|---|---|
| **Tachyon to API** | Lets Claude Code, Codex and OpenCode use a Tachyon GenAI workspace's web chat as their model. Includes the company knowledge search | [`apps/tachyon-to-api`](apps/tachyon-to-api) | [Quick start](docs/quick-start.md) |
| **Knowledge MCP** | The company knowledge search alone: no Tachyon, no routing | [`apps/knowledge-mcp`](apps/knowledge-mcp) | [Quick start](docs/quick-start-mcp.md) |
| **The knowledge library** | The search itself, a DLL (macOS: dylib) that both apps load | [`crates/knowledge`](crates/knowledge) | [Below](#the-knowledge-library) |

> **Unofficial.** This project is not made, endorsed or supported by Tachyon's provider. It talks to the same web API the Tachyon web app uses, which can change at any time. Use it only if your organization's rules and Tachyon's terms allow it.

## Tachyon to API

Tachyon to API lets **Claude Code**, **Codex** and **OpenCode** use a Tachyon GenAI workspace's web chat as their model. It runs an **Anthropic Messages API** (`/v1/messages`), and the Responses API for Codex, on your computer and passes each request to Tachyon with your own login. One switch points Claude Code, Codex or OpenCode at it, and switching off puts their settings back as they were.

```
Claude Code / Codex / OpenCode ──▶ Tachyon to API (127.0.0.1:8787) ──▶ Tachyon
```

What it does:

- The Tachyon chat models in the `/model` of Claude Code and Codex and in OpenCode's model list, with effort levels
- Claude Code and Codex work without a login of their own; if they are logged in, they keep the login and their own models, and Tachyon's are added to the list ([Codex](docs/clients.md#codex): command line, desktop app and editor extension)
- Tool calls (emulated over plain chat), file attachments (images, PDF, Office files), web search, `stop_sequences`, streaming and non-streaming replies
- Reuse of the same Tachyon chat across the turns of one conversation, so each turn sends only what is new
- Routing switches that edit and restore the settings of Claude Code, Codex and OpenCode; a watchdog restores them if the app disappears
- Company proxies: WPAD / PAC discovery on Windows and macOS, retries while the proxy answers 407
- An MCP server (`/mcp`) that searches and reads Confluence, Jira, Bitbucket (Data Center), Backlog, SharePoint and an SMB file server
- Login through the system WebView (company SSO), request log, usage page, trace log, English / Japanese / Chinese UI

## Knowledge MCP

Knowledge MCP lets **Claude Code**, **Codex**, **OpenCode** and **Kiro** search and read your company's systems with your own permissions, through a local MCP server (`/mcp`). It needs no Tachyon workspace and does not change which model your tools use.

```
Claude Code / Codex / OpenCode / Kiro ──MCP──▶ Knowledge MCP (127.0.0.1:8787) ──▶ Confluence, Jira, …
```

- Searches Confluence, Jira, Bitbucket (Data Center), Backlog, SharePoint, an SMB file server and the Teams messages kept on the computer, all at once; Office files and PDFs are read as text
- Connects each system with one login in the app, and registers the search in the tools that are installed
- Lists every search and read of the models

Tachyon to API has all of this too. The two share their settings, and only one of them runs at a time: Tachyon to API takes over when it is started. See [Knowledge MCP](docs/knowledge-mcp.md).

## The knowledge library

Both apps load the search at run time instead of having it compiled in. `crates/knowledge` builds it (`knowledge_library.dll` / `libknowledge_library.dylib`): the searching and reading, the MCP protocol, the tokens, the file index and the registration in the tools. The apps keep the windows, the tray, the HTTP server and the settings file.

- The interface is six C functions that pass JSON ([`crates/shared/src/knowledge/abi.rs`](crates/shared/src/knowledge/abi.rs)); the messages are in [`protocol.rs`](crates/shared/src/knowledge/protocol.rs). An app only loads a library with the same `ABI` number.
- `npm run dev` and `npm run dev:mcp` build it first, and the installers contain a release build. `cargo build` of an app does not build it: after a change in `crates/knowledge` or `crates/shared`, run `npm run library` (debug build, beside the debug apps).
- The rest of the code both apps use: `crates/shared` (no Tauri), `crates/desktop` (the Tauri part) and `ui/` (the interface).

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
npm run dev                            # run Tachyon to API (development build)
npm run dev:mcp                        # run Knowledge MCP (development build)
cargo test                             # the tests run offline, against a fake Tachyon
```

An installer of your own, in `target/release/bundle/` (it contains the library):

```sh
npm run installer                      # both apps
npm run installer -- tachyon-to-api    # only Tachyon to API
npm run installer -- knowledge-mcp     # only Knowledge MCP
```

## First start

### Tachyon to API

1. Open **Settings → Advanced → Tachyon** and set the **Workspace** to your Tachyon workspace's ID (the default `your_workspace` is a placeholder). Change the address too if your Tachyon is not at the default one.
2. Log in to Tachyon in the login window (the app opens it when it is not logged in; the **Status** page has a login button too).
3. On the **Status** page, switch on Claude Code, Codex or OpenCode, then start a new `claude`, `codex` or `opencode` session.
4. Optional: to search company knowledge, set the addresses under **Settings → Advanced → Addresses of Confluence, Jira, Bitbucket, Backlog and SharePoint**, then connect each system on the **Connections** page.

### Knowledge MCP

1. Open **Settings → Advanced → Addresses of Confluence, Jira, Bitbucket, Backlog and SharePoint** and enter yours (the defaults are placeholders).
2. On the **Connections** page, click the box of each system and log in. After the first connection the **MCP** switch goes on by itself.
3. Start a new session of Claude Code, Codex, OpenCode or Kiro.

### Where the settings are

Settings are stored in `config.toml` in the app's config folder (`io.github.fyellow123.tachyon-to-api`), the same file for both apps; they listen on `127.0.0.1:8787` by default.

## Documentation

### Tachyon to API

| Page | Contents |
|---|---|
| [Quick start](docs/quick-start.md) | From the first start to choosing a model in Claude Code, Codex or OpenCode |
| [Using the app](docs/using-the-app.md) | The tray icon, logging in, the main window, notifications |
| [Claude Code, Codex and OpenCode](docs/clients.md) | Routing switches, installing the clients, default model and effort |
| [Files, the web and the reply language](docs/files-and-web.md) | Attachments, web search and fetching |
| [Settings, debug mode and logs](docs/settings.md) | Every setting, the trace log, where files are |
| [How it works](docs/how-it-works.md) | The architecture, known limitations |

### Knowledge MCP

| Page | Contents |
|---|---|
| [Quick start of Knowledge MCP](docs/quick-start-mcp.md) | From the first start to the first search |
| [Knowledge MCP](docs/knowledge-mcp.md) | The main window, the tray icon, the settings, using it together with Tachyon to API |

### Both apps

| Page | Contents |
|---|---|
| [Company knowledge search](docs/knowledge-search.md) | Confluence, Jira, Bitbucket, Backlog, SharePoint and the file server through MCP |
| [Behind a company proxy](docs/company-proxy.md) | How the app finds the proxy, 407 errors |
| [Common questions](docs/faq.md) | By symptom |

## License

[MIT](LICENSE)
