//! Where things live. `CORRAL_SOCKET` (set inside every terminal) wins, so agents
//! always talk to the server that runs them.

use std::path::PathBuf;

pub fn uid() -> u32 {
    unsafe { libc::getuid() }
}

/// Private per-user runtime directory (0700).
pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("CORRAL_RUNTIME_DIR") {
        return PathBuf::from(dir);
    }
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join("corral");
    }
    std::env::temp_dir().join(format!("corral-{}", uid()))
}

pub fn socket_path(session: &str) -> PathBuf {
    if let Some(sock) = std::env::var_os("CORRAL_SOCKET")
        && session == "default"
    {
        return PathBuf::from(sock);
    }
    runtime_dir().join(format!("{session}.sock"))
}

pub fn log_path(session: &str) -> PathBuf {
    runtime_dir().join(format!("{session}.log"))
}

/// Where state that outlives a reboot is kept, such as the list of repositories
/// with a saved ledger. Unlike the runtime directory, it isn't cleared at boot.
pub fn state_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("CORRAL_STATE_DIR") {
        return PathBuf::from(dir);
    }
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local").join("state"))
        .join("corral")
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub fn config_path() -> PathBuf {
    if let Some(p) = std::env::var_os("CORRAL_CONFIG") {
        return PathBuf::from(p);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"));
    base.join("corral").join("config.toml")
}

/// `~` and `~/x` expand to the home directory.
pub fn expand(path: &str) -> PathBuf {
    if path == "~" {
        home()
    } else if let Some(rest) = path.strip_prefix("~/") {
        home().join(rest)
    } else {
        PathBuf::from(path)
    }
}

pub fn ensure_private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}
