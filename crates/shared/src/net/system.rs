//! The proxy the operating system has for an address: asked of Windows (windows.rs) or macOS
//! (macos.rs), each answer kept for a while.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use reqwest::Url;

#[cfg(target_os = "macos")]
use super::macos as os;
#[cfg(windows)]
use super::windows as os;

/// How long an answer is used before the system is asked again (the PC may have moved to
/// another network; an answer takes the system a few milliseconds to seconds).
const KEEP: Duration = Duration::from_secs(120);

/// Per origin ("https://host"): when the system was asked, and the proxy (None: direct).
type Answers = HashMap<String, (Instant, Option<String>)>;

static ANSWERS: Mutex<Option<Answers>> = Mutex::new(None);

/// Proxy variables are set: reqwest's own handling stays as it is (they win over the system's
/// settings, as before).
pub fn in_environment() -> bool {
    super::PROXIES.iter().any(|name| super::own_environment(name).next().is_some())
}

/// The proxy for `url` as the system has it (see the platform's lookup). None: connect directly.
pub fn proxy(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    if local(host) {
        return None;
    }
    let origin = url.origin().ascii_serialization();
    let known = answers(|answers| answers.get(&origin).cloned());
    if let Some((at, proxy)) = &known
        && at.elapsed() < KEEP
    {
        return proxy.clone();
    }
    let started = Instant::now();
    let proxy = os::lookup(&origin, url.scheme());
    let before = known.and_then(|(_, proxy)| proxy);
    if proxy != before {
        let settings = os::SETTINGS;
        match &proxy {
            Some(proxy) => log::info!("{origin} goes through the proxy {proxy} ({settings}, asked in {} ms)", started.elapsed().as_millis()),
            None => log::info!("{origin} goes without a proxy now ({settings})"),
        }
    }
    answers(|answers| answers.insert(origin, (Instant::now(), proxy.clone())));
    proxy
}

fn answers<T>(with: impl FnOnce(&mut Answers) -> T) -> T {
    with(ANSWERS.lock().expect("proxy answers lock").get_or_insert_with(HashMap::new))
}

/// This PC itself: never through a proxy.
fn local(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pc_never_goes_through_a_proxy() {
        for url in ["http://127.0.0.1:8787/ping", "http://localhost:1420/", "http://[::1]:8787/", "http://LOCALHOST/"] {
            assert_eq!(proxy(&url.parse().unwrap()), None, "{url}");
        }
        assert!(!local("localhost.example") && !local("10.0.0.1") && !local("proxy01.example"));
    }
}
