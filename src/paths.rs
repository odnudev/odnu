//! Where things live. `ODNU_SOCKET` (set inside every terminal) wins, so agents
//! always talk to the server that runs them.

use std::path::PathBuf;

#[cfg(unix)]
pub fn uid() -> u32 {
    unsafe { libc::getuid() }
}

/// Private per-user runtime directory (0700). On Windows, in the user's own temporary
/// folder, which only they may open.
pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ODNU_RUNTIME_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(unix)]
    {
        if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
            return PathBuf::from(dir).join("odnu");
        }
        std::env::temp_dir().join(format!("odnu-{}", uid()))
    }
    #[cfg(windows)]
    std::env::temp_dir().join("odnu")
}

/// The session a command talks to unless `--session` names another.
pub const DEFAULT_SESSION: &str = "default";

pub fn socket_path(session: &str) -> PathBuf {
    if let Some(sock) = std::env::var_os("ODNU_SOCKET")
        && session == DEFAULT_SESSION
    {
        return PathBuf::from(sock);
    }
    runtime_dir().join(format!("{session}.sock"))
}

pub fn log_path(session: &str) -> PathBuf {
    runtime_dir().join(format!("{session}.log"))
}

/// Odnu's name before 0.12. What it saved is read where Odnu has nothing of its own.
const OLD_NAME: &str = "corral";

/// Where state that outlives a reboot is kept, such as the list of repositories
/// with a saved ledger. Unlike the runtime directory, it isn't cleared at boot.
pub fn state_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ODNU_STATE_DIR") {
        return PathBuf::from(dir);
    }
    state_home().join("odnu")
}

/// Where corral kept its state, unless `ODNU_STATE_DIR` puts Odnu's elsewhere.
pub fn old_state_dir() -> Option<PathBuf> {
    if std::env::var_os("ODNU_STATE_DIR").is_some() {
        return None;
    }
    Some(state_home().join(OLD_NAME))
}

/// On Windows, `%LOCALAPPDATA%`, which stays on this computer.
fn state_home() -> PathBuf {
    #[cfg(windows)]
    if let Some(dir) = std::env::var_os("LOCALAPPDATA").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local").join("state"))
}

/// The home folder an environment names: `HOME`, or on Windows, where `HOME` is seldom
/// set, `USERPROFILE`.
pub fn home_in(var: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let home = var("HOME").filter(|h| !h.is_empty());
    #[cfg(windows)]
    let home = home.or_else(|| var("USERPROFILE").filter(|h| !h.is_empty()));
    home.map(PathBuf::from)
}

/// The user's home folder: `HOME`, or on Windows `USERPROFILE` where `HOME` isn't set.
pub fn home() -> PathBuf {
    let home = std::env::var_os("HOME");
    #[cfg(windows)]
    let home = home
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|h| !h.is_empty()));
    home.map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Odnu's config file, or corral's while Odnu has none.
pub fn config_path() -> PathBuf {
    if let Some(p) = std::env::var_os("ODNU_CONFIG") {
        return PathBuf::from(p);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    // On Windows, `%APPDATA%`, where programs keep what a person set.
    #[cfg(windows)]
    let base = base.or_else(|| {
        std::env::var_os("APPDATA")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
    });
    let base = base.unwrap_or_else(|| home().join(".config"));
    let path = base.join("odnu").join("config.toml");
    let old = base.join(OLD_NAME).join("config.toml");
    if !path.exists() && old.exists() {
        old
    } else {
        path
    }
}

/// `~` and `~/x` expand to the home directory, and on Windows `~\x` too.
pub fn expand(path: &str) -> PathBuf {
    let rest = path.strip_prefix("~/");
    #[cfg(windows)]
    let rest = rest.or_else(|| path.strip_prefix("~\\"));
    if path == "~" {
        home()
    } else if let Some(rest) = rest {
        home().join(rest)
    } else {
        PathBuf::from(path)
    }
}

/// Make `dir` if it isn't there, and make it private (0700). One that is already there
/// must be a folder of this user's, not a link: in a shared `/tmp`, another user could
/// make `odnu-<uid>` first and put a socket of theirs in it.
///
/// On Windows, Odnu's folders are in the user's own, which only they may open: a folder
/// there must still be a folder, not a link to somewhere else.
pub fn ensure_private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let meta = std::fs::symlink_metadata(dir)?;
    #[cfg(unix)]
    let theirs = {
        use std::os::unix::fs::MetadataExt;
        meta.uid() != uid()
    };
    #[cfg(windows)]
    let theirs = false;
    if !meta.is_dir() || theirs {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{} isn't a folder of yours", dir.display()),
        ));
    }
    crate::sys::set_mode(dir, 0o700)
}

