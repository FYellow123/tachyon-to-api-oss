//! The shares of the file server the user can read.
//!
//! Windows: the server's disk shares (NetShareEnum), opened as \\server\share with the user's own
//! logon; nothing to log in to. macOS: the shares the user mounted from the server (Finder's
//! "Connect to Server"), wherever they are mounted.

use std::path::PathBuf;

use crate::problem::Problem;

#[derive(Debug, Clone, PartialEq)]
pub struct Share {
    /// As the server names it, e.g. "10.全社共有".
    pub name: String,
    /// Where its files are: \\server\share, or its mount point.
    pub root: PathBuf,
}

/// The shares whose top folder can be listed, sorted by name; Err when the server cannot be asked
/// or has none for this user. Blocking: it asks the server.
pub fn readable(server: &str) -> Result<Vec<Share>, Problem> {
    let mut shares: Vec<Share> = listed(server)?.into_iter().filter(|share| std::fs::read_dir(&share.root).is_ok()).collect();
    shares.sort_by(|a, b| a.name.cmp(&b.name));
    if shares.is_empty() {
        return Err(none(server));
    }
    Ok(shares)
}

#[cfg(windows)]
fn none(server: &str) -> Problem {
    Problem::new("smb.no_share").arg("server", server)
}

#[cfg(not(windows))]
fn none(server: &str) -> Problem {
    Problem::new("smb.not_mounted").arg("server", server)
}

/// The server's disk shares (not the administrative ones like C$ and IPC$).
#[cfg(windows)]
fn listed(server: &str) -> Result<Vec<Share>, Problem> {
    use windows_sys::Win32::NetworkManagement::NetManagement::{NetApiBufferFree, MAX_PREFERRED_LENGTH};
    use windows_sys::Win32::Storage::FileSystem::{NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE};
    const ERROR_MORE_DATA: u32 = 234;

    let host: Vec<u16> = format!(r"\\{server}").encode_utf16().chain([0]).collect();
    let mut names = Vec::new();
    let mut resume = 0u32;
    loop {
        let mut buffer = std::ptr::null_mut::<u8>();
        let (mut read, mut total) = (0u32, 0u32);
        // SAFETY: `host` is NUL-terminated and outlives the call; the others are out parameters.
        let code = unsafe { NetShareEnum(host.as_ptr(), 1, &mut buffer, MAX_PREFERRED_LENGTH, &mut read, &mut total, &mut resume) };
        if !buffer.is_null() {
            if code == 0 || code == ERROR_MORE_DATA {
                // SAFETY: on these codes the buffer holds `read` SHARE_INFO_1 records, whose names
                // are NUL-terminated strings inside the same buffer.
                let entries = unsafe { std::slice::from_raw_parts(buffer.cast::<SHARE_INFO_1>(), read as usize) };
                for entry in entries.iter().filter(|e| e.shi1_type == STYPE_DISKTREE && !e.shi1_netname.is_null()) {
                    // SAFETY: a NUL-terminated string inside the buffer, not freed yet (see above).
                    names.push(unsafe { String::from_utf16_lossy(windows_core::PWSTR(entry.shi1_netname).as_wide()) });
                }
            }
            // SAFETY: the buffer came from NetShareEnum and is not used after this.
            unsafe { NetApiBufferFree(buffer.cast()) };
        }
        match code {
            0 => break,
            ERROR_MORE_DATA => {}
            code => return Err(Problem::new("smb.unreachable").arg("server", server).because(std::io::Error::from_raw_os_error(code as i32))),
        }
    }
    Ok(names.into_iter().map(|name| Share { root: PathBuf::from(format!(r"\\{server}\{name}")), name }).collect())
}

/// The SMB volumes mounted from the server.
#[cfg(target_os = "macos")]
fn listed(server: &str) -> Result<Vec<Share>, Problem> {
    use std::sync::Mutex;
    // getmntinfo answers from one buffer of its own: one caller at a time.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut mounts: *mut libc::statfs = std::ptr::null_mut();
    // SAFETY: getmntinfo points `mounts` at `count` records it owns, valid until its next call.
    let count = unsafe { libc::getmntinfo(&mut mounts, libc::MNT_NOWAIT) };
    if count <= 0 || mounts.is_null() {
        return Err(Problem::new("smb.mounts"));
    }
    // SAFETY: `count` records at `mounts`, checked above; read before the next getmntinfo (ONE).
    let mounts = unsafe { std::slice::from_raw_parts(mounts, count as usize) };
    // A fixed-size field, NUL-terminated by the kernel (cut at its end if it were not).
    let text = |chars: &[libc::c_char]| {
        let bytes: Vec<u8> = chars.iter().map(|&c| c as u8).take_while(|&b| b != 0).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    Ok(mounts
        .iter()
        .filter(|mount| text(&mount.f_fstypename) == "smbfs")
        .filter_map(|mount| Some(Share { name: mounted_share(&text(&mount.f_mntfromname), server)?, root: PathBuf::from(text(&mount.f_mntonname)) }))
        .collect())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn listed(_server: &str) -> Result<Vec<Share>, Problem> {
    Err(Problem::new("smb.unsupported"))
}

/// The share a mounted SMB volume comes from, if it is one of `server`'s:
/// "//user@fileserver/10.%E5%85%A8%E7%A4%BE" -> "10.全社". The server may be named in full
/// (fileserver.corp.example), and the user with a domain ("CORP;user").
#[cfg(any(target_os = "macos", test))]
fn mounted_share(from: &str, server: &str) -> Option<String> {
    let (host, share) = from.strip_prefix("//")?.split_once('/')?;
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    if !same_host(host, server) {
        return None;
    }
    let share = percent_encoding::percent_decode_str(share.trim_matches('/')).decode_utf8_lossy().to_string();
    (!share.is_empty()).then_some(share)
}

/// "FILESERVER" and "fileserver.corp.example" are the server "fileserver".
pub(super) fn same_host(host: &str, server: &str) -> bool {
    let (host, server) = (host.to_ascii_lowercase(), server.to_ascii_lowercase());
    !server.is_empty() && (host == server || host.strip_prefix(server.as_str()).is_some_and(|rest| rest.starts_with('.')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounted_volumes_are_matched_to_the_server() {
        assert_eq!(mounted_share("//alice@fileserver/d_share", "fileserver").as_deref(), Some("d_share"));
        let japanese = "//CORP;alice@FILESERVER.corp.example/10.%E5%85%A8%E7%A4%BE%E5%85%B1%E6%9C%89";
        assert_eq!(mounted_share(japanese, "fileserver").as_deref(), Some("10.全社共有"));
        assert_eq!(mounted_share("//guest:@fileserver/a%20b/", "fileserver").as_deref(), Some("a b"));
        assert_eq!(mounted_share("//alice@fileserver0/d_share", "fileserver"), None);
        assert_eq!(mounted_share("//alice@nas/d_share", "fileserver"), None);
        assert_eq!(mounted_share("//alice@fileserver/", "fileserver"), None);
        assert_eq!(mounted_share("/dev/disk3s1", "fileserver"), None);
        assert!(same_host("FILESERVER.corp.example", "fileserver") && !same_host("fileserver", ""));
    }
}
