//! The Tachyon account: logging in (also reported by the login windows), preparing the
//! session, logging out, and a new connection when its settings change.

use std::sync::Arc;

use tauri::{AppHandle, Manager};

use app_shared::knowledge::protocol::Command;

use super::switches::refresh_routing;
use super::{note, note_error, notify, publish, App, Paths, MAIN};
use crate::config::Config;
use crate::login::{LoginEvent, LoginStart, WebviewLogin};
use crate::problem::Problem;
use crate::routing;
use crate::status::{self, Level, LoginState};
use crate::tachyon::{ErrorKind, Settings, StateFiles, TachyonClient, TachyonError};
use crate::{catalog, i18n};

/// The login of the Tachyon client, reporting its progress to the status.
pub(super) fn webview_login(app: &AppHandle, cfg: &Config) -> Arc<WebviewLogin> {
    let handle = app.clone();
    Arc::new(WebviewLogin::new(app.clone(), cfg).observed(Arc::new(move |event| on_login(&handle, event))))
}

pub(super) fn tachyon_settings(cfg: &Config, paths: &Paths) -> Settings {
    let files = StateFiles { pool: Some(paths.pool.clone()), section: Some(paths.section.clone()) };
    Settings::from_config(cfg, files)
}

/// Log in (when needed); then delete what a killed run left in Tachyon, pre-create chats and
/// load the model choices.
pub(super) async fn login_and_prepare(app: &AppHandle, tachyon: &TachyonClient) {
    let state = app.state::<App>();
    // The user closed the login window in an earlier run: log in only if that asks nothing.
    if state.paths.login_declined.exists() && !tachyon.is_signed_out() && tachyon.login_silently().await.is_ok() {
        forget(&state.paths.login_declined);
    }
    if !tachyon.is_signed_out() {
        match tachyon.me().await {
            Ok(me) => {
                set_user(app, &me);
                clean_up_and_fill(app, tachyon).await;
                logged_in(app, tachyon).await;
                return;
            }
            Err(e) => login_failed(app, &e),
        }
    }
    // Logged out, the login window closed in an earlier run, or closed just now.
    if tachyon.is_signed_out() {
        log::info!("not logged in to Tachyon: not logging in until the user does");
        state.status().login = signed_out_state(&state.paths);
    }
    // Not logged in, whatever the reason (also a login that failed or a window closed just now):
    // names for the default model choice, or it shows the raw value. The real list comes with the login.
    {
        let mut status = state.status();
        if status.model_choices.is_empty() {
            let models: Vec<String> = catalog::FALLBACK_CHAT_MODELS.iter().map(|m| m.to_string()).collect();
            status.model_choices = status::model_choices(&models);
        }
    }
    publish(app);
}

/// Logged in: delete what a killed run left in Tachyon, then pre-create chats. In this order:
/// the first chat made ahead rewrites the list of the killed run's.
async fn clean_up_and_fill(app: &AppHandle, tachyon: &TachyonClient) {
    let state = app.state::<App>();
    tachyon.delete_leftover_pool().await;
    state.proxy.store.delete_leftovers(tachyon).await;
    state.proxy.sessions.delete_leftovers(tachyon).await;
    tachyon.fill_pool();
}

/// Logged in: the model choices are loaded, and the user is told.
async fn logged_in(app: &AppHandle, tachyon: &TachyonClient) {
    let count = refresh_choices(app, tachyon).await.to_string();
    note(app, Level::Info, "logged_in", &[("models", &count)], format!("logged in to Tachyon; {count} chat models available"));
}

/// How "nothing logs in until the user does" shows: they logged out, or closed the login window.
fn signed_out_state(paths: &Paths) -> LoginState {
    if paths.logged_out.exists() {
        LoginState::LoggedOut
    } else {
        LoginState::Declined
    }
}

/// Delete a marker file, if it is there.
fn forget(marker: &std::path::Path) {
    match std::fs::remove_file(marker) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => log::error!("cannot delete {}: {e}", marker.display()),
        _ => {}
    }
}

/// Tachyon cannot be used; a failed login was already reported by the login observer, and so
/// was a login window the user closed (which is no failure).
fn login_failed(app: &AppHandle, error: &TachyonError) {
    let state = app.state::<App>();
    if error.kind == Some(ErrorKind::SignedOut) {
        return;
    }
    if !matches!(state.status().login, LoginState::Failed { .. }) {
        let problem = error.problem().beyond("tachyon.auth"); // the tile and the notice say "login failed"
        state.status().login = LoginState::Failed { error: problem.clone() };
        note_error(app, Level::Error, "login_failed", &[], &problem, format!("Tachyon: {error}"));
    }
}

fn set_user(app: &AppHandle, me: &serde_json::Value) {
    let text = |key: &str| me[key].as_str().unwrap_or_default().to_string();
    app.state::<App>().status().login = LoginState::LoggedIn { name: text("name"), email: text("email") };
    publish(app);
}

/// Reload the default model choices; returns how many chat models there are.
pub(super) async fn refresh_choices(app: &AppHandle, tachyon: &TachyonClient) -> usize {
    let models = tachyon.chat_model_ids().await;
    app.state::<App>().status().model_choices = status::model_choices(&models);
    publish(app);
    models.len()
}

