//! When one of WebView2's processes fails (Windows): what failed goes to the log, and the main
//! window is brought back.
//!
//! All the app's windows share one browser process. Once it is gone their WebViews are closed
//! for good: the main window stays an empty frame (its page is transparent over Mica), and
//! every message to it fails with 0x8007139F ("not in the correct state"). That happened on a
//! colleague's PC right after the company search's login window closed (2026-11-12), and the
//! log could not say why: neither wry nor the app listened to ProcessFailed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, WebviewWindow};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2ProcessFailedEventArgs, ICoreWebView2ProcessFailedEventArgs2, COREWEBVIEW2_PROCESS_FAILED_KIND,
    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE, COREWEBVIEW2_PROCESS_FAILED_KIND_UTILITY_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_REASON, COREWEBVIEW2_PROCESS_FAILED_REASON_CRASHED,
    COREWEBVIEW2_PROCESS_FAILED_REASON_LAUNCH_FAILED, COREWEBVIEW2_PROCESS_FAILED_REASON_OUT_OF_MEMORY,
    COREWEBVIEW2_PROCESS_FAILED_REASON_PROFILE_DELETED, COREWEBVIEW2_PROCESS_FAILED_REASON_TERMINATED,
    COREWEBVIEW2_PROCESS_FAILED_REASON_UNEXPECTED, COREWEBVIEW2_PROCESS_FAILED_REASON_UNRESPONSIVE,
};
use webview2_com::{take_pwstr, ProcessFailedEventHandler};
use windows_core::{Interface, PWSTR};

use super::startup::create_main_window;
use super::{App, MAIN};

/// The main window is brought back at most this often within RECOVERIES_WITHIN: a process that
/// fails again and again (ended by security software, say) must not make the window flicker
/// for ever.
const RECOVERIES: usize = 3;
const RECOVERIES_WITHIN: Duration = Duration::from_secs(60);
/// destroy() frees a window's label only later: how long that is waited for.
const LABEL_FREED_WITHIN: Duration = Duration::from_secs(10);

/// When the main window was brought back lately.
static RECOVERED: Mutex<Vec<Instant>> = Mutex::new(Vec::new());
/// The main window is being made anew: for a moment the app has no window at all.
static REBUILDING: AtomicBool = AtomicBool::new(false);

/// See REBUILDING: tauri asks whether to exit when the last window is gone.
pub(crate) fn rebuilding() -> bool {
    REBUILDING.load(Ordering::SeqCst)
}

/// From now on, a failing WebView2 process `window` hears of is logged, and the main window
/// recovers from it.
pub(crate) fn watch(window: &WebviewWindow) {
    let app = window.app_handle().clone();
    let label = window.label().to_string();
    let scheduled = window.with_webview(move |webview| {
        let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                failed(&app, &label, &args);
            }
            Ok(())
        }));
        let mut token = 0;
        // SAFETY: COM calls on the window's own thread, where with_webview runs this.
        let added = unsafe { webview.controller().CoreWebView2().and_then(|core| core.add_ProcessFailed(&handler, &mut token)) };
        if let Err(e) = added {
            log::warn!("cannot watch a window's WebView2 processes: {e}");
        }
    });
    if let Err(e) = scheduled {
        log::warn!("cannot watch a window's WebView2 processes: {e}");
    }
}

/// On the window's thread, inside WebView2's call: nothing here may wait for that thread.
fn failed(app: &AppHandle, label: &str, args: &ICoreWebView2ProcessFailedEventArgs) {
    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
    // SAFETY: COM calls on the arguments WebView2 handed to this call.
    let _ = unsafe { args.ProcessFailedKind(&mut kind) };
    let detail = args.cast::<ICoreWebView2ProcessFailedEventArgs2>().ok().map(|args| {
        let mut reason = COREWEBVIEW2_PROCESS_FAILED_REASON::default();
        let mut exit_code = 0;
        let mut description = PWSTR::null();
        // SAFETY: as above; take_pwstr frees the text WebView2 allocated.
        unsafe {
            let _ = args.Reason(&mut reason);
            let _ = args.ExitCode(&mut exit_code);
            let _ = args.ProcessDescription(&mut description);
            (reason, exit_code, take_pwstr(description))
        }
    });
    let text = describe(kind, detail.as_ref());
    let page_gone = kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
        || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED;
    if page_gone {
        log::error!("WebView2 ({label} window): {text}");
    } else {
        log::warn!("WebView2 ({label} window): {text}"); // WebView2 gets over these by itself
    }
    if label != MAIN || !page_gone || !app.state::<App>().running() {
        return;
    }
    if !may_recover() {
        log::error!("the main window failed {RECOVERIES} times within a minute: it is left as it is (quit and start the app again)");
        return;
    }
    let app = app.clone();
    if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
        tauri::async_runtime::spawn(async move { rebuild_main(&app).await });
    } else {
        tauri::async_runtime::spawn(async move { reload_main(&app) });
    }
}

