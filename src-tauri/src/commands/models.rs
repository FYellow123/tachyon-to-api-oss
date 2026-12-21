//! The models' capacities on the settings page, and measuring a capacity.

use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::app::{App, Measured};
use crate::catalog::data::{self, Capacity};
use crate::catalog::{display_name, window_for};
use crate::measure;

/// A model's capacity in the settings (CapacityRow in src/api.ts).
#[derive(Serialize)]
pub struct CapacityRow {
    id: String,
    name: String,
    /// In effect (this computer's value if there is one).
    capacity: Capacity,
    /// What catalog/models.json says (or its default).
    file: Capacity,
    window: u64,
    usable: bool,
    free: bool,
    price: Option<f64>,
    /// Credits a measurement usually takes and at most; None: the price is not known yet.
    estimate: Option<(f64, f64)>,
}

/// The capacities on the settings page (Capacities in src/api.ts).
#[derive(Serialize)]
pub struct Capacities {
    /// Revision of the catalog/models.json in effect, and its date.
    revision: u64,
    updated: String,
    /// Fetched from the repository (else built in).
    remote: bool,
    models: Vec<CapacityRow>,
}

/// Every Tachyon chat model's capacity, for the settings page.
#[tauri::command]
pub async fn capacities(app: AppHandle) -> Capacities {
    let tachyon = app.state::<App>().proxy.tachyon();
    // Never logs in: the settings page asks again whenever the login's state changes, and a
    // login from here would change it (a login window and a notification, over and over).
    let ids = tachyon.chat_model_ids_without_login().await;
    let info = tachyon.model_details();
    let catalog = data::current();
    let models = ids
        .into_iter()
        .map(|id| {
            let record = info.get(&id);
            let free = record.is_some_and(|r| r["isFree"].as_bool().unwrap_or(false));
            let price = record.and_then(|r| r["pricePerThousandTokens"].as_f64());
            let capacity = catalog.capacity(&id);
            let (usual, most) = measure::estimate_tokens(&id, capacity.bytes);
            let estimate = if free { Some((0.0, 0.0)) } else { price.map(|p| (usual / 1000.0 * p, most / 1000.0 * p)) };
            CapacityRow {
                name: display_name(&id),
                file: catalog.file_capacity(&id),
                window: window_for(capacity.bytes),
                usable: catalog.usable(&id),
                capacity,
                free,
                price,
                estimate,
                id,
            }
        })
        .collect();
    Capacities { revision: catalog.revision(), updated: catalog.data().updated.clone(), remote: catalog.remote(), models }
}

/// Measure a model's capacity with real requests (they cost credits); saved as this computer's
/// value. Each probe arrives as a "measure" event.
#[tauri::command]
pub async fn measure_capacity(app: AppHandle, model: String) -> Result<Measured, crate::problem::Problem> {
    crate::app::measure_capacity(&app, model).await
}
