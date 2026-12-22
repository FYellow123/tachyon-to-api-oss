//! The way out for the app's HTTP clients. reqwest finds a proxy in the environment (HTTPS_PROXY
//! and the like) and in the system's manual proxy setting, but not the one the system finds by
//! itself: automatic detection (WPAD) or a setup script (PAC), which is all some company PCs
//! have. The login window (WebView2, WebKit) follows those, so there the login itself worked and
//! the check after it timed out. Without proxy variables in the environment, the system is asked
//! (Windows, macOS).
//!
//! Claude Code and OpenCode find a proxy in their environment only. What the app's programs
//! (`claude install`) and a routed Claude Code are told is here too (proxy, for_clients).

use std::future::Future;
use std::time::{Duration, Instant};

use reqwest::{RequestBuilder, Response, Url};

/// The corporate proxy answers 407 (it wants NTLM, which reqwest cannot do) to new tunnels for a
/// stretch now and then, often right when the app starts: seconds to a minute and more. Such a
/// request is sent again after 1, 2, 3, 4, 5, 5… s (PROXY_RETRY_STEP caps the wait) until
/// PROXY_RETRY_FOR s have passed. The same times as the Tachyon client's own retries
/// (tachyon.rs send_retrying, which also retries other connection failures).
const PROXY_RETRY_FOR: u32 = 60;
const PROXY_RETRY_STEP: u32 = 5;

/// `send()` for the requests that leave through the corporate proxy: its 407s are waited out
/// (see PROXY_RETRY_FOR). Nothing has reached the server when the proxy refuses the tunnel, so
/// sending again never runs a request twice. Any other failure is returned at once.
pub trait ThroughProxy {
    fn send_through_proxy(self) -> impl Future<Output = reqwest::Result<Response>> + Send;
}

impl ThroughProxy for RequestBuilder {
    fn send_through_proxy(self) -> impl Future<Output = reqwest::Result<Response>> + Send {
        send_retrying(self, Duration::from_secs(1))
    }
}

/// `unit`: a second in the app, less in tests.
async fn send_retrying(mut request: RequestBuilder, unit: Duration) -> reqwest::Result<Response> {
    let started = Instant::now();
    let mut attempt = 0;
    loop {
        // A body that is a stream cannot be sent twice: such a request is sent once.
        let sent = Instant::now();
        let Some(again) = request.try_clone() else { return traced(request.send().await, sent) };
        match traced(request.send().await, sent) {
            Err(e) if proxy_refused(&e) && started.elapsed() < unit * PROXY_RETRY_FOR => {
                attempt += 1;
                if attempt == 1 {
                    // Not the whole address: it may carry a token.
                    let host = e.url().and_then(|url| url.host_str()).unwrap_or("?");
                    log::warn!("the proxy answers 407 for {host}; trying again for up to a minute");
                }
                tokio::time::sleep(unit * attempt.min(PROXY_RETRY_STEP)).await;
                request = again;
            }
            result => return result,
        }
    }
}

/// A line in the trace log for a request that was sent at `sent`: how it ended, where it went
/// and how long it took. The address without its query (tokens and signatures are there).
pub fn traced(result: reqwest::Result<Response>, sent: Instant) -> reqwest::Result<Response> {
    if log::log_enabled!(log::Level::Trace) {
        let took = sent.elapsed().as_millis();
        match &result {
            Ok(response) => log::trace!("HTTP {} {} ({took} ms)", response.status().as_u16(), without_query(response.url())),
            Err(e) => {
                let address = e.url().map(without_query).unwrap_or_default();
                // The error's own text names the whole address: only what is behind it.
                let mut why = Vec::new();
                let mut cause = std::error::Error::source(e);
                while let Some(inner) = cause {
                    why.push(inner.to_string());
                    cause = inner.source();
                }
                log::trace!("HTTP failed {address} ({took} ms): {}", why.join(": "));
            }
        }
    }
    result
}

fn without_query(url: &Url) -> String {
    let mut bare = url.clone();
    bare.set_query(None);
    bare.set_fragment(None);
    bare.to_string()
}

/// The proxy answered 407 when asked for the tunnel to the server.
pub fn proxy_refused(error: &reqwest::Error) -> bool {
    let mut source: Option<&dyn std::error::Error> = Some(error);
    while let Some(e) = source {
        if e.to_string().contains("proxy authorization required") {
            return error.is_connect();
        }
        source = e.source();
    }
    false
}

/// Where every reqwest client starts, the tests' too. reqwest comes without a TLS library of its
/// own (Cargo.toml) and panics when a client is built before one is installed, even a client
/// that only speaks plain HTTP: ring is installed here. clippy.toml keeps `reqwest::Client::new()`
/// and `builder()` out of the rest of the code.
#[allow(clippy::disallowed_methods)]
pub fn builder() -> reqwest::ClientBuilder {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        // Err: another thread was first.
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    reqwest::Client::builder()
}

