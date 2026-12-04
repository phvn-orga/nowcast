//! Reading processes from Windows: the peer of a socket from
//! `SIO_AF_UNIX_GETPEERPID`, then each process held by a handle, and its
//! parent, creation time and executable read through that handle.
//!
//! A pid is reused once no handle holds its process, so every process is
//! held by a handle. A pid read before its handle is opened may already name
//! another process: the peer's and each parent's are checked by their
//! creation time once the handle holds them.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, AsRawSocket, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::Duration;

use nowcast_traits::PeerSocket;
use tokio::sync::oneshot;
use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
use windows_sys::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, FALSE, FILETIME, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Networking::WinSock::{
    SIO_AF_UNIX_GETPEERPID, SOCKET, WSAGetLastError, WSAIoctl,
};
use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, INFINITE, OpenProcess, PROCESS_BASIC_INFORMATION, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
    RegisterWaitForSingleObject, UnregisterWaitEx, WT_EXECUTEONLYONCE, WaitForSingleObject,
};

use crate::system::SystemProcess;

/// How often [`SystemProcess::wait_for_exit`] checks the process when the
/// system refuses to register a wait on it, which should not happen.
const FALLBACK_POLL: Duration = Duration::from_secs(1);

/// The longest path `QueryFullProcessImageNameW` can return, in UTF-16 units.
const MAX_PATH_UNITS: usize = 32_768;

/// A process held by a handle, with what was read through it.
#[derive(Debug)]
pub(crate) struct Process {
    handle: OwnedHandle,
    pid: u32,
    /// Creation time, in 100 ns since 1601-01-01 UTC (`GetProcessTimes`).
    /// With the pid, it names the process for the lifetime of the system.
    created: u64,
    /// `None` when unreadable, or for a process created by none.
    ppid: Option<u32>,
    /// `None` when unreadable: a protected process or one of another user.
    exe: Option<PathBuf>,
}

impl Process {
    /// Holds the process that has `pid` now, and reads it.
    fn open(pid: u32) -> io::Result<Self> {
        // SAFETY: no pointer is passed; a null result is checked below.
        let raw = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                FALSE,
                pid,
            )
        };
        if raw.is_null() {
            let error = io::Error::last_os_error();
            return Err(match error.raw_os_error() {
                // No process has this pid any more.
                Some(code) if code == ERROR_INVALID_PARAMETER as i32 => exited(),
                _ => error,
            });
        }
        // SAFETY: `raw` is a handle just opened, which nothing else owns.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        let created = creation_time(&handle)?;
        Ok(Self {
            ppid: parent_pid(&handle),
            exe: image_path(&handle),
            handle,
            pid,
            created,
        })
    }

    /// The process that has `pid`, provided it was created no later than
    /// `not_after`: a process created afterwards took the pid of one that
    /// exited meanwhile.
    fn created_by(pid: u32, not_after: u64) -> io::Result<Self> {
        let process = Self::open(pid)?;
        if process.created > not_after {
            return Err(exited());
        }
        Ok(process)
    }
}

impl SystemProcess for Process {
    type Handle = OwnedHandle;

    const EXE_IGNORES_CASE: bool = true;

    /// The process connected on `socket`.
    fn peer_of(socket: PeerSocket<'_>) -> io::Result<Self> {
        // The connection is accepted by now, and its peer was created before
        // it connected: a process created after this instant is not it.
        let accepted = now();
        let pid = peer_pid(socket)?;
        Self::created_by(pid, accepted)
    }

    /// The parent, or `None` at the top of the visible tree, or when the
    /// parent can no longer be read or proven to be this process's parent:
    /// a parent that exited may have left its pid to a younger process.
    fn parent(&self) -> Option<Self> {
        let parent = Self::open(self.ppid?).ok()?;
        (parent.created < self.created).then_some(parent)
    }

    fn exe(&self) -> Option<&Path> {
        self.exe.as_deref()
    }

    fn pid(&self) -> u32 {
        self.pid
    }

    fn start(&self) -> u64 {
        self.created
    }

    fn hold(self) -> OwnedHandle {
        self.handle
    }

    fn has_exited(handle: &OwnedHandle) -> bool {
        // SAFETY: `handle` is an open process handle with SYNCHRONIZE.
        unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) == WAIT_OBJECT_0 }
    }

    /// Resolves once the process held by `handle` has exited.
    async fn wait_for_exit(handle: &OwnedHandle) {
        if let Ok((_wait, exit)) = ExitWait::register(handle) {
            // The sender is dropped only with `_wait`, so the receiver
            // resolves once the process has exited.
            let _ = exit.await;
            return;
        }
        while !Self::has_exited(handle) {
            tokio::time::sleep(FALLBACK_POLL).await;
        }
    }
}

