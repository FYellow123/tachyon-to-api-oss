//! The app's windows: the main one, on the system's material, and what every WebView of the app
//! gets.

use tauri::utils::config::WindowEffectsConfig;
use tauri::window::Effect;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, Wry};

pub const MAIN: &str = "main";
/// The main window's size in logical pixels: wanted at first, and the smallest allowed.
const WANTED_WINDOW: (f64, f64) = (1200.0, 800.0);
const MIN_WINDOW: (f64, f64) = (760.0, 520.0);
/// macOS: the radius of the main window's corners. The glass, the page, the navigation panel
/// (glass.css: margin 8 + radius 18) and the close button all curve around one point, (26, 26)
/// from the window's corner. The system's 16 leaves no room for a panel inside it.
const WINDOW_RADIUS: f64 = 26.0;
/// The main window: on the system's glass where there is one (macOS: Liquid Glass on 26 and later,
/// vibrancy before; Windows 11: Mica), the page leaving its own background transparent. The page
/// learns the material and the title bar from `window.__TTA_WINDOW__` (main.tsx).
///
/// Also made anew after its WebView2 failed (webview.rs): hidden then, until it is in the old
/// window's place.
pub fn create_main_window(app: &AppHandle, visible: bool) -> tauri::Result<tauri::WebviewWindow> {
    let (width, height) = window_size(app);
    let material = window_material();
    let overlay = cfg!(target_os = "macos");
    let facts = serde_json::json!({ "material": material, "titleBar": if overlay { "overlay" } else { "system" } });
    let mut builder = common(app, WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App("index.html".into())))
        .title(crate::about().title)
        .inner_size(width, height)
        .min_inner_size(MIN_WINDOW.0, MIN_WINDOW.1)
        .center()
        .visible(visible)
        .initialization_script(format!("window.__TTA_WINDOW__ = {facts};"));
    if material.is_some() {
        // Each platform takes the first effect it knows: macOS Liquid Glass, else (macOS 15 and
        // earlier) the vibrancy material; Windows Mica.
        let effects = vec![Effect::LiquidGlassRegular, Effect::UnderWindowBackground, Effect::Mica];
        let radius = Some(WINDOW_RADIUS); // macOS only
        builder = builder.transparent(true).effects(WindowEffectsConfig { effects, radius, ..Default::default() });
    }
    #[cfg(target_os = "macos")]
    {
        // No title bar: the traffic lights sit on the navigation's glass panel (App.tsx), the close
        // button centered on the corner's center. x is its left edge (it is 14 wide); its center
        // comes out at y - 2 (measured on macOS 27; tao only changes the title bar's height).
        let lights = tauri::LogicalPosition::new(WINDOW_RADIUS - 7.0, WINDOW_RADIUS + 2.0);
        builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true).traffic_light_position(lights);
    }
    let window = builder.build()?;
    #[cfg(target_os = "macos")]
    {
        set_dock_icon();
        round_corners(&window)?;
    }
    watch_webview(&window);
    Ok(window)
}

/// The window's shape on macOS is the glass's rounded rectangle, and two things have to follow it:
/// - the page, which paints up to its view's square corners (the tint, the top bar's scroll edge,
///   a dialog's dimming) and would show outside the glass. CSS cannot clip it: the page scrolls,
///   and a clip scrolls with it;
/// - the window itself (see round_window).
#[cfg(target_os = "macos")]
fn round_corners(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    use objc2::{msg_send, runtime::AnyObject};
    // SAFETY: with_webview runs this on the main thread, with the window's own WKWebView and
    // NSWindow; the messages are CALayer's and NSView's documented ones.
    window.with_webview(|webview| unsafe {
        let view = webview.inner().cast::<AnyObject>();
        let _: () = msg_send![view, setWantsLayer: true];
        let layer: *mut AnyObject = msg_send![view, layer];
        let _: () = msg_send![layer, setCornerRadius: WINDOW_RADIUS];
        let _: () = msg_send![layer, setMasksToBounds: true];
        round_window(webview.ns_window().cast());
    })
}

