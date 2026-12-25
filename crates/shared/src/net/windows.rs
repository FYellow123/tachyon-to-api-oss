//! The proxy Windows has for an address: what it finds by itself ("Automatically detect
//! settings", a setup script), else the manual setting.

use hyper_util::client::proxy::matcher::Matcher;

/// Whose settings an answer is from, for the log.
pub const SETTINGS: &str = "Windows' proxy settings";

/// An environment variable as saved for new processes: the user's, the machine's.
pub fn saved(name: &str) -> Vec<String> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
    use winreg::RegKey;

    let user = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", KEY_READ);
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment", KEY_READ);
    [user, machine].into_iter().flatten().filter_map(|key| key.get_value::<String, _>(name).ok()).collect()
}

/// The proxy for the origin ("https://host", of `scheme`) as Windows has it: found
/// automatically (WPAD / PAC), else the manual setting the way reqwest reads it. None: connect
/// directly.
pub fn lookup(origin: &str, scheme: &str) -> Option<String> {
    match automatic(&format!("{origin}/"), scheme) {
        Automatic::Proxy(proxy) => Some(proxy),
        Automatic::Direct => None,
        Automatic::Unknown => manual(origin),
    }
}

/// The manual proxy setting (Internet Options), read the way reqwest reads it.
fn manual(origin: &str) -> Option<String> {
    let uri: http::Uri = origin.parse().ok()?;
    Some(Matcher::from_system().intercept(&uri)?.uri().to_string())
}

enum Automatic {
    Proxy(String),
    Direct,
    /// Not switched on, or it did not work (no WPAD in this network, the script cannot be
    /// loaded): the manual setting counts, as it does for Windows.
    Unknown,
}

/// What "Automatically detect settings" and the setup script say for `url`, asked of WinHTTP.
fn automatic(url: &str, scheme: &str) -> Automatic {
    use windows_sys::Win32::Foundation::{GetLastError, GlobalFree};
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpGetIEProxyConfigForCurrentUser, WinHttpGetProxyForUrl, WinHttpOpen,
        ERROR_WINHTTP_LOGIN_FAILURE, WINHTTP_ACCESS_TYPE_NAMED_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
        WINHTTP_AUTOPROXY_AUTO_DETECT, WINHTTP_AUTOPROXY_CONFIG_URL, WINHTTP_AUTOPROXY_OPTIONS,
        WINHTTP_AUTO_DETECT_TYPE_DHCP, WINHTTP_AUTO_DETECT_TYPE_DNS_A, WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WINHTTP_PROXY_INFO,
    };

    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // SAFETY: plain WinHTTP calls on structs and strings that live through them; every
    // string WinHTTP hands out is freed once (GlobalFree takes null), the session is closed.
    unsafe {
        let mut settings = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
        if WinHttpGetIEProxyConfigForCurrentUser(&mut settings) == 0 {
            return Automatic::Unknown;
        }
        GlobalFree(settings.lpszProxy.cast());
        GlobalFree(settings.lpszProxyBypass.cast());
        let script = settings.lpszAutoConfigUrl;
        if settings.fAutoDetect == 0 && script.is_null() {
            return Automatic::Unknown;
        }
        let session = WinHttpOpen(wide("tachyon-to-api").as_ptr(), WINHTTP_ACCESS_TYPE_NO_PROXY, std::ptr::null(), std::ptr::null(), 0);
        if session.is_null() {
            GlobalFree(script.cast());
            return Automatic::Unknown;
        }
        // Both switched on: WinHTTP detects first and takes the script when that finds nothing.
        let mut options = WINHTTP_AUTOPROXY_OPTIONS::default();
        if settings.fAutoDetect != 0 {
            options.dwFlags |= WINHTTP_AUTOPROXY_AUTO_DETECT;
            options.dwAutoDetectFlags = WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A;
        }
        if !script.is_null() {
            options.dwFlags |= WINHTTP_AUTOPROXY_CONFIG_URL;
            options.lpszAutoConfigUrl = script;
        }
        let url = wide(url);
        let mut found = WINHTTP_PROXY_INFO::default();
        let mut answered = WinHttpGetProxyForUrl(session, url.as_ptr(), &mut options, &mut found) != 0;
        if !answered && GetLastError() == ERROR_WINHTTP_LOGIN_FAILURE {
            // The script's server wants the Windows account: only now, as WinHTTP's manual says.
            options.fAutoLogonIfChallenged = 1;
            answered = WinHttpGetProxyForUrl(session, url.as_ptr(), &mut options, &mut found) != 0;
        }
        WinHttpCloseHandle(session);
        GlobalFree(script.cast());
        if !answered {
            return Automatic::Unknown;
        }
        // WinHTTP's strings end with a zero.
        let proxies = match found.lpszProxy.is_null() {
            true => String::new(),
            false => String::from_utf16_lossy(windows_core::PCWSTR(found.lpszProxy).as_wide()),
        };
        GlobalFree(found.lpszProxy.cast());
        GlobalFree(found.lpszProxyBypass.cast());
        if found.dwAccessType != WINHTTP_ACCESS_TYPE_NAMED_PROXY {
            return Automatic::Direct;
        }
        match first(&proxies, scheme) {
            Some(proxy) => Automatic::Proxy(proxy),
            None => Automatic::Unknown,
        }
    }
}

/// The first proxy for `scheme` in WinHTTP's list, as a URL. The entries are "host:port",
/// separated by ";" or spaces; "https=host:port" is for that scheme only.
fn first(proxies: &str, scheme: &str) -> Option<String> {
    proxies.split(|c: char| c == ';' || c.is_whitespace()).filter(|entry| !entry.is_empty()).find_map(|entry| {
        let address = match entry.split_once('=') {
            Some((only, address)) if only.eq_ignore_ascii_case(scheme) => address,
            Some(_) => return None,
            None => entry,
        };
        Some(if address.contains("://") { address.to_string() } else { format!("http://{address}") })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_proxy_of_winhttps_list() {
        assert_eq!(first("proxy01.example:8080", "https").as_deref(), Some("http://proxy01.example:8080"));
        assert_eq!(first("a.example:8080;b.example:8080", "https").as_deref(), Some("http://a.example:8080"));
        assert_eq!(first(" a.example:8080  b.example:8080", "http").as_deref(), Some("http://a.example:8080"));
        assert_eq!(first("http=a.example:80;https=b.example:443", "https").as_deref(), Some("http://b.example:443"));
        assert_eq!(first("HTTP=a.example:80;c.example:8080", "https").as_deref(), Some("http://c.example:8080"));
        assert_eq!(first("http://a.example:8080", "https").as_deref(), Some("http://a.example:8080"));
        assert_eq!(first("socks=a.example:1080", "https"), None);
        assert_eq!(first("", "https"), None);
    }

    #[test]
    fn reads_the_environment_saved_for_new_processes() {
        assert!(!saved("Path").is_empty()); // the machine always has one
        assert!(saved("TTA_NO_SUCH_VARIABLE").is_empty());
    }
}
