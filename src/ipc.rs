//! How Odnu's programs reach their server. On Unix, a socket in a folder that only this
//! user may open; on Windows, a named pipe that only this user may open, named after
//! where the socket would be. Each end checks who is at the other: what is typed and
//! shown must never go to another user.

use anyhow::Result;
use std::path::Path;

#[cfg(unix)]
pub use unix::{Listener, Stream, split};
#[cfg(windows)]
pub use windows::{Listener, Stream, pipe_name, split};

/// The server at `socket` runs as another user, so it isn't used.
#[derive(Debug)]
pub struct OtherUser(pub String);

impl std::fmt::Display for OtherUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OtherUser {}

/// A connection to the server at `socket`, once it is known to run as this user.
pub async fn connect(socket: &Path) -> Result<Stream> {
    #[cfg(unix)]
    return unix::connect(socket).await;
    #[cfg(windows)]
    return windows::connect(socket).await;
}

/// Whether the server at `socket` has ended: on Unix, its socket is gone; on Windows,
/// where its pipe goes as it stops listening, its lock is let go, as it is when the
/// server's process ends.
pub fn gone(socket: &Path) -> bool {
    #[cfg(unix)]
    return !socket.exists();
    #[cfg(windows)]
    return std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(socket.with_extension("lock"))
        .map_or(true, |lock| crate::sys::try_lock(&lock).unwrap_or(false));
}

/// Whether anything answers at `socket`, whoever it runs as.
pub async fn answers(socket: &Path) -> bool {
    #[cfg(unix)]
    return tokio::net::UnixStream::connect(socket).await.is_ok();
    #[cfg(windows)]
    return windows::answers(socket);
}

#[cfg(unix)]
mod unix {
    use super::OtherUser;
    use anyhow::{Context, Result};
    use std::os::fd::AsRawFd;
    use std::path::Path;

    pub type Stream = tokio::net::UnixStream;

    pub async fn connect(socket: &Path) -> Result<Stream> {
        let stream = tokio::net::UnixStream::connect(socket).await?;
        if let Some(uid) = crate::paths::other_user(stream.as_raw_fd())? {
            return Err(OtherUser(format!(
                "{} belongs to uid {uid}, another user; not using it",
                socket.display()
            ))
            .into());
        }
        Ok(stream)
    }

    pub fn split(
        s: Stream,
    ) -> (
        tokio::net::unix::OwnedReadHalf,
        tokio::net::unix::OwnedWriteHalf,
    ) {
        s.into_split()
    }

    /// The server's socket: only this user may open it.
    pub struct Listener(tokio::net::UnixListener);

    impl Listener {
        /// Listen at `socket`, in place of one that nothing answers at any more.
        pub fn bind(socket: &Path) -> Result<Listener> {
            if socket.exists() {
                std::fs::remove_file(socket)?;
            }
            let listener = tokio::net::UnixListener::bind(socket)
                .with_context(|| format!("bind {}", socket.display()))?;
            crate::sys::set_mode(socket, 0o600)?;
            Ok(Listener(listener))
        }

        /// The next connection from this user. The socket's permissions keep other
        /// users out; this keeps them out even if those permissions are loosened.
        pub async fn accept(&self) -> std::io::Result<Stream> {
            loop {
                let (stream, _) = self.0.accept().await?;
                match crate::paths::other_user(stream.as_raw_fd()) {
                    Ok(None) => return Ok(stream),
                    Ok(Some(uid)) => eprintln!("refused a connection from uid {uid}, another user"),
                    Err(e) => eprintln!("refused a connection: {e}"),
                }
            }
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::OtherUser;
    use anyhow::{Context, Result, anyhow};
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
    use windows_sys::Win32::Foundation::{ERROR_PIPE_BUSY, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::System::Pipes::{
        GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
    };

    /// Either end: the client's, or a connection the server accepted.
    pub type Stream = Box<dyn Duplex>;

    pub trait Duplex: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
    impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> Duplex for T {}

    pub fn split(s: Stream) -> (tokio::io::ReadHalf<Stream>, tokio::io::WriteHalf<Stream>) {
        tokio::io::split(s)
    }

    /// The pipe for `socket`: the same path always gives the same name, and the path is
    /// in this user's own folders, so two users' servers never share one.
    pub fn pipe_name(socket: &Path) -> String {
        let path = socket.to_string_lossy().to_lowercase();
        let digest = ring::digest::digest(&ring::digest::SHA256, path.as_bytes());
        let hex: String = digest.as_ref()[..12]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let stem = socket
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem: String = stem
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .take(40)
            .collect();
        format!(r"\\.\pipe\odnu-{stem}-{hex}")
    }

    fn open(socket: &Path) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
        ClientOptions::new().open(pipe_name(socket))
    }

    pub fn answers(socket: &Path) -> bool {
        match open(socket) {
            Ok(_) => true,
            Err(e) => e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32),
        }
    }