/// Write a file only its owner can read, all at once.
pub fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        ensure_private_dir(dir)?;
    }
    let tmp = path.with_extension("tmp");
    crate::sys::private(
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true),
    )
    .open(&tmp)?
    .write_all(bytes)?;
    std::fs::rename(&tmp, path)
}

/// The longest path a Unix socket can have here, in bytes: 107 on Linux, 103 on macOS.
#[cfg(unix)]
pub fn socket_path_max() -> usize {
    let addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    addr.sun_path.len() - 1
}

/// Room for a session's socket and for its holders' (`<stem>.held/t<id>.<ms>.sock`, at
/// most 29 bytes for the last part). macOS's per-user temporary folder takes half of
/// what a socket path may be, so a deep runtime folder or a long session name can run
/// out: say so when the server starts, rather than at each terminal.
///
/// On Windows the server listens on a named pipe, whose name is short whatever the path.
#[cfg(windows)]
pub fn check_socket_room(_: &std::path::Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(unix)]
pub fn check_socket_room(socket: &std::path::Path) -> std::io::Result<()> {
    let stem = socket.file_stem().map(|s| s.len()).unwrap_or(0);
    let parent = socket.parent().map(|p| p.as_os_str().len()).unwrap_or(0);
    let longest = (socket.as_os_str().len()).max(parent + 1 + stem + ".held/".len() + 29);
    let max = socket_path_max();
    if longest > max {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "{} leaves too little room for the sockets this session needs ({longest} bytes, at most {max} here): set ODNU_RUNTIME_DIR to a shorter folder, or use a shorter session name",
                socket.display()
            ),
        ));
    }
    Ok(())
}

/// The user at the other end of a Unix socket.
#[cfg(unix)]
pub fn peer_uid(fd: std::os::fd::RawFd) -> std::io::Result<u32> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let mut cred = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        let got = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        };
        if got != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(cred.uid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        let (mut uid, mut gid) = (0, 0);
        if unsafe { libc::getpeereid(fd, &mut uid, &mut gid) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(uid)
    }
}

/// The uid at the other end of a Unix socket, when that is another user. Root counts
/// as this user, since no permission keeps it out anyway.
#[cfg(unix)]
pub fn other_user(fd: std::os::fd::RawFd) -> std::io::Result<Option<u32>> {
    let peer = peer_uid(fd)?;
    Ok((peer != uid() && peer != 0).then_some(peer))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("odnu-paths-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_runtime_folder_too_deep_for_holders_sockets_is_refused_up_front() {
        #[cfg(target_os = "linux")]
        assert_eq!(socket_path_max(), 107);
        #[cfg(target_os = "macos")]
        assert_eq!(socket_path_max(), 103);
        check_socket_room(std::path::Path::new("/tmp/odnu-501/default.sock")).unwrap();
        // macOS's own temporary folder, with the default session.
        check_socket_room(std::path::Path::new(
            "/var/folders/7z/abcdefghijklmnopqrstuvwxyz12/T/odnu-501/default.sock",
        ))
        .unwrap();
        let deep = format!("/tmp/{}/default.sock", "d".repeat(70));
        let err = check_socket_room(std::path::Path::new(&deep))
            .unwrap_err()
            .to_string();
        assert!(err.contains("ODNU_RUNTIME_DIR"), "{err}");
    }

    #[test]
    fn a_socket_peer_of_the_same_user_is_not_another_user() {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        assert_eq!(peer_uid(a.as_raw_fd()).unwrap(), uid());
        assert_eq!(other_user(b.as_raw_fd()).unwrap(), None);
    }

    #[test]
    fn a_private_dir_is_made_private_and_a_link_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("link");
        let real = dir.join("real");
        ensure_private_dir(&real).unwrap();
        let mode = std::fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        let link = dir.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let err = ensure_private_dir(&link).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Only root can give a folder to another user, so this runs only as root.
    #[test]
    fn a_folder_of_another_user_is_refused() {
        if uid() != 0 {
            return;
        }
        let dir = scratch("owner");
        let theirs = dir.join("odnu-0");
        std::fs::create_dir(&theirs).unwrap();
        std::os::unix::fs::chown(&theirs, Some(65534), Some(65534)).unwrap();
        let err = ensure_private_dir(&theirs).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