/// What failed and why, e.g. "the browser process exited (ended from outside, exit code 0x1)".
fn describe(kind: COREWEBVIEW2_PROCESS_FAILED_KIND, detail: Option<&(COREWEBVIEW2_PROCESS_FAILED_REASON, i32, String)>) -> String {
    let kinds = [
        (COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, "the browser process exited"),
        (COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, "the page's process exited"),
        (COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE, "the page's process does not answer"),
        (COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED, "a frame's process exited"),
        (COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED, "the GPU process exited"),
        (COREWEBVIEW2_PROCESS_FAILED_KIND_UTILITY_PROCESS_EXITED, "a utility process exited"),
    ];
    let reasons = [
        (COREWEBVIEW2_PROCESS_FAILED_REASON_UNEXPECTED, "unexpectedly"),
        (COREWEBVIEW2_PROCESS_FAILED_REASON_UNRESPONSIVE, "it did not answer"),
        (COREWEBVIEW2_PROCESS_FAILED_REASON_TERMINATED, "ended from outside"),
        (COREWEBVIEW2_PROCESS_FAILED_REASON_CRASHED, "crashed"),
        (COREWEBVIEW2_PROCESS_FAILED_REASON_LAUNCH_FAILED, "could not start"),
        (COREWEBVIEW2_PROCESS_FAILED_REASON_OUT_OF_MEMORY, "out of memory"),
        (COREWEBVIEW2_PROCESS_FAILED_REASON_PROFILE_DELETED, "its profile was deleted"),
    ];
    let what = kinds.iter().find(|(known, _)| *known == kind).map_or_else(|| format!("a process failed (kind {})", kind.0), |(_, text)| text.to_string());
    let Some((reason, exit_code, description)) = detail else { return what };
    let why = reasons.iter().find(|(known, _)| known == reason).map_or_else(|| format!("reason {}", reason.0), |(_, text)| text.to_string());
    let process = if description.is_empty() { String::new() } else { format!(", {description}") };
    format!("{what} ({why}, exit code {exit_code:#x}{process})")
}

/// Whether the main window may be brought back once more (and note that it is).
fn may_recover() -> bool {
    let mut recovered = RECOVERED.lock().unwrap_or_else(|e| e.into_inner());
    recovered.retain(|at| at.elapsed() < RECOVERIES_WITHIN);
    if recovered.len() >= RECOVERIES {
        return false;
    }
    recovered.push(Instant::now());
    true
}

/// The page's process is gone, the WebView is still there: load the page again.
fn reload_main(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN) else { return };
    match window.reload() {
        Ok(()) => log::info!("the main window's page is loaded again"),
        Err(e) => log::error!("cannot load the main window's page again: {e}"),
    }
}

/// The browser process is gone and the WebView with it: a new main window in the old one's
/// place (a new WebView starts a new browser process).
async fn rebuild_main(app: &AppHandle) {
    REBUILDING.store(true, Ordering::SeqCst);
    let result = replace_main(app).await;
    REBUILDING.store(false, Ordering::SeqCst);
    match result {
        Ok(()) => log::info!("the main window is made anew"),
        Err(e) => log::error!("cannot make the main window anew: {e}"),
    }
}

async fn replace_main(app: &AppHandle) -> Result<(), String> {
    // Where the old window is, unless it is minimized or maximized (then its place says nothing).
    let mut visible = true;
    let (mut minimized, mut maximized, mut place) = (false, false, None);
    if let Some(old) = app.get_webview_window(MAIN) {
        visible = old.is_visible().unwrap_or(true);
        minimized = old.is_minimized().unwrap_or(false);
        maximized = old.is_maximized().unwrap_or(false);
        if !minimized && !maximized {
            place = old.outer_position().ok().zip(old.inner_size().ok());
        }
        old.destroy().map_err(|e| format!("the old one stays ({e})"))?;
    }
    let started = Instant::now();
    while app.get_webview_window(MAIN).is_some() {
        if started.elapsed() > LABEL_FREED_WITHIN {
            return Err("the old one did not go away".into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if !app.state::<App>().running() {
        return Ok(()); // quitting meanwhile
    }
    let window = create_main_window(app, false).map_err(|e| e.to_string())?;
    if let Some((position, size)) = place {
        let _ = window.set_size(size);
        let _ = window.set_position(position);
    }
    if maximized {
        let _ = window.maximize();
    }
    if visible {
        let _ = window.show();
        if minimized {
            let _ = window.minimize();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_described_with_its_reason() {
        let browser = COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED;
        let ended = (COREWEBVIEW2_PROCESS_FAILED_REASON_TERMINATED, 1, String::new());
        assert_eq!(describe(browser, Some(&ended)), "the browser process exited (ended from outside, exit code 0x1)");
        let crashed = (COREWEBVIEW2_PROCESS_FAILED_REASON_CRASHED, -1073741819, "Renderer".to_string());
        assert_eq!(
            describe(COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, Some(&crashed)),
            "the page's process exited (crashed, exit code 0xc0000005, Renderer)"
        );
        // An older WebView2 without the details, and values this code does not know.
        assert_eq!(describe(browser, None), "the browser process exited");
        let unknown = (COREWEBVIEW2_PROCESS_FAILED_REASON(99), 0, String::new());
        assert_eq!(describe(COREWEBVIEW2_PROCESS_FAILED_KIND(77), Some(&unknown)), "a process failed (kind 77) (reason 99, exit code 0x0)");
    }
}