fn on_login(app: &AppHandle, event: LoginEvent) {
    let state = app.state::<App>();
    match event {
        LoginEvent::Started(LoginStart::Silent) => {
            let mut status = state.status();
            // A silent refresh while logged in changes nothing the user needs to see.
            if !matches!(status.login, LoginState::LoggedIn { .. }) {
                status.login = LoginState::LoggingIn { visible: false };
            }
        }
        LoginEvent::Started(LoginStart::AskedWindow) => {
            state.status().login = LoginState::LoggingIn { visible: true };
        }
        LoginEvent::Started(LoginStart::Window) => {
            state.status().login = LoginState::LoggingIn { visible: true };
            note(app, Level::Warn, "login_window", &[], "silent login failed; waiting for the user in the login window".into());
            notify(app, "notify.login.title", i18n::t("notify.login.body", None, &[]));
        }
        LoginEvent::Succeeded => {
            let was_logged_in = matches!(state.status().login, LoginState::LoggedIn { .. });
            if !was_logged_in {
                // The user's name comes with the next /users/me. Clients routed meanwhile got
                // the last or the built-in model list (routing never logs in): now the real one.
                let tachyon = state.proxy.tachyon();
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Ok(me) = tachyon.me().await {
                        set_user(&handle, &me);
                        refresh_choices(&handle, &tachyon).await;
                        refresh_routing(&handle, routing::Force::NONE).await;
                    }
                });
            }
        }
        LoginEvent::Failed(error) => {
            state.status().login = LoginState::Failed { error: error.clone() };
            note_error(app, Level::Error, "login_failed", &[], &error, format!("Tachyon login failed: {error}"));
        }
        LoginEvent::Declined => {
            // Remembered across restarts; a logout stays one (its own marker says so).
            if !state.paths.logged_out.exists()
                && let Err(e) = std::fs::write(&state.paths.login_declined, b"")
            {
                log::error!("cannot write {}: {e}", state.paths.login_declined.display());
            }
            state.status().login = signed_out_state(&state.paths);
            note(app, Level::Info, "login_declined", &[], "the login window was closed: not logging in to Tachyon until the user does".into());
        }
    }
    publish(app);
}

/// A new Tachyon client for new connection settings: requests in progress finish with the old
/// one, which is then closed (its pre-created chats deleted).
pub(super) fn replace_tachyon(app: &AppHandle, cfg: &Config) -> Result<(), Problem> {
    let state = app.state::<App>();
    let old = state.proxy.tachyon();
    let new = old
        .reconfigured(tachyon_settings(cfg, &state.paths), webview_login(app, cfg))
        .map_err(|e| e.problem())?;
    let same = old.same_workspace(&new);
    state.proxy.set_tachyon(new.clone());
    state.proxy.sessions.clear(); // the old connection deletes its chats before it closes
    if !same {
        state.status().login = LoginState::Checking;
    }
    note(app, Level::Info, "tachyon_changed", &[], "Tachyon connection settings changed: using a new connection".into());
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = handle.state::<App>();
        if !same {
            state.proxy.store.cleanup(&old).await; // files of another workspace
        }
        old.close().await;
        login_and_prepare(&handle, &new).await;
        refresh_routing(&handle, routing::Force::NONE).await;
    });
    Ok(())
}

/// Log in again on request (silently, else in a window).
pub(crate) async fn relogin(app: &AppHandle) {
    let state = app.state::<App>();
    state.status().login = LoginState::LoggingIn { visible: false };
    publish(app);
    let tachyon = state.proxy.tachyon();
    let result = match tachyon.login_again().await {
        Ok(()) => tachyon.me().await,
        Err(e) => Err(e),
    };
    match result {
        Ok(me) => {
            forget(&state.paths.logged_out);
            forget(&state.paths.login_declined);
            set_user(app, &me);
            // Also here: the start may not have logged in (declined, failed), and its leftovers wait.
            clean_up_and_fill(app, &tachyon).await;
            logged_in(app, &tachyon).await;
        }
        Err(e) => login_failed(app, &e),
    }
}

/// Log out on request: delete this account's chats, forget the session cookies and the
/// login windows' SSO session, and stay logged out (also after a restart) until the user logs in.
pub(crate) async fn logout(app: &AppHandle) {
    let state = app.state::<App>();
    let tachyon = state.proxy.tachyon();
    state.proxy.sessions.clear(); // deleted with the session's cookies, before they are forgotten
    tachyon.sign_out(state.proxy.store.cleanup(&tachyon)).await;
    // All the app's WebViews share one profile: this signs the login windows out of Auth0 and
    // the company IdP, so the next login asks for the account.
    match app.get_webview_window(MAIN).map(|window| window.clear_all_browsing_data()) {
        Some(Ok(())) => {}
        Some(Err(e)) => log::error!("cannot clear the WebView's browsing data: {e}"),
        None => log::error!("cannot clear the WebView's browsing data: no main window"),
    }
    // SharePoint's login went with the profile's sessions.
    app.state::<App>().ask_knowledge(Command::LoggedOut).await;
    if let Err(e) = std::fs::write(&state.paths.logged_out, b"") {
        log::error!("cannot write {}: {e}", state.paths.logged_out.display());
    }
    forget(&state.paths.login_declined); // logged out now: a start does not even try silently
    state.status().login = LoginState::LoggedOut;
    note(app, Level::Info, "logged_out", &[], "logged out of Tachyon".into());
}
