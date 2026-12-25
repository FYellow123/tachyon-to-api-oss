//! The prompt texts: what the model is told about the bridge, the tools and attachments, and the
//! notes sent back when a turn has to be corrected.
//!
//! None of them says which language to reply in: that is left to the client's own instructions
//! (forwarded as they are) and to the chat service (user decision, 2026-11-04).

pub(super) const BRIDGE_INTRO: &str = "\
You are connected through an API bridge to a client application (typically an AI coding agent \
such as Claude Code, Codex or OpenCode) running on the user's computer. Everything below was forwarded \
by that client: its system prompt, the tools it provides, and the conversation so far. Act as the \
assistant described by the client's system prompt and continue the conversation.";

pub(super) const BRIDGE_TOOLS: &str = "\
How this environment works:
- The tools under <tools> are real and are executed by the client on the user's machine. When you \
write a tool call in the format below, the client runs it and returns the output in the next turn \
inside <tool_result> tags. Through these tools you CAN read and edit the user's files, run \
commands, and so on. Never say that you cannot access files or the system; call the appropriate \
tool instead.
- IMPORTANT: these tools are NOT registered with your native function-calling / tool-use \
mechanism. A native call to any of them always fails with \"Tool not found\", because the chat \
service you are running in does not know them. The ONLY way to call them is to write \
<tool_call> blocks as plain text in your reply, exactly as described below.
- The chat service may tell you that its own web search is OFF. That only concerns its built-in \
tools. Client tools that access the internet (for example WebSearch and WebFetch, which may have \
to be loaded through ToolSearch first, or websearch and webfetch) are executed by the client and \
work normally: use them whenever the user needs information from the web, such as documentation \
or source code on GitHub.
- {builtin_rule}";

pub(super) const READ_MEDIA_RULE: &str = "Files attached to this chat are read with read_media, a built-in tool of the chat service \
itself (not one of the client's tools): call it with your native function calling, never as \
a <tool_call> text block.";
pub(super) const NO_BUILTINS: &str = "Use only the tools listed under <tools>, plus read_media for attached files. Do not use any \
other built-in tools or features of the chat service you are running in (web search, \
document generation, task lists, etc.). ";
pub(super) const WEB_SEARCH_ALLOWED: &str = "Use only the tools listed under <tools>, plus read_media for attached files and your \
built-in web search tool (web_explore, called natively) when the user needs information \
from the web. Do not use any other built-in tools of the chat service. ";
/// The request comes from a client's web search tool (e.g. Claude Code's WebSearch), which sends
/// Anthropic's server-side web_search tool and expects the search to happen here.
pub(super) const WEB_SEARCH_TASK: &str = "The client asked for a web search. Search the web with your built-in web search tool \
(web_explore, called natively), then answer from what you found and cite the URLs of the \
pages you used.";

