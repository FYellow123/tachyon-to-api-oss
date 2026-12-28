# Tachyon to API 和 Knowledge MCP（开源版）

[English](README.md) | [日本語](README.ja.md) | 中文

这个仓库里有两个 Windows 和 macOS 托盘应用（Rust + Tauri 2，界面用 React），以及它们共用的库：

| | 是什么 | 源码 | 从这里开始 |
|---|---|---|---|
| **Tachyon to API** | 让 Claude Code、Codex 和 OpenCode 把 Tachyon GenAI 工作区的网页聊天当作模型来用，已包含公司知识搜索 | [`apps/tachyon-to-api`](apps/tachyon-to-api) | [快速上手](docs/quick-start.zh-CN.md) |
| **Knowledge MCP** | 只有公司知识搜索：不需要 Tachyon，也没有路由 | [`apps/knowledge-mcp`](apps/knowledge-mcp) | [快速上手](docs/quick-start-mcp.zh-CN.md) |
| **知识搜索库** | 搜索功能本身，两个应用都加载的 DLL（macOS 上是 dylib） | [`crates/knowledge`](crates/knowledge) | [见下文](#知识搜索库) |

> **非官方项目。** 本项目不是 Tachyon 的提供方开发、认可或支持的。它使用的是 Tachyon 网页应用用的同一套 Web API，这套接口随时可能变化。请只在你所在组织的规定和 Tachyon 的使用条款允许时使用。

## Tachyon to API

Tachyon to API 让 **Claude Code**、**Codex** 和 **OpenCode** 把 Tachyon GenAI 工作区的网页聊天当作模型来用。它在你的电脑上提供 **Anthropic Messages API**（`/v1/messages`）和供 Codex 使用的 Responses API，并用你自己的登录把每个请求转给 Tachyon。一个开关就能让 Claude Code、Codex 或 OpenCode 连到它，关掉时把它们的设置恢复原样。

```
Claude Code / Codex / OpenCode ──▶ Tachyon to API (127.0.0.1:8787) ──▶ Tachyon
```

功能：

- Claude Code 和 Codex 的 `/model`、OpenCode 的模型列表里出现 Tachyon 的聊天模型，可以选 effort
- Claude Code 和 Codex 自己不登录也能用；已经登录的，保留登录和原有的模型，只把 Tachyon 的模型加进列表（[Codex](docs/clients.zh-CN.md#codex) 支持命令行版、桌面版和编辑器扩展）
- 工具调用（在普通聊天上模拟）、文件附件（图片、PDF、Office 文件）、联网搜索、`stop_sequences`、流式和非流式回复
- 同一个对话的各轮复用同一个 Tachyon 对话，每轮只发新增的部分
- 路由开关：改写并恢复 Claude Code、Codex 和 OpenCode 的设置；应用意外消失时由看门狗恢复
- 公司代理：Windows 和 macOS 上的 WPAD / PAC 自动发现、代理返回 407 时自动重试
- MCP 服务（`/mcp`）：搜索和读取 Confluence、Jira、Bitbucket（Data Center）、Backlog、SharePoint 和 SMB 文件服务器
- 用系统 WebView 登录（公司 SSO）、请求日志、用量页、Trace 日志、英 / 日 / 中三语界面

## Knowledge MCP

Knowledge MCP 让 **Claude Code**、**Codex**、**OpenCode** 和 **Kiro** 用你自己的权限搜索和读取公司的系统，方式是在你的电脑上运行一个 MCP 服务（`/mcp`）。它不需要 Tachyon 工作区，也不改变你的工具使用的模型。

```
Claude Code / Codex / OpenCode / Kiro ──MCP──▶ Knowledge MCP (127.0.0.1:8787) ──▶ Confluence, Jira, …
```

- 一次搜索 Confluence、Jira、Bitbucket（Data Center）、Backlog、SharePoint、SMB 文件服务器，以及保存在电脑上的 Teams 消息；Office 文件和 PDF 会转成文字来读
- 每个系统在应用里登录一次即可连接，搜索会自动注册到已安装的工具里
- 列出模型的每次搜索和读取

这些功能 Tachyon to API 里也都有。两个应用共用设置，同一时间只运行一个：打开 Tachyon to API 时由它接手。见 [Knowledge MCP](docs/knowledge-mcp.zh-CN.md)。

## 知识搜索库

搜索功能没有编译进应用，而是由两个应用在运行时加载。`crates/knowledge` 编出这个库（`knowledge_library.dll` / `libknowledge_library.dylib`），负责搜索和读取、MCP 协议、令牌、文件索引，以及注册到各个工具；窗口、托盘、HTTP 服务和设置文件由应用负责。

- 接口是六个传递 JSON 的 C 函数（[`crates/shared/src/knowledge/abi.rs`](crates/shared/src/knowledge/abi.rs)），消息定义在 [`protocol.rs`](crates/shared/src/knowledge/protocol.rs)。应用只加载 `ABI` 编号相同的库。
- `npm run dev` 和 `npm run dev:mcp` 会先编好这个库，安装包里带的是正式版。应用的 `cargo build` 不会编它：改了 `crates/knowledge` 或 `crates/shared` 之后，运行 `npm run library`（编出调试版，放在调试版应用旁边）。
- 两个应用共用的其他代码：`crates/shared`（不依赖 Tauri）、`crates/desktop`（Tauri 部分）和 `ui/`（界面）。

## 本版不包含的内容

本仓库是从一个私有仓库生成的。和它相比，本版：

- **没有安装包、发行版和自动更新**：请自己从源码构建（见下文）。更新检查是关闭的。
- **没有容量实测**：不包含各模型单条消息上限的实测值，也不包含应用内的实测功能。在 **设置 → 高级 → 上下文上限** 里填入自己的值之前，所有模型都使用 `catalog/models.json` 里的默认值。
- **没有公司专用的默认值**：知识搜索各系统的地址是占位值（`example.com`），请在设置里填写。

[`docs/`](docs/) 里的页面是私有版的用户手册，去掉了图片和安装页，所以有些页面会提到本版没有的安装包和自动更新。

## 构建和运行

需要 Node.js 20.19+ 或 22.12+，以及 Rust（stable，edition 2024）。Windows 上还需要 Visual Studio Build Tools 的 C++ 工具和 WebView2；macOS 上需要 Xcode Command Line Tools。

```sh
npm install
npm run dev                            # 运行 Tachyon to API（开发版）
npm run dev:mcp                        # 运行 Knowledge MCP（开发版）
cargo test                             # 测试离线运行，对接的是一个假的 Tachyon
```

构建自己的安装包（在 `target/release/bundle/`，里面带着这个库）：

```sh
npm run installer                      # 两个应用
npm run installer -- tachyon-to-api    # 只构建 Tachyon to API
npm run installer -- knowledge-mcp     # 只构建 Knowledge MCP
```

## 第一次启动

### Tachyon to API

1. 在 **设置 → 高级 → Tachyon** 里，把 **工作区** 改成你的 Tachyon 工作区 ID（默认的 `your_workspace` 只是占位值）。如果你的 Tachyon 不在默认地址，也改一下地址。
2. 在登录窗口里登录 Tachyon（没登录时应用会打开它；**状态** 页也有登录按钮）。
3. 在 **状态** 页打开 Claude Code、Codex 或 OpenCode 的开关，然后新开一个 `claude`、`codex` 或 `opencode` 会话。
4. 可选：要搜索公司知识，先在 **设置 → 高级 → Confluence、Jira、Bitbucket、Backlog、SharePoint 的地址** 里填好地址，再到 **连接** 页逐个连接。

### Knowledge MCP

1. 在 **设置 → 高级 → Confluence、Jira、Bitbucket、Backlog、SharePoint 的地址** 里填好自己的地址（默认值只是占位）。
2. 在 **连接** 页点各个系统的方框并登录。第一次连接成功后，**MCP** 开关会自动打开。
3. 在 Claude Code、Codex、OpenCode 或 Kiro 里新开一个会话。

### 设置在哪里

设置保存在应用配置目录（`io.github.fyellow123.tachyon-to-api`）的 `config.toml` 里，两个应用共用一份；它们默认监听 `127.0.0.1:8787`。

## 文档

### Tachyon to API

| 页面 | 内容 |
|---|---|
| [快速上手](docs/quick-start.zh-CN.md) | 从第一次启动到在 Claude Code / Codex / OpenCode 里选模型 |
| [使用应用](docs/using-the-app.zh-CN.md) | 托盘图标、登录、主窗口、通知 |
| [Claude Code、Codex 和 OpenCode](docs/clients.zh-CN.md) | 路由开关、安装客户端、默认模型和 effort |
| [文件、联网和回复语言](docs/files-and-web.zh-CN.md) | 附件、联网搜索和抓取 |
| [设置、调试模式和日志](docs/settings.zh-CN.md) | 全部设置、Trace 日志、文件位置 |
| [工作原理](docs/how-it-works.zh-CN.md) | 架构、已知限制 |

### Knowledge MCP

| 页面 | 内容 |
|---|---|
| [Knowledge MCP 快速上手](docs/quick-start-mcp.zh-CN.md) | 从第一次启动到第一次搜索 |
| [Knowledge MCP](docs/knowledge-mcp.zh-CN.md) | 主窗口、托盘图标、设置、和 Tachyon to API 一起用 |

### 两个应用共用

| 页面 | 内容 |
|---|---|
| [公司知识搜索](docs/knowledge-search.zh-CN.md) | 通过 MCP 搜索 Confluence、Jira、Bitbucket、Backlog、SharePoint 和文件服务器 |
| [在公司代理后面使用](docs/company-proxy.zh-CN.md) | 应用怎么找到代理、407 错误 |
| [常见问题](docs/faq.zh-CN.md) | 按症状查 |

## 许可证

[MIT](LICENSE)
