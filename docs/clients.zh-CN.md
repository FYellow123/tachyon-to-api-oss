# Claude Code 和 OpenCode

[English](clients.md) | [日本語](clients.ja.md) | 中文 · [返回 README](../README.zh-CN.md)

## 路由开关

状态页（和托盘菜单）里有 Claude Code 和 OpenCode 各一个开关。开关打开期间，之后在任何地方启动的 `claude` 或 `opencode` 都会走 Tachyon：

| 客户端 | 改动的文件 | 改动内容 |
|---|---|---|
| Claude Code（含 VS Code 和 JetBrains 插件） | `~/.claude/settings.json`（设了 `CLAUDE_CONFIG_DIR` 时在那个目录里） | 在 `env` 里加入 `ANTHROPIC_BASE_URL` 和 `ANTHROPIC_AUTH_TOKEN`（如果有 `ANTHROPIC_API_KEY`，暂时移除）；加入 `modelPicker`，让 `/model` 列出 Tachyon 模型；设置 `effortLevel`（默认 Effort），并为每个 Tachyon 模型设置压缩窗口（见上下文长度）；默认模型不是“最新 Opus”时还会设置 `model`；还会设置代理环境变量（见[在公司代理后面](company-proxy.zh-CN.md#claude-code)） |
| OpenCode | `~/.config/opencode/opencode.jsonc`（设了 `XDG_CONFIG_HOME` 时在 `$XDG_CONFIG_HOME/opencode` 里；如果该目录里已经有 `opencode.json` 或 `config.json`，改用那个文件） | 加入 `providers.tachyon`（Tachyon 模型，带 effort variant 以及每个模型的 `limit.context` 和 `limit.output`，还有要求 thinking 的请求体，让 OpenCode 显示思考过程），并把所选的默认模型设为 OpenCode 的默认模型 |

- **总开关**：状态页**路由**卡片的右上角（和托盘菜单）有一个总开关，可以一次暂停全部路由。关掉它会还原两边的配置，但 Claude Code 和 OpenCode 各自的开关保持不变（变灰）。再打开时，只恢复原来开着的那些。

- **开关状态会被记住**（总开关也一样）：退出时开着的开关，下次启动应用时会重新路由。全新安装后，两个客户端开关默认关，总开关默认开。
- **关掉开关或退出应用时会还原文件**：只动上表里的键。如果路由期间 Claude Code、OpenCode 或你自己改了这些文件里的其他内容（例如用 `/model` 选了模型），这些改动会保留，只撤掉应用加的键。没人改过的话，原文件会一字节不差地恢复。
- 一个例外：如果你在 `/model` 里选了 Tachyon 模型（`tachyon/...`）并存为默认，`model` 会改回开启路由前的值。否则之后直连 Anthropic 的会话会用一个不存在的模型。`/effort` 为这些模型记下的档位（`modelSettings`）会保留，下次开启路由时继续生效。
- 如果应用崩溃，或者被任务管理器的**结束任务**（macOS：活动监视器或**强制退出**）、IDE 的停止按钮结束，由一个后台的看门狗进程还原配置。看门狗不是应用的子进程，所以不会跟着应用一起被结束（它单独显示为一个后台进程）。如果应用运行时 Windows 关机或你注销，应用会在被结束前还原配置。连这样也来不及的话（例如断电），应用会在下次启动时首先还原。
- **正在运行的 Claude Code 会话会重新读取设置**：路由开始时开着的会话会在对话中途被切到 Tachyon，之后也切不回去。所以有 Claude Code 会话在运行时，应用先不路由 Claude Code：Claude Code 那一行会显示在等几个会话，它们都关闭后自动开始路由。点**现在就切换**会立即路由，这些会话也跟着切过去。Claude Code 路由期间打开的会话不用等（它们本来就连着应用）。
- 关掉路由或退出应用之后，路由期间开着的 Claude Code 会话仍然指向应用：请开一个新会话。OpenCode 的后台服务会自己重新读取配置。
- 端口被占用时，应用会依次尝试后面的端口（最多 +10），并按实际使用的端口路由。如果占用端口的是另一个 Tachyon 代理，应用照常启动，但不开启路由，并发出系统通知。
- 没有安装的客户端不路由（见[安装和卸载](#安装和卸载-claude-code-与-opencode)）。

## 在公司代理后面

应用把公司代理告诉 Claude Code 和 OpenCode 的做法，见[在公司代理后面](company-proxy.zh-CN.md#claude-code)。

## 安装和卸载 Claude Code 与 OpenCode

电脑上没有 Claude Code 或 OpenCode 时，状态页上它的开关会变成**安装**按钮。点一下，应用就会自己下载并安装，不需要 npm、Node.js、Git 或终端：

| 客户端 | 安装的是 | 下载来源 | 装到哪里 |
|---|---|---|---|
| Claude Code | 命令行版（Anthropic 的原生安装） | Anthropic 的 `downloads.claude.ai`，按发布清单里的 SHA-256 校验 | `~/.local/bin/claude`（Windows：`claude.exe`）和 `~/.local/share/claude`。`~/.local/bin` 不在 PATH 里时，应用会把它加进去：Windows 上加到当前用户的 PATH；macOS 上在 `~/.zprofile`（bash 用户是 `~/.bash_profile`）末尾追加 `export PATH="$HOME/.local/bin:$PATH"`，除非该文件里已经提到 `.local/bin` |
| OpenCode | 桌面版 | `opencode.ai` 上的最新版；能连上 GitHub 时，还会和 GitHub 上公布的 SHA-256 比对 | Windows：只为当前用户安装（`%LOCALAPPDATA%\Programs\ai.opencode.desktop`，带开始菜单和桌面快捷方式）；macOS：`/Applications`（失败时装到 `~/Applications`） |

- 下载进度显示在状态页上。安装失败时，原因会显示在那里（以及设置页的**客户端**卡片上），在线路图里点该客户端可以重试。

- 装好后，应用会**打开该客户端的路由开关**（总开关关着时只记住开关），然后**启动这个客户端**：Claude Code 在主目录里新开一个终端窗口运行（装了 Windows Terminal 就用它，否则是 PowerShell 窗口；macOS 上是“终端”），OpenCode 桌面版直接打开它的窗口。以后在**新打开的**终端里输入 `claude` 启动 Claude Code；已经开着的程序（如 VS Code）要重启才能读到新的 PATH。
- 任何形式的安装都算已安装：用 npm、WinGet、Homebrew 等装的命令行版，VS Code 或其他编辑器（Cursor、Windsurf、Kiro）里的 Claude Code 扩展，Claude 桌面版，以及 OpenCode 的命令行版。
- **Kiro**：Kiro 自带的代理用不了 Tachyon（Kiro 没有指定其他模型端点的设置，始终用你 Kiro 账号的模型）。想在 Kiro 里用 Tachyon，就在 Kiro 里装 Claude Code 扩展：它算作 Claude Code，跟着 Claude Code 的开关走。公司知识搜索也会注册到 Kiro（见 [MCP 开关](knowledge-search.zh-CN.md#mcp-开关)）。应用不负责安装 Kiro。
- **没有安装的客户端不路由**：它的开关状态会保留，之后不管用什么方式装上，都会按开关恢复路由。应用每分钟检查一次，主窗口回到前台时也会检查。
- **卸载**在设置页的**客户端**卡片里，按每种安装方式分别列出。本应用会装的两种（Claude Code 的原生安装和 OpenCode 桌面版）有**卸载**按钮；其他方式装的，卡片上会显示卸载用的命令（带复制按钮），Claude 桌面版则说明怎么删除（Windows：**设置 → 应用**；macOS：移到废纸篓）。

- 卸载默认只删除程序。配置和会话历史（`~/.claude`、`~/.config/opencode` 等）会保留，重新安装后照常可用。在确认框里勾选**同时删除配置和历史**才会一起删除（确认框会列出这些路径；删除后无法恢复）。加进 PATH 的 `~/.local/bin` 不会移除，因为其他工具也可能用这个文件夹。

- 在 Windows 上，Claude Code 正在运行时（在终端或编辑器里）无法卸载：请先在所有地方退出它。

## 默认模型

在状态页或托盘菜单里选择。列表分两组：**系列最新版**（例如“最新 Opus（当前 Claude Opus 5.5）”，会跟随新版本）和**全部模型**。它是 OpenCode 的默认模型，也是新开的 Claude Code 会话的默认模型（会话里仍可用 `/model` 切换）。选“最新 Opus”时，应用让 Claude Code 的 `model` 保持开启路由前的值（如果原来没有设置，Claude Code 用它自己的默认 Opus，经映射后走 Tachyon 上的最新 Opus）。客户端发来的模型名什么都匹配不上时，也用默认模型（见模型映射）。

## 默认 Effort

在状态页的**默认模型**卡片里选择（默认 `HIGH`）。Claude Code 路由期间，它是新开的 Claude Code 会话的默认档位：应用把它写进 `effortLevel`，会话里仍可用 `/effort` 修改。Claude Code 最多只记住 `xhigh`，所以 `MAX` 会写成 `xhigh`；要用 `max`，请在会话里用 `/effort` 选。客户端没有指定 effort 时，代理也用它（见Effort 映射）。默认模型不支持的档位显示得淡一些（鼠标悬停可以看到原因）；仍然可以选，因为默认 Effort 对所有模型都生效，发给不支持这个档位的模型的请求会改用它支持的最接近的档位。切换默认模型时，如果新模型不支持当前的默认 Effort，应用会把默认 Effort 改成新模型支持的最接近的档位，并保持下去。路由期间用 `/effort` 设置的档位，关掉路由后仍会保留。

## 在 Claude Code 里选模型

Claude Code 路由期间，它的 `/model` 只列出 **Default 和 Tachyon 的聊天模型**（标题如 `GPT 6 Luna`；说明里显示“免费”或价格、是否支持图片，适用时还有“即将停用”），和 OpenCode 的模型列表一样。在模型数据里标为不可用的模型不会列出。这需要 Claude Code v2.1.257 或更新版本。

- 每一行的模型 ID 是 `tachyon/<lower-case ID>`，例如 `tachyon/claude-opus-5`。GPT、Gemini 等非 Claude 的行末尾带 `[1m]`，例如 `tachyon/gpt-6-luna[1m]`。这些 ID 直通到对应的 Tachyon 模型；和 `claude-opus-*` 不同，它们**不会**被映射到最新版。
- Claude 的行由 Claude Code 自己识别（effort 档位和 thinking 与对应的 Claude 模型一样）。GPT、Gemini 等行按 Claude Opus 4.6 的 effort 档位显示：`/effort`（或 `/model` 里的 ←/→）可选 low、medium、high 和 max，应用再取整到模型实际支持的档位。没有 xhigh。在你为某一行选择 effort 之前，它使用应用写进 `effortLevel` 的默认 Effort。有了 `[1m]`，应用才能把这些行的压缩窗口设得比 200K 大（见上下文长度）。
- 列表每 10 分钟随 Tachyon 同步一次，Claude Code 会自己重新读取设置文件。
- 也可以直接指定模型：`claude --model tachyon/gpt-6-luna[1m]`、`claude --model gemini-4-argon:max`、`opencode -m tachyon/CLAUDE_OPUS_5_5#max`。（GPT 和 Gemini 请保留 `[1m]`：见上下文长度。）

## 在 OpenCode 里选模型

OpenCode 路由期间，它的模型列表里多出一组 **Tachyon**，里面是 Tachyon 的聊天模型，名字后面带 **(Tachyon)**（例如 `CLAUDE_OPUS_5_5 (Tachyon)`）。新会话默认用应用里选的[默认模型](#默认模型)。打开路由时已经在运行的 OpenCode 桌面版会继续用它原来的模型，已打开的对话和新开的对话都是：在列表里选一个 Tachyon 模型，或者重启 OpenCode。

桌面版打开后，输入框下面显示当前的模型：

点这个模型名打开列表，在搜索框里输入 `Tachyon` 就能筛出这一组。列表里 OpenCode 自带的其他模型不经过本应用。

命令行版用 `-m` 指定，effort 档位写在 `#` 后面：`opencode -m tachyon/CLAUDE_OPUS_5_5#max`。
