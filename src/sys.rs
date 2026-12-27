//! What Unix and Windows do differently, in one place: other processes, files that only
//! their owner may read, and how a program is started apart from the terminal it was
//! started from.
//!
//! On Windows, Odnu records agents that run in windows of their own, through their
//! plugins. Its own terminals, which hand a PTY from one process to another, are Unix
//! only for now: there, [`OwnedFd`] and [`LinkStream`] are types that never hold a
//! value, so the code that uses them builds and is never reached.

use std::path::Path;

#[cfg(unix)]
pub use std::os::fd::{AsRawFd, OwnedFd, RawFd};
#[cfg(unix)]
pub use std::os::unix::net::UnixStream as LinkStream;

#[cfg(windows)]
pub use windows::{AsRawFd, LinkStream, OwnedFd, RawFd};

/// Stop a process at once, with what it started: on Unix, its process group, which
/// [`own_group`] gave it.
#[cfg(unix)]
pub fn kill_group(pid: u32) {
    if pid > 0 {
        unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
    }
}

/// A path with its links followed, as [`std::fs::canonicalize`] gives it, but on Windows
/// without the `\\?\` it puts before a path there, which git and many other programs
/// don't take. A path too long to be written without it keeps it.
pub fn real(path: impl AsRef<Path>) -> std::io::Result<std::path::PathBuf> {
    let real = std::fs::canonicalize(path)?;
    #[cfg(windows)]
    if let Some(rest) = real.to_str().and_then(|r| r.strip_prefix(r"\\?\")) {
        let plain = match rest.strip_prefix(r"UNC\") {
            Some(share) => format!(r"\\{share}"),
            None if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
            None => return Ok(real),
        };
        if plain.len() < 260 {
            return Ok(std::path::PathBuf::from(plain));
        }
    }
    Ok(real)
}

/// Start a command in a group of its own, so that [`kill_group`] stops all it started.
#[cfg(unix)]
pub fn own_group(cmd: &mut std::process::Command) -> &mut std::process::Command {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0)
}

/// Start a program apart from this one: in a session of its own, so that a terminal
/// that closes doesn't take it along.
#[cfg(unix)]
pub fn spawn_detached(cmd: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt;
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn()
}

/// The process that started this one.
#[cfg(unix)]
pub fn parent_id() -> u32 {
    std::os::unix::process::parent_id()
}

/// `path`, when it is a file that may be run.
#[cfg(unix)]
pub fn runnable(path: &Path) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && meta.permissions().mode() & 0o111 != 0).then(|| path.to_path_buf())
}

/// Set a file's permission bits, where there are any.
#[cfg(unix)]
pub fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

/// A file made with these options can be read by its owner alone (`0o600`). Windows
/// keeps a user's own folders to the user already.
#[cfg(unix)]
pub fn private(opts: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    use std::os::unix::fs::OpenOptionsExt;
    opts.mode(0o600)
}

/// A folder made with this builder is its owner's alone (`0o700`).
#[cfg(unix)]
pub fn private_dir(builder: &mut std::fs::DirBuilder) -> &mut std::fs::DirBuilder {
    use std::os::unix::fs::DirBuilderExt;
    builder.mode(0o700)
}

/// A path that a program wrote as bytes, such as git.
#[cfg(unix)]
pub fn path_from_bytes(bytes: &[u8]) -> std::path::PathBuf {
    use std::os::unix::ffi::OsStrExt;
    std::path::PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

/// Take `file`'s lock while nobody else holds it: `Ok(false)` while another does. The
/// lock goes with the file, however the program ends.
#[cfg(unix)]
pub fn try_lock(file: &std::fs::File) -> std::io::Result<bool> {
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(true);
    }
    let e = std::io::Error::last_os_error();
    match e.raw_os_error() {
        Some(libc::EWOULDBLOCK | libc::EINTR) => Ok(false),
        _ => Err(e),
    }
}

