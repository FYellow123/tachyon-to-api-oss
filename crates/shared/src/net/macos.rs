//! The proxy macOS has for an address, asked of CFNetwork as the login window's WebKit does:
//! the manual HTTP / HTTPS proxies with their exceptions, the automatic configuration (a PAC
//! file) and the automatic discovery (WPAD), which macOS itself turns into a PAC address.

use std::ffi::c_void;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::runloop::{CFRunLoop, CFRunLoopSource};
use core_foundation::string::CFString;
use core_foundation::url::CFURL;
use core_foundation::ConcreteCFType;
use core_foundation_sys::array::CFArrayRef;
use core_foundation_sys::base::kCFAllocatorDefault;
use core_foundation_sys::dictionary::CFDictionaryRef;
use core_foundation_sys::error::CFErrorRef;
use core_foundation_sys::runloop::{CFRunLoopSourceInvalidate, CFRunLoopSourceRef};
use core_foundation_sys::string::CFStringRef;
use core_foundation_sys::url::{CFURLCreateWithString, CFURLRef};

/// Whose settings an answer is from, for the log.
pub const SETTINGS: &str = "macOS' proxy settings";

/// How long a PAC file may take to answer, loading it included. Then it counts as not there.
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(10);

/// The run loop mode a PAC file's answer is waited for in: nothing else of the thread runs.
const SCRIPT_MODE: &str = "io.github.fyellow123.tachyon-to-api.proxy-script";

/// CFNetwork's list of proxies for an address, the one to try first at the front.
type Proxies = CFArray<CFDictionary>;

/// CFStreamClientContext, with its optional callbacks left out.
#[repr(C)]
struct Context {
    version: isize,
    info: *mut c_void,
    retain: *const c_void,
    release: *const c_void,
    describe: *const c_void,
}

// The constants are `safe`: reading one only copies a pointer that CFNetwork never changes.
#[link(name = "CFNetwork", kind = "framework")]
unsafe extern "C" {
    safe static kCFProxyTypeKey: CFStringRef;
    safe static kCFProxyHostNameKey: CFStringRef;
    safe static kCFProxyPortNumberKey: CFStringRef;
    safe static kCFProxyAutoConfigurationURLKey: CFStringRef;
    safe static kCFProxyTypeNone: CFStringRef;
    safe static kCFProxyTypeHTTP: CFStringRef;
    safe static kCFProxyTypeHTTPS: CFStringRef;
    safe static kCFProxyTypeAutoConfigurationURL: CFStringRef;

    fn CFNetworkCopySystemProxySettings() -> CFDictionaryRef;
    fn CFNetworkCopyProxiesForURL(url: CFURLRef, settings: CFDictionaryRef) -> CFArrayRef;
    fn CFNetworkExecuteProxyAutoConfigurationURL(
        script: CFURLRef,
        url: CFURLRef,
        answered: extern "C" fn(*mut c_void, CFArrayRef, CFErrorRef),
        context: *mut Context,
    ) -> CFRunLoopSourceRef;
}

/// The proxy for the origin ("https://host") as macOS has it. None: connect directly.
pub fn lookup(origin: &str, _scheme: &str) -> Option<String> {
    let url = url(&format!("{origin}/"))?;
    // SAFETY: both hand out an object the caller owns, or null.
    let proxies: Proxies = unsafe {
        let settings = CFNetworkCopySystemProxySettings();
        if settings.is_null() {
            return None;
        }
        let settings: CFDictionary = TCFType::wrap_under_create_rule(settings);
        let proxies = CFNetworkCopyProxiesForURL(url.as_concrete_TypeRef(), settings.as_concrete_TypeRef());
        if proxies.is_null() {
            return None;
        }
        TCFType::wrap_under_create_rule(proxies)
    };
    first(&proxies, &url, true).flatten()
}

fn url(text: &str) -> Option<CFURL> {
    let text = CFString::new(text);
    // SAFETY: a new URL the caller owns, or null when the text is not one.
    unsafe {
        let url = CFURLCreateWithString(kCFAllocatorDefault, text.as_concrete_TypeRef(), std::ptr::null());
        (!url.is_null()).then(|| CFURL::wrap_under_create_rule(url))
    }
}

/// The first entry of the list that can be used: Some(None) says "directly". A PAC file is run
/// for its own list (`scripts`: not for a PAC file named by a PAC file); one that does not
/// answer and the kinds reqwest has nothing for (SOCKS) are passed over, as a missing proxy is.
fn first(proxies: &Proxies, url: &CFURL, scripts: bool) -> Option<Option<String>> {
    let (none, http, https, script) = (kCFProxyTypeNone, kCFProxyTypeHTTP, kCFProxyTypeHTTPS, kCFProxyTypeAutoConfigurationURL);
    // SAFETY: CFNetwork's constants are CFStrings, there for as long as the framework is.
    let is = |kind: &CFString, name: CFStringRef| *kind == unsafe { CFString::wrap_under_get_rule(name) };
    proxies.iter().find_map(|proxy| {
        let kind: CFString = value(&proxy, kCFProxyTypeKey)?;
        if is(&kind, none) {
            Some(None)
        } else if is(&kind, http) || is(&kind, https) {
            // Either is a proxy that is spoken to in HTTP; the kind says which addresses it is for.
            let host = value::<CFString>(&proxy, kCFProxyHostNameKey)?.to_string();
            let port = value::<CFNumber>(&proxy, kCFProxyPortNumberKey).and_then(|port| port.to_i32());
            Some(Some(address(&host, port)))
        } else if scripts && is(&kind, script) {
            let script: CFURL = value(&proxy, kCFProxyAutoConfigurationURLKey)?;
            first(&run(&script, url)?, url, false)
        } else {
            None
        }
    })
}

