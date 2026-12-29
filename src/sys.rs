//! What Unix and Windows do differently, in one place: other processes, files that only
//! their owner may read, and how a program is started apart from the terminal it was
//! started from.
//!
use std::path::Path;

#[cfg(unix)]
pub use std::os::fd::{AsRawFd, OwnedFd, RawFd};
#[cfg(unix)]
pub use std::os::unix::net::UnixStream as LinkStream;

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

/// Start a program apart from this one, with this environment, writing to the end of
/// `log`: in a session of its own, so that a terminal that closes doesn't take it along.
/// It is reaped if it ends while this one runs.
#[cfg(unix)]
pub fn start_apart(
    program: &Path,
    args: &[&str],
    env: &[(std::ffi::OsString, std::ffi::OsString)],
    log: &Path,
) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)?;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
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
    ConsoleModes, Keys, Resizes, Stops, all_pids, argv, born_ms, environment_block, hostname,
    kill_group, own_group, parent, parent_id, private, private_dir, quoted_line,
    read_sequences_out, runnable, same_user, set_mode, start_apart, start_with, try_lock,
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

    /// Start a program apart from this one, with this environment, writing to the end of
    /// `log`: with a console of its own that nobody sees, which its programs share, out
    /// of the job that may end this one's programs with it where that job allows, and in
    /// the log's folder, so that it holds no project folder open, which Windows wouldn't
    /// then let anyone delete.
    ///
    /// It gets no handle of this one's but the three it is given. A program started on
    /// Windows the usual way gets every handle that may be handed on, and this one may
    /// hold others than its own standard input and output: `cmd`, which runs a plugin's
    /// script, hands on what a redirection replaced too. One that outlives this one would
    /// hold them open, and what started this one, as Claude Code or Codex starts a hook,
    /// would wait for its output to end as long as it runs.
    pub fn start_apart(
        program: &Path,
        args: &[&str],
        env: &[(std::ffi::OsString, std::ffi::OsString)],
        log: &Path,
    ) -> std::io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        let open_log = || {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)
        };
        let (input, output, error) = (std::fs::File::open("NUL")?, open_log()?, open_log()?);
        start_with(
            program,
            args,
            env,
            log.parent().unwrap_or(log),
            [
                input.as_raw_handle(),
                output.as_raw_handle(),
                error.as_raw_handle(),
            ],
        )
    }

    /// Start a program apart from this one, as [`start_apart`] does, in `folder`, with
    /// these three handles of this one's as its standard input, output and error, and no
    /// other.
    pub fn start_with(
        program: &Path,
        args: &[&str],
        env: &[(std::ffi::OsString, std::ffi::OsString)],
        folder: &Path,
        handed: [HANDLE; 3],
    ) -> std::io::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
        use windows_sys::Win32::System::Threading::{
            CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
            EXTENDED_STARTUPINFO_PRESENT, InitializeProcThreadAttributeList,
            LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION,
            STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute,
        };
        let failed = std::io::Error::last_os_error;
        for h in handed {
            if unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
                return Err(failed());
            }
        }
        // The one attribute: which handles it gets.
        let mut size = 0usize;
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size) };
        let mut room = vec![0u64; size.div_ceil(8)];
        let list: LPPROC_THREAD_ATTRIBUTE_LIST = room.as_mut_ptr().cast();
        if unsafe { InitializeProcThreadAttributeList(list, 1, 0, &mut size) } == 0 {
            return Err(failed());
        }
        struct List(LPPROC_THREAD_ATTRIBUTE_LIST);
        impl Drop for List {
            fn drop(&mut self) {
                unsafe { DeleteProcThreadAttributeList(self.0) };
            }
        }
        let _list = List(list);
        let given = unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handed.as_ptr().cast(),
                std::mem::size_of_val(&handed),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if given == 0 {
            return Err(failed());
        }
        let mut start = STARTUPINFOEXW::default();
        start.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        start.StartupInfo.hStdInput = handed[0];
        start.StartupInfo.hStdOutput = handed[1];
        start.StartupInfo.hStdError = handed[2];
        start.lpAttributeList = list;
        let wide = |s: &std::ffi::OsStr| -> Vec<u16> { s.encode_wide().chain([0]).collect() };
        let program_w = wide(program.as_os_str());
        let mut line = quoted_line(program.as_os_str(), args);
        let block = environment_block(env);
        let folder_w = wide(folder.as_os_str());
        let apart = CREATE_NEW_PROCESS_GROUP
            | CREATE_NO_WINDOW
            | EXTENDED_STARTUPINFO_PRESENT
            | CREATE_UNICODE_ENVIRONMENT;
        let mut started = PROCESS_INFORMATION::default();
        for flags in [apart | CREATE_BREAKAWAY_FROM_JOB, apart] {
            let ok = unsafe {
                CreateProcessW(
                    program_w.as_ptr(),
                    line.as_mut_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    1,
                    flags,
                    block.as_ptr().cast(),
                    folder_w.as_ptr(),
                    &start.StartupInfo,
                    &mut started,
                )
            };
            if ok != 0 {
                unsafe {
                    CloseHandle(started.hThread);
                    CloseHandle(started.hProcess);
                }
                return Ok(());
            }
            // A job that may not be left: started in it, then.
            let e = failed();
            if e.raw_os_error() != Some(ERROR_ACCESS_DENIED as i32) {
                return Err(e);
            }
        }
        Err(failed())
    }

    /// The command line that hands a program these arguments, quoted as programs read them
    /// back (as `CommandLineToArgvW` and Rust do).
    pub fn quoted_line(program: &std::ffi::OsStr, args: &[&str]) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        let (quote, slash, space, tab) = (b'"' as u16, b'\\' as u16, b' ' as u16, b'\t' as u16);
        let mut line = Vec::new();
        let words = std::iter::once(program.encode_wide().collect::<Vec<u16>>())
            .chain(args.iter().map(|a| a.encode_utf16().collect()));
        for (n, word) in words.enumerate() {
            if n > 0 {
                line.push(space);
            }
            if !word.is_empty() && !word.iter().any(|&c| c == space || c == tab || c == quote) {
                line.extend(word);
                continue;
            }
            line.push(quote);
            let mut slashes = 0;
            for c in word {
                if c == slash {
                    slashes += 1;
                    continue;
                }
                let more = if c == quote { slashes * 2 + 1 } else { slashes };
                line.extend(std::iter::repeat_n(slash, more));
                line.push(c);
                slashes = 0;
            }
            line.extend(std::iter::repeat_n(slash, slashes * 2));
            line.push(quote);
        }
        line.push(0);
        line
    }

    /// An environment for CreateProcessW: `NAME=value` each, by name, in which Windows
    /// doesn't tell upper case from lower, the later of two the same.
    pub fn environment_block(env: &[(std::ffi::OsString, std::ffi::OsString)]) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        let mut vars: std::collections::BTreeMap<
            String,
            (&std::ffi::OsString, &std::ffi::OsString),
        > = std::collections::BTreeMap::new();
        for (k, v) in env {
            vars.insert(k.to_string_lossy().to_uppercase(), (k, v));
        }
        let mut block = Vec::new();
        for (k, v) in vars.values() {
            block.extend(k.encode_wide());
            block.push(b'=' as u16);
            block.extend(v.encode_wide());
            block.push(0);
        }
        if block.is_empty() {
            block.push(0);
        }
        block.push(0);
        block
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

    /// Have the console this process writes to read the escape sequences it is sent, as
    /// a terminal does, rather than show them as text. Nothing where it writes elsewhere.
    pub fn read_sequences_out() {
        use windows_sys::Win32::System::Console::{
            ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode,
            GetStdHandle, STD_OUTPUT_HANDLE, SetConsoleMode,
        };
        let out = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        let mut mode = 0u32;
        if unsafe { GetConsoleMode(out, &mut mode) } != 0 {
            let wanted = mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
            unsafe { SetConsoleMode(out, wanted) };
        }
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

    /// The console this process runs in, set up as a terminal is for the TUI: what is
    /// typed comes as a terminal sends it, keys as escape sequences, with nothing taken
    /// for editing a line, Ctrl-C included; what is written is read as escape sequences;
    /// and Quick Edit leaves the mouse to the TUI. How it was comes back when this goes.
    pub struct ConsoleModes {
        was: Vec<(HANDLE, u32)>,
    }

    impl ConsoleModes {
        pub fn set() -> ConsoleModes {
            use windows_sys::Win32::System::Console::{
                ENABLE_ECHO_INPUT, ENABLE_EXTENDED_FLAGS, ENABLE_LINE_INPUT,
                ENABLE_PROCESSED_INPUT, ENABLE_PROCESSED_OUTPUT, ENABLE_QUICK_EDIT_MODE,
                ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode,
                GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode,
            };
            let mut was = Vec::new();
            let mut change = |which, set: u32, clear: u32| {
                let h = unsafe { GetStdHandle(which) };
                let mut mode = 0u32;
                if unsafe { GetConsoleMode(h, &mut mode) } != 0 {
                    was.push((h, mode));
                    unsafe { SetConsoleMode(h, (mode | set) & !clear) };
                }
            };
            change(
                STD_INPUT_HANDLE,
                ENABLE_VIRTUAL_TERMINAL_INPUT | ENABLE_EXTENDED_FLAGS,
                ENABLE_LINE_INPUT
                    | ENABLE_ECHO_INPUT
                    | ENABLE_PROCESSED_INPUT
                    | ENABLE_QUICK_EDIT_MODE,
            );
            change(
                STD_OUTPUT_HANDLE,
                ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
                0,
            );
            ConsoleModes { was }
        }
    }

    impl Drop for ConsoleModes {
        fn drop(&mut self) {
            use windows_sys::Win32::System::Console::SetConsoleMode;
            for (h, mode) in &self.was {
                unsafe { SetConsoleMode(*h, *mode) };
            }
        }
    }

    /// What is typed in the console, as UTF-8: read a whole key at a time, as the console
    /// gives it, by a thread of its own. Ctrl-Z comes as itself, not as an end.
    pub struct Keys {
        typed: tokio::sync::mpsc::Receiver<Vec<u8>>,
        rest: Vec<u8>,
    }

    impl Keys {
        pub fn new() -> std::io::Result<Keys> {
            use windows_sys::Win32::System::Console::{
                GetConsoleMode, GetStdHandle, ReadConsoleW, STD_INPUT_HANDLE,
            };
            let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) } as usize;
            let mut mode = 0u32;
            let console = unsafe { GetConsoleMode(input as HANDLE, &mut mode) } != 0;
            let (tx, typed) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
            std::thread::Builder::new()
                .name("keys".into())
                .spawn(move || {
                    if !console {
                        // A pipe, as some terminals give: its bytes as they come.
                        use std::io::Read;
                        let mut buf = vec![0u8; 4096];
                        while let Ok(n @ 1..) = std::io::stdin().read(&mut buf) {
                            if tx.blocking_send(buf[..n].to_vec()).is_err() {
                                break;
                            }
                        }
                        return;
                    }
                    let mut wide = vec![0u16; 4096];
                    // The first half of a character that came at the end of a read.
                    let mut half: Option<u16> = None;
                    loop {
                        let mut n = 0u32;
                        let ok = unsafe {
                            ReadConsoleW(
                                input as HANDLE,
                                wide.as_mut_ptr().cast(),
                                wide.len() as u32,
                                &mut n,
                                std::ptr::null(),
                            )
                        };
                        if ok == 0 {
                            break;
                        }
                        let mut units: Vec<u16> = half.take().into_iter().collect();
                        units.extend_from_slice(&wide[..n as usize]);
                        if units.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) {
                            half = units.pop();
                        }
                        if units.is_empty() {
                            continue;
                        }
                        let text = String::from_utf16_lossy(&units);
                        if tx.blocking_send(text.into_bytes()).is_err() {
                            break;
                        }
                    }
                })?;
            Ok(Keys {
                typed,
                rest: Vec::new(),
            })
        }

        /// What was typed since, at most `buf.len()` bytes; 0 once the console is gone.
        pub async fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.rest.is_empty() {
                match self.typed.recv().await {
                    Some(bytes) => self.rest = bytes,
                    None => return Ok(0),
                }
            }
            let n = self.rest.len().min(buf.len());
            buf[..n].copy_from_slice(&self.rest[..n]);
            self.rest.drain(..n);
            Ok(n)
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