/// Where every HTTP client of the app that goes out starts (the tests' clients talk to local
/// servers and use no proxy at all).
pub fn client() -> reqwest::ClientBuilder {
    let builder = builder();
    #[cfg(any(windows, target_os = "macos"))]
    let builder = if system::in_environment() { builder } else { builder.proxy(reqwest::Proxy::custom(system::proxy)) };
    builder
}

/// The proxy to name to an HTTP client that is not built here (the updater's): the one the
/// system finds for `url`. None: that client's own way (the environment, the manual setting)
/// is right.
pub fn proxy(url: &Url) -> Option<Url> {
    #[cfg(any(windows, target_os = "macos"))]
    if !system::in_environment() {
        return system::proxy(url).and_then(|proxy| proxy.parse().ok());
    }
    let _ = url;
    None
}

/// What a client is told for the requests it sends by itself (Claude Code's WebFetch, its
/// updates): it finds a proxy in its environment only, see routing/claude.rs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClientProxy {
    /// The proxy the system finds for the internet, while no environment names one (then the
    /// client has that one, or the user wants none).
    pub proxy: Option<String>,
    /// The environment's NO_PROXY values (comma lists), to keep with what is added to them.
    pub no_proxy: Vec<String>,
}

/// An address on the internet: the system's answer for it is the proxy a client is told (a
/// setup script can name one per address; the environment has room for one).
#[cfg(any(windows, target_os = "macos"))]
const OUTSIDE: &str = "https://claude.ai/";

/// See ClientProxy. Asks the system, which can take seconds: not for an async thread.
pub fn for_clients() -> ClientProxy {
    #[cfg(any(windows, target_os = "macos"))]
    let proxy = match PROXIES.iter().any(|name| !environment(name).is_empty()) {
        true => None,
        false => system::proxy(&OUTSIDE.parse().expect("a URL")),
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let proxy = None;
    ClientProxy { proxy, no_proxy: environment("NO_PROXY") }
}

/// The variables that name a proxy.
#[cfg(any(windows, target_os = "macos"))]
const PROXIES: [&str; 3] = ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"];

/// The values of an environment variable a new terminal may have: the app's own (in either
/// case) and, on Windows, what is saved for new processes (the app keeps the environment it
/// started with). What a shell's profile sets on a Mac is not seen.
pub(crate) fn environment(name: &str) -> Vec<String> {
    let mut values: Vec<String> = own_environment(name).collect();
    #[cfg(windows)]
    values.extend(windows::saved(name).into_iter().filter(|value| !value.trim().is_empty()));
    values.dedup();
    values
}

/// What the app's own environment has for a variable, under its name in capitals and in small
/// letters (the usual spelling on a Mac; reqwest reads both too).
fn own_environment(name: &str) -> impl Iterator<Item = String> {
    [name.to_string(), name.to_lowercase()].into_iter().filter_map(|name| std::env::var(name).ok()).filter(|value| !value.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::*;
    use crate::testing::refusing_proxy;

    fn through(proxy: &str) -> reqwest::Client {
        builder().proxy(reqwest::Proxy::all(proxy).unwrap()).build().unwrap()
    }

    #[tokio::test]
    async fn the_proxys_407s_are_waited_out() {
        let unit = Duration::from_millis(10);
        // Six 407s, then the proxy opens the tunnel: the request got through the proxy on its
        // seventh try (and fails there, at once: the tunnel leads nowhere).
        let (proxy, asked) = refusing_proxy(6).await;
        let error = send_retrying(through(&proxy).get("https://tachyon.invalid/x?token=secret"), unit).await.unwrap_err();
        assert!(!proxy_refused(&error), "{error:?}");
        assert_eq!(asked.load(Ordering::SeqCst), 7);

        // 407s that do not end: given up after 1+2+3+4+5+5... = 60 units.
        let (proxy, asked) = refusing_proxy(usize::MAX).await;
        let started = Instant::now();
        let error = send_retrying(through(&proxy).get("https://tachyon.invalid/"), unit).await.unwrap_err();
        assert!(proxy_refused(&error), "{error:?}");
        assert!(started.elapsed() >= unit * PROXY_RETRY_FOR, "{:?}", started.elapsed());
        let tries = asked.load(Ordering::SeqCst);
        assert!((8..=16).contains(&tries), "{tries}");
    }

    #[test]
    fn traced_addresses_have_no_query() {
        let url: Url = "https://files.example/upload/a.png?sig=secret&token=abc#part".parse().unwrap();
        assert_eq!(without_query(&url), "https://files.example/upload/a.png");
    }

    #[tokio::test]
    async fn other_failures_are_not_retried() {
        // Nothing listens there: no proxy's 407, so the one failure is the answer.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        drop(listener);
        let http = builder().no_proxy().build().unwrap();
        let started = Instant::now();
        let error = send_retrying(http.get(&url), Duration::from_secs(1)).await.unwrap_err();
        assert!(error.is_connect() && !proxy_refused(&error), "{error:?}");
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    }
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(windows, target_os = "macos"))]
mod system;
#[cfg(windows)]
mod windows;
