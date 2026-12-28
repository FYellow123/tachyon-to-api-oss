# 快速上手

[English](quick-start.md) | [日本語](quick-start.ja.md) | 中文 · [返回 README](../README.zh-CN.md)

从安装到在 Claude Code、Codex 或 OpenCode 里用上 Tachyon 的模型，一共六步，大约 5 分钟。三个客户端用哪个都行，也可以都用；下面每一步都放了各自的画面。截图是 Windows 11 上的深色界面；应用跟随系统的深浅色，macOS 上的不同之处用文字说明。

只想搜索公司的 Confluence、Jira、Teams 等，不用 Tachyon 的模型时，有一个更小的应用：见 [Knowledge MCP 快速上手](quick-start-mcp.zh-CN.md)。

## 1. 安装

从仓库的 `releases/` 目录里最新的版本文件夹下载安装包（Windows：`tachyon-to-api_<version>_x64-setup.exe`；macOS：`tachyon-to-api_<version>_universal.dmg`），然后运行它。

安装包没有使用系统信任的证书签名，所以 Windows 第一次运行时会出现“Windows 已保护你的电脑”（英文系统是 *Windows protected your PC*）。点**更多信息**（*More info*）：

再点**仍要运行**（*Run anyway*）。

安装向导一路点 **Next** 即可。它只为当前用户安装，不需要管理员权限。

最后一页保持**Run Tachyon to API** 勾选，点 **Finish**，应用就会启动。

- **macOS**：打开 dmg，把应用拖进“应用程序”文件夹。提示无法验证开发者时，打开**系统设置 → 隐私与安全性**，点**仍要打开**。
- 也可以不用安装包，粘贴一行命令来安装（不会出现上面的警告）：见用一行命令安装。

## 2. 登录 Tachyon

第一次启动时，应用会打开 Tachyon 的登录窗口。在里面用公司账号登录一次（公司 SSO：点 **Continue with Microsoft**，或者输入邮箱和密码）。没登录就把窗口关掉的话，应用不会再追着你登录；之后想登录时点**状态**页上的**登录**。

登录成功后窗口自动关闭，主窗口**状态**页的 **Tachyon 登录**卡片显示你的名字和**已登录**。登录状态保存在应用自己的浏览器配置里，以后不用再登录；过期时应用会在后台自动刷新。

## 3. 打开路由开关

**状态**页的**路由**卡片里，Claude Code、Codex 和 OpenCode 各有一个开关。打开你要用的（可以都开）。

开关打开后，线路图里从这个客户端到代理、再到 Tachyon 的线会亮起，窗口右上角的状态变成绿色的**运行中**。

**电脑上还没有安装 Claude Code、Codex 或 OpenCode 时**，开关的位置是一个**安装**按钮。点一下，应用会自己下载并安装，装好后自动打开开关并启动它（见[安装和卸载](clients.zh-CN.md#安装和卸载-claude-codecodex-与-opencode)）。

## 4. 开一个新会话

开关打开之后要**新开一个**会话。如果当时有 Claude Code 会话在运行，应用会先等它们关闭（否则它们会在对话中途被切到 Tachyon）：Claude Code 那一行会这样提示，点**现在就切换**可以不等。

**Claude Code**：打开一个新的终端窗口，运行 `claude`。

**Codex**：在新的终端窗口里运行 `codex`，或者重新启动桌面版、编辑器。不需要 OpenAI 账号；Codex 已登录时见 [Codex](clients.zh-CN.md#codex)。

**OpenCode**：打开 OpenCode（桌面版从开始菜单打开；命令行版在终端里运行 `opencode`）。输入框下面显示的 **Tachyon / …** 就是当前的模型。

## 5. 选模型

不选也可以：默认用状态页**默认模型**卡片里选的模型（见[默认模型](clients.zh-CN.md#默认模型)）。

**Claude Code**：输入 `/model`，列表里是 Tachyon 的聊天模型，说明里写着价格和是否支持图片。（Claude Code 已登录时，它自己的模型也留在列表里，Tachyon 的模型加在其中：见 [Claude Code 已登录时](clients.zh-CN.md#claude-code-已登录时)。）用上下键选择，左右键调整 effort 档位。

**Codex**：命令行版里输入 `/model`。桌面版里点输入框下面的模型名，再点弹出框里的模型名（见[在 Codex 里选模型](clients.zh-CN.md#在-codex-里选模型)）。

**OpenCode**：点输入框下面的模型名打开模型列表，在搜索框里输入 `Tachyon`，就能看到应用提供的模型（名字后面带 **(Tachyon)**）。列表里 OpenCode 自带的其他模型不经过本应用。

## 6. 开始提问

和平时一样用就行。让模型读文件、看图片、联网搜索都可以（见[文件、联网和回答语言](files-and-web.zh-CN.md)）。

**Claude Code**：

**Codex**（命令行版和桌面版）：

**OpenCode**：

每个请求都会出现在应用的**请求日志**页里，能看到是哪个客户端、用了哪个模型、花了多久。

## 接下来

- **让模型搜索公司的 Confluence、Jira、Bitbucket、Backlog、SharePoint 和文件服务器**：在**连接**页（导航的**公司知识 MCP** 组里）点要连接的系统。见[公司知识搜索](knowledge-search.zh-CN.md#连接)。

- **关闭主窗口后应用仍在托盘里运行。** 图标在任务栏右下角的时钟旁边（macOS：菜单栏）。要停止，在托盘菜单里选**退出**：Claude Code、Codex 和 OpenCode 的设置会被还原。见[托盘图标](using-the-app.zh-CN.md#托盘图标)。

- **遇到问题**：先看[常见问题](faq.zh-CN.md)。
