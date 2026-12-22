# 工作原理

[English](how-it-works.md) | [日本語](how-it-works.ja.md) | 中文 · [返回 README](../README.zh-CN.md)

## 概览

```
Claude Code / Codex / OpenCode ──/v1/messages──▶ 本应用（127.0.0.1:8787） ──Cookie──▶ Tachyon
                                          │
                                          ├─ 新对话：把 system、tools 和历史压平成一条消息
                                          ├─ 同一会话一直用这个 Tachyon 对话，之后只发新增内容
                                          ├─ 把模型名和 effort 映射到 Tachyon 的取值
                                          └─ 把模型输出里的 <tool_call> 转成 tool_use
```

接口：`/v1/messages`（流式和非流式）、`/v1/responses` 和 `/codex/…`（供 [Codex](clients.zh-CN.md#codex) 使用的 OpenAI Responses API）、`/v1/messages/count_tokens`、`/v1/models`、`/ping`（存活检查，不连接 Tachyon）、`/health`（会连接 Tachyon），以及 `/mcp`（[公司知识搜索](knowledge-search.zh-CN.md)）。

Tachyon 没有公开的 API，本应用调用的是它网页聊天的内部接口。

## 已知限制

- **工具调用是用提示词模拟的**：模型必须按 `<tool_call>{"name":..., "arguments":...}</tool_call>` 的格式输出。GPT 和 Gemini 受 Tachyon 服务端系统提示词的影响，偶尔会拒绝调用工具。下面这些情况应用会自己补救（每轮最多续写 3 次；可以在**请求日志**页的**代理续写次数**里看到，或者在日志文件里找 `asking the model`）：
  - `<tool_call>` 里的 JSON 写坏了：应用不把它传给客户端，而是回复“格式错误，请重写”，让模型在同一轮里重写；
  - 输出在 `<tool_call>` 中间断掉了（通常是因为一次调用写的内容太多）：应用让模型拆成几次较小的调用；
  - 请求要求必须调用工具（`tool_choice` 为 `any` 或指定了某个工具），而模型一次也没调用：应用提醒一次。
- **原生函数调用防护**：Tachyon 的 agent 有自己的原生函数调用通道（带有 `explore` 等始终存在、无法关闭的工具）。Opus 等模型有时会用这种方式调用客户端的工具，结果只能得到 "Tool not found"。提示词里禁止这样做；如果仍然发生，应用不再转发这条回复，并纠正模型一次：在会话的对话里，等这条回复写完后在同一个对话里告诉模型（日志文件里写着 `telling it in the same chat`）；否则换一个新对话、附上纠正说明重试（`retrying with a correction`）。被停掉的回复在 Tachyon 那边仍会跑完（见下一条）。
- **中途打断不会让 Tachyon 停下来**：Tachyon 没有“停止生成”的接口（网页聊天也没有停止按钮），断开连接后服务器仍会把这一轮生成完。在 Claude Code 里按 Esc 时，应用会立即断开。你发下一条消息时，应用先把被打断的回复从会话的对话里撤回，这要等 Tachyon 把它写完（最多等 30 秒，等不到就用新对话重发整个会话）。用付费模型时，请按被打断的这一轮全额计费来估算。
- **公司代理**：应用自己找代理，代理返回 407 时会重试；见[在公司代理后面](company-proxy.zh-CN.md#应用怎么找到代理)。
- 只支持列出的[附件格式](files-and-web.zh-CN.md#文件附件)；其他二进制文件（如 bmp 或 zip）会被替换成一条占位说明。用 URL 给出的图片和 PDF（`"source": {"type": "url"}`）由应用在你的电脑上下载后上传；Files API 的 `file_id` 无法转交。
- token 用量是估算值：UTF-8 字节数 ÷ 4（见上下文长度），不是 Tachyon 实际计费的 token 数。
- `max_tokens`、`temperature` 和 `top_p` 无法传给 Tachyon，会被忽略。`stop_sequences` 由应用模拟：回复在出现停止序列的地方截断，`stop_reason` 为 `stop_sequence`。
- 结构化输出（`output_config.format` 里的 `json_schema`）靠提示词要求模型只输出 JSON，应用再从回复里取出 JSON。不会校验 schema。
- Anthropic 预定义的客户端工具 `bash_*`、`text_editor_*` 和 `memory_*` 会补上参数说明，照常可用。`computer_*`、代码执行和其他服务端工具不支持，会被忽略（日志里会有警告）。
- **费用**：同一个会话一直用同一个 Tachyon 对话，每一轮只发送新增内容，之前的消息由模型从缓存读取，费用约为十分之一（见[同一会话复用对话](settings.zh-CN.md#同一会话复用对话)）。停顿超过 5 分钟后缓存就没有这个会话了，下一轮要按全价付一次整个会话。请求里的 `cache_control` 会被忽略，告诉客户端的用量里也没有缓存相关的数字。
