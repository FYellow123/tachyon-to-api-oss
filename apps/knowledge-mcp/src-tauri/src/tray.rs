//! The tray icon: a status dot on the app icon, a tooltip, and a menu with the MCP switch, the
//! main window and quit.

use app_desktop::window::show_main;
use app_shared::knowledge::protocol::Command;
use serde_json::Value;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::app::{install_update, redraw_tray, request_exit, App};
use crate::status::{Health, Status};
use crate::text::t;
use crate::update::UpdateState;

pub const ID: &str = "main";
const ICON: &[u8] = include_bytes!("../icons/32x32.png");

/// What the tray shows; it is rebuilt only when this changes.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    language: &'static str,
    health: Health,
    url: Option<String>,
    mcp: bool,
    quitting: bool,
    /// The version of a downloaded update.
    update: Option<String>,
}

impl View {
    pub fn of(status: &Status) -> Self {
        Self {
            language: status.language,
            health: status.health,
            url: status.url.clone(),
            mcp: status.knowledge.mcp,
            quitting: status.quitting.is_some(),
            update: match &status.update {
                UpdateState::Ready { version } => Some(version.clone()),
                _ => None,
            },
        }
    }
}

fn color(health: Health) -> [u8; 3] {
    match health {
        Health::Ok => [0x2f, 0x9e, 0x44],
        Health::McpOff => [0x86, 0x8e, 0x96],
        Health::Knowledge => [0xf0, 0x8c, 0x00],
        Health::Error => [0xe0, 0x31, 0x31],
    }
}

fn title(view: &View) -> String {
    let health = match view.health {
        Health::Ok => "health.ok",
        Health::McpOff => "health.mcp_off",
        Health::Knowledge => "health.knowledge",
        Health::Error => "health.error",
    };
    format!("{} — {}", app_desktop::about().title, t(health, &[]))
}

fn address(view: &View) -> String {
    view.url.as_ref().map_or_else(|| t("no_address", &[]), |url| t("address", &[("url", url)]))
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    TrayIconBuilder::with_id(ID)
        .icon(app_desktop::tray::dotted(ICON, color(Health::McpOff)))
        .tooltip(app_desktop::about().title)
        // Windows: the left click opens the window, the right click the menu; macOS: the menu.
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| on_menu(app, event.id().as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    #[cfg(windows)]
    app_desktop::promote::once();
    Ok(())
}

pub fn update(app: &AppHandle, view: &View) {
    let Some(tray) = app.tray_by_id(ID) else { return };
    let _ = tray.set_icon(Some(app_desktop::tray::dotted(ICON, color(view.health))));
    let _ = tray.set_tooltip(Some(format!("{}\n{}", title(view), address(view))));
    match menu(app, view) {
        Ok(menu) => {
            let _ = tray.set_menu(Some(menu));
        }
        Err(e) => log::warn!("cannot build the tray menu: {e}"),
    }
}

fn menu(app: &AppHandle, view: &View) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    let item = |id: &str, text: String, enabled: bool| MenuItem::with_id(app, id, text, enabled, None::<&str>);
    menu.append(&item("title", title(view), false)?)?;
    menu.append(&item("address", address(view), false)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&item("open", t("open", &[]), true)?)?;
    menu.append(&CheckMenuItem::with_id(app, "mcp", t("mcp", &[]), !view.quitting, view.mcp, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    // A downloaded update: without this it is installed when the app is quit.
    if let Some(version) = view.update.as_ref().filter(|_| !view.quitting) {
        menu.append(&item("install_update", t("install_update", &[("version", version)]), true)?)?;
    }
    menu.append(&item("quit", t("quit", &[]), !view.quitting)?)?;
    Ok(menu)
}

fn on_menu(app: &AppHandle, id: &str) {
    match id {
        "open" => show_main(app),
        "quit" => request_exit(app),
        "install_update" => {
            if let Err(e) = install_update(app) {
                log::warn!("cannot install the update: {e}");
            }
        }
        "mcp" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let state = app.state::<App>();
                let enabled = !state.cfg().knowledge.mcp;
                if let Err(e) = state.knowledge::<Value>(Command::SetMcp { enabled }).await {
                    log::warn!("cannot switch the MCP server: {e}");
                }
                redraw_tray(&app);
            });
        }
        _ => {}
    }
}
