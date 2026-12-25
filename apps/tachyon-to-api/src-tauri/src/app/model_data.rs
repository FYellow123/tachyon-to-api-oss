//! Model facts (catalog/data.rs): the copy of catalog/models.json fetched from the repository,
//! the user's own capacities, and measuring a capacity from the settings (measure.rs).

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use super::account::refresh_choices;
use super::switches::refresh_routing;
use super::{note, App};
use crate::net::ThroughProxy;
use crate::catalog::{self, data};
use crate::config::Config;
use crate::measure::{self, Verdict};
use crate::problem::Problem;
use crate::routing::Force;
use crate::status::Level;
use crate::update;

const FETCH_EVERY: Duration = Duration::from_secs(24 * 3600);
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);
/// GitHub's API turns a request without a User-Agent away (403), and reqwest sends none.
const USER_AGENT: &str = concat!("tachyon-to-api/", env!("CARGO_PKG_VERSION"));

fn catalog_client(builder: reqwest::ClientBuilder) -> reqwest::Result<reqwest::Client> {
    builder.user_agent(USER_AGENT).timeout(FETCH_TIMEOUT).build()
}

/// At setup: the user's capacities, and the copy fetched last time if it is newer than the one
/// built in.
pub(super) fn load_catalog(cache: &Path, cfg: &Config) {
    data::set_overrides(cfg.models.capacity.clone());
    let Ok(text) = std::fs::read_to_string(cache) else { return };
    match data::ModelData::parse(&text) {
        Ok(copy) => {
            let revision = copy.revision;
            if data::adopt(copy) {
                log::info!("model catalog: using revision {revision} fetched earlier");
            }
        }
        Err(e) => log::warn!("ignoring the saved model catalog {} ({e})", cache.display()),
    }
}

/// At startup and every 24 hours.
pub(super) async fn catalog_loop(app: AppHandle) {
    loop {
        if !app.state::<App>().running() {
            return;
        }
        fetch_catalog(&app).await;
        tokio::time::sleep(FETCH_EVERY).await;
    }
}

/// Fetch catalog/models.json from the repositories (where updates come from, in the same order:
/// the next one is asked when one fails or has nothing newer); a newer revision is used right
/// away: the default model choices and the routed clients follow it.
pub(super) async fn fetch_catalog(app: &AppHandle) {
    let state = app.state::<App>();
    let sources = catalog_sources();
    if sources.is_empty() {
        return; // a development build: the built-in file stands
    }
    let Ok(http) = catalog_client(crate::net::client()) else { return };
    for source in &sources {
        let (text, copy) = match fetch_one(&http, source).await {
            Ok(fetched) => fetched,
            Err(e) => {
                log::warn!("cannot fetch the model catalog from {} ({e})", source.name);
                continue;
            }
        };
        let revision = copy.revision;
        if !data::adopt(copy) {
            continue; // not newer than what the app has
        }
        if let Err(e) = std::fs::write(&state.paths.model_catalog, &text) {
            log::warn!("cannot save the model catalog to {} ({e})", state.paths.model_catalog.display());
        }
        let text = format!("model catalog updated to revision {revision}");
        note(app, Level::Info, "catalog_updated", &[("revision", &revision.to_string())], text);
        refresh_choices(app, &state.proxy.tachyon()).await;
        refresh_routing(app, Force::NONE).await;
        return;
    }
}

/// Testing: a catalog URL used instead of the repositories, without credentials.
const CATALOG_ENV: &str = "TACHYON_MODEL_CATALOG";

/// Where catalog/models.json is fetched from: the same repositories as updates, in the same
/// order. A development build uses the file it was built with (fetching only with the test override).
fn catalog_sources() -> Vec<update::Source> {
    if let Ok(url) = std::env::var(CATALOG_ENV) {
        return vec![update::Source { name: "test", url, headers: Vec::new() }];
    }
    if cfg!(debug_assertions) {
        return Vec::new();
    }
    update::repository_files("catalog/models.json", "catalog/models.json")
}

async fn fetch_one(http: &reqwest::Client, source: &update::Source) -> Result<(String, data::ModelData), String> {
    let mut request = http.get(&source.url);
    for (name, value) in &source.headers {
        request = request.header(*name, value);
    }
    let response = request.send_through_proxy().await.map_err(|e| e.to_string())?;
    let status = response.status();
    let text = response.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("HTTP {status}"));
    }
    let copy = data::ModelData::parse(&text)?;
    Ok((text, copy))
}

/// The user's capacities changed (settings saved).
pub(super) async fn capacities_changed(app: &AppHandle, cfg: &Config) {
    if data::set_overrides(cfg.models.capacity.clone()) {
        refresh_routing(app, Force::NONE).await;
    }
}

/// What a measurement found (Measured in src/api.ts).
#[derive(Debug, Serialize)]
pub(crate) struct Measured {
    model: String,
    /// Bytes; now this computer's value for the model.
    capacity: usize,
    /// The smallest size that was cut (None: even the largest probe came through).
    cut: Option<usize>,
    probes: usize,
    /// "YYYY-MM-DD".
    measured: String,
}

