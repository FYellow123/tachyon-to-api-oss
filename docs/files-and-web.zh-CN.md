# 文件、联网和回答语言

[English](files-and-web.md) | [日本語](files-and-web.ja.md) | 中文 · [返回 README](../README.zh-CN.md)

## 文件附件

支持 Tachyon 网页聊天能上传的格式：png、jpg、jpeg、gif、webp、pdf、pptx、xlsx、docx、md、txt 和 csv（图片最大 20 MB，其他文件最大 50 MB，每条消息最多 10 个）。在 Claude Code、Codex 或 OpenCode 里照常提要求即可，例如“读一下 `C:\docs\spec.docx`”（macOS：“读一下 `~/Documents/spec.docx`”）：

| 情况 | 处理方式 |
|---|---|
| 客户端的 Read 工具读取的图片和 PDF（或粘贴进对话的截图） | 应用把它们上传到 Tachyon 并附加 |
| docx、pptx、xlsx 等客户端读不了的文件 | 模型调用应用提供的 `tachyon_attach_file(path)` 工具，由应用读取本机文件并上传（不受路径限制，客户端也不会弹出权限确认） |
| md、txt 和 csv | 客户端本来就能当文本读，所以不做特殊处理 |

附加之后，模型用 Tachyon 内置的 `read_media` 工具读取文件（上传和读取都在 Tachyon 的服务器上进行）。

- 应用附加文件时，回复里会有一行 `📎 Attached for Tachyon: <path>`。后续轮次靠这一行重新附加文件，所以不要删掉它。

- 每个文件只上传一次（按内容哈希判断）。引用某个文件的对话全部删除后，Tachyon 会删掉这个文件，所以应用运行期间会保留首次附加每个文件的那个 Tachyon 对话，退出时再删除；这些对话的样子和清理方式与[预建对话](settings.zh-CN.md#预建对话)相同。
- 本地文件改动后，会作为新文件重新上传。

## 联网：搜索和读取网页

直接提要求即可，例如“查一下 GitHub 上 xxx 的源码”或“xxx 的最新版本是多少”。要不要联网、用哪个工具，和其他工具一样由模型决定，客户端也照常请求权限。联网用的是**客户端自己的联网工具**（Codex 例外，用的是 Tachyon 的网页搜索）：

| 工具 | 在哪执行 | 说明 |
|---|---|---|
| Claude Code `WebFetch`、OpenCode `webfetch` | 你的电脑 | 直接从你的电脑抓取网页，所以公司内网页面也能访问。Claude Code 的 WebFetch 会再用 Haiku 把网页摘要一遍（经过本应用，免费），所以内容不保证逐字一致。要准确查看源码，请让模型通过 Bash 用 `curl` 或 `gh`。电脑需要代理才能访问外网时，见[在公司代理后面](company-proxy.zh-CN.md) |
| Claude Code `WebSearch` | Tachyon | WebSearch 会再向本应用发一个请求，由应用交给 Tachyon 的网页搜索（`web_explore`），并按 Anthropic 的格式返回答案和来源链接 |
| Codex 的网页搜索 | Tachyon | 由 Tachyon 的网页搜索在同一个对话里完成，不会多发请求 |
| OpenCode `websearch` | 你的电脑 → Exa | OpenCode 自带的搜索服务，不经过本应用 |

- Tachyon 的模型怎么读取附件（`read_media`）、怎么用上客户端的联网工具（Tachyon 自己的提示词说网页搜索已关闭，除了 Codex 的网页搜索，它的原生搜索也保持关闭），都由应用处理，你不用做任何事。
- Claude Code 的 WebSearch 和 WebFetch 是延迟加载的工具，所以模型会先调用 `ToolSearch` 加载它们。这是正常现象。
- 经 Tachyon 搜索的请求，在请求日志的详情里能看到它用了几个网页来源（**网页来源数**）。

## 回答语言

应用不干预回答语言：发给模型的提示词里没有任何关于语言的指示，应用也不看你用什么语言写。回答用什么语言，由 Claude Code、Codex 或 OpenCode 发来的指令以及 Tachyon 自己的系统提示词决定。

- 要固定回答语言，请在客户端里设置：Claude Code 的 `language` 设置（`settings.json` 里的 `"language"`，例如 `"中文"`），或者在 CLAUDE.md、AGENTS.md 等指令文件里写一行。这些指令会原样传给模型。
- Tachyon 自己的系统提示词偏向日语：客户端没有设置语言时，用中文或英文提问也经常得到日语回答。即使在 Claude Code 里设了 `language`，用日语写的问题仍可能用日语回答。
