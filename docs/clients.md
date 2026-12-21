# Claude Code and OpenCode

English | [日本語](clients.ja.md) | [中文](clients.zh-CN.md) · [Back to README](../README.md)

## Routing switches

The status page (and the tray menu) has a switch for Claude Code and one for OpenCode. While a switch is on, every `claude` or `opencode` you start from then on, anywhere, goes through Tachyon:

| Client | File changed | What changes |
|---|---|---|
| Claude Code (including the VS Code and JetBrains extensions) | `~/.claude/settings.json` (in the `CLAUDE_CONFIG_DIR` folder if that is set) | Adds `ANTHROPIC_BASE_URL` and `ANTHROPIC_AUTH_TOKEN` to `env` (and takes out `ANTHROPIC_API_KEY` for the time being, if it is there); adds `modelPicker` so that `/model` lists the Tachyon models; sets `effortLevel` (the default effort) and a compaction window for each Tachyon model (see Context length); sets `model` when the default model is not "latest Opus"; and sets the proxy variables (see [Behind a company proxy](company-proxy.md#claude-code)) |
| OpenCode | `~/.config/opencode/opencode.jsonc` (in `$XDG_CONFIG_HOME/opencode` if that is set; if the folder already has `opencode.json` or `config.json`, that file is used instead) | Adds `providers.tachyon` (the Tachyon models, with effort variants and each model's `limit.context` and `limit.output`, and a request body that asks for thinking so that OpenCode shows it) and makes the chosen default model OpenCode's default |

- **Master switch**: the top right of the **Routing** card on the status page (and the tray menu) has a master switch that pauses all routing at once. Switching it off restores both configs but keeps the Claude Code and OpenCode switches as they are (greyed out). Switching it on again resumes only the ones that were on.

- **The switches are remembered** (the master switch too): switches that are on when you quit are routed again the next time the app starts. After a fresh install, both client switches are off and the master switch is on.
- **Switching off, or quitting the app, restores the files.** Only the keys in the table above are touched. If Claude Code, OpenCode or you changed anything else in these files while they were routed (for example, by choosing a model with `/model`), those changes are kept and only the app's keys are taken out. If nobody changed them, the original files come back byte for byte.
- One exception: if you picked a Tachyon model (`tachyon/...`) in `/model` and saved it as the default, `model` goes back to its value from before routing. Otherwise sessions that talk to Anthropic directly afterwards would use a model that does not exist. The effort that `/effort` remembers for these models (`modelSettings`) is kept and applies again the next time you route.
- If the app crashes, or is ended by Task Manager's **End task** (macOS: Activity Monitor or **Force Quit**) or an IDE's stop button, a background watchdog process restores the configs. The watchdog is not a child of the app, so it is not ended with it (it shows up as a separate background process). If Windows shuts down or you sign out while the app is running, the app restores the configs before it is ended. If even that is not possible (a power cut, for example), the app restores them first thing the next time it starts.
- **Claude Code sessions that are running read the settings again**: a session that is open when routing starts would switch to Tachyon in the middle of its conversation, and would not switch back afterwards. So the app does not route Claude Code while sessions of it are running: the Claude Code row says how many it is waiting for, and routing starts by itself once they are closed. **Switch now** routes right away, together with those sessions. Sessions that were opened while Claude Code was routed are not waited for: they talk to the app already.
- After routing is switched off or the app quits, Claude Code sessions that were open during routing still point at the app: start a new session. OpenCode's background server reads the config again by itself.
- If the port is taken, the app tries the next ports (up to +10) and routes to the port it actually uses. If the port is held by another Tachyon proxy, the app starts but does not route, and shows a notification.
- A client that is not installed is not routed (see [Installing and uninstalling](#installing-and-uninstalling-claude-code-and-opencode)).

## Behind a company proxy

What the app tells Claude Code and OpenCode about the company proxy is on [Behind a company proxy](company-proxy.md#claude-code).

## Installing and uninstalling Claude Code and OpenCode

If Claude Code or OpenCode is not on the computer, its switch on the status page becomes an **Install** button. Click it and the app downloads and installs it. You do not need npm, Node.js, Git or a terminal:

| Client | What is installed | Downloaded from | Installed to |
|---|---|---|---|
| Claude Code | The command-line version (Anthropic's native install) | Anthropic's `downloads.claude.ai`, checked against the SHA-256 in the release manifest | `~/.local/bin/claude` (Windows: `claude.exe`) and `~/.local/share/claude`. If `~/.local/bin` is not on the PATH, the app adds it: on Windows to the current user's PATH; on macOS it appends `export PATH="$HOME/.local/bin:$PATH"` to `~/.zprofile` (`~/.bash_profile` for bash users) unless that file already mentions `.local/bin` |
| OpenCode | The desktop app | The latest version from `opencode.ai`, also compared with the SHA-256 published on GitHub when GitHub can be reached | Windows: for the current user only (`%LOCALAPPDATA%\Programs\ai.opencode.desktop`, with Start menu and desktop shortcuts); macOS: `/Applications` (or `~/Applications` if that fails) |

- The download progress is shown on the status page. If the installation fails, the reason is shown there (and on the **Clients** card of the settings page), and clicking the client in the route map tries again.

- After installing, the app **switches on that client's routing** (while the master switch is off, it only remembers the switch) and then **starts the client**: Claude Code in a new terminal window in your home folder (Windows Terminal if it is installed, otherwise a PowerShell window; on macOS, Terminal), the OpenCode desktop app in its own window. After that, start Claude Code by typing `claude` in a **new** terminal; programs that are already open, such as VS Code, need a restart to see the new PATH.
- Any kind of install counts as installed: a command-line version installed with npm, WinGet, Homebrew and so on, the Claude Code extension in VS Code or another editor (Cursor, Windsurf, Kiro), the Claude desktop app, and OpenCode's command-line version.
- **Kiro**: Kiro's own agent cannot use Tachyon (Kiro has no setting for another model endpoint; it always uses the models of your Kiro account). To use Tachyon in Kiro, install the Claude Code extension there: it counts as Claude Code and follows the Claude Code switch. The company knowledge search is registered with Kiro too (see [The MCP switch](knowledge-search.md#the-mcp-switch)). The app does not install Kiro.
- **A client that is not installed is not routed.** Its switch is kept, and once it is installed (in any way), routing resumes according to the switch. The app checks every minute and whenever the main window comes to the front.
- **Uninstalling** is on the **Clients** card of the settings page, which lists each install. The two kinds this app installs (Claude Code's native install and the OpenCode desktop app) have an **Uninstall** button; for the others, the card shows the command that uninstalls them (with a copy button), or for the Claude desktop app, how to remove it (Windows: **Settings → Apps**; macOS: move it to the Trash).

- Uninstalling removes only the program by default. Settings and session history (`~/.claude`, `~/.config/opencode` and so on) are kept and work again after a reinstall. Tick **Delete its settings and history too** in the confirmation to delete them as well (the confirmation lists the paths; this cannot be undone). The `~/.local/bin` entry added to the PATH is not removed, because other tools may use that folder.

- On Windows, Claude Code cannot be uninstalled while it is running (in a terminal or an editor): quit it everywhere first.

## Default model

Choose it on the status page or in the tray menu. The list has two groups: **Latest of a family** (for example "Latest Opus (now Claude Opus 5.5)", which follows new versions) and **All models**. It is OpenCode's default model and the default model of new Claude Code sessions (you can still switch with `/model` in a session). With "latest Opus", the app leaves Claude Code's `model` as it was before routing (if it was not set, Claude Code uses its own default, Opus, which is mapped to the latest Opus on Tachyon). It is also used when a model name from a client matches nothing (see Model mapping).

## Default effort

Choose it on the **Default model** card of the status page (default: `HIGH`). While Claude Code is routed, it is the default effort of new Claude Code sessions: the app writes it to `effortLevel`, and you can still change it with `/effort` in a session. Claude Code remembers at most `xhigh`, so `MAX` is written as `xhigh`; choose `max` with `/effort` in a session. The proxy also uses it when a client does not ask for an effort (see Effort mapping). Tiers the default model does not support are shown fainter (hover for the reason); you can still choose one, since the default effort applies to every model, and requests to a model that does not support it use the nearest tier it does. When you change the default model and it does not support the current default effort, the app moves the default effort to the nearest tier the new model supports and keeps it there. Efforts you set with `/effort` while routed are kept after routing is switched off.

## Choosing a model in Claude Code

While Claude Code is routed, its `/model` lists only **Default and the Tachyon chat models** (titles such as `GPT 6 Luna`; the description shows "free" or the price, image support, and "end of support soon" where that applies), just like OpenCode's model list. Models marked unusable in the model data are left out. This needs Claude Code v2.1.257 or later.

- Each row's model ID is `tachyon/<lower-case ID>`, for example `tachyon/claude-opus-5`. The GPT, Gemini and other non-Claude rows end in `[1m]`, for example `tachyon/gpt-6-luna[1m]`. These IDs go straight to that Tachyon model; unlike `claude-opus-*`, they are **not** mapped to the latest version.
- Claude Code recognises the Claude rows by itself (effort tiers and thinking work as for the matching Claude model). The GPT, Gemini and other rows show the effort tiers of Claude Opus 4.6: `/effort` (or ←/→ in `/model`) offers low, medium, high and max, and the app rounds to the tiers the model actually supports. There is no xhigh. Until you choose an effort for a row, it uses the default effort the app writes to `effortLevel`. The `[1m]` lets the app set these rows' compaction window above 200K (see Context length).
- The list follows Tachyon every 10 minutes, and Claude Code reloads its settings file by itself.
- You can also name a model directly: `claude --model tachyon/gpt-6-luna[1m]`, `claude --model gemini-4-argon:max`, `opencode -m tachyon/CLAUDE_OPUS_5_5#max`. (For GPT and Gemini, keep the `[1m]`: see Context length.)

## Choosing a model in OpenCode

While OpenCode is routed, its model list has one more group, **Tachyon**, with Tachyon's chat models; their names end in **(Tachyon)** (for example `CLAUDE_OPUS_5_5 (Tachyon)`). New sessions start with the [default model](#default-model) chosen in the app. An OpenCode desktop app that was already running when routing was switched on keeps the model it was using, in the conversations that are open and in new ones: choose a Tachyon model in the list, or restart OpenCode.

In the desktop app, the current model is shown under the input box:

Click the model name to open the list and type `Tachyon` in the search box to see just this group. OpenCode's own models in the list do not go through this app.

With the command-line version, name the model with `-m` and put the effort after `#`: `opencode -m tachyon/CLAUDE_OPUS_5_5#max`.
