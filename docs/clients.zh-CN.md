# Claude Code、Codex 和 OpenCode

[English](clients.md) | [日本語](clients.ja.md) | 中文 · [返回 README](../README.zh-CN.md)

## 路由开关

状态页（和托盘菜单）里 Claude Code、Codex 和 OpenCode 各有一个开关。开关打开期间，之后在任何地方启动的 `claude`、`codex` 或 `opencode` 都会走 Tachyon：

| 客户端 | 改动的文件 | 改动内容 |
|---|---|---|
| Claude Code（含 VS Code 和 JetBrains 插件） | `~/.claude/settings.json`（设了 `CLAUDE_CONFIG_DIR` 时在那个目录里） | 在 `env` 里加入 `ANTHROPIC_BASE_URL` 和 `ANTHROPIC_AUTH_TOKEN`（如果有 `ANTHROPIC_API_KEY`，暂时移除）；加入 `modelPicker`，让 `/model` 列出 Tachyon 模型；设置 `effortLevel`（默认 Effort），并为每个 Tachyon 模型设置压缩窗口（见上下文长度）；默认模型不是“最新 Opus”时还会设置 `model`；还会设置代理环境变量（见[在公司代理后面](company-proxy.zh-CN.md#claude-code)）。已登录的 Claude Code 写的内容更少：见 [Claude Code 已登录时](#claude-code-已登录时) |
| Codex（命令行版、桌面版、编辑器扩展） | `~/.codex/config.toml`（设了 `CODEX_HOME` 时在那个目录里），你的注释和排版保持原样 | 没有登录时：加入提供方 `model_providers.tachyon` 并设为 `model_provider`，设置 `model` 和 `model_reasoning_effort`，用 `model_catalog_json` 指向应用写的模型列表。已登录时：只设置 `openai_base_url`（用 API 密钥登录时还有 `model_catalog_json`）。见 [Codex](#codex) |
| OpenCode | `~/.config/opencode/opencode.jsonc`（设了 `XDG_CONFIG_HOME` 时在 `$XDG_CONFIG_HOME/opencode` 里；如果该目录里已经有 `opencode.json` 或 `config.json`，改用那个文件） | 加入 `providers.tachyon`（Tachyon 模型，带 effort variant 以及每个模型的 `limit.context` 和 `limit.output`，还有要求 thinking 的请求体，让 OpenCode 显示思考过程），并把所选的默认模型设为 OpenCode 的默认模型 |

- **总开关**：状态页**路由**卡片的右上角（和托盘菜单）有一个总开关，可以一次暂停全部路由。关掉它会还原所有配置，但 Claude Code、Codex 和 OpenCode 各自的开关保持不变（变灰）。再打开时，只恢复原来开着的那些。

- **开关状态会被记住**（总开关也一样）：退出时开着的开关，下次启动应用时会重新路由。全新安装后，客户端开关默认关，总开关默认开。
- **关掉开关或退出应用时会还原文件**：只动上表里的键。如果路由期间 Claude Code、Codex、OpenCode 或你自己改了这些文件里的其他内容（例如用 `/model` 选了模型），这些改动会保留，只撤掉应用加的键。没人改过的话，原文件会一字节不差地恢复。
- 一个例外：如果你在 `/model` 里选了 Tachyon 模型（`tachyon/...`）并存为默认，`model` 会改回开启路由前的值。否则之后直连 Anthropic 的会话会用一个不存在的模型。`/effort` 为这些模型记下的档位（`modelSettings`）会保留，下次开启路由时继续生效。
- 如果应用崩溃，或者被任务管理器的**结束任务**（macOS：活动监视器或**强制退出**）、IDE 的停止按钮结束，由一个后台的看门狗进程还原配置。看门狗不是应用的子进程，所以不会跟着应用一起被结束（它单独显示为一个后台进程）。如果应用运行时 Windows 关机或你注销，应用会在被结束前还原配置。连这样也来不及的话（例如断电），应用会在下次启动时首先还原。
- **正在运行的 Claude Code 会话会重新读取设置**：路由开始时开着的会话会在对话中途被切到 Tachyon，之后也切不回去。所以有 Claude Code 会话在运行时，应用先不路由 Claude Code：Claude Code 那一行会显示在等几个会话，它们都关闭后自动开始路由。点**现在就切换**会立即路由，这些会话也跟着切过去。Claude Code 路由期间打开的会话不用等（它们本来就连着应用）。
- 关掉路由或退出应用之后，路由期间开着的 Claude Code 会话仍然指向应用：请开一个新会话。OpenCode 的后台服务会自己重新读取配置。
- 端口被占用时，应用会依次尝试后面的端口（最多 +10），并按实际使用的端口路由。如果占用端口的是另一个 Tachyon 代理，应用照常启动，但不开启路由，并发出系统通知。
- **不支持 Claude 桌面版**：它的 Code 标签页会忽略 `settings.json` 里的地址，所以即使打开了 Claude Code 的开关，它也不经过 Tachyon。请用命令行版的 `claude`（或者 VS Code、JetBrains 插件）。
- 没有安装的客户端不路由（见[安装和卸载](#安装和卸载-claude-codecodex-与-opencode)）。

## Claude Code 已登录时

如果 Claude Code 已登录（claude.ai 订阅、Console 账号，或者设置、环境变量里有 API 密钥或令牌），应用不会把它整个接管：Claude Code 继续用自己的登录和自己的模型，应用只是把 Tachyon 的模型加进 `/model`。应用在路由 Claude Code 时自动判断，之后每 10 分钟再看一次。这种状态下，**路由**卡片里 Claude Code 那一行会有一句说明。没有登录时，路由和上面说的一样，所有请求都发给 Tachyon。

已登录时的不同之处：

- **`/model` 保留 Claude Code 自己的行**，Tachyon 的聊天模型加在其中（说明以“Tachyon”开头）。
- **发给 Claude Code 自己的模型的请求，原样转给 Anthropic**，用的是你自己的登录，用量算在你自己的套餐上，和没有应用时一样。Claude Code 连的地址是本应用，所以这些请求会经过应用，但应用什么都不留：**请求日志**和用量里没有它们，应用也不读取、不保存你的登录。发给 `tachyon/...` 行的请求走 Tachyon。
- **默认模型和默认 Effort 仍是 Claude Code 自己的**：应用不写 `model`，也不写 `effortLevel`。**默认模型**卡片仍对 OpenCode 生效，也用在没有指定代理认识的模型或 Effort 的请求上。
- Claude Code 发给自己模型的**后台请求和子代理**（比如小的 Haiku 请求）同样转给 Anthropic，在你选了 Tachyon 模型的会话里也是。
- **对话中途可以用 `/model` 来回切换**。Tachyon 模型产生的 thinking 和联网搜索内容块不会发给 Anthropic（Anthropic 会拒绝），正文和工具调用保留。
- **写进 `settings.json` 的内容**：`ANTHROPIC_BASE_URL`；在 `ANTHROPIC_CUSTOM_HEADERS` 里加一行 `x-tachyon-proxy: ...`（加在你原有的后面），代替 `ANTHROPIC_AUTH_TOKEN`；`modelPicker` 里的 Tachyon 行（加在你原有的后面）；每个 Tachyon 行的压缩窗口；以及代理变量。`ANTHROPIC_API_KEY` 不动。
- 这时 Tachyon 的 Claude 行名字里不带 `claude-`，例如 `tachyon/opus-5-5`，这样它的压缩窗口不会同时作用到 Claude Code 自己的 Opus 5.5 上。
- **路由期间登录或退出登录**，应用会在 10 分钟内跟上。已经在运行的会话按它启动时的方式继续工作。
- **有自己的网关时**：如果设置或环境变量里指定了 `ANTHROPIC_BASE_URL`，应用和没有登录时一样把所有请求发给 Tachyon，路由结束后把你的地址放回去。
- 和任何路由一样，路由期间会话连的是本应用：关掉路由或退出应用后，请重开会话。Remote Control 这类需要直连 Anthropic 的 Claude Code 功能，在路由期间不可用。

## Codex

一个开关管所有形式的 Codex：命令行版、桌面版（Codex 在 OpenAI 的 ChatGPT 应用里），以及 VS Code 等编辑器里的扩展。它们读的是同一个 `config.toml`。开关的效果取决于 Codex 有没有登录：应用会自动判断，之后每 10 分钟再看一次。

**Codex 没有登录时**：不需要 OpenAI 账号。应用加入一个名为 Tachyon 的提供方，Codex 的模型列表里只有 Tachyon 的聊天模型，默认模型和 Effort 用应用里选的。

**Codex 已登录时**（ChatGPT 或 OpenAI 的 API 密钥）：它的登录、自己的模型和默认模型都不变。

- Tachyon 的模型加在列表末尾，名字后面带 **(Tachyon)**。同一个对话里可以来回切换两边的模型。
- 发给 Codex 自己的模型的请求会经过本应用，原样转给 OpenAI，用的是你自己的登录和套餐。应用什么都不留：**请求日志**里没有它们，也不读取、不保存你的登录。
- 因此，如果应用没在运行、而设置又没能还原，Codex 自己的模型也会连不上。正常情况下，退出应用或关掉路由会立即还原。

需要知道的：

- **已经打开的 Codex**（桌面版、编辑器）要重新启动后才会列出 Tachyon 的模型；应用告诉它的代理也是重新启动后生效。
- 用 Tachyon 的模型时，**网页搜索**用的是 Tachyon 自带的搜索。
- 已登录时，命令行版的 `/model` 会显示一条红色警告，说 base URL 被改过；`codex exec` 会输出一行 WebSocket 连接失败。两者都是正常的，不影响使用。
- **关掉路由后**，用过 Tachyon 模型的对话可以用 Codex 自己的模型继续。只有一个例外：已登录时由 Tachyon 的模型压缩过的对话，OpenAI 读不了那份摘要。请开一个新对话，或者重新打开路由。
- `config.toml` 里有**你自己的提供方或地址**（`model_provider`、`openai_base_url`）时，路由期间会被替换，之后放回去。
- 建议使用 Codex 0.142 或更新的版本。把模型列表交给 Codex 之前，应用会先确认每个已安装的 Codex 都读得了它（读不了的会无法启动）。如果有读不了的，状态页会写明该更新哪一个。

## 在公司代理后面

应用把公司代理告诉 Claude Code、Codex 和 OpenCode 的做法，见[在公司代理后面](company-proxy.zh-CN.md#claude-code)。

## 安装和卸载 Claude Code、Codex 与 OpenCode

电脑上没有 Claude Code、Codex 或 OpenCode 时，状态页上它的开关会变成**安装**按钮。点一下，应用就会自己下载并安装，不需要 npm、Node.js、Git 或终端：

| 客户端 | 安装的是 | 下载来源 | 装到哪里 |
|---|---|---|---|
| Claude Code | 命令行版（Anthropic 的原生安装） | Anthropic 的 `downloads.claude.ai`，按发布清单里的 SHA-256 校验 | `~/.local/bin/claude`（Windows：`claude.exe`）和 `~/.local/share/claude`。`~/.local/bin` 不在 PATH 里时，应用会把它加进去：Windows 上加到当前用户的 PATH；macOS 上在 `~/.zprofile`（bash 用户是 `~/.bash_profile`）末尾追加 `export PATH="$HOME/.local/bin:$PATH"`，除非该文件里已经提到 `.local/bin` |
| Codex | 点**安装**时由你选：命令行版，或桌面版（OpenAI 的 ChatGPT 应用，内含 Codex） | 命令行版：OpenAI 的 `releases.openai.com`，按发布信息里的 SHA-256 校验。桌面版：Windows 从微软商店安装（通过 `winget`）；macOS 用 OpenAI 的磁盘映像，并检查签名 | 命令行版：`~/.codex/packages/standalone`，命令在 `%LOCALAPPDATA%\Programs\OpenAI\Codex\bin`（会加进 PATH），macOS 上在 `~/.local/bin`；之后由 Codex 自己更新。桌面版：商店的默认位置；macOS：`/Applications` |
| OpenCode | 桌面版 | `opencode.ai` 上的最新版；能连上 GitHub 时，还会和 GitHub 上公布的 SHA-256 比对 | Windows：只为当前用户安装（`%LOCALAPPDATA%\Programs\ai.opencode.desktop`，带开始菜单快捷方式）；macOS：`/Applications`（失败时装到 `~/Applications`） |

- Codex 的**安装**会让你选装哪一种：

- 下载进度显示在状态页上。安装失败时，原因会显示在那里（以及设置页的**客户端**卡片上），在线路图里点该客户端可以重试。

- 装好后，应用会**打开该客户端的路由开关**（总开关关着时只记住开关），然后**启动这个客户端**：Claude Code 在主目录里新开一个终端窗口运行（在默认终端应用里打开的 PowerShell；macOS 上是“终端”），Codex 命令行版也是这样，桌面版直接打开自己的窗口。以后在**新打开的**终端里输入 `claude` 启动 Claude Code；已经开着的程序（如 VS Code）要重启才能读到新的 PATH。
- 任何形式的安装都算已安装：用 npm、WinGet、Homebrew 等装的命令行版，VS Code 或其他编辑器（Cursor、Windsurf、Kiro）里的 Claude Code 或 Codex 扩展，以及 OpenCode 的命令行版。Claude 桌面版不算，因为不支持它。
- **Kiro**：Kiro 自带的代理用不了 Tachyon（Kiro 没有指定其他模型端点的设置，始终用你 Kiro 账号的模型）。想在 Kiro 里用 Tachyon，就在 Kiro 里装 Claude Code 扩展：它算作 Claude Code，跟着 Claude Code 的开关走。公司知识搜索也会注册到 Kiro（见 [MCP 开关](knowledge-search.zh-CN.md#mcp-开关)）。应用不负责安装 Kiro。
- **没有安装的客户端不路由**：它的开关状态会保留，之后不管用什么方式装上，都会按开关恢复路由。应用每分钟检查一次，主窗口回到前台时也会检查。
- **卸载**在设置页的**客户端**卡片里，按每种安装方式分别列出。本应用会装的几种（Claude Code 的原生安装、Codex 的命令行版和桌面版、OpenCode 桌面版）有**卸载**按钮；其他方式装的，卡片上会显示卸载用的命令（带复制按钮）。

- 卸载默认只删除程序。配置和会话历史（`~/.claude`、`~/.config/opencode` 等）会保留，重新安装后照常可用。在确认框里勾选**同时删除配置和历史**才会一起删除（确认框会列出这些路径；删除后无法恢复）。加进 PATH 的 `~/.local/bin` 不会移除，因为其他工具也可能用这个文件夹。

- 在 Windows 上，Claude Code 正在运行时（在终端或编辑器里）无法卸载：请先在所有地方退出它。

## 默认模型

在状态页或托盘菜单里选择。列表分两组：**系列最新版**（例如“最新 Opus（当前 Claude Opus 5.5）”，会跟随新版本）和**全部模型**。它是 OpenCode 的默认模型，也是新开的 Claude Code 和 Codex 会话的默认模型（会话里仍可用 `/model` 切换）；已登录的 Claude Code 和 Codex 保持它们自己的默认模型（见 [Claude Code 已登录时](#claude-code-已登录时)和 [Codex](#codex)）。选“最新 Opus”时，应用让 Claude Code 的 `model` 保持开启路由前的值（如果原来没有设置，Claude Code 用它自己的默认 Opus，经映射后走 Tachyon 上的最新 Opus）。客户端发来的模型名什么都匹配不上时，也用默认模型（见模型映射）。

## 默认 Effort

在状态页的**默认模型**卡片里选择（默认 `HIGH`）。Claude Code 路由期间且没有登录时，它是新开的 Claude Code 会话的默认档位：应用把它写进 `effortLevel`，会话里仍可用 `/effort` 修改。Claude Code 最多只记住 `xhigh`，所以 `MAX` 会写成 `xhigh`；要用 `max`，请在会话里用 `/effort` 选。Codex 也一样：路由期间且没有登录时，新会话从这个档位开始（`model_reasoning_effort`），用 `/model` 修改。客户端没有指定 effort 时，代理也用它（见Effort 映射）。默认模型不支持的档位显示得淡一些（鼠标悬停可以看到原因）；仍然可以选，因为默认 Effort 对所有模型都生效，发给不支持这个档位的模型的请求会改用它支持的最接近的档位。切换默认模型时，如果新模型不支持当前的默认 Effort，应用会把默认 Effort 改成新模型支持的最接近的档位，并保持下去。路由期间用 `/effort` 设置的档位，关掉路由后仍会保留。

## 在 Claude Code 里选模型

Claude Code 路由期间，它的 `/model` 只列出 **Default 和 Tachyon 的聊天模型**（标题如 `GPT 6 Luna`；说明里显示“免费”或价格、是否支持图片，适用时还有“即将停用”），和 OpenCode 的模型列表一样。在模型数据里标为不可用的模型不会列出。这需要 Claude Code v2.1.257 或更新版本。已登录的 Claude Code 保留它自己的行，Tachyon 的行加在其中（见 [Claude Code 已登录时](#claude-code-已登录时)）。

- 每一行的模型 ID 是 `tachyon/<lower-case ID>`，例如 `tachyon/claude-opus-5`。GPT、Gemini 等非 Claude 的行末尾带 `[1m]`，例如 `tachyon/gpt-6-luna[1m]`。这些 ID 直通到对应的 Tachyon 模型；和 `claude-opus-*` 不同，它们**不会**被映射到最新版。
- Claude 的行由 Claude Code 自己识别（effort 档位和 thinking 与对应的 Claude 模型一样）。GPT、Gemini 等行按 Claude Opus 4.6 的 effort 档位显示：`/effort`（或 `/model` 里的 ←/→）可选 low、medium、high 和 max，应用再取整到模型实际支持的档位。没有 xhigh。在你为某一行选择 effort 之前，它使用应用写进 `effortLevel` 的默认 Effort。有了 `[1m]`，应用才能把这些行的压缩窗口设得比 200K 大（见上下文长度）。
- 列表每 10 分钟随 Tachyon 同步一次，Claude Code 会自己重新读取设置文件。
- 也可以直接指定模型：`claude --model tachyon/gpt-6-luna[1m]`、`claude --model gemini-4-argon:max`、`opencode -m tachyon/CLAUDE_OPUS_5_5#max`。（GPT 和 Gemini 请保留 `[1m]`：见上下文长度。）

## 在 Codex 里选模型

Codex 路由期间，它的模型列表里有 Tachyon 的聊天模型：Codex 没有登录时只有这些，已登录时排在它自己的模型后面（见 [Codex](#codex)）。

命令行版里输入 `/model`，先选模型，再选 Effort：

桌面版里点输入框下面的模型名，再点弹出框里的模型名（框里的滑块是 Effort）：

- 选中的模型会成为 Codex 的默认模型，直到关掉路由或退出应用。
- **桌面版要你登录？** 说明它是在 Codex 路由之前打开的：打开 Codex 的开关，退出桌面版再重新打开，就不需要登录了。
- 桌面版第一次启动时会问几个简单的问题，并提议导入 Claude Code 的设置和对话，两样都可以跳过。

## 在 OpenCode 里选模型

OpenCode 路由期间，它的模型列表里多出一组 **Tachyon**，里面是 Tachyon 的聊天模型，名字后面带 **(Tachyon)**（例如 `CLAUDE_OPUS_5_5 (Tachyon)`）。新会话默认用应用里选的[默认模型](#默认模型)。打开路由时已经在运行的 OpenCode 桌面版会继续用它原来的模型，已打开的对话和新开的对话都是：在列表里选一个 Tachyon 模型，或者重启 OpenCode。

桌面版打开后，输入框下面显示当前的模型：

点这个模型名打开列表，在搜索框里输入 `Tachyon` 就能筛出这一组。列表里 OpenCode 自带的其他模型不经过本应用。

命令行版用 `-m` 指定，effort 档位写在 `#` 后面：`opencode -m tachyon/CLAUDE_OPUS_5_5#max`。
