//! What the apps and the knowledge library have in common: the way out for HTTP clients (net),
//! errors for people to read (problem) in the UI language (lang), the clients' config files
//! (config_files) and where they are (clients), and writing files whole (atomic).
//!
//! The library is loaded into an app as a DLL with a copy of this crate of its own: what is kept
//! in statics here (the UI language, the proxies found) is there twice.

pub mod atomic;
pub mod clients;
pub mod config;
pub mod config_files;
pub mod json;
pub mod knowledge;
pub mod lang;
pub mod net;
pub mod no_proxy;
pub mod port;
pub mod problem;
pub mod requests;
pub mod running;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

/// An error and its sources: "error sending request: … : dns error: …".
pub fn error_chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// The SHA-256 of `parts`, one after another, in hex.
pub fn sha256_hex(parts: &[&[u8]]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}