/// A wait on a process handle, registered with the system's thread pool,
/// which signals the process's exit from one of its threads. Dropping it
/// cancels the wait.
struct ExitWait {
    wait: HANDLE,
    /// What the callback sends on, owned by the registration until it is
    /// unregistered.
    context: *mut Option<oneshot::Sender<()>>,
}

// SAFETY: the wait handle and the context are not tied to the thread that
// registered them; the context is touched by the callback, then by `drop`
// once the callback can no longer run.
unsafe impl Send for ExitWait {}

impl ExitWait {
    /// Registers a wait on the process `handle` holds, which must stay open
    /// as long as the returned wait lives. The receiver resolves once the
    /// process has exited.
    fn register(handle: &OwnedHandle) -> io::Result<(Self, oneshot::Receiver<()>)> {
        let (sender, receiver) = oneshot::channel();
        let context = Box::into_raw(Box::new(Some(sender)));
        let mut wait: HANDLE = ptr::null_mut();
        // SAFETY: `handle` is an open process handle with SYNCHRONIZE, which
        // the caller keeps open while the wait lives; `context` stays valid
        // until the wait is unregistered.
        let registered = unsafe {
            RegisterWaitForSingleObject(
                &mut wait,
                handle.as_raw_handle(),
                Some(exit_signalled),
                context.cast(),
                INFINITE,
                WT_EXECUTEONLYONCE,
            )
        };
        if registered == FALSE {
            let error = io::Error::last_os_error();
            // SAFETY: the registration failed, so nothing else holds `context`.
            drop(unsafe { Box::from_raw(context) });
            return Err(error);
        }
        Ok((Self { wait, context }, receiver))
    }
}

impl Drop for ExitWait {
    fn drop(&mut self) {
        // INVALID_HANDLE_VALUE makes the call return only once a callback
        // already running has returned, so the context is no longer used.
        // SAFETY: `wait` is the registered wait, unregistered only here.
        unsafe { UnregisterWaitEx(self.wait, INVALID_HANDLE_VALUE) };
        // SAFETY: the wait is unregistered, so the context is ours again.
        drop(unsafe { Box::from_raw(self.context) });
    }
}

/// Called by the thread pool, at most once, when the process has exited.
unsafe extern "system" fn exit_signalled(context: *mut std::ffi::c_void, _timed_out: bool) {
    // SAFETY: `context` is the one `ExitWait::register` passed, valid until
    // the wait is unregistered, which waits for this callback to return.
    let sender = unsafe { &mut *context.cast::<Option<oneshot::Sender<()>>>() };
    if let Some(sender) = sender.take() {
        let _ = sender.send(());
    }
}

fn exited() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "the process has exited")
}

/// The system time, in 100 ns since 1601-01-01 UTC, the unit of
/// [`creation_time`].
fn now() -> u64 {
    let mut time = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    // SAFETY: `time` is valid for writes.
    unsafe { GetSystemTimePreciseAsFileTime(&mut time) };
    filetime(time)
}

fn filetime(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// When the process `handle` holds was created.
fn creation_time(handle: &OwnedHandle) -> io::Result<u64> {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exit, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: an open process handle and four FILETIMEs valid for writes.
    let ok = unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &mut created,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    if ok == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(filetime(created))
}

/// The pid of the process that created the one `handle` holds. It is never
/// updated: once that process exits, the pid may name another one.
fn parent_pid(handle: &OwnedHandle) -> Option<u32> {
    let mut info = PROCESS_BASIC_INFORMATION::default();
    // SAFETY: an open process handle and a buffer of the size given.
    let status = unsafe {
        NtQueryInformationProcess(
            handle.as_raw_handle(),
            ProcessBasicInformation,
            (&raw mut info).cast(),
            size_of::<PROCESS_BASIC_INFORMATION>() as u32,
            ptr::null_mut(),
        )
    };
    if status < 0 {
        return None;
    }
    u32::try_from(info.InheritedFromUniqueProcessId)
        .ok()
        .filter(|&ppid| ppid != 0)
}

/// The executable of the process `handle` holds, as a Win32 path.
fn image_path(handle: &OwnedHandle) -> Option<PathBuf> {
    let mut buffer = vec![0u16; MAX_PATH_UNITS];
    let mut len = buffer.len() as u32;
    // SAFETY: an open process handle, and `len` holds the size of `buffer`.
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle.as_raw_handle(),
            PROCESS_NAME_WIN32,
            buffer.as_mut_ptr(),
            &mut len,
        )
    };
    if ok == FALSE {
        return None;
    }
    buffer.truncate(len as usize);
    Some(PathBuf::from(OsString::from_wide(&buffer)))
}

