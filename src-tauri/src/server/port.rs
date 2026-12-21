//! The proxy's listening port: the first free one from the configured port on, recognising
//! another Tachyon proxy on a port, and checking an address before the settings page saves it.

use std::time::Duration;

use serde_json::Value;

use super::SERVICE;
use crate::problem::Problem;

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

/// Whether a Tachyon proxy answers /ping on that port.
pub async fn is_tachyon_proxy(host: &str, port: u16) -> bool {
    if port < FIRST_USER_PORT {
        return false; // a Tachyon proxy is never there, and asking a system service looks like a scan
    }
    let url = format!("{}/ping", crate::routing::proxy_url(host, port));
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
