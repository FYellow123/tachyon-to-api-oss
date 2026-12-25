// Japanese window text only this app has.

import type { Messages } from "./en";

export const ja: Messages = {
  "app.title": "Knowledge MCP",
  "nav.group.mcp": "社内ナレッジ",
  "health.mcp_off": "MCP オフ",
  "settings.advanced": "詳細設定",
  "settings.section.server": "MCP サーバー",
  "settings.address": "アドレス",
  "settings.address.hint": "Claude Code、Codex、OpenCode、Kiro の接続先です（Tachyon to API と共通）。ポートが使用中のときは、次の空きポート（最大 +10）を使います。",
  "settings.address.https": "http のみ使えます（https には対応していません）。",
  "settings.address.remote": "ほかの PC からもこのアドレスに接続でき、あなたの権限で検索できます。",
  "settings.address.other_proxy": "ポート {port} では Tachyon to API が動いています。保存すると次の空きポートを使います。",
  "settings.address.not_here": "この PC に {host} というアドレスはないため、待ち受けできません。",
  "settings.api_key.hint": "空欄：確認しません。登録済みのクライアントには新しいキーが自動で設定されます。",
  "settings.debug.hint": "オンにすると、MCP の検索と読み取りが返した内容をすべて保存し、呼び出し記録の詳細に表示します（7 日間）。社内の情報が含まれますが、この PC にだけ保存されます。",
  "settings.debug.switch": "返した内容をすべて保存",
  "notice.listening": "{url} で待ち受けています",
  "notice.cannot_listen": "待ち受けを開始できません：{error}",
};
