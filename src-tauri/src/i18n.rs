//! Text the app shows to people, in Japanese, Chinese or English.
//!
//! The Claude Code model picker, the tray and system notifications follow the OS display
//! language unless the settings fix one ([ui] language), and so do the errors returned to a
//! client. Logs stay in English. The window's text is in src/i18n.ts.


use std::sync::Mutex;

use crate::tachyon::{ErrorKind, TachyonError};


/// key -> [ja, zh, en]; `{name}` is replaced by the parameter of that name.
const MESSAGES: &[(&str, [&str; 3])] = &[
    ("model.free", ["無料", "免费", "free"]),
    (
        "model.price",
        ["{price} 円/1000 トークン", "{price} 日元/千 token", "{price} yen/1K tokens"],
    ),
    ("model.images", ["画像対応", "支持图片", "images"]),
    ("model.end_of_support", ["まもなく提供終了", "即将停用", "end of support soon"]),
    // The tray icon: its menu and tooltip.
    ("tray.open", ["メインウィンドウを開く", "打开主窗口", "Open main window"]),
    ("tray.master", ["ルーティング（マスタースイッチ）", "路由总开关", "Routing (master switch)"]),
    ("tray.routing", ["{client} をプロキシ経由にする", "{client} 走代理", "Route {client} through the proxy"]),
    ("tray.default_model", ["デフォルトモデル", "默认模型", "Default model"]),
    ("tray.latest", ["最新の {family}（{model}）", "最新 {family}（{model}）", "Latest {family} ({model})"]),
    ("tray.quit", ["終了", "退出", "Quit"]),
    (
        "tray.install_update",
        ["再起動して {version} をインストール", "重启并安装 {version}", "Restart to install {version}"],
    ),
    (
        "tray.quit_now",
        [
            "今すぐ終了（{count} 件のリクエストを中断）",
            "立即退出（中断 {count} 个请求）",
            "Quit now (interrupt {count} request(s))",
        ],
    ),
    ("tray.health.ok", ["稼働中", "运行中", "Running"]),
    ("tray.health.routing_off", ["ルーティングオフ", "路由已关闭", "Routing off"]),
    ("tray.health.paused", ["ルーティング一時停止中", "路由已暂停", "Routing paused"]),
    ("tray.health.login", ["Tachyon 未ログイン", "未登录 Tachyon", "Not logged in to Tachyon"]),
    ("tray.health.error", ["エラー", "出错", "Error"]),
    (
        "tray.health.knowledge",
        ["社内ナレッジ検索の再接続が必要", "公司知识搜索需要重新连接", "Company knowledge needs reconnecting"],
    ),
    ("tray.proxy", ["プロキシ：{url}", "代理：{url}", "Proxy: {url}"]),
    ("tray.proxy_off", ["プロキシ：停止中", "代理：未运行", "Proxy: not running"]),
    ("tray.client_on", ["{client}：オン", "{client}：开", "{client}: on"]),
    ("tray.client_off", ["{client}：オフ", "{client}：关", "{client}: off"]),
    (
        "tray.client_waiting",
        ["{client}：実行中のセッション（{sessions} 個）の終了待ち", "{client}：等待 {sessions} 个会话关闭", "{client}: waiting for {sessions} running session(s) to end"],
    ),
    ("tray.client_missing",["{client}：未インストール", "{client}：未安装", "{client}: not installed"]),
    (
        "tray.routing_missing",
        ["{client} をプロキシ経由にする（未インストール）", "{client} 走代理（未安装）", "Route {client} through the proxy (not installed)"],
    ),
    ("notify.installed.title", ["インストールしました", "安装完成", "Installed"]),
    (
        "notify.installed.claude_code",
        [
            "Claude Code {version} をインストールしました。新しく開いたターミナルで claude と入力すると起動します。",
            "Claude Code {version} 已安装。在新打开的终端里输入 claude 即可启动。",
            "Claude Code {version} is installed. Type claude in a new terminal window to start it.",
        ],
    ),
    (
        "notify.installed.codex",
        [
            "Codex {version} をインストールしました。新しく開いたターミナルで codex と入力すると起動します。",
            "Codex {version} 已安装。在新打开的终端里输入 codex 即可启动。",
            "Codex {version} is installed. Type codex in a new terminal window to start it.",
        ],
    ),
    (
        "notify.installed.codex_desktop",
        [
            "ChatGPT デスクトップ版（Codex を含む）{version} をインストールしました。スタートメニュー（macOS：アプリケーション）から起動できます。",
            "ChatGPT 桌面版（含 Codex）{version} 已安装，可以从开始菜单（macOS：应用程序）打开。",
            "The ChatGPT desktop app {version}, with Codex in it, is installed. Open it from the Start menu (macOS: Applications).",
        ],
    ),
    (
        "notify.installed.opencode",
        [
            "OpenCode デスクトップ版 {version} をインストールしました。スタートメニュー（macOS：アプリケーション）から起動できます。",
            "OpenCode 桌面版 {version} 已安装，可以从开始菜单（macOS：应用程序）打开。",
            "The OpenCode desktop app {version} is installed. Open it from the Start menu (macOS: Applications).",
        ],
    ),
    (
        "notify.installed.claude_code.started",
        [
            "Claude Code {version} をインストールし、新しいターミナルで起動しました。次回からは、新しく開いたターミナルで claude と入力すると起動します。",
            "Claude Code {version} 已安装，并已在新的终端窗口里启动。以后在新打开的终端里输入 claude 即可启动。",
            "Claude Code {version} is installed and running in a new terminal window. From now on, type claude in a new terminal window to start it.",
        ],
    ),
    (
        "notify.installed.codex.started",
        [
            "Codex {version} をインストールし、新しいターミナルで起動しました。次回からは、新しく開いたターミナルで codex と入力すると起動します。",
            "Codex {version} 已安装，并已在新的终端窗口里启动。以后在新打开的终端里输入 codex 即可启动。",
            "Codex {version} is installed and running in a new terminal window. From now on, type codex in a new terminal window to start it.",
        ],
    ),
    (
        "notify.installed.codex_desktop.started",
        [
            "ChatGPT デスクトップ版（Codex を含む）{version} をインストールし、起動しました。次回からはスタートメニュー（macOS：アプリケーション）から起動できます。",
            "ChatGPT 桌面版（含 Codex）{version} 已安装并已打开。以后可以从开始菜单（macOS：应用程序）打开。",
            "The ChatGPT desktop app {version}, with Codex in it, is installed and open. From now on, open it from the Start menu (macOS: Applications).",
        ],
    ),
    (
        "notify.installed.opencode.started",
        [
            "OpenCode デスクトップ版 {version} をインストールし、起動しました。次回からはスタートメニュー（macOS：アプリケーション）から起動できます。",
            "OpenCode 桌面版 {version} 已安装并已打开。以后可以从开始菜单（macOS：应用程序）打开。",
            "The OpenCode desktop app {version} is installed and open. From now on, open it from the Start menu (macOS: Applications).",
        ],
    ),
    ("notify.install_failed.title", ["インストールできませんでした", "安装失败", "Installation failed"]),
    ("notify.install_failed.body", ["{client}：{error}", "{client}：{error}", "{client}: {error}"]),
    // System notifications: only for what the user has to deal with.
    ("notify.login.title", ["Tachyon にログインしてください", "请登录 Tachyon", "Log in to Tachyon"]),
    (
        "notify.login.body",
        [
            "自動ログインできませんでした。開いたウィンドウでログインしてください。",
            "自动登录失败，请在弹出的窗口中登录。",
            "The automatic login failed. Log in in the window that opened.",
        ],
    ),
    ("notify.other_proxy.title", ["ルーティングできません", "无法开启路由", "Routing is blocked"]),
    (
        "notify.other_proxy.body",
        [
            "ポート {port} で別の Tachyon プロキシが動いています。先にそちらを終了してください。",
            "端口 {port} 上已有另一个 Tachyon 代理在运行，请先关闭它。",
            "Another Tachyon proxy is running on port {port}. Close it first.",
        ],
    ),
    ("notify.cannot_listen.title", ["プロキシを起動できません", "代理无法启动", "The proxy cannot start"]),
    ("notify.credits.title", ["Tachyon の利用上限", "Tachyon 用量已达上限", "Tachyon usage limit"]),
    (
        "notify.credits.CREDIT_EXHAUSTED",
        ["Tachyon の credits を使い切りました。", "Tachyon 的 credits 已用完。", "Your Tachyon credits are used up."],
    ),
    (
        "notify.credits.USER_USAGE_LIMIT_EXCEEDED",
        ["Tachyon の利用上限に達しました。", "已达到 Tachyon 的使用上限。", "You reached your Tachyon usage limit."],
    ),
    (
        "notify.credits.WORKSPACE_USAGE_LIMIT_EXCEEDED",
        [
            "ワークスペースの Tachyon 利用上限に達しました。",
            "已达到工作区的 Tachyon 使用上限。",
            "The workspace reached its Tachyon usage limit.",
        ],
    ),
    ("notify.knowledge.title", ["社内ナレッジ検索", "公司知识搜索", "Company knowledge"]),
    (
        "notify.knowledge.login_invalid",
        [
            "{service} のログインが無効になりました。「接続」ページで再接続してください。",
            "{service} 的登录已失效，请在「连接」页重新连接。",
            "The {service} login is not accepted any more. Reconnect on the Connections page.",
        ],
    ),
    (
        "notify.knowledge.invalid",
        [
            "{service} のトークンが無効になりました。「接続」ページで再接続してください。",
            "{service} 的令牌已失效，请在「连接」页重新连接。",
            "The {service} token is not accepted any more: reconnect it on the Connections page.",
        ],
    ),
    ("notify.restore_failed.title", ["設定を元に戻せませんでした", "配置还原失败", "Could not restore a config"]),
    (
        "notify.opencode_restart_failed.title",
        ["OpenCode を再起動してください", "请重新启动 OpenCode", "Restart OpenCode"],
    ),
    (
        "notify.opencode_restart_failed.body",
        [
            "ネットワークのプロキシが変わりましたが、OpenCode にまだ反映されていません：{error}",
            "网络代理变了，但 OpenCode 还没有用上：{error}",
            "The network's proxy changed, but OpenCode does not use it yet: {error}",
        ],
    ),
    ("notify.restore_failed.body", ["{client}：{error}", "{client}：{error}", "{client}: {error}"]),
];

