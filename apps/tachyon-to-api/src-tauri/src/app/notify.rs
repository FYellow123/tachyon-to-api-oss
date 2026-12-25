//! Telling the window, the tray and the user: the status sent out, recent events, system
//! notifications, and each request's record (with Tachyon's credit errors).

use std::collections::BTreeMap;

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

use super::App;
use crate::i18n;
use crate::problem::Problem;
use crate::requests::{Record, State as RequestState};
use crate::status::{Level, Notice};
use crate::tray;

/// Send the status to the window, and to the tray if what it shows changed.
pub(super) fn publish(app: &AppHandle) {
    let status = app.state::<App>().snapshot();
    let _ = app.emit("status", &status);
    show_in_tray(app, status.seq, tray::View::of(&status));
}

/// The tray shows `view` (of the status `seq`), unless a newer one is on its way. Statuses are
/// published from several tasks at once: the tray is drawn by one of them at a time, and always
/// with the newest view. Nobody waits for the one who draws (drawing may need the main thread,
/// which may be publishing itself): they leave their view to it.
fn show_in_tray(app: &AppHandle, seq: u64, view: tray::View) {
    let state = app.state::<App>();
    let tray = || state.tray.lock().unwrap_or_else(|e| e.into_inner());
    {
        let mut tray = tray();
        if tray.wanted.as_ref().is_some_and(|(newest, _)| *newest > seq) {
            return;
        }
        tray.wanted = Some((seq, view));
    }
    let next = || {
        let mut tray = tray();
        let view = tray.wanted.as_ref().map(|(_, view)| view).filter(|view| tray.drawn.as_ref() != Some(*view))?.clone();
        tray.drawn = Some(view.clone());
        Some(view)
    };
    loop {
        {
            let _drawing = match state.tray_drawing.try_lock() {
                Ok(drawing) => drawing,
                Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(), // a drawing panicked: go on
                Err(std::sync::TryLockError::WouldBlock) => return,
            };
            while let Some(view) = next() {
                tray::update(app, &view);
            }
        }
        // A view that came just as the drawing ended was left to this one: look once more.
        let tray = tray();
        if tray.wanted.as_ref().map(|(_, view)| view) == tray.drawn.as_ref() {
            return;
        }
    }
}

/// Rebuild the tray menu even if the status did not change: a click on a check item toggles
/// its mark by itself, which may not match what happened.
pub(crate) fn force_tray_update(app: &AppHandle) {
    app.state::<App>().tray.lock().unwrap_or_else(|e| e.into_inner()).drawn = None;
    publish(app);
}

/// Log `text` and add the event to "recent events" (the window words it from key + args).
pub(super) fn note(app: &AppHandle, level: Level, key: &'static str, args: &[(&'static str, &str)], text: String) {
    push_notice(app, level, key.into(), owned(args), None, text);
}

/// `note` for an event whose text says what went wrong (`{error}`, worded by the window).
pub(super) fn note_error(app: &AppHandle, level: Level, key: &'static str, args: &[(&'static str, &str)], error: &Problem, text: String) {
    push_notice(app, level, key.into(), owned(args), Some(error.clone()), text);
}

fn owned(args: &[(&'static str, &str)]) -> BTreeMap<String, String> {
    args.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
}

pub(super) fn push_notice(app: &AppHandle, level: Level, key: String, args: BTreeMap<String, String>, error: Option<Problem>, text: String) {
    match level {
        Level::Info => log::info!("{text}"),
        Level::Warn => log::warn!("{text}"),
        Level::Error => log::error!("{text}"),
    }
    let notice = Notice {
        time: chrono::Local::now().format("%H:%M:%S").to_string(),
        level,
        key,
        args,
        error,
    };
    app_shared::knowledge::push_notice(&mut app.state::<App>().status().notices, notice);
    publish(app);
}

/// A system notification, for what the user has to deal with.
pub(super) fn notify(app: &AppHandle, title_key: &str, body: String) {
    let title = i18n::t(title_key, None, &[]);
    if let Err(e) = app.notification().builder().title(title).body(body).show() {
        log::warn!("cannot show a notification: {e}");
    }
}

pub(super) fn on_request(app: &AppHandle, record: &Record) {
    let state = app.state::<App>();
    state.requests.observe(record);
    let _ = app.emit("request", record);
    if record.mcp.is_some() {
        return; // the company's systems, not Tachyon: nothing about credits
    }
    let code = record.error.as_ref().and_then(|e| i18n::error_code(&e.message)).filter(|c| i18n::CREDIT_CODES.contains(c));
    let changed = {
        let mut status = state.status();
        match (record.state, code) {
            (RequestState::Error, Some(code)) if status.credit_error.as_deref() != Some(code) => {
                status.credit_error = Some(code.to_string());
                Some(code.to_string())
            }
            (RequestState::Done, _) if status.credit_error.is_some() => {
                status.credit_error = None;
                None
            }
            _ => return,
        }
    };
    match changed {
        Some(code) => {
            note(app, Level::Error, "credits", &[("code", &code)], format!("Tachyon refused a request: {code}"));
            notify(app, "notify.credits.title", i18n::t(&format!("notify.credits.{code}"), None, &[]));
        }
        None => publish(app),
    }
}