/// The pid of the process connected on `socket`, the one that called
/// `connect`, recorded by the system at connection time.
fn peer_pid(socket: PeerSocket<'_>) -> io::Result<u32> {
    let mut pid: u32 = 0;
    let mut written: u32 = 0;
    // SAFETY: `pid` is valid for writes of the size given, and `written`
    // for writes too.
    let ret = unsafe {
        WSAIoctl(
            socket.as_raw_socket() as SOCKET,
            SIO_AF_UNIX_GETPEERPID,
            ptr::null(),
            0,
            (&raw mut pid).cast(),
            size_of::<u32>() as u32,
            &mut written,
            ptr::null_mut(),
            None,
        )
    };
    if ret != 0 {
        // SAFETY: no precondition.
        return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
    }
    // `written` is not checked: several versions of Windows report 0 bytes
    // although the pid was written.
    if pid == 0 {
        return Err(io::Error::other("SIO_AF_UNIX_GETPEERPID returned no pid"));
    }
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use std::os::windows::io::AsSocket;
    use std::process::{Child, Command, Stdio};

    use tempfile::TempDir;
    use tokio::time::timeout;
    use uds_windows::{UnixListener, UnixStream};

    use super::*;
    use crate::system::Ancestors;

    /// Long enough for a loaded CI runner to start or end a process.
    const PATIENCE: Duration = Duration::from_secs(30);

    /// How long a future that must not resolve is given to do so anyway.
    const GRACE: Duration = Duration::from_millis(300);

    /// A child that lives until it is killed, or a minute at most.
    fn long_lived_child() -> Child {
        Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }

    /// A connected pair: the accepted end, then the connecting one.
    fn socket_pair() -> (TempDir, UnixStream, UnixStream) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("socket");
        let listener = UnixListener::bind(&path).unwrap();
        let theirs = UnixStream::connect(&path).unwrap();
        let (ours, _) = listener.accept().unwrap();
        (dir, ours, theirs)
    }

    #[test]
    fn the_peer_of_a_socket_pair_is_this_process() {
        let (_dir, ours, _theirs) = socket_pair();
        let process = Process::peer_of(ours.as_socket()).unwrap();
        assert_eq!(process.pid, std::process::id());
        assert_eq!(process.exe, Some(std::env::current_exe().unwrap()));
        assert!(process.created <= now());
        assert!(!Process::has_exited(&process.handle));
    }

    #[test]
    fn a_socket_that_is_not_unix_is_rejected() {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        assert!(Process::peer_of(socket.as_socket()).is_err());
    }

    #[test]
    fn a_process_created_after_the_connection_is_rejected() {
        let before = now();
        let mut child = long_lived_child();
        let error = Process::created_by(child.id(), before).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(Process::created_by(child.id(), now()).is_ok());
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn a_pid_no_process_has_is_not_found() {
        // Pids are multiples of 4: no process has an odd one.
        let error = Process::open(4_000_001).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn the_ancestors_reach_this_process_from_its_child() {
        let mut child = long_lived_child();
        let chain: Vec<_> = Ancestors::of(Process::open(child.id()).unwrap())
            .take(2)
            .collect();
        assert_eq!(chain[1].pid, std::process::id());
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn a_parent_created_after_its_child_is_not_its_parent() {
        let mut child = long_lived_child();
        // This process, as if its parent's pid had gone to the younger child.
        let mut this = Process::open(std::process::id()).unwrap();
        this.ppid = Some(child.id());
        assert!(this.parent().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[tokio::test]
    async fn the_exit_of_a_held_process_is_signalled() {
        let mut child = long_lived_child();
        let held = Process::open(child.id()).unwrap().hold();
        assert!(!Process::has_exited(&held));
        // A waiter given up before the exit cancels its wait cleanly.
        assert!(
            timeout(GRACE, Process::wait_for_exit(&held))
                .await
                .is_err()
        );
        child.kill().unwrap();
        timeout(PATIENCE, Process::wait_for_exit(&held))
            .await
            .expect("the exit was signalled");
        assert!(Process::has_exited(&held));
        // Once exited, a new waiter resolves at once.
        timeout(PATIENCE, Process::wait_for_exit(&held))
            .await
            .unwrap();
        child.wait().unwrap();
    }
}
