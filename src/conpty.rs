//! A pseudo console (ConPTY): the terminal a program of Odnu's runs in on Windows. What
//! the program shows comes out of one pipe as a terminal's byte stream, and what is typed
//! goes into the other, as text and escape sequences. Closing it ends the program, with
//! whatever else it started that shares its console, as closing a terminal does on Unix.

use std::ffi::OsString;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
};

/// One pseudo console. Its program ends when it goes.
pub struct Console {
    handle: HPCON,
}

// The handle is only passed to the calls above, which Windows makes safe from any thread.
unsafe impl Send for Console {}
unsafe impl Sync for Console {}

impl Drop for Console {
    fn drop(&mut self) {
        unsafe { ClosePseudoConsole(self.handle) };
    }
}

fn size(rows: u16, cols: u16) -> COORD {
    COORD {
        X: cols.clamp(2, i16::MAX as u16) as i16,
        Y: rows.clamp(2, i16::MAX as u16) as i16,
    }
}

/// A pipe's two ends, neither handed on to programs started later.
fn pipe() -> std::io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
    if unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe {
        (
            OwnedHandle::from_raw_handle(read),
            OwnedHandle::from_raw_handle(write),
        )
    })
}

impl Console {
    /// A pseudo console of this size, with the end that takes what is typed and the end
    /// that gives what it shows.
    ///
    /// It asks nothing of the terminal on the other side: no cursor position to start
    /// from, which it would wait for before it showed anything, and keys as a terminal
    /// sends them, not as Windows Terminal's own events.
    pub fn open(rows: u16, cols: u16) -> std::io::Result<(Console, std::fs::File, std::fs::File)> {
        let (typed_from, typed) = pipe()?;
        let (shown, shown_to) = pipe()?;
        let mut handle: HPCON = 0;
        let hr = unsafe {
            use std::os::windows::io::AsRawHandle;
            CreatePseudoConsole(
                size(rows, cols),
                typed_from.as_raw_handle(),
                shown_to.as_raw_handle(),
                0,
                &mut handle,
            )
        };
        if hr < 0 {
            return Err(std::io::Error::other(format!(
                "Windows made no pseudo console (HRESULT {hr:#010x}): it needs Windows 10 1809 or later"
            )));
        }
        // The console keeps copies of its own ends: these close here.
        drop(typed_from);
        drop(shown_to);
        Ok((Console { handle }, typed.into(), shown.into()))
    }

    pub fn resize(&self, rows: u16, cols: u16) -> std::io::Result<()> {
        let hr = unsafe { ResizePseudoConsole(self.handle, size(rows, cols)) };
        if hr < 0 {
            return Err(std::io::Error::other(format!(
                "resizing the pseudo console (HRESULT {hr:#010x})"
            )));
        }
        Ok(())
    }

    /// Start `argv` in this console, in `cwd`, with exactly `env`.
    pub fn start(
        &self,
        argv: &[String],
        cwd: &Path,
        env: &[(String, String)],
    ) -> Result<Program, String> {
        let first = argv.first().ok_or("nothing to run")?;
        let found = find(first, cwd, env).ok_or_else(|| match is_path(first) {
            true => format!("{first}: no such program"),
            false => format!("{first}: not found on the program's PATH"),
        })?;
        let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
        let (program, mut line) = command_line(&found, &args);
        let env: Vec<(OsString, OsString)> = env
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect();
        let block = crate::sys::environment_block(&env);
        let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() };
        let program_w = wide(&program);
        let cwd_w = wide(cwd);
        // The one attribute: this console.
        let mut room_size = 0usize;
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut room_size) };
        let mut room = vec![0u64; room_size.div_ceil(8)];
        let list: LPPROC_THREAD_ATTRIBUTE_LIST = room.as_mut_ptr().cast();
        let failed = |what: &str| format!("{first}: {what}: {}", std::io::Error::last_os_error());
        if unsafe { InitializeProcThreadAttributeList(list, 1, 0, &mut room_size) } == 0 {
            return Err(failed("its start"));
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
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                self.handle as *const core::ffi::c_void,
                std::mem::size_of::<HPCON>(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if given == 0 {
            return Err(failed("its console"));
        }
        let mut start = STARTUPINFOEXW::default();
        start.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        // No standard handles of this process's: the program's are its console's, as
        // Windows Terminal starts one. Without this it could get this process's own.
        start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        start.lpAttributeList = list;
        let mut started = PROCESS_INFORMATION::default();
        let ok = unsafe {
            CreateProcessW(
                program_w.as_ptr(),
                line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                block.as_ptr().cast(),
                cwd_w.as_ptr(),
                &start.StartupInfo,
                &mut started,
            )
        };
        if ok == 0 {
            return Err(failed("starting it"));
        }
        unsafe { CloseHandle(started.hThread) };
        Ok(Program {
            pid: started.dwProcessId,
            process: unsafe { OwnedHandle::from_raw_handle(started.hProcess) },
        })
    }
}