/// One probe of a measurement, sent to the window as a "measure" event (MeasureStep in src/api.ts).
#[derive(Debug, Clone, Serialize)]
struct Step {
    model: String,
    step: usize,
    bytes: usize,
    verdict: Option<Verdict>,
    error: Option<Problem>,
}

/// Measure a model's capacity (one measurement at a time) and keep it as this computer's value.
pub(crate) async fn measure_capacity(app: &AppHandle, model: String) -> Result<Measured, Problem> {
    let state = app.state::<App>();
    let Ok(_measuring) = state.measuring.try_lock() else {
        return Err(Problem::new("measure.running"));
    };
    state.ensure_running()?;
    let tachyon = state.proxy.tachyon();
    if tachyon.is_signed_out() {
        return Err(Problem::new("measure.logged_out"));
    }
    let start = catalog::capacity_bytes(&model);
    let effort = catalog::supported_efforts(&model).first().copied(); // the cheapest tier
    let namespaces = state.cfg().tachyon.tool_namespaces.clone();
    log::info!("measuring the capacity of {model}, starting at {start} bytes");
    let steps = Arc::new(AtomicUsize::new(0));
    let found = measure::search(start, |size| {
        let (tachyon, model, namespaces, app, steps) =
            (tachyon.clone(), model.clone(), namespaces.clone(), app.clone(), steps.clone());
        async move {
            let step = steps.fetch_add(1, Ordering::SeqCst) + 1;
            let probe = measure::build_probe(&model, size);
            let payload = crate::tachyon::message_body(probe.text.clone(), &model, effort, &namespaces);
            let result = measure::ask(&tachyon, &payload).await.map(|reply| measure::judge(&reply, &probe.codes));
            let (verdict, error) = match &result {
                Ok(verdict) => (Some(*verdict), None),
                Err(e) => (None, Some(e.problem())),
            };
            log::info!("capacity probe {step} of {model}: {size} bytes -> {}", error.as_ref().map_or_else(|| format!("{verdict:?}"), |e| format!("error: {e}")));
            let _ = app.emit("measure", Step { model, step, bytes: size, verdict, error });
            result.map_err(|e| e.problem())
        }
    })
    .await
    .inspect_err(|e| log::warn!("measuring the capacity of {model} failed: {e}"))?;
    keep_capacity(app, &model, found.capacity).await?;
    let (bytes, probes) = (found.capacity.to_string(), found.probes.to_string());
    let text = format!("{model} keeps {bytes} bytes intact ({probes} probes); saved as this computer's value");
    note(app, Level::Info, "capacity_measured", &[("model", &model), ("bytes", &bytes)], text);
    let measured = chrono::Local::now().format("%Y-%m-%d").to_string();
    Ok(Measured { model, capacity: found.capacity, cut: found.cut, probes: found.probes, measured })
}

/// Save a measured capacity in [models] capacity and apply it.
async fn keep_capacity(app: &AppHandle, model: &str, bytes: usize) -> Result<(), Problem> {
    let state = app.state::<App>();
    let cfg = {
        let _settings = state.settings.lock().await;
        state.update_cfg(|cfg| {
            cfg.models.capacity.insert(model.to_string(), bytes);
        })?
    };
    capacities_changed(app, &cfg).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn source(server: &MockServer, file: &str) -> update::Source {
        update::Source {
            name: "test",
            url: format!("{}/{file}", server.uri()),
            headers: vec![("Authorization", "Bearer t".into())],
        }
    }

    #[tokio::test]
    async fn the_catalog_is_fetched_with_the_source_headers_and_checked() {
        let server = MockServer::start().await;
        let good = r#"{"format": 1, "revision": 7, "default_capacity": 1000000, "models": {"X": {"capacity": 500000}}}"#;
        // Without the User-Agent, GitHub answers 403: here the request would match nothing (404).
        Mock::given(method("GET")).and(path("/good.json")).and(header("Authorization", "Bearer t"))
            .and(header("User-Agent", USER_AGENT))
            .respond_with(ResponseTemplate::new(200).set_body_string(good)).mount(&server).await;
        Mock::given(method("GET")).and(path("/old-format.json"))
            .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"format": 9, "revision": 8, "default_capacity": 1000000}"#))
            .mount(&server).await;
        let http = catalog_client(crate::net::builder().no_proxy()).unwrap();

        let (text, copy) = fetch_one(&http, &source(&server, "good.json")).await.unwrap();
        assert_eq!((text.as_str(), copy.revision), (good, 7));
        assert!(fetch_one(&http, &source(&server, "old-format.json")).await.unwrap_err().contains("format 9"));
        assert!(fetch_one(&http, &source(&server, "missing.json")).await.unwrap_err().contains("404"));
    }
}