/// The system draws the outline and the shadow of the window that has the focus along the
/// window's own corners (16), not along the glass: a black line standing off each corner. AppKit
/// has no public way to round a window more, so the window's class gets the private
/// `-_cornerRadius`, answering for this window only, and the window is told its corners changed.
/// Without either method (another macOS) the corners stay the system's.
///
/// # Safety
///
/// `window` is the main window's NSWindow, on the main thread.
#[cfg(target_os = "macos")]
unsafe fn round_window(window: *mut objc2::runtime::AnyObject) {
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{msg_send, sel};
    use std::sync::atomic::{AtomicPtr, Ordering};
    use std::sync::OnceLock;

    static ROUNDED: AtomicPtr<AnyObject> = AtomicPtr::new(std::ptr::null_mut());
    static ABOVE: OnceLock<&'static AnyClass> = OnceLock::new();

    extern "C-unwind" fn corner_radius(this: &AnyObject, _: Sel) -> f64 {
        if std::ptr::eq(this, ROUNDED.load(Ordering::Relaxed)) {
            return WINDOW_RADIUS;
        }
        // The other windows of this class (login, update progress): what the system says.
        match ABOVE.get() {
            // SAFETY: `above` is this window's superclass, which answers -_cornerRadius (checked below).
            Some(above) => unsafe { msg_send![super(this, *above), _cornerRadius] },
            None => 16.0,
        }
    }

    // `-class`, not the object's class: key-value observing has put a class of its own on top.
    // SAFETY: the caller's promise: `window` is a live NSWindow.
    let class: &'static AnyClass = unsafe { msg_send![&*window, class] };
    let Some(above) = class.superclass() else { return };
    if !above.responds_to(sel!(_cornerRadius)) || !above.responds_to(sel!(_cornerMaskChanged)) {
        log::warn!("this macOS cannot round the window's corners; the focused window's outline stays square");
        return;
    }
    ABOVE.get_or_init(|| above);
    ROUNDED.store(window, Ordering::Relaxed);
    // SAFETY: `corner_radius` has the C signature of a method returning a double ("d@:"), which
    // is what an Imp is called with; the class and the window are live (the caller's promise).
    unsafe {
        // Refused when the class has the method already (a second main window), which is fine.
        let imp: Imp = std::mem::transmute(corner_radius as extern "C-unwind" fn(&AnyObject, Sel) -> f64);
        objc2::ffi::class_addMethod(std::ptr::from_ref(class).cast_mut(), sel!(_cornerRadius), imp, c"d@:".as_ptr());
        let _: () = msg_send![&*window, _cornerMaskChanged];
    }
}

/// The system material under the main window: "glass" (macOS), "mica" (Windows 11), or none
/// (Windows 10, Linux), where the page paints its own background.
pub fn window_material() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        Some("glass")
    } else {
        mica_supported().then_some("mica")
    }
}

#[cfg(windows)]
fn mica_supported() -> bool {
    windows_version::OsVersion::current().build >= 22000
}

#[cfg(not(windows))]
fn mica_supported() -> bool {
    false
}

/// WANTED_WINDOW, shrunk to fit the primary monitor's work area (taskbar excluded) on small or
/// highly scaled screens.
fn window_size(app: &AppHandle) -> (f64, f64) {
    let Ok(Some(monitor)) = app.primary_monitor() else { return WANTED_WINDOW };
    let area = monitor.work_area().size.to_logical::<f64>(monitor.scale_factor());
    // Leave room for the title bar and a margin.
    let fit = |wanted: f64, room: f64, min: f64| wanted.min(room * 0.92 - 40.0).max(min);
    (fit(WANTED_WINDOW.0, area.width, MIN_WINDOW.0), fit(WANTED_WINDOW.1, area.height, MIN_WINDOW.1))
}

