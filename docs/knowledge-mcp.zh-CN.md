# Knowledge MCP

[English](knowledge-mcp.md) | [日本語](knowledge-mcp.ja.md) | 中文 · [返回 README](../README.zh-CN.md)

Knowledge MCP 是 Tachyon to API 的轻量版，只有其中的[公司知识搜索](knowledge-search.zh-CN.md)。Claude Code、Codex、OpenCode 和 Kiro 可以通过它，用你自己的权限搜索和读取 Confluence、Jira、Bitbucket、Backlog、SharePoint、文件服务器和 Teams 消息。它不做 Tachyon 路由，也不需要登录 Tachyon。

| 你想要 | 安装 |
|---|---|
| 只用公司知识搜索 | Knowledge MCP |
| 在 Claude Code、Codex 或 OpenCode 里用 Tachyon 的模型（已包含搜索） | Tachyon to API |

已经装了 Tachyon to API 就不需要这个应用：它的功能都在 Tachyon to API 的**连接**页和**调用记录**页里。

安装和第一次使用见 [Knowledge MCP 快速上手](quick-start-mcp.zh-CN.md)。

## 主窗口

导航里有三项：**连接**和**调用记录**是同一张长页面里的两段，**设置**在最下面。

| 部分 | 显示的内容 |
|---|---|
| **连接** | MCP 开关、各个客户端和各个系统。点一个系统的方框来连接它，点一个客户端的方框来决定要不要在它里面搜索（见[公司知识搜索](knowledge-search.zh-CN.md#连接)） |
| **最近事件** | 应用最近做了什么：连接、断开、更新等 |
| **调用记录** | 模型的每次搜索和读取：时间、客户端、搜索词或读取的对象、访问的系统、耗时、结果和返回字数。可以按日期和客户端查看，保留 7 天；点一行看详情 |
| **设置** | 见下面的[设置](#设置) |

右上角是应用的状态，和托盘图标上的圆点一致：

| 状态 | 圆点 | 意思 |
|---|---|---|
| **运行中** | 绿 | 一切正常 |
| **MCP 已关闭** | 灰 | MCP 开关关着，模型不能搜索 |
| **知识搜索需要重新连接** | 黄 | 某个系统的令牌或登录失效了：点它的方框重新连接 |
| **出错** | 红 | 应用没能在设置的地址上监听 |

## 托盘图标

应用常驻在托盘（Windows：任务栏右下角；macOS：菜单栏）。**关闭主窗口只是把它隐藏**，搜索继续可用。Windows 上左键点击图标打开主窗口，右键打开菜单；macOS 上点击图标打开菜单。菜单里有状态和地址、**打开主窗口**、**公司知识搜索（MCP）**开关和**退出**；更新下载好之后还有**重启并安装版本 <版本>**。

退出后，客户端里的注册会保留，但在再次打开应用之前搜索不可用。

## 设置

| 卡片 | 内容 |
|---|---|
| **常用** | 应用的界面语言 |
| **更新** | 版本、更新状态和**立即检查**（见自动更新） |
| **Confluence · Jira · Bitbucket · Backlog · SharePoint** | 令牌和 SharePoint 的连接 |
| **高级** | **MCP 服务**的地址（默认 `http://127.0.0.1:8787`，端口被占用时自动往后找空闲端口）和 API 密钥、各个系统的地址，以及**调试模式**：把每次搜索和读取返回的完整内容保存 7 天，在**调用记录**的详情里查看 |

最下面是**打开日志文件夹**和**打开数据文件夹**。

## 和 Tachyon to API 装在同一台电脑上

两个应用同一时间只运行一个：

- **Knowledge MCP 运行时打开 Tachyon to API**：Knowledge MCP 自动退出，由 Tachyon to API 接着提供搜索。那一刻正在进行的搜索可能会中断。
- **Tachyon to API 运行时打开 Knowledge MCP**：Tachyon to API 会显示到最前面并打开**连接**页，提示里面已经包含搜索；Knowledge MCP 不会留在后台。

两个应用用同一个设置文件，所以令牌、开关、地址和语言都一样，Claude Code 等客户端里也不用重新设置。在 Windows 上，应用自己窗口里的登录（SharePoint）也是共用的；在 Mac 上，SharePoint 可能要在两个应用里各登录一次。

退出 Tachyon to API 后，Knowledge MCP 不会自动打开。

## 文件在哪里

| 内容 | Windows | macOS |
|---|---|---|
| 设置（和 Tachyon to API 共用） | `%APPDATA%\io.github.fyellow123.tachyon-to-api\config.toml` | `~/Library/Application Support/io.github.fyellow123.tachyon-to-api/config.toml` |
| 程序 | `%LOCALAPPDATA%\Tachyon to API\`（共用） | `Knowledge MCP.app` |
| 日志（`knowledge-mcp.log`） | `%LOCALAPPDATA%\io.github.fyellow123.tachyon-to-api\logs\` | `~/Library/Logs/io.github.fyellow123.tachyon-to-api/` |

在 Windows 上，另一个应用还装着时，卸载其中一个不会删掉这些设置；卸载最后一个时选择删除应用数据才会删。

各版本的改动：更新日志。两个应用的版本号始终相同。
