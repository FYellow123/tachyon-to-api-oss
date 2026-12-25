//! Text of the tray and the notifications, in Japanese, Chinese and English; the window's is in
//! ui/src/i18n. Logs stay in English.

use app_shared::lang::{fill, ui_language};

/// key -> [ja, zh, en]; `{name}` is replaced by the parameter of that name.
const MESSAGES: &[(&str, [&str; 3])] = &[
    ("open", ["メインウィンドウを開く", "打开主窗口", "Open main window"]),
    ("mcp", ["社内ナレッジ検索（MCP）", "公司知识搜索（MCP）", "Company knowledge search (MCP)"]),
    ("quit", ["終了", "退出", "Quit"]),
    ("install_update", ["再起動してバージョン {version} をインストール", "重启并安装版本 {version}", "Restart to install version {version}"]),
    ("address", ["アドレス：{url}", "地址：{url}", "Address: {url}"]),
    ("no_address", ["停止中", "未运行", "Not running"]),
    ("health.ok", ["稼働中", "运行中", "Running"]),
    ("health.mcp_off", ["MCP オフ", "MCP 已关闭", "MCP off"]),
    ("health.knowledge", ["再接続が必要", "需要重新连接", "Reconnecting needed"]),
    ("health.error", ["エラー", "出错", "Error"]),
    ("notify.title", ["社内ナレッジ検索", "公司知识搜索", "Company knowledge"]),
    (
        "notify.login_invalid",
        [
            "{service} のログインが無効になりました。「接続」ページで再接続してください。",
            "{service} 的登录已失效，请在「连接」页重新连接。",
            "The {service} login is not accepted any more. Reconnect on the Connections page.",
        ],
    ),
    (
        "notify.invalid",
        [
            "{service} のトークンが無効になりました。「接続」ページで再接続してください。",
            "{service} 的令牌已失效，请在「连接」页重新连接。",
            "The {service} token is not accepted any more: reconnect it on the Connections page.",
        ],
    ),
    (
        "notify.tachyon_runs",
        [
            "Tachyon to API が起動しています。社内ナレッジ検索はその「接続」ページにあるため、このアプリは起動しません。",
            "Tachyon to API 正在运行，里面已包含公司知识搜索（「连接」页），所以本应用不再打开。",
            "Tachyon to API is running and has the company knowledge search in it (its Connections page), so this app does not open.",
        ],
    ),
    ("notify.cannot_listen", ["起動できませんでした", "无法启动", "Could not start"]),
];

/// The text for `key` in the UI language.
pub fn t(key: &str, params: &[(&str, &str)]) -> String {
    let Some((_, texts)) = MESSAGES.iter().find(|(known, _)| *known == key) else { return key.to_string() };
    let index = match ui_language() {
        "ja" => 0,
        "zh" => 1,
        _ => 2,
    };
    fill(texts[index], params)
}