    pub async fn connect(socket: &Path) -> Result<Stream> {
        // Every instance busy: the server makes the next one as it takes a connection.
        let mut tries = 0;
        let client = loop {
            match open(socket) {
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && tries < 50 => {
                    tries += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                opened => break opened?,
            }
        };
        let mut pid = 0u32;
        let handle = client.as_raw_handle();
        if unsafe { GetNamedPipeServerProcessId(handle, &mut pid) } == 0 {
            return Err(std::io::Error::last_os_error()).context("who serves the pipe");
        }
        match crate::sys::same_user(pid) {
            Some(true) => Ok(Box::new(client)),
            Some(false) => Err(OtherUser(format!(
                "the server for {} runs as another user; not using it",
                socket.display()
            ))
            .into()),
            // As when it is ending, or runs as administrator and this doesn't.
            None => anyhow::bail!(
                "Windows doesn't say who runs the server for {}; not using it",
                socket.display()
            ),
        }
    }

    /// A security descriptor that lets this user alone open the pipe, and where the server
    /// runs as administrator, none of this user's programs that don't: they would have it
    /// write files as administrator.
    struct OnlyMe(*mut core::ffi::c_void);

    unsafe impl Send for OnlyMe {}
    unsafe impl Sync for OnlyMe {}

    impl OnlyMe {
        fn new() -> Result<OnlyMe> {
            let sid = crate::sys::user_sid().ok_or_else(|| anyhow!("who this user is"))?;
            let label = crate::sys::raised_integrity()
                .map(|level| format!("S:(ML;;NW;;;{level})"))
                .unwrap_or_default();
            let sddl: Vec<u16> = format!("D:P(A;;GA;;;{sid}){label}")
                .encode_utf16()
                .chain([0])
                .collect();
            let mut sd = std::ptr::null_mut();
            let ok = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    SDDL_REVISION_1,
                    &mut sd,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(std::io::Error::last_os_error()).context("the pipe's permissions");
            }
            Ok(OnlyMe(sd))
        }

        fn create(&self, name: &str, first: bool) -> std::io::Result<NamedPipeServer> {
            let mut attrs = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: self.0,
                bInheritHandle: 0,
            };
            unsafe {
                ServerOptions::new()
                    .first_pipe_instance(first)
                    .reject_remote_clients(true)
                    .create_with_security_attributes_raw(
                        name,
                        (&mut attrs as *mut SECURITY_ATTRIBUTES).cast(),
                    )
            }
        }
    }

    impl Drop for OnlyMe {
        fn drop(&mut self) {
            unsafe { LocalFree(self.0) };
        }
    }

    /// The server's pipe: one instance waits for the next connection at any time.
    pub struct Listener {
        name: String,
        only_me: OnlyMe,
        next: tokio::sync::Mutex<NamedPipeServer>,
    }

    impl Listener {
        /// The first instance of the pipe: where another program has the name already,
        /// whoever it runs as, this fails rather than share it.
        pub fn bind(socket: &Path) -> Result<Listener> {
            let name = pipe_name(socket);
            let only_me = OnlyMe::new()?;
            let first = only_me
                .create(&name, true)
                .with_context(|| format!("listen on {name}"))?;
            Ok(Listener {
                name,
                only_me,
                next: tokio::sync::Mutex::new(first),
            })
        }

        /// The next connection from a program of this user's.
        pub async fn accept(&self) -> std::io::Result<Stream> {
            loop {
                let mut next = self.next.lock().await;
                next.connect().await?;
                let fresh = self.only_me.create(&self.name, false)?;
                let conn = std::mem::replace(&mut *next, fresh);
                drop(next);
                let mut pid = 0u32;
                if unsafe { GetNamedPipeClientProcessId(conn.as_raw_handle(), &mut pid) } == 0 {
                    eprintln!("refused a connection: {}", std::io::Error::last_os_error());
                    continue;
                }
                match crate::sys::same_user(pid) {
                    Some(true) => return Ok(Box::new(conn)),
                    Some(false) => {
                        eprintln!("refused a connection from process {pid}, another user's")
                    }
                    // As when it has gone already, having only looked whether one listens.
                    None => {}
                }
            }
        }
    }
}