/// errorCodes of Tachyon's refusals for credits / usage limits.
pub const CREDIT_CODES: [&str; 3] = ["CREDIT_EXHAUSTED", "USER_USAGE_LIMIT_EXCEEDED", "WORKSPACE_USAGE_LIMIT_EXCEEDED"];

/// Errors returned to clients: kind -> [ja, zh]. English keeps the original message, which
/// already says what to do.
const ERRORS: &[(&str, [&str; 2])] = &[
    (
        "auth",
        [
            "Tachyon にログインできませんでした。表示された Tachyon のログインウィンドウでログインしてから、\
             もう一度お試しください（Tachyon to API のメインウィンドウから再ログインすることもできます）。",
            "无法登录 Tachyon。请在弹出的 Tachyon 登录窗口中登录后重试（也可以在 Tachyon to API 主窗口里重新登录）。",
        ],
    ),
    (
        "signed_out",
        [
            "Tachyon to API は Tachyon にログインしていません。Tachyon to API のウィンドウ（状態ページ）で\
             ログインしてから、もう一度お試しください。",
            "Tachyon to API 没有登录 Tachyon。请在 Tachyon to API 窗口（状态页）登录后重试。",
        ],
    ),
    (
        "proxy_key",
        [
            "プロキシの API キーが正しくありません（Tachyon to API の設定にある API キー）。",
            "代理的 API 密钥不正确（Tachyon to API 设置里的 API 密钥）。",
        ],
    ),
    (
        "unreachable",
        [
            "Tachyon に接続できません（ネットワークまたは社内プロキシの問題）。しばらくしてからやり直してください。",
            "无法连接 Tachyon（网络或公司代理问题），请稍后重试。",
        ],
    ),
    ("credits", ["Tachyon の credits を使い切りました。", "Tachyon 的 credits 已用完。"]),
    ("usage_limit", ["Tachyon の利用上限に達しました。", "已达到 Tachyon 的使用上限。"]),
    (
        "rate_limit",
        [
            "Tachyon へのリクエストが多すぎます。しばらくしてからやり直してください。",
            "请求 Tachyon 过于频繁，请稍后重试。",
        ],
    ),
    (
        "server",
        [
            "Tachyon 側でエラーが発生しました。しばらくしてからやり直してください。",
            "Tachyon 服务端出错，请稍后重试。",
        ],
    ),
    ("rejected", ["Tachyon がリクエストを受け付けませんでした。", "Tachyon 拒绝了这个请求。"]),
];