pub(super) const TOOL_FORMAT: &str = "\
To call a tool, write a block exactly like this (valid JSON on its own lines):
<tool_call>
{\"name\": \"TOOL_NAME\", \"arguments\": {...}}
</tool_call>

Rules:
- \"arguments\" must be a JSON object that matches the tool's input_schema.
- To run several independent tools at once, write several <tool_call> blocks one after another.
- You may write a short message before your tool calls. After the last </tool_call>, STOP \
immediately: write nothing else and never invent tool results; the real results arrive in the \
next turn.
- Never put <tool_call> blocks inside code fences.
- If no tool is needed, simply answer in plain text.";

pub(super) const TOOL_REMINDER: &str = "Reminder: call the client's tools only by writing <tool_call> text blocks in your reply. \
Never use native function calling for them; it cannot reach the client.";

/// Appended when a retry is needed because the model used native function calling anyway.
pub const NATIVE_CALL_CORRECTION: &str = "Note from the bridge: in a previous attempt at this turn you invoked `{name}` through native \
function calling, and it failed with \"Tool not found\" because the client's tools are not \
registered natively. Do not use native function calls for them. Write <tool_call> text \
blocks in your reply instead.";

/// Sent after the model's native call to a client tool, in the same chat (the reply that made
/// the call has ended by then).
pub const NATIVE_CALL_FOLLOW_UP: &str = "Note from the bridge: in your last message you invoked `{name}` through native function \
calling, and it failed with \"Tool not found\" because the client's tools are not registered \
natively. The user received only what you wrote before that call; nothing after it was \
delivered. Continue the turn from there: do not repeat that text, and write the call as a \
<tool_call> text block.";

/// A new chat's first message when the part every conversation of this client starts with (its
/// system prompt and tools) is sent on its own: the same text in every such chat, which the
/// model's prompt cache then holds across chats.
pub(super) const HEAD_ONLY: &str = "The conversation follows in the next message. Reply to this message with exactly: OK";
/// In a chat that is continued: the last reply went on after its tool calls, and the client was
/// not given that part.
pub const DROPPED_AFTER_CALLS: &str = "Note from the bridge: what you wrote after the tool call(s) in your last message was not \
delivered, and nothing in it has happened. The real results follow.";

pub const CONTINUE_AFTER_BRIDGE: &str = "The bridge handled the tool call(s) above itself; the results are included. Continue the \
same assistant turn from where it stopped. The user has already seen the text above, so do \
not repeat it.";
/// Result given when the model writes read_media as a <tool_call> block instead of calling it.
pub const READ_MEDIA_AS_TEXT: &str = "Error: read_media is not a client tool. It is built into the chat service, so call it with \
your native function calling (a real tool call), not as a <tool_call> text block.";
/// Results for a <tool_call> block the bridge could not parse; the turn is resumed after them.
pub const INVALID_CALL: &str = "Error: this <tool_call> block is not valid, so nothing was run. It must contain exactly one \
JSON object: {\"name\": \"TOOL_NAME\", \"arguments\": {...}}, with double-quoted keys and strings \
and with quotes, backslashes and newlines inside strings escaped. Write the call again.";
pub const TRUNCATED_CALL: &str = "Error: your reply ended in the middle of this <tool_call> block, most likely because the \
chat service's output length limit was reached, so nothing was run. Do not repeat the same \
large call: split the work into smaller calls (for example, write a file in parts: create it \
with the first part, then append the rest with further edit calls).";
pub const TOOL_CHOICE_CORRECTION: &str = "Note from the bridge: this turn must include a call to {what}, written as a <tool_call> \
block. Continue the turn from where it stopped and make that call now.";
pub(super) const JSON_OUTPUT_RULE: &str = "Output format: when you answer (rather than call a tool), your whole reply must be one JSON \
value that matches the JSON Schema below. Write nothing before or after it and no code \
fence.\n<json_schema>{schema}</json_schema>";
/// The closing instruction: the request ends with a partial assistant turn (prefill), or not.
pub(super) const CONTINUE_TURN: &str = "Continue the final <assistant> turn exactly where it stops. Output only the \
continuation, without repeating what is already there.";
pub(super) const NEXT_TURN: &str = "Now write the assistant's next turn. Output only the content of that turn, without \
an <assistant> tag.";

/// Before the tools the client's tool search found.
pub(super) const FOUND_TOOLS: &str = "These tools can be called from now on, with <tool_call> blocks like the ones listed before:";

/// Codex asks for a summary of the conversation, to go on with it in the conversation's place.
pub const COMPACT: &str = "The conversation is about to be replaced by a summary of it. Write that summary now, for \
another assistant that will take over this work and will see nothing else of the conversation. Cover: what the user \
asked for, and every instruction and preference they gave; what was done and decided, and why; the files, commands, \
names, values and errors that matter, exactly as they are; the state things are in now; and what is left to do, \
beginning with the next step. Do not call any tool. Write only the summary.";
/// Before such a summary, in the conversation that goes on with it.
pub const SUMMARY_FOLLOWS: &str = "The conversation before this point was replaced by this summary of it, written by the \
assistant that did the work. Go on from there, without doing again what is done:";
/// In place of a summary only OpenAI's models can read.
pub const FOREIGN_SUMMARY: &str = "[The conversation before this point was replaced by a summary that is encrypted for \
OpenAI's models and cannot be shown here. If something from it is needed, look at the files, or ask the user.]";

pub(super) const IMAGE_OMITTED: &str = "[image omitted: only PNG, JPEG, GIF and WebP images can be forwarded]";
pub(super) const ATTACHMENT_LIMIT_OMITTED: &str = "[file omitted: Tachyon allows at most {limit} attachments per message]";
