# Knowledge MCP 快速上手

[English](quick-start-mcp.md) | [日本語](quick-start-mcp.ja.md) | 中文 · [返回 README](../README.zh-CN.md)

从安装到让 Claude Code、Codex、OpenCode 或 Kiro 搜索公司的资料，一共四步，大约 5 分钟。截图是 Windows 11 上的深色界面；应用跟随系统的深浅色，macOS 上的不同之处用文字说明。

已经在用 Tachyon to API，或者还想用 Tachyon 的模型时，不需要这个应用：Tachyon to API 里已经包含搜索（见 [Tachyon to API 的快速上手](quick-start.zh-CN.md)）。

## 1. 安装

从仓库的 `releases/` 目录里最新的版本文件夹下载，然后运行它：

- **Windows**：`knowledge-mcp_<version>_x64-setup.exe`。只为当前用户安装，不需要管理员权限。
- **macOS**：`tachyon-to-api_<version>_universal.dmg`。里面有两个应用，把 **Knowledge MCP** 拖进“应用程序”文件夹。

安装包没有使用系统信任的证书签名，所以第一次运行时系统会发出警告。Windows 上出现“Windows 已保护你的电脑”时，点**更多信息**（*More info*）→ **仍要运行**（*Run anyway*）；macOS 上打开**系统设置 → 隐私与安全性**，点**仍要打开**。

之后的安装向导一路点 **Next**，最后一页点 **Finish**，应用就会启动。也可以不用安装包，粘贴一行命令来安装（不会出现上面的警告）：见用一行命令安装。

## 2. 连接公司的系统

第一次打开时，**连接**页上还没有连接任何系统。点要用的系统的方框，或者点**全部连接**，然后在打开的窗口里用公司账号登录。已经登录的系统会自动跳过。

连上的系统，方框会亮起并显示你的名字。第一次连接成功后，右上角的 **MCP** 开关会自动打开，应用会把搜索注册到电脑上已安装的 Claude Code、Codex、OpenCode 和 Kiro。

- **fileserver**（文件服务器）不用连接：应用用你登录电脑的账号去读。只有在公司网络里才连得上。
- **Teams** 默认不搜索。点它的方框可以打开，还可以选择哪些聊天不搜索：打开之前请先看 [Teams 消息](knowledge-search.zh-CN.md#teams-消息)。

## 3. 开一个新会话，开始提问

搜索只对**新开的**会话生效：重新运行 `claude` 或 `codex`，或者重新打开 OpenCode、Kiro。然后照常提问就行，要不要搜、搜什么都由模型决定，例如：

- “X20 的超时问题在 Jira 上有没有类似的工单？”
- “看一下这个 Confluence 页面，总结成三点：<链接>”
- “文件服务器上有没有 X20 的接口规格书？”

模型看到的，正好是你自己有权限看的内容。

## 4. 看看模型查了什么

模型的每次搜索和读取都列在**连接**页下方的**调用记录**里：搜索词、访问了哪些系统、花了多久。点一行可以看详情。

## 接下来

- **关闭主窗口后应用仍在托盘里运行，搜索只有在应用运行时才能用。** 图标在任务栏右下角的时钟旁边（macOS：菜单栏）。要停止，在托盘菜单里选**退出**。
- **每个系统能搜到什么、文件服务器和 Teams 的细节**：见[公司知识搜索](knowledge-search.zh-CN.md)。
- **托盘、设置，以及和 Tachyon to API 一起用**：见 [Knowledge MCP](knowledge-mcp.zh-CN.md)。
- **遇到问题**：先看[常见问题](faq.zh-CN.md)。
