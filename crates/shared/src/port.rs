//! The apps' listening port: the first free one from the configured port on, recognising
//! another Tachyon proxy on a port, and checking an address before the settings page saves it.

use std::time::Duration;

use serde_json::Value;

use crate::problem::Problem;

/// Tachyon to API answers /ping with {"service": SERVICE}; its Python version answered the same, so each
/// recognises the other as a Tachyon proxy.
pub const SERVICE: &str = "tachyon-proxy";

/// Ports tried, from [server] port on.
const PORT_TRIES: u16 = 11;
/// Ports below this belong to system services: never probed (2026-11-06: the company's security
/// software ended the app when it tried port 135, Windows RPC). The settings page refuses them too.
pub const FIRST_USER_PORT: u16 = 1024;

pub struct Bound {
    pub listener: tokio::net::TcpListener,
    pub port: u16,
    /// A port taken by another Tachyon proxy (anything answering /ping with SERVICE).
    pub other_proxy: Option<u16>,
}

/// Listen on the first free port from `first` on.
pub async fn bind(host: &str, first: u16) -> Result<Bound, Problem> {
    let mut other_proxy = None;
    let last = first.saturating_add(PORT_TRIES - 1);
    for port in first..=last {
        match tokio::net::TcpListener::bind((host, port)).await {
            Ok(listener) => return Ok(Bound { listener, port, other_proxy }),
            Err(e) => {
                log::warn!("port {port} is not available ({e})");
                if other_proxy.is_none() && is_tachyon_proxy(host, port).await {
                    log::warn!("another Tachyon proxy is running on port {port}");
                    other_proxy = Some(port);
                }
            }
        }
    }
    Err(Problem::new("port.none_free").arg("first", first).arg("last", last).arg("host", host))
}

/// The port of a Tachyon proxy that runs where one with these settings listens: on `first`, or on
/// a later port when others were taken (as `bind` goes on). `own`: the port the asking app listens
/// on itself. Ports in `strangers` are not asked again: other programs that had them the last
/// time; those still there are kept in it. Quick where nothing runs: only ports in use are asked,
/// all at once.
pub async fn find_proxy(host: &str, first: u16, own: Option<u16>, strangers: &mut Vec<u16>) -> Option<u16> {
    let mut taken = Vec::new();
    for port in first..=first.saturating_add(PORT_TRIES - 1) {
        if Some(port) == own {
            continue;
        }
        match tokio::net::TcpListener::bind((host, port)).await {
            // Free: one that started after the others would be there.
            Ok(_) if own.is_none_or(|own| port > own) => break,
            Ok(_) => {}
            // (Windows denies a port that an exclusive listener has; see check_address.)
            Err(e) if matches!(e.kind(), std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied) => taken.push(port),
            Err(_) => return None, // no such address here now: nothing listens on it
        }
    }
    strangers.retain(|port| taken.contains(port));
    taken.retain(|port| !strangers.contains(port));
    let answers = futures_util::future::join_all(taken.iter().map(|&port| is_tachyon_proxy(host, port))).await;
    let found = taken.iter().zip(&answers).find(|(_, answer)| **answer).map(|(&port, _)| port);
    strangers.extend(taken.iter().zip(&answers).filter(|(_, answer)| !**answer).map(|(port, _)| port));
    found
}

/// Whether a Tachyon proxy answers /ping on that port.
pub async fn is_tachyon_proxy(host: &str, port: u16) -> bool {
    if port < FIRST_USER_PORT {
        return false; // a Tachyon proxy is never there, and asking a system service looks like a scan
    }
    let url = format!("{}/ping", url_of(host, port));
    let Ok(http) = crate::net::builder().no_proxy().timeout(Duration::from_secs(2)).build() else { return false };
    match http.get(url).send().await {
        Ok(response) => response.json::<Value>().await.is_ok_and(|v| v["service"] == SERVICE),
        Err(_) => false,
    }
}

/// What listening on `host:port` would meet; the settings page asks before a new proxy address is
/// saved (2026-11-06).
#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AddressCheck {
    /// The proxy can listen there.
    Free,
    /// Another program has the port: the proxy would take the next free one (see `bind`).
    Taken,
    /// Another Tachyon proxy has it: the next free port, and no routing until that one is closed.
    OtherProxy,
    /// This computer has no such address.
    NotHere { error: Problem },
    /// The host does not resolve, or listening failed some other way.
    Failed { error: Problem },
}

/// Tries to listen on `host:port`. `ours`: the port the proxy listens on now; a clash with it is
/// no clash, since moving to a new address stops the old listener.
pub async fn check_address(host: &str, port: u16, ours: Option<u16>) -> AddressCheck {
    use std::io::ErrorKind as Io;
    if port < FIRST_USER_PORT {
        return AddressCheck::Failed { error: Problem::new("port.system").arg("port", FIRST_USER_PORT) };
    }
    match tokio::net::TcpListener::bind((host, port)).await {
        Ok(_) => AddressCheck::Free,
        Err(e) => match e.kind() {
            Io::AddrNotAvailable => AddressCheck::NotHere { error: Problem::error(e) },
            // Windows answers "access denied" for ports in use by an exclusive listener or reserved.
            Io::AddrInUse | Io::PermissionDenied if ours == Some(port) => AddressCheck::Free,
            Io::AddrInUse | Io::PermissionDenied => {
                if is_tachyon_proxy(host, port).await { AddressCheck::OtherProxy } else { AddressCheck::Taken }
            }
            _ => AddressCheck::Failed { error: Problem::error(e) },
        },
    }
}

/// The address clients on this computer use for what listens on `host` and `port`.
pub fn url_of(host: &str, port: u16) -> String {
    let host = if ["0.0.0.0", "::", ""].contains(&host) { "127.0.0.1" } else { host };
    format!("http://{host}:{port}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn a_proxy_is_found_beside_the_own_port() {
        let server = MockServer::start().await;
        let port = server.address().port();
        let mut strangers = Vec::new();
        assert_eq!(find_proxy("127.0.0.1", port, None, &mut strangers).await, None); // no answer to /ping
        assert!(strangers.contains(&port));
        let ping = ResponseTemplate::new(200).set_body_json(serde_json::json!({"service": SERVICE}));
        Mock::given(path("/ping")).respond_with(ping).mount(&server).await;
        assert_eq!(find_proxy("127.0.0.1", port, None, &mut strangers).await, None); // known as a stranger
        assert_eq!(find_proxy("127.0.0.1", port, None, &mut Vec::new()).await, Some(port));
        assert_eq!(find_proxy("127.0.0.1", port, Some(port), &mut Vec::new()).await, None); // the app itself
        // An address this computer does not have (another network): known at once.
        let asked = std::time::Instant::now();
        assert_eq!(find_proxy("192.0.2.1", port, None, &mut Vec::new()).await, None);
        assert!(asked.elapsed() < Duration::from_secs(1));
    }
}
