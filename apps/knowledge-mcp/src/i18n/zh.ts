// Chinese window text only this app has.

import type { Messages } from "./en";

export const zh: Messages = {
  "app.title": "Knowledge MCP",
  "nav.group.mcp": "公司知识",
  "health.mcp_off": "MCP 已关闭",
  "settings.advanced": "高级",
  "settings.section.server": "MCP 服务",
  "settings.address": "地址",
  "settings.address.hint": "Claude Code、Codex、OpenCode、Kiro 连到这里，和 Tachyon to API 用同一个地址。端口被占用时自动往后找空闲端口（最多 +10）。",
  "settings.address.https": "只能用 http（不支持 https）。",
  "settings.address.remote": "其他电脑也能连上这个地址，并用你的权限搜索。",
  "settings.address.other_proxy": "端口 {port} 上正运行着 Tachyon to API：保存后会改用后面的空闲端口。",
  "settings.address.not_here": "这台电脑上没有 {host} 这个地址，无法在这里监听。",
  "settings.api_key.hint": "留空：不检查。已注册的客户端会自动改用新密钥。",
  "settings.debug.hint": "打开后，每次 MCP 搜索和读取返回的完整内容都会保存下来，在调用记录的详情里查看，保留 7 天。里面有公司内部资料，只保存在这台电脑上。",
  "settings.debug.switch": "保存完整的返回内容",
  "notice.listening": "正在监听 {url}",
  "notice.cannot_listen": "无法监听：{error}",
};