/// What asks the server to stop from outside: on Unix, TERM and INT. A hang-up doesn't:
/// detached, a closing terminal must not stop it.
#[cfg(unix)]
pub struct Stops {
    term: tokio::signal::unix::Signal,
    int: tokio::signal::unix::Signal,
    hup: tokio::signal::unix::Signal,
}

#[cfg(unix)]
impl Stops {
    pub fn new() -> std::io::Result<Stops> {
        use tokio::signal::unix::{SignalKind, signal};
        Ok(Stops {
            term: signal(SignalKind::terminate())?,
            int: signal(SignalKind::interrupt())?,
            hup: signal(SignalKind::hangup())?,
        })
    }

    /// Wait until asked to stop.
    pub async fn next(&mut self) {
        loop {
            tokio::select! {
                _ = self.term.recv() => return,
                _ = self.int.recv() => return,
                _ = self.hup.recv() => {}
            }
        }
    }
}

/// When the window this runs in changes size: on Unix, SIGWINCH.
#[cfg(unix)]
pub struct Resizes(tokio::signal::unix::Signal);

#[cfg(unix)]
impl Resizes {
    pub fn new() -> std::io::Result<Resizes> {
        use tokio::signal::unix::{SignalKind, signal};
        Ok(Resizes(signal(SignalKind::window_change())?))
    }

    pub async fn next(&mut self) {
        self.0.recv().await;
    }
}

/// This computer's name.
#[cfg(unix)]
pub fn hostname() -> Option<String> {
    let mut buf = [0u8; 256];
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return None;
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    Some(String::from_utf8_lossy(&buf[..end]).into_owned())
}

#[cfg(windows)]
pub use windows::{
    Resizes, Stops, all_pids, argv, born_ms, hostname, kill_group, own_group, parent, parent_id,
    private, private_dir, runnable, same_user, set_mode, spawn_detached, try_lock,
};

#[cfg(windows)]
mod windows {
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, FILETIME, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
        WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Security::{
        EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, GetCurrentProcess,
        GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
    };

    /// Never a value: Odnu's own terminals are Unix only for now.
    pub enum OwnedFd {}
    /// Never a value, as [`OwnedFd`].
    pub enum LinkStream {}
    pub type RawFd = i32;

    pub trait AsRawFd {
        fn as_raw_fd(&self) -> RawFd;
    }

    impl AsRawFd for OwnedFd {
        fn as_raw_fd(&self) -> RawFd {
            match *self {}
        }
    }

    impl LinkStream {
        pub fn try_clone(&self) -> std::io::Result<LinkStream> {
            match *self {}
        }
        pub fn shutdown(&self, _: std::net::Shutdown) -> std::io::Result<()> {
            match *self {}
        }
    }

