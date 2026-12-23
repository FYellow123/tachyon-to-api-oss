# Claude Code, Codex and OpenCode

English | [日本語](clients.ja.md) | [中文](clients.zh-CN.md) · [Back to README](../README.md)

## Routing switches

The status page (and the tray menu) has a switch each for Claude Code, Codex and OpenCode. While a switch is on, every `claude`, `codex` or `opencode` you start from then on, anywhere, goes through Tachyon:

| Client | File changed | What changes |
|---|---|---|
| Claude Code (including the VS Code and JetBrains extensions) | `~/.claude/settings.json` (in the `CLAUDE_CONFIG_DIR` folder if that is set) | Adds `ANTHROPIC_BASE_URL` and `ANTHROPIC_AUTH_TOKEN` to `env` (and takes out `ANTHROPIC_API_KEY` for the time being, if it is there); adds `modelPicker` so that `/model` lists the Tachyon models; sets `effortLevel` (the default effort) and a compaction window for each Tachyon model (see Context length); sets `model` when the default model is not "latest Opus"; and sets the proxy variables (see [Behind a company proxy](company-proxy.md#claude-code)). A Claude Code that is logged in gets less: see [When Claude Code has its own login](#when-claude-code-has-its-own-login) |
| Codex (command line, desktop app, editor extensions) | `~/.codex/config.toml` (in `$CODEX_HOME` if that is set), with your comments and layout kept | Not logged in: adds the provider `model_providers.tachyon`, makes it `model_provider`, sets `model` and `model_reasoning_effort`, and points `model_catalog_json` at a model list the app writes. Logged in: sets `openai_base_url` only (with an API key, `model_catalog_json` too). See [Codex](#codex) |
| OpenCode | `~/.config/opencode/opencode.jsonc` (in `$XDG_CONFIG_HOME/opencode` if that is set; if the folder already has `opencode.json` or `config.json`, that file is used instead) | Adds `providers.tachyon` (the Tachyon models, with effort variants and each model's `limit.context` and `limit.output`, and a request body that asks for thinking so that OpenCode shows it) and makes the chosen default model OpenCode's default |

- **Master switch**: the top right of the **Routing** card on the status page (and the tray menu) has a master switch that pauses all routing at once. Switching it off restores all the configs but keeps the Claude Code, Codex and OpenCode switches as they are (greyed out). Switching it on again resumes only the ones that were on.

- **The switches are remembered** (the master switch too): switches that are on when you quit are routed again the next time the app starts. After a fresh install, the client switches are off and the master switch is on.
- **Switching off, or quitting the app, restores the files.** Only the keys in the table above are touched. If Claude Code, Codex, OpenCode or you changed anything else in these files while they were routed (for example, by choosing a model with `/model`), those changes are kept and only the app's keys are taken out. If nobody changed them, the original files come back byte for byte.
- One exception: if you picked a Tachyon model (`tachyon/...`) in `/model` and saved it as the default, `model` goes back to its value from before routing. Otherwise sessions that talk to Anthropic directly afterwards would use a model that does not exist. The effort that `/effort` remembers for these models (`modelSettings`) is kept and applies again the next time you route.
- If the app crashes, or is ended by Task Manager's **End task** (macOS: Activity Monitor or **Force Quit**) or an IDE's stop button, a background watchdog process restores the configs. The watchdog is not a child of the app, so it is not ended with it (it shows up as a separate background process). If Windows shuts down or you sign out while the app is running, the app restores the configs before it is ended. If even that is not possible (a power cut, for example), the app restores them first thing the next time it starts.
- **Claude Code sessions that are running read the settings again**: a session that is open when routing starts would switch to Tachyon in the middle of its conversation, and would not switch back afterwards. So the app does not route Claude Code while sessions of it are running: the Claude Code row says how many it is waiting for, and routing starts by itself once they are closed. **Switch now** routes right away, together with those sessions. Sessions that were opened while Claude Code was routed are not waited for: they talk to the app already.
- After routing is switched off or the app quits, Claude Code sessions that were open during routing still point at the app: start a new session. OpenCode's background server reads the config again by itself.
- If the port is taken, the app tries the next ports (up to +10) and routes to the port it actually uses. If the port is held by another Tachyon proxy, the app starts but does not route, and shows a notification.
- **The Claude desktop app is not supported**: its Code tab ignores the address in `settings.json`, so it does not go through Tachyon even while the Claude Code switch is on. Use the command-line `claude` (or the VS Code or JetBrains extension).
- A client that is not installed is not routed (see [Installing and uninstalling](#installing-and-uninstalling-claude-code-codex-and-opencode)).

## When Claude Code has its own login

If Claude Code is logged in (a claude.ai subscription, a Console account, or an API key or token in its settings or environment), the app does not take it over: Claude Code keeps its login and its own models, and the app only adds Tachyon's models to `/model`. The app finds this out by itself when it routes Claude Code, and looks again every 10 minutes. While it applies, the Claude Code row of the **Routing** card says so. Without a login, routing works as described above and every request goes to Tachyon.

What is different with a login:

- **`/model` keeps Claude Code's own rows**, and the Tachyon chat models are added to them (their descriptions start with "Tachyon").
- **Requests for Claude Code's own models go on to Anthropic unchanged**, with your own login, and count against your own plan, as without the app. They pass through the app, since it is the address Claude Code talks to, but the app keeps nothing of them: they are not in **Requests** or in the usage, and the app neither reads nor stores your login. Requests for a `tachyon/...` row go to Tachyon.
- **The default model and effort stay Claude Code's own**: the app writes neither `model` nor `effortLevel`. The **Default model** card still applies to OpenCode, and to requests that name no model or effort the proxy knows.
- **Background requests and subagents** that Claude Code sends to its own models (its small Haiku requests, for example) go to Anthropic as well, also in a session where you picked a Tachyon model.
- **You can switch with `/model` in the middle of a conversation**, in both directions. Thinking and web search blocks from a Tachyon model are left out of what is sent to Anthropic, which would refuse them; the text and the tool calls stay.
- **What is written to `settings.json`**: `ANTHROPIC_BASE_URL`; a line `x-tachyon-proxy: ...` in `ANTHROPIC_CUSTOM_HEADERS` (added to yours) instead of `ANTHROPIC_AUTH_TOKEN`; the Tachyon rows in `modelPicker` (added to yours); a compaction window for each Tachyon row; and the proxy variables. `ANTHROPIC_API_KEY` is left alone.
- The Claude rows of Tachyon are named without `claude-` here, for example `tachyon/opus-5-5`, so that their compaction window does not also apply to Claude Code's own Opus 5.5.
- **If you log in or out while Claude Code is routed**, the app follows within 10 minutes. Sessions that are already running keep working the way they started.
- **A gateway of your own**: if your settings or environment set `ANTHROPIC_BASE_URL`, the app routes every request to Tachyon, as without a login, and puts your address back when routing ends.
- As with any routing, sessions talk to the app while routed: after routing is switched off or the app quits, start new sessions. Claude Code features that need a direct connection to Anthropic, such as Remote Control, are not available while it is routed.

## Codex

One switch covers every kind of Codex: the command line, the desktop app (Codex is part of OpenAI's ChatGPT app) and the extension in VS Code and other editors. They all read the same `config.toml`. What the switch does depends on whether Codex is logged in; the app finds that out by itself, and looks again every 10 minutes.

**Codex is not logged in**: it needs no OpenAI account. The app adds a provider named Tachyon, Codex's model list has exactly Tachyon's chat models, and the default model and effort are the ones chosen in the app.

**Codex is logged in** (with ChatGPT or an OpenAI API key): it keeps its login, its own models and its default model.

- Tachyon's models are added to the end of the list; their names end in **(Tachyon)**. You can switch between both kinds within a conversation.
- Requests for Codex's own models pass through this app and go on to OpenAI as they are, with your own login and on your own plan. The app keeps nothing of them: they are not in **Requests**, and your login is neither read nor saved.
- Because of that, Codex's own models cannot be reached either while the app is closed but the settings could not be put back. Normally, quitting the app or switching the routing off puts them back at once.

Good to know:

- **A Codex that is already open** (the desktop app, an editor) lists Tachyon's models only after you restart it. The same goes for a proxy it is given.
- **Web search** in a conversation with a Tachyon model is Tachyon's own.
- In the command line, `/model` shows a red warning that the base URL is overridden while Codex is logged in, and `codex exec` prints one line about a WebSocket that could not be opened. Both are expected and change nothing.
- **After switching the routing off**, a conversation that used Tachyon's models can go on with Codex's own. One exception: if it was compacted by a Tachyon model while Codex was logged in, OpenAI cannot read that summary; start a new conversation, or switch the routing on again.
- **A provider or address of your own** in `config.toml` (`model_provider`, `openai_base_url`) is replaced while Codex is routed, and put back afterwards.
- Codex 0.142 or later is recommended. Before the app gives Codex a model list, it makes sure that every installed Codex can read it: one that cannot would not start. If there is such a Codex, the status page says which one to update.

## Behind a company proxy

What the app tells Claude Code, Codex and OpenCode about the company proxy is on [Behind a company proxy](company-proxy.md#claude-code).

## Installing and uninstalling Claude Code, Codex and OpenCode

If Claude Code, Codex or OpenCode is not on the computer, its switch on the status page becomes an **Install** button. Click it and the app downloads and installs it. You do not need npm, Node.js, Git or a terminal:

| Client | What is installed | Downloaded from | Installed to |
|---|---|---|---|
| Claude Code | The command-line version (Anthropic's native install) | Anthropic's `downloads.claude.ai`, checked against the SHA-256 in the release manifest | `~/.local/bin/claude` (Windows: `claude.exe`) and `~/.local/share/claude`. If `~/.local/bin` is not on the PATH, the app adds it: on Windows to the current user's PATH; on macOS it appends `export PATH="$HOME/.local/bin:$PATH"` to `~/.zprofile` (`~/.bash_profile` for bash users) unless that file already mentions `.local/bin` |
| Codex | Your choice when you click **Install**: the command-line version, or the desktop app (OpenAI's ChatGPT app, with Codex in it) | Command line: OpenAI's `releases.openai.com`, checked against the SHA-256 of the release. Desktop app: Windows, the Microsoft Store (through `winget`); macOS, OpenAI's disk image, whose signature is checked | Command line: `~/.codex/packages/standalone`, with the command in `%LOCALAPPDATA%\Programs\OpenAI\Codex\bin` (added to your PATH) or, on macOS, `~/.local/bin`; Codex keeps it up to date by itself. Desktop app: where the Store puts it; macOS: `/Applications` |
| OpenCode | The desktop app | The latest version from `opencode.ai`, also compared with the SHA-256 published on GitHub when GitHub can be reached | Windows: for the current user only (`%LOCALAPPDATA%\Programs\ai.opencode.desktop`, with a Start menu shortcut); macOS: `/Applications` (or `~/Applications` if that fails) |

- For Codex, **Install** asks which kind you want:

- The download progress is shown on the status page. If the installation fails, the reason is shown there (and on the **Clients** card of the settings page), and clicking the client in the route map tries again.

- After installing, the app **switches on that client's routing** (while the master switch is off, it only remembers the switch) and then **starts the client**: Claude Code in a new terminal window in your home folder (PowerShell in your default terminal app; on macOS, Terminal), Codex's command-line version the same way, a desktop app in its own window. After that, start Claude Code by typing `claude` in a **new** terminal; programs that are already open, such as VS Code, need a restart to see the new PATH.
- Any kind of install counts as installed: a command-line version installed with npm, WinGet, Homebrew and so on, the Claude Code or Codex extension in VS Code or another editor (Cursor, Windsurf, Kiro), and OpenCode's command-line version. The Claude desktop app does not count: it is not supported.
- **Kiro**: Kiro's own agent cannot use Tachyon (Kiro has no setting for another model endpoint; it always uses the models of your Kiro account). To use Tachyon in Kiro, install the Claude Code extension there: it counts as Claude Code and follows the Claude Code switch. The company knowledge search is registered with Kiro too (see [The MCP switch](knowledge-search.md#the-mcp-switch)). The app does not install Kiro.
- **A client that is not installed is not routed.** Its switch is kept, and once it is installed (in any way), routing resumes according to the switch. The app checks every minute and whenever the main window comes to the front.
- **Uninstalling** is on the **Clients** card of the settings page, which lists each install. The kinds this app installs (Claude Code's native install, Codex's command-line version and desktop app, the OpenCode desktop app) have an **Uninstall** button; for the others, the card shows the command that uninstalls them (with a copy button).

- Uninstalling removes only the program by default. Settings and session history (`~/.claude`, `~/.config/opencode` and so on) are kept and work again after a reinstall. Tick **Delete its settings and history too** in the confirmation to delete them as well (the confirmation lists the paths; this cannot be undone). The `~/.local/bin` entry added to the PATH is not removed, because other tools may use that folder.

- On Windows, Claude Code cannot be uninstalled while it is running (in a terminal or an editor): quit it everywhere first.

## Default model

Choose it on the status page or in the tray menu. The list has two groups: **Latest of a family** (for example "Latest Opus (now Claude Opus 5.5)", which follows new versions) and **All models**. It is OpenCode's default model and the default model of new Claude Code and Codex sessions (you can still switch with `/model` in a session); a Claude Code or Codex that is logged in keeps its own default (see [When Claude Code has its own login](#when-claude-code-has-its-own-login) and [Codex](#codex)). With "latest Opus", the app leaves Claude Code's `model` as it was before routing (if it was not set, Claude Code uses its own default, Opus, which is mapped to the latest Opus on Tachyon). It is also used when a model name from a client matches nothing (see Model mapping).

## Default effort

Choose it on the **Default model** card of the status page (default: `HIGH`). While Claude Code is routed and not logged in, it is the default effort of new Claude Code sessions: the app writes it to `effortLevel`, and you can still change it with `/effort` in a session. Claude Code remembers at most `xhigh`, so `MAX` is written as `xhigh`; choose `max` with `/effort` in a session. The same goes for Codex: while it is routed and not logged in, new sessions start at this effort (`model_reasoning_effort`), and `/model` changes it. The proxy also uses it when a client does not ask for an effort (see Effort mapping). Tiers the default model does not support are shown fainter (hover for the reason); you can still choose one, since the default effort applies to every model, and requests to a model that does not support it use the nearest tier it does. When you change the default model and it does not support the current default effort, the app moves the default effort to the nearest tier the new model supports and keeps it there. Efforts you set with `/effort` while routed are kept after routing is switched off.

## Choosing a model in Claude Code

While Claude Code is routed, its `/model` lists only **Default and the Tachyon chat models** (titles such as `GPT 6 Luna`; the description shows "free" or the price, image support, and "end of support soon" where that applies), just like OpenCode's model list. Models marked unusable in the model data are left out. This needs Claude Code v2.1.257 or later. A Claude Code that is logged in keeps its own rows and gets Tachyon's added (see [When Claude Code has its own login](#when-claude-code-has-its-own-login)).

- Each row's model ID is `tachyon/<lower-case ID>`, for example `tachyon/claude-opus-5`. The GPT, Gemini and other non-Claude rows end in `[1m]`, for example `tachyon/gpt-6-luna[1m]`. These IDs go straight to that Tachyon model; unlike `claude-opus-*`, they are **not** mapped to the latest version.
- Claude Code recognises the Claude rows by itself (effort tiers and thinking work as for the matching Claude model). The GPT, Gemini and other rows show the effort tiers of Claude Opus 4.6: `/effort` (or ←/→ in `/model`) offers low, medium, high and max, and the app rounds to the tiers the model actually supports. There is no xhigh. Until you choose an effort for a row, it uses the default effort the app writes to `effortLevel`. The `[1m]` lets the app set these rows' compaction window above 200K (see Context length).
- The list follows Tachyon every 10 minutes, and Claude Code reloads its settings file by itself.
- You can also name a model directly: `claude --model tachyon/gpt-6-luna[1m]`, `claude --model gemini-4-argon:max`, `opencode -m tachyon/CLAUDE_OPUS_5_5#max`. (For GPT and Gemini, keep the `[1m]`: see Context length.)

## Choosing a model in Codex

While Codex is routed, its model list has Tachyon's chat models: only these when Codex is not logged in, and after its own ones when it is (see [Codex](#codex)).

In the command line, type `/model`, choose a model and then its effort:

In the desktop app, click the model name under the input box, then the model name in the box that opens (the slider there is the effort):

- The model you choose becomes Codex's default until the routing is switched off or the app quits.
- **The desktop app asks you to sign in?** It was opened before Codex was routed: turn the Codex switch on, quit the desktop app and start it again. It then needs no login.
- The first time it starts, the desktop app asks a few questions about you and offers to import your settings and chats from Claude Code. You can skip both.

## Choosing a model in OpenCode

While OpenCode is routed, its model list has one more group, **Tachyon**, with Tachyon's chat models; their names end in **(Tachyon)** (for example `CLAUDE_OPUS_5_5 (Tachyon)`). New sessions start with the [default model](#default-model) chosen in the app. An OpenCode desktop app that was already running when routing was switched on keeps the model it was using, in the conversations that are open and in new ones: choose a Tachyon model in the list, or restart OpenCode.

In the desktop app, the current model is shown under the input box:

Click the model name to open the list and type `Tachyon` in the search box to see just this group. OpenCode's own models in the list do not go through this app.

With the command-line version, name the model with `-m` and put the effort after `#`: `opencode -m tachyon/CLAUDE_OPUS_5_5#max`.
