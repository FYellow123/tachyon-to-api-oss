//! OpenCode's background service (`opencode serve --service`): which one runs, whether an
//! OpenCode is connected to it, and ending it.
//!
//! It is only ever ended, never started here: an OpenCode that is connected starts it again by
//! itself, with its own environment (on a Mac the desktop app takes the login shell's, PATH and
//! all, which this app does not have), about 5 seconds later (2.4.4). Ended the way OpenCode
//! itself does it: the process, then its registration.

use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use reqwest::Url;
use serde_json::Value;

use super::Places;
use crate::problem::Problem;

const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);
/// How long the process may take to end (as OpenCode itself allows).
const END_TIMEOUT: Duration = Duration::from_secs(5);

/// A service as it registered itself (service.json in OpenCode's state folder, written once when
/// it is ready).
#[derive(Debug, Clone)]
pub struct Service {
    file: PathBuf,
    id: String,
    pid: u32,
    url: Url,
    password: String,
    /// When it registered, a moment after it read its settings (ms since 1970).
    pub started: u64,
}

impl Service {
    /// The service that registered last; it may be gone (see answers).
    pub fn registered(places: &Places) -> Option<Service> {
        let file = places.xdg_state.join("opencode").join("service.json");
        let modified = std::fs::metadata(&file).ok()?.modified().ok()?;
        let said: Value = serde_json::from_str(&std::fs::read_to_string(&file).ok()?).ok()?;
        let text = |key: &str| said[key].as_str().unwrap_or_default().to_string();
        Some(Service {
            id: text("id"),
            pid: u32::try_from(said["pid"].as_u64()?).ok().filter(|pid| *pid > 0)?,
            url: said["url"].as_str()?.parse().ok()?,
            password: text("password"),
            started: modified.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64,
            file,
        })
    }

    pub fn is(&self, other: &Service) -> bool {
        self.id == other.id && self.pid == other.pid
    }

    /// The process that registered is there and is OpenCode's service: it answers with its pid.
    pub async fn answers(&self) -> bool {
        // This PC: no proxy. No connection is kept, which would count in `in_use`.
        let http = crate::net::builder().no_proxy().timeout(ANSWER_TIMEOUT).pool_max_idle_per_host(0).build();
        let (Ok(http), Ok(url)) = (http, self.url.join("/api/info")) else { return false };
        let Ok(response) = http.get(url).basic_auth("opencode", Some(&self.password)).send().await else { return false };
        response.json::<Value>().await.is_ok_and(|info| info["pid"].as_u64() == Some(self.pid.into()))
    }

    /// Something is connected to it: an open window of the desktop app, a command-line session.
    /// (Both keep a connection for the service's events.)
    pub fn in_use(&self) -> std::io::Result<bool> {
        connected(self.url.port_or_known_default().unwrap_or_default())
    }

    /// End it. The caller has made sure that it is the service (answers).
    pub async fn end(&self) -> Result<(), Problem> {
        let pid = self.pid;
        let ended = tokio::task::spawn_blocking(move || end_process(pid)).await;
        ended.unwrap_or_else(|e| Err(std::io::Error::other(e))).map_err(|e| Problem::new("opencode.end_service").because(e))?;
        if Self::read_id(&self.file).is_some_and(|id| id == self.id) {
            let _ = std::fs::remove_file(&self.file);
        }
        Ok(())
    }

    fn read_id(file: &std::path::Path) -> Option<String> {
        let said: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
        Some(said["id"].as_str().unwrap_or_default().to_string())
    }
}

