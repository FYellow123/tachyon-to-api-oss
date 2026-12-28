# 在公司代理后面

[English](company-proxy.md) | [日本語](company-proxy.ja.md) | 中文 · [返回 README](../README.zh-CN.md)

这台电脑要经公司代理上网时需要了解的事。

## 应用怎么找到代理

- **公司代理由应用自己找**：设置了环境变量 `HTTPS_PROXY` / `HTTP_PROXY` 时用它指定的代理，否则用系统的代理设置。这也包括系统自己找到的代理：Windows 的**自动检测设置**或设置脚本，macOS 的**自动发现代理**或**自动配置代理**。
- **公司代理有时会返回 407**：代理返回 407 期间，应用发出的每个请求都会重试约 1 分钟；一直失败的话，客户端会收到 502。

Claude Code 和 OpenCode 自己不会这样做；Codex 也只做到一部分；应用为它们设置的内容见 [Claude Code](#claude-code)、[Codex](#codex) 和 [OpenCode](#opencode)。

## Claude Code

Claude Code 和 OpenCode 只认环境变量 `HTTPS_PROXY` / `HTTP_PROXY` 里的代理。它们不用系统的代理设置（Windows 的**自动检测设置**、设置脚本、手动代理），Claude Code 也不会自己把发给本机的请求排除在代理之外。对 Claude Code，应用会补上这两点：

- **发给应用的请求不会被送去代理。** Claude Code 路由期间，应用在 `settings.json` 的 `env` 里设置 `NO_PROXY` 和 `no_proxy`：你已有的条目（`settings.json` 里的和电脑环境变量里的）加上 `localhost,127.0.0.1`。没有它的话，在只设了 `HTTPS_PROXY`、没有为本机设 `NO_PROXY` 的终端里，Claude Code 会把发给应用的请求也送去公司代理：聊天卡住或报 `407`，应用的 MCP 服务连接超时。只开着 [MCP 开关](knowledge-search.zh-CN.md#mcp-开关)、Claude Code 没有路由时，应用在运行期间只设置这两个键。
- `settings.json` 里的值会取代只在某一个终端里设置的 `NO_PROXY`。想在 Claude Code 里也生效的条目，请放进电脑的环境变量或 `settings.json`，应用会保留它们。
- **把系统找到的代理告诉 Claude Code。** `settings.json` 和电脑的环境变量里都没有代理变量时（macOS 上指应用启动时带的环境变量；只写在 `~/.zshrc` 这类 shell 配置里的变量应用看不到，`settings.json` 里的值会取代它），应用还会把系统设置给出的代理写进 `HTTPS_PROXY` 和 `HTTP_PROXY`。这样 Claude Code 的 `WebFetch`、它自己的更新，以及它在 shell 里运行的 `git`、`curl` 等命令就能访问外网。你自己在 `settings.json` 里设置的代理不会被改动。
- 应用每 10 分钟重新查一次，所以换到另一个网络后，新开的会话会用那个网络的代理（或者不用代理）。已经打开的会话保持启动时的代理：换网络后请开一个新会话。

## Codex

- 聊天，以及发给 Codex 自己的模型的请求，都经过本应用，不需要代理；Codex 访问本机时总是直连。
- **把系统找到的代理告诉 Codex**，供它自己发的请求（登录、插件）和它在 shell 里运行的 `git`、`curl` 等命令使用。Codex 路由期间，或注册了应用的 [MCP 服务](knowledge-search.zh-CN.md#mcp-开关)期间，应用会把 `HTTPS_PROXY` 和 `HTTP_PROXY` 写进 `~/.codex/.env`。应用每 10 分钟重新查一次；网络不需要代理时、两个开关都关掉时、退出应用时，会把它们去掉。文件里的其他行保持原样。
- **Codex 只在启动时读这个文件**：换网络后，请重新启动已经打开的 Codex。
- **你自己设置的代理不会被改动**：`.env` 里的，或电脑环境变量里的。

## OpenCode

- **把系统找到的代理告诉 OpenCode。** 聊天经过本应用，不需要代理；但 OpenCode 的 `webfetch`、`websearch` 工具，以及它在 shell 里运行的 `curl` 等命令需要。OpenCode 路由期间，或注册了应用的 [MCP 服务](knowledge-search.zh-CN.md#mcp-开关)期间，应用会把 `HTTPS_PROXY` 和 `HTTP_PROXY` 写进 OpenCode 后台服务的设置（`~/.config/opencode/service.json` 的 `env`，和 `opencode service set env` 是同一处）。应用每 10 分钟重新查一次；网络不需要代理时、两个开关都关掉时、退出应用时，会把它们去掉。
- **代理变化时，应用会重启 OpenCode 的后台服务**，因为服务只在启动时读这些设置。打开着的 OpenCode 窗口会断开几秒，那一刻正在生成的回答或正在运行的命令会中断：请重新发送消息。没有打开 OpenCode 时，应用会等到你打开它。关掉路由或退出应用不会重启服务。
- **你自己设置的代理不会被改动**：`service.json` 里的，或电脑环境变量里的。在 macOS 上，只写在 `~/.zshrc` 这类 shell 配置里的变量应用看不到，`service.json` 里的值会取代它。
- **如果"最近事件"里显示 OpenCode 还没有用上新的代理**，请自己重启服务：运行 `opencode service restart`；或者退出 OpenCode，在任务管理器（macOS 上是"活动监视器"）里结束 `opencode-cli`（命令行版是 `opencode`），再重新打开 OpenCode。窗口关掉后，这个服务还在运行。
- **旧版本的 OpenCode** 在设了 `HTTP_PROXY` 时可能报 `UnexpectedStatus: 503` 后退出：请更新 OpenCode。

## 在 macOS 上用一行命令安装

“终端”里的 `curl` 只使用环境变量 `HTTPS_PROXY` 里的代理：如果这台 Mac 要经公司代理上网，请先设置（`export HTTPS_PROXY=http://<代理>:<端口>`），再粘贴安装命令。

## 公司知识搜索

应用检查[公司知识搜索的令牌](knowledge-search.zh-CN.md#令牌失效时)时，连不上的系统（例如公司代理正在返回 407 时）会自动重新检查：一开始隔几秒，之后每分钟一次，直到连上为止。

**Knowledge MCP 会为你的工具设置什么。** 环境变量里有代理时，Claude Code 发给本应用的请求也会走代理，而代理连不到你的电脑。所以在 Claude Code 里注册了搜索期间，应用会把本机加进 `~/.claude/settings.json` 的 `NO_PROXY`，取消注册时还原。其他的访问（例如 Claude Code 连 Anthropic、OpenCode 打开网页）用的是工具自己的代理设置，本应用不会改动（Tachyon to API 会为它路由的客户端设置）。