pub fn show_main(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
        let _ = app.run_on_main_thread(set_dock_icon); // the Dock makes a new tile for it
    }
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// The icon in the Dock and in Cmd+Tab of a program run outside an app bundle (RustRover, cargo
/// run), which gets a generic icon otherwise. In a bundle the system shows the bundle's icon, the
/// same picture in the shape and the light it gives every icon. Main thread only.
#[cfg(target_os = "macos")]
pub fn set_dock_icon() {
    use objc2::{class, msg_send, runtime::AnyObject};
    if std::env::current_exe().is_ok_and(|exe| exe.to_string_lossy().contains(".app/Contents/MacOS/")) {
        return;
    }
    // SAFETY: AppKit's documented messages with the argument types they take, on the main thread;
    // NSData copies the bytes, and the one reference this function owns (`alloc`) is released.
    unsafe {
        let bytes = crate::about().icon.as_ptr().cast::<std::ffi::c_void>();
        let data: *mut AnyObject = msg_send![class!(NSData), dataWithBytes: bytes, length: crate::about().icon.len()];
        let image: *mut AnyObject = msg_send![class!(NSImage), alloc];
        let image: *mut AnyObject = msg_send![image, initWithData: data];
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, setApplicationIconImage: image];
        let _: () = msg_send![image, release]; // the application keeps its own reference
    }
}

/// Closing the main window only hides it: the app stays in the tray.
pub fn hide_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.hide();
    }
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
}

/// What every window of the apps has in common.
/// - Windows: the WebView2 profile, one for both apps (only one of them runs at a time): what the
///   user logged in to in one is logged in to in the other. A Mac keeps it by the bundle.
/// - Debug builds only: TACHYON_DEVTOOLS_PORT=9222 opens the WebView2 DevTools protocol on that
///   port, for scripted checks of the window. Every window of a profile needs the same browser
///   arguments.
pub fn common<'a, M: Manager<Wry>>(manager: &M, builder: WebviewWindowBuilder<'a, Wry, M>) -> WebviewWindowBuilder<'a, Wry, M> {
    let builder = match manager.path().local_data_dir() {
        Ok(folder) if cfg!(windows) => builder.data_directory(folder.join(app_shared::config::FOLDER)),
        _ => builder,
    };
    match std::env::var("TACHYON_DEVTOOLS_PORT") {
        Ok(port) if cfg!(debug_assertions) => builder.additional_browser_args(&format!(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --remote-debugging-port={port}"
        )),
        _ => builder,
    }
}

/// A login window offers to save the password and fills it in next time: WebView2's own password
/// manager (off by default in WebView2; the user chose it, 2026-11-05). The passwords stay in the
/// app's WebView2 profile, encrypted by WebView2; the app never sees them. Windows only.
///
/// The setting applies from the next navigation: open the window on about:blank, call this, then
/// navigate (both go through the event loop in order).
pub fn offer_saved_passwords(window: &tauri::WebviewWindow) {
    #[cfg(windows)]
    {
        let scheduled = window.with_webview(|webview| {
            use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings4;
            use windows_core::Interface;
            // SAFETY: COM calls on the window's own thread, where with_webview runs this.
            let applied = unsafe {
                webview.controller().CoreWebView2().and_then(|core| core.Settings()).and_then(|settings| {
                    let settings = settings.cast::<ICoreWebView2Settings4>()?;
                    settings.SetIsPasswordAutosaveEnabled(true)?;
                    settings.SetIsGeneralAutofillEnabled(true)
                })
            };
            if let Err(e) = applied {
                log::warn!("cannot turn on saved passwords in the login window: {e}");
            }
        });
        if let Err(e) = scheduled {
            log::warn!("cannot turn on saved passwords in the login window: {e}");
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// A failing WebView2 process of `window` is logged from now on, and the main window recovers
/// from it (webview.rs). Windows only.
pub fn watch_webview(window: &tauri::WebviewWindow) {
    #[cfg(windows)]
    crate::webview::watch(window);
    #[cfg(not(windows))]
    let _ = window;
}

/// The main window is being made anew after its WebView2 failed: the app has no window for a
/// moment, which is not the user quitting.
pub fn rebuilding_main() -> bool {
    #[cfg(windows)]
    return crate::webview::rebuilding();
    #[cfg(not(windows))]
    false
}

/// Where a login window starts, before offer_saved_passwords and the real page.
pub fn blank_page() -> tauri::WebviewUrl {
    tauri::WebviewUrl::External("about:blank".parse().expect("about:blank is a URL"))
}