/// A connection to `port` of this PC is open.
#[cfg(windows)]
fn connected(port: u16) -> std::io::Result<bool> {
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetTcpTable, MIB_TCPROW_LH, MIB_TCPTABLE, MIB_TCP_STATE_ESTAB};
    let mut size = 0;
    // u32s: the table's alignment.
    let mut table: Vec<u32> = Vec::new();
    loop {
        // SAFETY: `size` says how many bytes `table` has; Windows writes no more than that, and
        // the size it wants when that is too few.
        let result = unsafe { GetTcpTable(table.as_mut_ptr().cast::<MIB_TCPTABLE>(), &mut size, 0) };
        match result {
            NO_ERROR => break,
            // More connections than a moment ago, too: some room to spare.
            ERROR_INSUFFICIENT_BUFFER => {
                size += 4096;
                table = vec![0; size as usize / 4 + 1];
            }
            error => return Err(std::io::Error::from_raw_os_error(error as i32)),
        }
    }
    // SAFETY: Windows filled the table in: the number of rows, then as many rows.
    let rows = unsafe {
        let table = table.as_ptr().cast::<MIB_TCPTABLE>();
        std::slice::from_raw_parts((&raw const (*table).table).cast::<MIB_TCPROW_LH>(), (*table).dwNumEntries as usize)
    };
    Ok(rows.iter().any(|row| {
        // SAFETY: both members of the union are the same 32 bits.
        let state = unsafe { row.Anonymous.dwState };
        state == MIB_TCP_STATE_ESTAB as u32 && u16::from_be(row.dwLocalPort as u16) == port
    }))
}

#[cfg(not(windows))]
fn connected(port: u16) -> std::io::Result<bool> {
    // The full path: an app's PATH on a Mac is short.
    let program = if cfg!(target_os = "macos") { "/usr/sbin/netstat" } else { "netstat" };
    let out = std::process::Command::new(program).args(["-an", "-p", "tcp"]).output()?;
    if !out.status.success() {
        return Err(std::io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_string()));
    }
    Ok(listed(&String::from_utf8_lossy(&out.stdout), port))
}

/// netstat on a Mac lists an open connection to `port`:
/// `tcp4       0      0  127.0.0.1.49374        127.0.0.1.61234        ESTABLISHED`.
#[cfg(any(test, not(windows)))]
fn listed(netstat: &str, port: u16) -> bool {
    let port = format!(".{port}");
    netstat.lines().any(|line| {
        let columns: Vec<&str> = line.split_whitespace().collect();
        columns.len() >= 6 && columns[3].ends_with(&port) && columns[5] == "ESTABLISHED"
    })
}

#[cfg(windows)]
fn end_process(pid: u32) -> std::io::Result<()> {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };
    // SAFETY: plain Win32 calls on a handle this function owns; a null handle is not used.
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let result = match TerminateProcess(handle, 1) {
            0 => Err(std::io::Error::last_os_error()),
            _ if WaitForSingleObject(handle, END_TIMEOUT.as_millis() as u32) == WAIT_OBJECT_0 => Ok(()),
            _ => Err(std::io::ErrorKind::TimedOut.into()),
        };
        CloseHandle(handle);
        result
    }
}

