//! The tray icon: a status dot on the app icon, a tooltip with the overview, and a menu with the
//! routing switches, the default model, the main window and quit (logging in again is only in
//! the main window).

use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::app::{force_tray_update, install_update, request_exit, set_default_model, set_master, set_routing, show_main, App};
use crate::i18n::t;
use crate::routing::Client;
use crate::status::{Health, ModelChoice, Status, Switches};
use crate::update::UpdateState;

#[cfg(windows)]
mod promote;

pub const ID: &str = "main";
const ICON: &[u8] = include_bytes!("../icons/32x32.png");

/// What the tray shows; it is rebuilt only when this changes.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    language: &'static str,
    health: Health,
    url: Option<String>,
    master: bool,
    switches: Switches,
    routed: Switches,
    /// Claude Code's routing waits for this many of its sessions to end.
    waiting: Option<usize>,
    /// The clients that are installed (the others cannot be routed).
    installed: Switches,
    blocked: bool,
    default_model: String,
    choices: Vec<ModelChoice>,
    quitting: Option<usize>,
    /// The version of a downloaded update.
    update: Option<String>,
}

impl View {
    pub fn of(status: &Status) -> Self {
        Self {
            language: status.language,
            health: status.health,
            url: status.url.clone(),
            master: status.master,
            switches: status.switches,
            routed: status.routed,
            waiting: status.waiting,
            installed: Switches::of(|client| status.clients.get(client).installed()),
            blocked: status.blocked_by.is_some(),
            default_model: status.default_model.clone(),
            choices: status.model_choices.clone(),
            quitting: status.quitting,
            update: match &status.update {
                UpdateState::Ready { version } => Some(version.clone()),
                _ => None,
            },
        }
    }
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    TrayIconBuilder::with_id(ID)
        .icon(icon(Health::RoutingOff))
        .tooltip("Tachyon to API")
        // Windows: the left click opens the window, the right click the menu; macOS: the menu.
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| on_tray_menu(app, event.id().as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    #[cfg(windows)]
    promote::once();
    Ok(())
}

/// Show `view` (the caller checked that it changed).
pub fn update(app: &AppHandle, view: &View) {
    let Some(tray) = app.tray_by_id(ID) else { return };
    let _ = tray.set_icon(Some(icon(view.health)));
    let _ = tray.set_tooltip(Some(tooltip(view)));
    match menu(app, view) {
        Ok(menu) => {
            let _ = tray.set_menu(Some(menu));
        }
        Err(e) => log::warn!("cannot build the tray menu: {e}"),
    }
}

fn health_text(view: &View) -> String {
    let key = match view.health {
        Health::Ok => "tray.health.ok",
        Health::RoutingOff if !view.master => "tray.health.paused",
        Health::RoutingOff => "tray.health.routing_off",
        Health::Login => "tray.health.login",
        Health::Error => "tray.health.error",
        Health::Knowledge => "tray.health.knowledge",
    };
    t(key, Some(view.language), &[])
}

fn proxy_text(view: &View) -> String {
    let lang = Some(view.language);
    match &view.url {
        Some(url) => t("tray.proxy", lang, &[("url", url)]),
        None => t("tray.proxy_off", lang, &[]),
    }
}

fn tooltip(view: &View) -> String {
    let lang = Some(view.language);
    let mut lines = vec![format!("Tachyon to API — {}", health_text(view)), proxy_text(view)];
    for client in Client::ALL {
        let waiting = view.waiting.filter(|_| client == Client::ClaudeCode).map(|sessions| sessions.to_string());
        let key = if view.routed.get(client) {
            "tray.client_on"
        } else if waiting.is_some() {
            "tray.client_waiting"
        } else if view.installed.get(client) {
            "tray.client_off"
        } else {
            "tray.client_missing"
        };
        lines.push(t(key, lang, &[("client", client.label()), ("sessions", waiting.as_deref().unwrap_or_default())]));
    }
    lines.join("\n")
}

/// "CLAUDE_OPUS" -> "Opus".
fn family_name(family: &str) -> String {
    let name = family.trim_start_matches("CLAUDE_").to_lowercase();
    let mut chars = name.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn menu(app: &AppHandle, view: &View) -> tauri::Result<Menu<Wry>> {
    let lang = Some(view.language);
    let menu = Menu::new(app)?;
    let title = format!("Tachyon to API — {}", health_text(view));
    menu.append(&MenuItem::with_id(app, "title", title, false, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "proxy", proxy_text(view), false, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "open", t("tray.open", lang, &[]), true, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;

    let quitting = view.quitting.is_some();
    // A switch that is off cannot be turned on while another proxy blocks routing.
    let enabled = !quitting && (view.master || !view.blocked);
    menu.append(&CheckMenuItem::with_id(app, "master", t("tray.master", lang, &[]), enabled, view.master, None::<&str>)?)?;
    for client in Client::ALL {
        let on = view.switches.get(client);
        let installed = view.installed.get(client);
        let key = if installed { "tray.routing" } else { "tray.routing_missing" };
        let text = t(key, lang, &[("client", client.label())]);
        // Greyed out while the master switch pauses routing (they keep their state), and while
        // the client is not installed (the main window installs it).
        let enabled = !quitting && view.master && installed && (on || !view.blocked);
        let id = format!("route:{}", client.id());
        menu.append(&CheckMenuItem::with_id(app, id, text, enabled, on, None::<&str>)?)?;
    }

    let models = Submenu::with_id(app, "models", t("tray.default_model", lang, &[]), !view.choices.is_empty())?;
    for (i, choice) in view.choices.iter().enumerate() {
        let text = match &choice.family {
            Some(family) => t("tray.latest", lang, &[("family", &family_name(family)), ("model", &choice.label)]),
            None => choice.label.clone(),
        };
        let checked = choice.id == view.default_model;
        models.append(&CheckMenuItem::with_id(app, format!("model:{}", choice.id), text, true, checked, None::<&str>)?)?;
        if choice.family.is_some() && view.choices.get(i + 1).is_some_and(|next| next.family.is_none()) {
            models.append(&PredefinedMenuItem::separator(app)?)?;
        }
    }
    menu.append(&models)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;

    // A downloaded update: without this it is installed when the app is quit.
    if let Some(version) = view.update.as_ref().filter(|_| !quitting) {
        let text = t("tray.install_update", lang, &[("version", version)]);
        menu.append(&MenuItem::with_id(app, "install_update", text, true, None::<&str>)?)?;
    }
    let quit = match view.quitting {
        Some(count) if count > 0 => t("tray.quit_now", lang, &[("count", &count.to_string())]),
        _ => t("tray.quit", lang, &[]),
    };
    menu.append(&MenuItem::with_id(app, "quit", quit, true, None::<&str>)?)?;
    Ok(menu)
}

fn dot_color(health: Health) -> [u8; 3] {
    match health {
        Health::Ok => [0x2f, 0x9e, 0x44],
        Health::RoutingOff => [0x86, 0x8e, 0x96],
        Health::Login | Health::Knowledge => [0xf0, 0x8c, 0x00],
        Health::Error => [0xe0, 0x31, 0x31],
    }
}

/// The app icon with a status dot in its lower right corner.
pub fn icon(health: Health) -> Image<'static> {
    let base = Image::from_bytes(ICON).expect("the bundled icon is a PNG");
    let (width, height) = (base.width(), base.height());
    let mut rgba = base.rgba().to_vec();
    let radius = width as f32 * 0.24;
    let (cx, cy) = (width as f32 - radius - 0.5, height as f32 - radius - 0.5);
    for y in 0..height {
        for x in 0..width {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let pixel = &mut rgba[((y * width + x) * 4) as usize..][..4];
            // A light ring keeps the dot visible on any icon colour, then the dot itself.
            over(pixel, [255, 255, 255], (radius + 1.5 - d).clamp(0.0, 1.0));
            over(pixel, dot_color(health), (radius - d).clamp(0.0, 1.0));
        }
    }
    Image::new_owned(rgba, width, height)
}

/// Paint `color` with opacity `alpha` over a straight-alpha RGBA pixel.
fn over(pixel: &mut [u8], color: [u8; 3], alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let below = pixel[3] as f32 / 255.0;
    let out = alpha + below * (1.0 - alpha);
    for (channel, value) in pixel.iter_mut().zip(color).take(3) {
        *channel = ((value as f32 * alpha + *channel as f32 * below * (1.0 - alpha)) / out).round() as u8;
    }
    pixel[3] = (out * 255.0).round() as u8;
}

fn on_tray_menu(app: &AppHandle, id: &str) {
    if id == "open" {
        show_main(app);
    } else if id == "quit" {
        request_exit(app);
    } else if id == "install_update" {
        if let Err(e) = install_update(app) {
            log::warn!("cannot install the update: {e}");
        }
    } else if id == "master" {
        let enabled = !app.state::<App>().status().master;
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let _ = set_master(&handle, enabled).await;
            force_tray_update(&handle);
        });
    } else if let Some(client) = id.strip_prefix("route:").and_then(Client::from_id) {
        let enabled = !app.state::<App>().status().switches.get(client);
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            // Failures are in the recent events; the menu shows the real state again.
            let _ = set_routing(&handle, client, enabled).await;
            force_tray_update(&handle);
        });
    } else if let Some(model) = id.strip_prefix("model:") {
        let (handle, model) = (app.clone(), model.to_string());
        tauri::async_runtime::spawn(async move {
            if let Err(e) = set_default_model(&handle, model).await {
                log::warn!("cannot change the default model: {e}");
            }
            force_tray_update(&handle);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dot_shows_the_health() {
        for health in [Health::Ok, Health::RoutingOff, Health::Login, Health::Error, Health::Knowledge] {
            let image = icon(health);
            let (w, h) = (image.width(), image.height());
            let radius = w as f32 * 0.24;
            let (x, y) = ((w as f32 - radius) as u32, (h as f32 - radius) as u32);
            let i = ((y * w + x) * 4) as usize;
            assert_eq!(&image.rgba()[i..i + 4], [dot_color(health).as_slice(), &[255]].concat(), "{health:?}");
            assert_eq!(&image.rgba()[..4], &Image::from_bytes(ICON).unwrap().rgba()[..4]); // the rest is untouched
        }
    }

    #[test]
    fn over_blends_onto_transparent_and_opaque_pixels() {
        let mut clear = [10, 20, 30, 0];
        over(&mut clear, [200, 100, 0], 0.5);
        assert_eq!(clear, [200, 100, 0, 128]);
        let mut white = [255, 255, 255, 255];
        over(&mut white, [0, 0, 0], 0.5);
        assert_eq!(white, [128, 128, 128, 255]);
    }

    #[test]
    fn family_names() {
        assert_eq!(family_name("CLAUDE_OPUS"), "Opus");
        assert_eq!(family_name("CLAUDE_HAIKU"), "Haiku");
    }
}
