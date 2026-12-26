//! Other processes, as macOS tells about them: libproc for a process's state, start
//! and folder, `getsid` for its session, and `sysctl` for its arguments and
//! environment. Linux reads the same from `/proc` where these are used.

use std::collections::HashMap;

/// What a process is now.
#[cfg(target_os = "macos")]
pub struct Info {
    pub zombie: bool,
    pub parent: u32,
    /// When it started, in milliseconds since the epoch.
    pub start_ms: u64,
}

/// A process this user may look at, or `None`.
#[cfg(target_os = "macos")]
pub fn info(pid: u32) -> Option<Info> {
    let mut bsd: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let n = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            &mut bsd as *mut libc::proc_bsdinfo as *mut libc::c_void,
            size,
        )
    };
    if n != size {
        return None;
    }
    Some(Info {
        zombie: bsd.pbi_status == libc::SZOMB,
        parent: bsd.pbi_ppid,
        start_ms: bsd.pbi_start_tvsec * 1000 + bsd.pbi_start_tvusec / 1000,
    })
}

/// The process session a process is in: its leader's pid.
#[cfg(target_os = "macos")]
pub fn session(pid: u32) -> Option<u32> {
    let sid = unsafe { libc::getsid(pid as libc::pid_t) };
    (sid > 0).then_some(sid as u32)
}

/// Every process there is.
#[cfg(target_os = "macos")]
pub fn all() -> Vec<u32> {
    // How many first. Some may start before the second call, so there is room for more.
    let n = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if n <= 0 {
        return Vec::new();
    }
    let mut pids: Vec<libc::pid_t> = vec![0; n as usize + 64];
    let bytes = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr() as *mut libc::c_void, bytes) };
    if got <= 0 {
        return Vec::new();
    }
    pids.truncate(got as usize);
    pids.into_iter()
        .filter(|p| *p > 0)
        .map(|p| p as u32)
        .collect()
}

/// The folder a process works in.
#[cfg(target_os = "macos")]
pub fn cwd(pid: u32) -> Option<String> {
    let mut v: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    let n = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            &mut v as *mut libc::proc_vnodepathinfo as *mut libc::c_void,
            size,
        )
    };
    if n != size {
        return None;
    }
    // A C string in a fixed buffer.
    let raw: &[u8] = unsafe {
        std::slice::from_raw_parts(
            v.pvi_cdir.vip_path.as_ptr() as *const u8,
            std::mem::size_of_val(&v.pvi_cdir.vip_path),
        )
    };
    let path = &raw[..raw.iter().position(|b| *b == 0)?];
    (!path.is_empty()).then(|| String::from_utf8_lossy(path).into_owned())
}

/// A process's environment, from `KERN_PROCARGS2`. macOS gives it for the user's own
/// processes only.
#[cfg(target_os = "macos")]
pub fn environ(pid: u32) -> Option<HashMap<String, String>> {
    procargs_environ(&procargs(pid)?)
}

/// A process's arguments, from `KERN_PROCARGS2`.
#[cfg(target_os = "macos")]
pub fn argv(pid: u32) -> Option<Vec<String>> {
    procargs_argv(&procargs(pid)?)
}

#[cfg(target_os = "macos")]
fn procargs(pid: u32) -> Option<Vec<u8>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
    let mut size: libc::size_t = 0;
    let asked = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if asked != 0 || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size];
    let got = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr() as *mut libc::c_void,
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if got != 0 {
        return None;
    }
    buf.truncate(size);
    Some(buf)
}

/// A `KERN_PROCARGS2` answer: the argument count (a C int), the executable's path,
/// NULs up to the arguments, the arguments, then the environment, each ended by a
/// NUL, up to an empty string. Gives the count and the strings after the path.
fn procargs_parts(buf: &[u8]) -> Option<(usize, Vec<&[u8]>)> {
    let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?);
    let rest = buf.get(4..)?;
    let rest = &rest[rest.iter().position(|b| *b == 0)?..];
    let rest = &rest[rest.iter().position(|b| *b != 0)?..];
    Some((argc.max(0) as usize, rest.split(|b| *b == 0).collect()))
}

/// The arguments in a `KERN_PROCARGS2` answer.
pub fn procargs_argv(buf: &[u8]) -> Option<Vec<String>> {
    let (argc, parts) = procargs_parts(buf)?;
    let argv: Vec<String> = parts
        .iter()
        .take(argc)
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect();
    (argv.len() == argc).then_some(argv)
}

/// The environment in a `KERN_PROCARGS2` answer.
pub fn procargs_environ(buf: &[u8]) -> Option<HashMap<String, String>> {
    let (argc, parts) = procargs_parts(buf)?;
    Some(
        parts
            .get(argc..)?
            .iter()
            .take_while(|p| !p.is_empty())
            .filter_map(|kv| {
                let (k, v) = std::str::from_utf8(kv).ok()?.split_once('=')?;
                Some((k.to_string(), v.to_string()))
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(argc: i32, path: &str, pad: usize, args: &[&str], env: &[&str]) -> Vec<u8> {
        let mut b = argc.to_ne_bytes().to_vec();
        b.extend_from_slice(path.as_bytes());
        b.extend(std::iter::repeat_n(0u8, pad));
        for s in args.iter().chain(env) {
            b.extend_from_slice(s.as_bytes());
            b.push(0);
        }
        // Then the strings Apple adds after an empty one, which aren't the environment.
        b.push(0);
        b.extend_from_slice(b"ptr_munge=\0main_stack=\0");
        b
    }

    #[test]
    fn the_environment_comes_after_the_path_and_the_arguments() {
        let b = answer(
            2,
            "/usr/local/bin/claude",
            3,
            &["claude", "--permission-mode=acceptEdits"],
            &[
                "HOME=/Users/me",
                "CLAUDE_CONFIG_DIR=/Users/me/.cc",
                "EMPTY=",
            ],
        );
        let env = procargs_environ(&b).unwrap();
        assert_eq!(
            procargs_argv(&b).unwrap(),
            ["claude", "--permission-mode=acceptEdits"]
        );
        assert_eq!(env.len(), 3);
        assert_eq!(env["HOME"], "/Users/me");
        assert_eq!(env["CLAUDE_CONFIG_DIR"], "/Users/me/.cc");
        assert_eq!(env["EMPTY"], "");
        assert!(!env.contains_key("ptr_munge"));
    }

    #[test]
    fn a_short_or_odd_answer_is_no_environment_rather_than_a_wrong_one() {
        assert!(procargs_environ(&[]).is_none());
        assert!(procargs_environ(&[1, 0, 0]).is_none());
        // Fewer arguments than it counts.
        let b = answer(5, "/bin/sh", 1, &["sh"], &[]);
        assert!(procargs_environ(&b[..b.len() - 24]).is_none());
        assert!(procargs_argv(&b[..b.len() - 24]).is_none());
        // No environment at all.
        let env = procargs_environ(&answer(1, "/bin/sh", 2, &["sh"], &[])).unwrap();
        assert!(env.is_empty());
    }
}