#[cfg(unix)]
fn end_process(pid: u32) -> std::io::Result<()> {
    use nix::errno::Errno;
    use nix::sys::signal::{kill, Signal};
    use nix::unistd::Pid;
    let pid = Pid::from_raw(i32::try_from(pid).map_err(std::io::Error::other)?);
    for signal in [Signal::SIGTERM, Signal::SIGKILL] {
        match kill(pid, signal) {
            Err(Errno::ESRCH) => return Ok(()),
            result => result?,
        }
        let asked = std::time::Instant::now();
        while asked.elapsed() < END_TIMEOUT {
            if kill(pid, None) == Err(Errno::ESRCH) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    Err(std::io::ErrorKind::TimedOut.into())
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::matchers::{header, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::testing::temp_dir;

    fn register(places: &Places, id: &str, pid: u32, url: &str) -> Service {
        let dir = places.xdg_state.join("opencode");
        std::fs::create_dir_all(&dir).unwrap();
        let said = json!({"id": id, "version": "2.5.1", "url": url, "pid": pid, "password": "pw"});
        std::fs::write(dir.join("service.json"), said.to_string()).unwrap();
        Service::registered(places).unwrap()
    }

    #[test]
    fn only_a_whole_registration_counts() {
        let places = Places::under(&temp_dir("service-none"));
        assert!(Service::registered(&places).is_none());
        let service = register(&places, "a", 7, "http://127.0.0.1:49374");
        assert!(service.started > 1_700_000_000_000);
        assert!(service.is(&Service::registered(&places).unwrap()));
        assert!(!service.is(&register(&places, "b", 7, "http://127.0.0.1:49374")));
        for broken in ["{", "{}", r#"{"pid": 0, "url": "http://127.0.0.1:1"}"#, r#"{"pid": 7, "url": "?"}"#] {
            std::fs::write(&service.file, broken).unwrap();
            assert!(Service::registered(&places).is_none(), "{broken}");
        }
    }

    #[tokio::test]
    async fn it_is_the_service_only_if_it_answers_with_its_pid() {
        let places = Places::under(&temp_dir("service-answers"));
        let server = MockServer::start().await;
        // "opencode:pw"
        let info = Mock::given(path("/api/info")).and(header("authorization", "Basic b3BlbmNvZGU6cHc="));
        info.respond_with(ResponseTemplate::new(200).set_body_json(json!({"version": "2.5.1", "pid": 7}))).mount(&server).await;
        assert!(register(&places, "a", 7, &server.uri()).answers().await);
        assert!(!register(&places, "a", 8, &server.uri()).answers().await); // the port is another one's now
        assert!(!register(&places, "a", 7, "http://127.0.0.1:1").answers().await);
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn an_open_connection_means_it_is_in_use() {
        let places = Places::under(&temp_dir("service-in-use"));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let service = register(&places, "a", 7, &format!("http://{address}"));
        assert!(!service.in_use().unwrap());
        let _client = std::net::TcpStream::connect(address).unwrap();
        let _server = listener.accept().unwrap();
        assert!(service.in_use().unwrap());
    }

    #[test]
    fn netstat_on_a_mac() {
        let out = "Active Internet connections (including servers)\n\
            Proto Recv-Q Send-Q  Local Address          Foreign Address        (state)\n\
            tcp4       0      0  127.0.0.1.49374        127.0.0.1.61234        ESTABLISHED\n\
            tcp4       0      0  127.0.0.1.61234        127.0.0.1.49374        ESTABLISHED\n\
            tcp4       0      0  127.0.0.1.8787         127.0.0.1.50000        TIME_WAIT\n\
            tcp4       0      0  127.0.0.1.50001        *.*                    LISTEN\n";
        assert!(listed(out, 49374));
        assert!(!listed(out, 9374) && !listed(out, 8787) && !listed(out, 50001));
    }

    #[tokio::test]
    async fn ending_it_takes_its_registration_away_but_not_the_next_ones() {
        let places = Places::under(&temp_dir("service-end"));
        let sleeper = || {
            let (program, args): (_, &[&str]) = if cfg!(windows) { ("ping", &["-n", "60", "127.0.0.1"]) } else { ("sleep", &["60"]) };
            std::process::Command::new(program).args(args).stdout(std::process::Stdio::null()).spawn().unwrap()
        };
        let mut child = sleeper();
        let service = register(&places, "a", child.id(), "http://127.0.0.1:1");
        // Reaped as it ends: a child of this test's would stay as a zombie on Unix.
        let waiting = std::thread::spawn(move || child.wait().unwrap());
        service.end().await.unwrap();
        assert!(!waiting.join().unwrap().success());
        assert!(Service::registered(&places).is_none());

        let mut child = sleeper();
        let service = register(&places, "a", child.id(), "http://127.0.0.1:1");
        let next = register(&places, "b", 7, "http://127.0.0.1:1");
        let waiting = std::thread::spawn(move || child.wait().unwrap());
        service.end().await.unwrap();
        waiting.join().unwrap();
        assert!(Service::registered(&places).unwrap().is(&next));
    }
}