/// An entry's value under one of CFNetwork's keys, when it is of the expected type.
fn value<T: ConcreteCFType>(entry: &CFDictionary, key: CFStringRef) -> Option<T> {
    let value = *entry.find(key.cast::<c_void>())?;
    // SAFETY: a value of a CFDictionary is a CF object, kept alive by the dictionary.
    unsafe { CFType::wrap_under_get_rule(value) }.downcast_into()
}

fn address(host: &str, port: Option<i32>) -> String {
    let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
    match port {
        Some(port) => format!("http://{host}:{port}"),
        None => format!("http://{host}"),
    }
}

/// What the PAC file at `script` says for `url`. CFNetwork loads and runs the file and answers
/// through a run loop source, which this thread's run loop serves until then. None: no answer
/// (the file cannot be loaded, has an error, takes too long).
fn run(script: &CFURL, url: &CFURL) -> Option<Proxies> {
    struct Answer {
        done: bool,
        proxies: Option<Proxies>,
        error: Option<String>,
    }
    extern "C" fn answered(info: *mut c_void, proxies: CFArrayRef, error: CFErrorRef) {
        // SAFETY: `info` is the Answer below, alive until the source is done with; the list
        // and the error are CFNetwork's, kept by taking a reference of our own.
        unsafe {
            let answer = &mut *info.cast::<Answer>();
            answer.done = true;
            if !error.is_null() {
                answer.error = Some(core_foundation::error::CFError::wrap_under_get_rule(error).description().to_string());
            } else if !proxies.is_null() {
                answer.proxies = Some(TCFType::wrap_under_get_rule(proxies));
            }
        }
    }

    let answer = Box::into_raw(Box::new(Answer { done: false, proxies: None, error: None }));
    let mut context = Context { version: 0, info: answer.cast(), retain: std::ptr::null(), release: std::ptr::null(), describe: std::ptr::null() };
    // SAFETY: CFNetwork's calls as its manual has them. The source is the caller's to release;
    // `answered` runs on this thread only, while the run loop below runs. Once the source is
    // invalidated it runs no more, so the Answer is freed after that; when no answer came in
    // time it is left behind instead (a few bytes), in case CFNetwork still holds its address.
    let answer = unsafe {
        let source = CFNetworkExecuteProxyAutoConfigurationURL(script.as_concrete_TypeRef(), url.as_concrete_TypeRef(), answered, &mut context);
        if source.is_null() {
            drop(Box::from_raw(answer));
            return None;
        }
        let source = CFRunLoopSource::wrap_under_create_rule(source);
        let mode = CFString::from_static_string(SCRIPT_MODE);
        let run_loop = CFRunLoop::get_current();
        run_loop.add_source(&source, mode.as_concrete_TypeRef());
        let started = Instant::now();
        while !(*answer).done && started.elapsed() < SCRIPT_TIMEOUT {
            CFRunLoop::run_in_mode(mode.as_concrete_TypeRef(), SCRIPT_TIMEOUT.saturating_sub(started.elapsed()), true);
        }
        CFRunLoopSourceInvalidate(source.as_concrete_TypeRef());
        run_loop.remove_source(&source, mode.as_concrete_TypeRef());
        match (*answer).done {
            true => *Box::from_raw(answer),
            false => Answer { done: false, proxies: None, error: Some(format!("no answer in {} seconds", SCRIPT_TIMEOUT.as_secs())) },
        }
    };
    failed(script, answer.error.as_deref());
    answer.proxies
}

/// A line in the log when a PAC file stops answering (`error`) and when it answers again: the
/// system is asked every couple of minutes, the log is told about a change only.
fn failed(script: &CFURL, error: Option<&str>) {
    static LAST: Mutex<Option<String>> = Mutex::new(None);
    let now = error.map(|error| format!("{} ({error})", script.get_string()));
    let mut last = LAST.lock().expect("proxy script lock");
    if *last != now {
        match &now {
            Some(failure) => log::warn!("macOS' proxy script does not answer: {failure}; going on without it"),
            None => log::info!("macOS' proxy script answers again: {}", script.get_string()),
        }
        *last = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_addresses() {
        assert_eq!(address("proxy01.example", Some(8080)), "http://proxy01.example:8080");
        assert_eq!(address("proxy01.example", None), "http://proxy01.example");
        assert_eq!(address("fd00::1", Some(3128)), "http://[fd00::1]:3128");
    }

    /// The real system is asked: whatever this Mac's settings are, an answer comes back, and
    /// a PAC file that is not there is given up without waiting for the timeout.
    #[test]
    fn asks_macos_without_hanging() {
        let started = Instant::now();
        let _ = lookup("https://tachyon.invalid", "https");
        let missing = url("http://127.0.0.1:9/none.pac").unwrap();
        assert!(run(&missing, &url("https://tachyon.invalid/").unwrap()).is_none());
        assert!(started.elapsed() < SCRIPT_TIMEOUT * 2, "{:?}", started.elapsed());
    }
}