static UI_LANGUAGE: Mutex<Option<&'static str>> = Mutex::new(None);

/// "auto" (the OS display language) or "ja", "zh", "en".
pub fn set_ui_language(value: &str) {
    *UI_LANGUAGE.lock().unwrap_or_else(|e| e.into_inner()) = Some(resolve_ui_language(value));
}

pub fn ui_language() -> &'static str {
    UI_LANGUAGE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(system_language)
}

fn resolve_ui_language(value: &str) -> &'static str {
    match value {
        "ja" => "ja",
        "zh" => "zh",
        "en" => "en",
        _ => system_language(),
    }
}

pub fn system_language() -> &'static str {
    language_of_locale(&sys_locale::get_locale().unwrap_or_default())
}

/// "ja-JP" -> "ja", "zh-Hans-CN" -> "zh", anything else -> "en".
fn language_of_locale(locale: &str) -> &'static str {
    let primary = locale.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    match primary.as_str() {
        "ja" => "ja",
        "zh" => "zh",
        _ => "en",
    }
}

/// The text for `key` in `lang` (None: the UI language), e.g. t("model.price", None, &[("price", "4")]).
pub fn t(key: &str, lang: Option<&str>, params: &[(&str, &str)]) -> String {
    let Some((_, texts)) = MESSAGES.iter().find(|(k, _)| *k == key) else {
        return key.to_string();
    };
    let index = match lang.unwrap_or_else(|| ui_language()) {
        "ja" => 0,
        "zh" => 1,
        _ => 2,
    };
    fill(texts[index], params)
}

