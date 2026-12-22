# How it works

English | [日本語](how-it-works.ja.md) | [中文](how-it-works.zh-CN.md) · [Back to README](../README.md)

## Overview

```
Claude Code / Codex / OpenCode ──/v1/messages──▶ this app (127.0.0.1:8787) ──cookies──▶ Tachyon
                                          │
                                          ├─ flattens system, tools and the history into one message for a new chat
                                          ├─ keeps that Tachyon chat for the conversation and sends it only what is new
                                          ├─ maps model names and effort to Tachyon's values
                                          └─ turns <tool_call> in the model's output into tool_use
```

Endpoints: `/v1/messages` (streaming and non-streaming), `/v1/responses` and `/codex/…` (OpenAI's Responses API, for [Codex](clients.md#codex)), `/v1/messages/count_tokens`, `/v1/models`, `/ping` (liveness, does not contact Tachyon), `/health` (contacts Tachyon), and `/mcp` ([company knowledge search](knowledge-search.md)).

Tachyon has no public API: the app calls the internal interface of its web chat.

## Known limitations

- **Tool calls are emulated with the prompt.** The model has to write `<tool_call>{"name":..., "arguments":...}</tool_call>`. GPT and Gemini, influenced by Tachyon's server-side system prompt, occasionally refuse to call tools. The app repairs these cases by itself (at most 3 continuations per turn; see **Proxy continuations** on the **Requests** page, or `asking the model` in the log file):
  - the JSON in `<tool_call>` is broken: instead of passing it to the client, the app answers "malformed, please write it again" and lets the model rewrite it in the same turn;
  - the output stops in the middle of a `<tool_call>` (usually because one call writes too much): the app asks the model to split it into smaller calls;
  - the request requires a tool call (`tool_choice` is `any` or names a tool) and the model made none: the app reminds it once.
- **Native function calls are guarded against.** Tachyon's agent has its own native function-calling channel (with tools such as `explore` that are always present and cannot be switched off). Opus and other models sometimes call the client's tools that way, which only gets "Tool not found". The prompt forbids it; if it still happens, the app stops passing that reply on and corrects the model once: in a conversation's chat it waits for the reply to end and tells the model there (the log file says `telling it in the same chat`), otherwise it retries in a new chat with a correction (`retrying with a correction`). The reply that was stopped still runs to the end on Tachyon's side (see the next point).
- **Interrupting does not stop Tachyon.** Tachyon has no "stop generating" endpoint (its web chat has no stop button either), and after a disconnect the server still finishes the turn. When you press Esc in Claude Code, the app disconnects at once. With your next message it takes the interrupted reply back out of the conversation's chat, for which Tachyon has to finish writing it first (the app waits at most 30 seconds, then it starts a new chat with the whole conversation). With paid models, assume the interrupted turn is charged in full.
- **The company proxy**: the app finds it by itself, and retries while it answers 407; see [Behind a company proxy](company-proxy.md#how-the-app-finds-the-proxy).
- Only the [attachment formats](files-and-web.md#attaching-files) listed are supported; other binary files (such as bmp or zip) are replaced by a placeholder note. Images and PDFs given by URL (`"source": {"type": "url"}`) are downloaded by the app on your computer and uploaded; a Files API `file_id` cannot be passed on.
- Token usage is an estimate: UTF-8 bytes ÷ 4 (see Context length), not the tokens Tachyon actually charges for.
- `max_tokens`, `temperature` and `top_p` cannot be passed to Tachyon and are ignored. `stop_sequences` is emulated by the app: the reply is cut where a sequence appears, with `stop_reason` `stop_sequence`.
- Structured output (`json_schema` in `output_config.format`) relies on the prompt asking the model for JSON only; the app then takes the JSON out of the reply. The schema is not validated.
- Anthropic's predefined client tools `bash_*`, `text_editor_*` and `memory_*` are given parameter descriptions and work as usual. `computer_*`, code execution and other server tools are not supported and are ignored (with a warning in the log).
- **Cost**: a conversation keeps its Tachyon chat and each turn sends only what is new, so the model reads the earlier messages from its cache at about a tenth of the price (see [Reusing the chat within a conversation](settings.md#reusing-the-chat-within-a-conversation)). After a pause of more than 5 minutes the cache has let go of the conversation, and the next turn pays the full price for all of it once. `cache_control` in a request is ignored, and the usage the clients are told has no cache figures.