#[cfg(all(test, windows))]
mod tests {
    use super::windows::{environment_block, quoted_line};
    use std::ffi::OsString;

    /// What a program reads back from a command line, as `CommandLineToArgvW` splits it.
    fn read_back(line: &[u16]) -> Vec<String> {
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::UI::Shell::CommandLineToArgvW;
        let mut n = 0;
        let args = unsafe { CommandLineToArgvW(line.as_ptr(), &mut n) };
        assert!(!args.is_null());
        let words = (0..n as usize)
            .map(|i| {
                let p = unsafe { *args.add(i) };
                let len = (0..).take_while(|j| unsafe { *p.add(*j) } != 0).count();
                String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) })
            })
            .collect();
        unsafe { LocalFree(args.cast()) };
        words
    }

    #[test]
    fn a_program_started_apart_reads_its_arguments_back_as_they_were() {
        let program = r"C:\Program Files\Odnu\odnu.exe";
        let args = [
            "server",
            "two words",
            "",
            r#"a "quoted" word"#,
            r"ends with a slash\",
            r"C:\Users\Ann Lee\",
            r#"slashes \\" then a quote"#,
            "tab\there",
        ];
        let line = quoted_line(program.as_ref(), &args);
        let mut want = vec![program.to_string()];
        want.extend(args.iter().map(|a| a.to_string()));
        assert_eq!(read_back(&line), want);
    }

    #[test]
    fn its_environment_has_each_name_once_by_name_the_later_kept() {
        let env: Vec<(OsString, OsString)> = [("Path", "a"), ("ODNU_X", "1"), ("PATH", "b")]
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect();
        let block = String::from_utf16(&environment_block(&env)).unwrap();
        assert_eq!(block, "ODNU_X=1\0PATH=b\0\0");
        assert_eq!(environment_block(&[]), [0, 0]);
    }
}