pub(crate) fn fill(template: &str, params: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let Some(len) = rest[start..].find('}') else { break };
        let name = &rest[start + 1..start + len];
        out.push_str(&rest[..start]);
        match params.iter().find(|(n, _)| *n == name) {
            Some((_, value)) => out.push_str(value),
            None => out.push_str(&rest[start..=start + len]),
        }
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    out
}

/// A TachyonError's message for a client, in the UI language.
pub fn error_message(error: &TachyonError) -> String {
    localize(error, ui_language())
}

fn localize(error: &TachyonError, lang: &str) -> String {
    if error.kind == Some(ErrorKind::TooLong) {
        return error.message.clone(); // clients match the exact English wording
    }
    let index = match lang {
        "ja" => 0,
        "zh" => 1,
        _ => return error.message.clone(),
    };
    let kind = error_kind(error);
    let hint = ERRORS.iter().find(|(k, _)| *k == kind).map_or("", |(_, texts)| texts[index]);
    let detail = &error.message;
    if index == 0 { format!("{hint}（詳細：{detail}）") } else { format!("{hint}（详情：{detail}）") }
}

pub(crate) fn error_kind(error: &TachyonError) -> &'static str {
    match error.kind {
        Some(ErrorKind::Auth) => return "auth",
        Some(ErrorKind::SignedOut) => return "signed_out",
        Some(ErrorKind::ProxyKey) => return "proxy_key",
        Some(ErrorKind::Unreachable) => return "unreachable",
        Some(ErrorKind::TooLong) | None => {}
    }
    match error_code(&error.message) {
        Some("CREDIT_EXHAUSTED") => return "credits",
        Some("USER_USAGE_LIMIT_EXCEEDED" | "WORKSPACE_USAGE_LIMIT_EXCEEDED") => return "usage_limit",
        _ => {}
    }
    match error.status {
        401 => "auth",
        429 => "rate_limit",
        s if s >= 500 => "server",
        _ => "rejected",
    }
}

/// "Forbidden (errorCode=CREDIT_EXHAUSTED)" -> "CREDIT_EXHAUSTED".
pub fn error_code(message: &str) -> Option<&str> {
    let start = message.find("errorCode=")? + "errorCode=".len();
    let rest = &message[start..];
    let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

#[cfg(test)]
mod tests;
