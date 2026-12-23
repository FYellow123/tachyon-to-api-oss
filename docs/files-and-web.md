# Files, the web and the reply language

English | [日本語](files-and-web.ja.md) | [中文](files-and-web.zh-CN.md) · [Back to README](../README.md)

## Attaching files

The formats Tachyon's web chat can upload are supported: png, jpg, jpeg, gif, webp, pdf, pptx, xlsx, docx, md, txt and csv (images up to 20 MB, other files up to 50 MB, at most 10 per message). In Claude Code, Codex or OpenCode, just ask as usual, for example "read `C:\docs\spec.docx`" (macOS: "read `~/Documents/spec.docx`"):

| Case | What happens |
|---|---|
| Images and PDFs read by the client's Read tool (or screenshots pasted into the conversation) | The app uploads them to Tachyon and attaches them |
| docx, pptx, xlsx and other files the client cannot read | The model calls the app's `tachyon_attach_file(path)` tool, and the app reads the local file and uploads it (no path restrictions, and no permission prompt from the client) |
| md, txt and csv | The client can read them as text anyway, so nothing special happens |

Once a file is attached, the model reads it with Tachyon's built-in `read_media` tool (the upload and the reading both happen on Tachyon's servers).

- When the app attaches a file, the reply contains a line `📎 Attached for Tachyon: <path>`. Later turns use this line to attach the file again, so do not delete it.

- Each file is uploaded only once (by the hash of its content). Tachyon deletes a file once every chat that refers to it is deleted, so while the app runs it keeps the Tachyon chat that first attached each file, and deletes it when you quit; these chats look and are cleaned up like the [chats created ahead](settings.md#chats-created-ahead).
- If the local file changes, it is uploaded again as a new file.

## The web: searching and reading pages

Just ask, for example "look up the source of xxx on GitHub" or "what is the latest version of xxx". Whether to go online and which tool to use is up to the model, as with any other tool, and the client asks for permission as usual. The web is reached through **the client's own web tools**, except in Codex, whose web search is Tachyon's:

| Tool | Runs on | Notes |
|---|---|---|
| Claude Code `WebFetch`, OpenCode `webfetch` | Your computer | Fetches the page directly from your computer, so internal company pages work too. Claude Code's WebFetch summarises the page once more with Haiku (through this app, free of charge), so the content is not guaranteed word for word. To see source code exactly, ask the model to use `curl` or `gh` through Bash. On a computer that needs a proxy for the internet, see [Behind a company proxy](company-proxy.md) |
| Claude Code `WebSearch` | Tachyon | WebSearch sends one more request to this app, which hands it to Tachyon's web search (`web_explore`) and returns the answer and source links in Anthropic's format |
| Codex's web search | Tachyon | Tachyon's web search answers within the same conversation, without one more request |
| OpenCode `websearch` | Your computer → Exa | OpenCode's own search service; it does not go through this app |

- How Tachyon's model reads attached files (`read_media`) and gets to use the client's web tools (Tachyon's own prompt says web search is off, and its native search stays off, except for the web search of Codex) is handled by the app: there is nothing for you to do.
- Claude Code's WebSearch and WebFetch are deferred tools, so the model first calls `ToolSearch` to load them. This is normal.
- For a search that went through Tachyon, the request's details in the request log show how many web sources it used (**Web sources**).

## The reply language

The app does not steer the reply language: the prompt sent to the model contains no instruction about language, and the app does not look at which language you write in. The language of the reply is decided by the instructions Claude Code, Codex or OpenCode send, and by Tachyon's own system prompt.

- To fix the reply language, set it in the client: Claude Code's `language` setting (`"language"` in `settings.json`, for example `"English"`), or a line in an instruction file such as CLAUDE.md or AGENTS.md. These instructions are passed to the model unchanged.
- Tachyon's own system prompt leans towards Japanese: when the client sets no language, questions in Chinese or English are often answered in Japanese. Even with `language` set in Claude Code, a question written in Japanese may still be answered in Japanese.