    impl std::io::Write for &LinkStream {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            match **self {}
        }
        fn flush(&mut self) -> std::io::Result<()> {
            match **self {}
        }
    }

    impl From<OwnedFd> for std::fs::File {
        fn from(fd: OwnedFd) -> std::fs::File {
            match fd {}
        }
    }

    /// A handle that is closed when it goes.
    struct Handle(HANDLE);

    impl Handle {
        fn open(pid: u32, access: u32) -> Option<Handle> {
            let h = unsafe { OpenProcess(access, 0, pid) };
            (!h.is_null()).then_some(Handle(h))
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    /// When a process started, in milliseconds since the epoch, while it runs.
    pub fn born_ms(pid: u32) -> Option<u64> {
        let h = Handle::open(pid, PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION)?;
        if unsafe { WaitForSingleObject(h.0, 0) } != WAIT_TIMEOUT {
            return None;
        }
        let mut times = [FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        }; 4];
        let [created, exited, kernel, user] = &mut times;
        if unsafe { GetProcessTimes(h.0, created, exited, kernel, user) } == 0 {
            return None;
        }
        let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        // From 100 ns since 1601 to ms since 1970.
        Some(ticks.checked_sub(116_444_736_000_000_000)? / 10_000)
    }

    /// Every process, with its parent and the name of its program.
    fn snapshot() -> Vec<(u32, u32, String)> {
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == INVALID_HANDLE_VALUE {
            return Vec::new();
        }
        let snap = Handle(snap);
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut all = Vec::new();
        let mut more = unsafe { Process32FirstW(snap.0, &mut entry) } != 0;
        while more {
            let name = &entry.szExeFile;
            let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
            let name = String::from_utf16_lossy(&name[..end]);
            all.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
            more = unsafe { Process32NextW(snap.0, &mut entry) } != 0;
        }
        all
    }

    pub fn all_pids() -> Vec<u32> {
        snapshot().into_iter().map(|(pid, ..)| pid).collect()
    }

    /// The process that started this one. Windows keeps the number after that process
    /// has ended, and may give it to another one: a parent that started after its child
    /// isn't its parent.
    pub fn parent(pid: u32) -> Option<u32> {
        let (_, parent, _) = snapshot().into_iter().find(|(p, ..)| *p == pid)?;
        let born = born_ms(pid)?;
        born_ms(parent).filter(|b| *b <= born).map(|_| parent)
    }

    pub fn parent_id() -> u32 {
        parent(std::process::id()).unwrap_or(0)
    }

    /// A process's arguments, from its command line; where Windows won't tell those, its
    /// program's name alone.
    pub fn argv(pid: u32) -> Option<Vec<String>> {
        command_line(pid).or_else(|| {
            let (.., name) = snapshot().into_iter().find(|(p, ..)| *p == pid)?;
            Some(vec![name])
        })
    }

    fn command_line(pid: u32) -> Option<Vec<String>> {
        use windows_sys::Wdk::System::Threading::{
            NtQueryInformationProcess, ProcessCommandLineInformation,
        };
        use windows_sys::Win32::Foundation::UNICODE_STRING;
        use windows_sys::Win32::UI::Shell::CommandLineToArgvW;
        let h = Handle::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        // A UNICODE_STRING, then the characters it points to.
        let mut buf = vec![0u64; 4096];
        let mut len = 0u32;
        let size = (buf.len() * 8) as u32;
        let status = unsafe {
            NtQueryInformationProcess(
                h.0,
                ProcessCommandLineInformation,
                buf.as_mut_ptr().cast(),
                size,
                &mut len,
            )
        };
        if status < 0 {
            return None;
        }
        let line = unsafe { &*(buf.as_ptr() as *const UNICODE_STRING) };
        if line.Buffer.is_null() || line.Length == 0 {
            return None;
        }
        let chars =
            unsafe { std::slice::from_raw_parts(line.Buffer, usize::from(line.Length / 2)) };
        let mut line: Vec<u16> = chars.to_vec();
        line.push(0);
        let mut n = 0;
        let args = unsafe { CommandLineToArgvW(line.as_ptr(), &mut n) };
        if args.is_null() {
            return None;
        }
        let argv = (0..usize::try_from(n).unwrap_or(0))
            .map(|i| unsafe {
                let arg = *args.add(i);
                let len = (0..).take_while(|j| *arg.add(*j) != 0).count();
                String::from_utf16_lossy(std::slice::from_raw_parts(arg, len))
            })
            .collect();
        unsafe { LocalFree(args.cast()) };
        Some(argv)
    }

    /// Stop a process at once, and every process it started.
    pub fn kill_group(pid: u32) {
        let all = snapshot();
        let mut doomed = vec![pid];
        let mut i = 0;
        while i < doomed.len() {
            let above = doomed[i];
            doomed.extend(all.iter().filter(|(_, p, _)| *p == above).map(|(c, ..)| *c));
            i += 1;
        }
        // The parent first, so it starts nothing more; then what it had started.
        for pid in doomed {
            if let Some(h) = Handle::open(pid, PROCESS_TERMINATE) {
                unsafe { TerminateProcess(h.0, 1) };
            }
        }
    }

    /// No console window of its own, and Ctrl-C in this one doesn't reach it.
    pub fn own_group(cmd: &mut std::process::Command) -> &mut std::process::Command {
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)
    }

    /// Start a program apart from this one: with a console of its own that nobody sees,
    /// which its programs share, out of the job that may end this one's programs with it
    /// where that job allows.
    ///
    /// A program started on Windows gets every handle of this one's that may be handed
    /// on, its own standard input and output included, whatever it was given in their
    /// place. One that outlives this one would hold them open: what started this one, as
    /// Claude Code starts a hook, would wait for this one's output to end as long as it
    /// runs. So they are handed on no more, from now on.
    pub fn spawn_detached(cmd: &mut std::process::Command) -> std::io::Result<std::process::Child> {
        use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
        use windows_sys::Win32::System::Console::{
            GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        };
        for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let h = unsafe { GetStdHandle(which) };
            if !h.is_null() && h != INVALID_HANDLE_VALUE {
                unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0) };
            }
        }
        let apart = CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW;
        match cmd
            .creation_flags(apart | CREATE_BREAKAWAY_FROM_JOB)
            .spawn()
        {
            Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {
                cmd.creation_flags(apart).spawn()
            }
            spawned => spawned,
        }
    }

    /// `path`, or `path` with one of the endings Windows runs (`PATHEXT`), when that
    /// is a file.
    pub fn runnable(path: &Path) -> Option<std::path::PathBuf> {
        let endings = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
        let endings: Vec<&str> = endings.split(';').filter(|e| e.starts_with('.')).collect();
        let has_one = path.extension().is_some_and(|e| {
            let e = e.to_string_lossy();
            endings.iter().any(|x| x[1..].eq_ignore_ascii_case(&e))
        });
        if has_one && path.is_file() {
            return Some(path.to_path_buf());
        }
        endings
            .iter()
            .map(|e| {
                let mut p = path.as_os_str().to_owned();
                p.push(e.to_ascii_lowercase());
                std::path::PathBuf::from(p)
            })
            .find(|p| p.is_file())
    }

    pub fn set_mode(_: &Path, _: u32) -> std::io::Result<()> {
        Ok(())
    }

    pub fn private(opts: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
        opts
    }

    pub fn private_dir(builder: &mut std::fs::DirBuilder) -> &mut std::fs::DirBuilder {
        builder
    }

    pub fn hostname() -> Option<String> {
        std::env::var("COMPUTERNAME").ok().filter(|n| !n.is_empty())
    }

    pub fn try_lock(file: &std::fs::File) -> std::io::Result<bool> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::ERROR_LOCK_VIOLATION;
        use windows_sys::Win32::Storage::FileSystem::{
            LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
        };
        let mut overlapped: windows_sys::Win32::System::IO::OVERLAPPED =
            unsafe { std::mem::zeroed() };
        let flags = LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY;
        let handle = file.as_raw_handle();
        if unsafe { LockFileEx(handle, flags, 0, u32::MAX, u32::MAX, &mut overlapped) } != 0 {
            return Ok(true);
        }
        let e = std::io::Error::last_os_error();
        match e.raw_os_error() {
            Some(code) if code == ERROR_LOCK_VIOLATION as i32 => Ok(false),
            _ => Err(e),
        }
    }

    /// When the console changes size. Windows tells only through what is read from the
    /// console, so its size is looked at four times a second.
    pub struct Resizes(Option<(u16, u16)>);

    impl Resizes {
        pub fn new() -> std::io::Result<Resizes> {
            Ok(Resizes(ratatui::crossterm::terminal::size().ok()))
        }

        pub async fn next(&mut self) {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                let now = ratatui::crossterm::terminal::size().ok();
                if now != self.0 {
                    self.0 = now;
                    return;
                }
            }
        }
    }

    /// What asks the server to stop from outside: Ctrl-C or Ctrl-Break where it runs in
    /// a console, and the console closing.
    pub struct Stops {
        c: tokio::signal::windows::CtrlC,
        brk: tokio::signal::windows::CtrlBreak,
        close: tokio::signal::windows::CtrlClose,
    }

    impl Stops {
        pub fn new() -> std::io::Result<Stops> {
            use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close};
            Ok(Stops {
                c: ctrl_c()?,
                brk: ctrl_break()?,
                close: ctrl_close()?,
            })
        }

        pub async fn next(&mut self) {
            tokio::select! {
                _ = self.c.recv() => {}
                _ = self.brk.recv() => {}
                _ = self.close.recv() => {}
            }
        }
    }

    /// What a process's token tells of one kind, as the structure Windows writes, in a
    /// buffer aligned for it.
    fn token_info(
        process: HANDLE,
        class: windows_sys::Win32::Security::TOKEN_INFORMATION_CLASS,
    ) -> Option<Vec<u64>> {
        let mut token: HANDLE = std::ptr::null_mut();
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return None;
        }
        let token = Handle(token);
        let mut buf = vec![0u64; 64];
        let mut len = 0u32;
        let size = (buf.len() * 8) as u32;
        let ok =
            unsafe { GetTokenInformation(token.0, class, buf.as_mut_ptr().cast(), size, &mut len) };
        (ok != 0).then_some(buf)
    }

    /// The user a process runs as.
    fn user_of(process: HANDLE) -> Option<Vec<u64>> {
        token_info(process, TokenUser)
    }

    fn sid_in(user: &[u64]) -> windows_sys::Win32::Security::PSID {
        unsafe { (*(user.as_ptr() as *const TOKEN_USER)).User.Sid }
    }

    /// Whether a process runs as this user: `None` where Windows won't tell, as for a
    /// process run as administrator.
    pub fn same_user(pid: u32) -> Option<bool> {
        let ours = user_of(unsafe { GetCurrentProcess() })?;
        let h = Handle::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let theirs = user_of(h.0)?;
        Some(unsafe { EqualSid(sid_in(&ours), sid_in(&theirs)) } != 0)
    }

    /// The integrity level this process runs at, as SDDL names one above the usual: `HI`
    /// as administrator, `SI` as the system. `None` for the usual one.
    pub fn raised_integrity() -> Option<&'static str> {
        use windows_sys::Win32::Security::{
            GetSidSubAuthority, GetSidSubAuthorityCount, TOKEN_MANDATORY_LABEL, TokenIntegrityLevel,
        };
        let label = token_info(unsafe { GetCurrentProcess() }, TokenIntegrityLevel)?;
        let sid = unsafe {
            (*(label.as_ptr() as *const TOKEN_MANDATORY_LABEL))
                .Label
                .Sid
        };
        let count = unsafe { *GetSidSubAuthorityCount(sid) };
        let rid = unsafe { *GetSidSubAuthority(sid, u32::from(count.checked_sub(1)?)) };
        match rid {
            // SECURITY_MANDATORY_SYSTEM_RID, SECURITY_MANDATORY_HIGH_RID.
            0x4000.. => Some("SI"),
            0x3000.. => Some("HI"),
            _ => None,
        }
    }

    /// This user's security identifier, as text (`S-1-5-21-…`).
    pub fn user_sid() -> Option<String> {
        use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
        let ours = user_of(unsafe { GetCurrentProcess() })?;
        let sid = sid_in(&ours);
        let mut text: windows_sys::core::PWSTR = std::ptr::null_mut();
        if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
            return None;
        }
        let len = (0..).take_while(|i| unsafe { *text.add(*i) } != 0).count();
        let sid = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
        unsafe { LocalFree(text.cast()) };
        Some(sid)
    }
}

#[cfg(windows)]
pub use windows::{raised_integrity, user_sid};