/// A program started in a console.
pub struct Program {
    pub pid: u32,
    process: OwnedHandle,
}

impl Program {
    /// Wait until it has ended: its exit code.
    pub fn wait(&self) -> Option<u32> {
        use std::os::windows::io::AsRawHandle;
        let h = self.process.as_raw_handle();
        if unsafe { WaitForSingleObject(h, INFINITE) } != WAIT_OBJECT_0 {
            return None;
        }
        let mut code = 0u32;
        (unsafe { GetExitCodeProcess(h, &mut code) } != 0).then_some(code)
    }
}

/// What to run for `name`, as a shell finds it: a path as it is, from `cwd` when it is
/// relative, and a bare name in the folders on the program's `PATH` only, never in `cwd`,
/// so that a project's files are never run in place of a program. Either may leave out
/// one of the endings Windows runs (`PATHEXT`).
pub fn find(name: &str, cwd: &Path, env: &[(String, String)]) -> Option<PathBuf> {
    if is_path(name) {
        return crate::sys::runnable(&cwd.join(name));
    }
    let path = env
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    path.split(';')
        .filter(|dir| !dir.trim().is_empty())
        .find_map(|dir| crate::sys::runnable(&Path::new(dir.trim().trim_matches('"')).join(name)))
}

/// Whether `name` says where the program is, rather than naming one to look for.
fn is_path(name: &str) -> bool {
    name.contains(['\\', '/']) || Path::new(name).is_absolute()
}

/// The program Windows starts and its command line: the program itself, or for a batch
/// file (`.cmd`, `.bat`), which Windows runs only in `cmd`, `cmd` running it.
fn command_line(found: &Path, args: &[&str]) -> (PathBuf, Vec<u16>) {
    let batch = found
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    let line = crate::sys::quoted_line(found.as_os_str(), args);
    if !batch {
        return (found.to_path_buf(), line);
    }
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let cmd = Path::new(&system).join("System32").join("cmd.exe");
    // `/s` and the quotes around the whole line: cmd takes the line inside as it is.
    let mut wrapped: Vec<u16> = r#"cmd.exe /d /s /c ""#.encode_utf16().collect();
    wrapped.extend(&line[..line.len() - 1]);
    wrapped.extend("\"".encode_utf16());
    wrapped.push(0);
    (cmd, wrapped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(line: &[u16]) -> String {
        String::from_utf16_lossy(&line[..line.len() - 1])
    }

    #[test]
    fn a_batch_file_runs_in_cmd_and_a_program_as_itself() {
        let (program, line) = command_line(Path::new(r"C:\tools\codex.cmd"), &["exec", "a b"]);
        assert!(
            program.ends_with(r"System32\cmd.exe"),
            "{}",
            program.display()
        );
        assert_eq!(
            text(&line),
            r#"cmd.exe /d /s /c "C:\tools\codex.cmd exec "a b"""#
        );
        let (program, line) = command_line(Path::new(r"C:\tools\claude.exe"), &["-p"]);
        assert_eq!(program, Path::new(r"C:\tools\claude.exe"));
        assert_eq!(text(&line), r"C:\tools\claude.exe -p");
    }

    #[test]
    fn a_bare_name_is_found_on_the_programs_path_and_never_in_its_folder() {
        let at = std::env::temp_dir().join(format!("odnu-find-{}", std::process::id()));
        let (project, tools) = (at.join("project"), at.join("tools"));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&tools).unwrap();
        std::fs::write(project.join("agent.exe"), b"").unwrap();
        std::fs::write(project.join("run.cmd"), b"").unwrap();
        let env = |path: &Path| vec![("Path".to_string(), path.display().to_string())];
        assert_eq!(find("agent", &project, &env(&tools)), None);
        std::fs::write(tools.join("agent.cmd"), b"").unwrap();
        assert_eq!(
            find("agent", &project, &env(&tools)),
            Some(tools.join("agent.cmd"))
        );
        // A path is the one it names, from the program's folder.
        assert_eq!(
            find(r".\agent", &project, &env(&tools)),
            Some(project.join(r".\agent.exe"))
        );
        assert_eq!(find("run.cmd", &project, &env(&tools)), None);
        let _ = std::fs::remove_dir_all(&at);
    }
}
