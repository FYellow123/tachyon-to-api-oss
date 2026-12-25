# Tachyon to API（开源版）

[English](README.md) | [日本語](README.ja.md) | 中文

Tachyon to API 让 **Claude Code**、**Codex** 和 **OpenCode** 把 Tachyon GenAI 工作区的网页聊天当作模型来用。它是一个常驻 Windows 和 macOS 托盘的应用（Rust + Tauri 2，界面用 React），在你的电脑上提供 **Anthropic Messages API**（`/v1/messages`）和供 Codex 使用的 Responses API，并用你自己的登录把每个请求转给 Tachyon。一个开关就能让 Claude Code、Codex 或 OpenCode 连到它，关掉时把它们的设置恢复原样。

```
Claude Code / Codex / OpenCode ──▶ Tachyon to API (127.0.0.1:8787) ──▶ Tachyon
```

> **非官方项目。** 本项目不是 Tachyon 的提供方开发、认可或支持的。它使用的是 Tachyon 网页应用用的同一套 Web API，这套接口随时可能变化。请只在你所在组织的规定和 Tachyon 的使用条款允许时使用。

## 功能

- Claude Code 和 Codex 的 `/model`、OpenCode 的模型列表里出现 Tachyon 的聊天模型，可以选 effort
- Claude Code 和 Codex 自己不登录也能用；已经登录的，保留登录和原有的模型，只把 Tachyon 的模型加进列表（[Codex](docs/clients.zh-CN.md#codex) 支持命令行版、桌面版和编辑器扩展）
- 工具调用（在普通聊天上模拟）、文件附件（图片、PDF、Office 文件）、联网搜索、`stop_sequences`、流式和非流式回复
- 同一个对话的各轮复用同一个 Tachyon 对话，每轮只发新增的部分
- 路由开关：改写并恢复 Claude Code、Codex 和 OpenCode 的设置；应用意外消失时由看门狗恢复
- 公司代理：Windows 和 macOS 上的 WPAD / PAC 自动发现、代理返回 407 时自动重试
- MCP 服务（`/mcp`）：搜索和读取 Confluence、Jira、Bitbucket（Data Center）、Backlog、SharePoint 和 SMB 文件服务器
- 用系统 WebView 登录（公司 SSO）、请求日志、用量页、Trace 日志、英 / 日 / 中三语界面

## Knowledge MCP

`apps/knowledge-mcp` 是单独的公司知识搜索应用，不含路由，用 `npm run installer -- knowledge-mcp` 构建。两个应用都以动态库的形式加载搜索功能（`crates/knowledge`），共用设置，同一时间只运行一个：打开 Tachyon to API 时由它从 Knowledge MCP 接手。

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
npm run dev                            # 运行开发版（dev:mcp 是 Knowledge MCP）
npm run installer                      # 构建自己的安装包（target/release/bundle/）
cargo test              # 测试离线运行，对接的是一个假的 Tachyon
```

## 第一次启动

1. 在 **设置 → 高级 → Tachyon** 里，把 **工作区** 改成你的 Tachyon 工作区 ID（默认的 `your_workspace` 只是占位值）。如果你的 Tachyon 不在默认地址，也改一下地址。
2. 在登录窗口里登录 Tachyon（没登录时应用会打开它；**状态** 页也有登录按钮）。
3. 在 **状态** 页打开 Claude Code、Codex 或 OpenCode 的开关，然后新开一个 `claude`、`codex` 或 `opencode` 会话。
4. 可选：要搜索公司知识，先在 **设置 → 高级 → Confluence、Jira、Bitbucket、Backlog、SharePoint 的地址** 里填好地址，再到 **连接** 页逐个连接。

设置保存在应用配置目录（`io.github.fyellow123.tachyon-to-api`）的 `config.toml` 里；代理默认监听 `127.0.0.1:8787`。

## 文档

| 页面 | 内容 |
|---|---|
| [快速上手](docs/quick-start.zh-CN.md) | 从第一次启动到在 Claude Code / Codex / OpenCode 里选模型 |
| [使用应用](docs/using-the-app.zh-CN.md) | 托盘图标、登录、主窗口、通知 |
| [Claude Code、Codex 和 OpenCode](docs/clients.zh-CN.md) | 路由开关、安装客户端、默认模型和 effort |
| [在公司代理后面使用](docs/company-proxy.zh-CN.md) | 应用怎么找到代理、407 错误 |
| [文件、联网和回复语言](docs/files-and-web.zh-CN.md) | 附件、联网搜索和抓取 |
| [公司知识搜索](docs/knowledge-search.zh-CN.md) | 通过 MCP 搜索 Confluence、Jira、Bitbucket、Backlog、SharePoint 和文件服务器 |
| [设置、调试模式和日志](docs/settings.zh-CN.md) | 全部设置、Trace 日志、文件位置 |
| [常见问题](docs/faq.zh-CN.md) | 按症状查 |
| [工作原理](docs/how-it-works.zh-CN.md) | 架构、已知限制 |

## 许可证

[MIT](LICENSE)
