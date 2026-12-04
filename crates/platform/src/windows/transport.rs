//! The Windows transport: an `AF_UNIX` socket, which Windows has had since
//! Windows 10 1803.
//!
//! Neither tokio nor `std` offers one on Windows yet: `uds_windows` opens it,
//! `async-io` waits on it, and `tokio_util::compat` hands its bytes to tokio.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{
    AsRawHandle, AsRawSocket, AsSocket, BorrowedSocket, FromRawHandle, OwnedHandle,
};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::ptr;
use std::task::{Context, Poll, ready};

use async_io::{Async, IoSafe};
use nowcast_traits::PeerSocket;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_util::compat::{Compat, FuturesAsyncReadCompatExt};
use uds_windows::{UnixListener, UnixStream};
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, FALSE, HLOCAL, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetTokenInformation,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    TOKEN_INFORMATION_CLASS, TOKEN_OWNER, TOKEN_QUERY, TOKEN_USER, TokenOwner, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FileAttributeTagInfo, GetFileInformationByHandle,
    GetFileInformationByHandleEx, READ_CONTROL,
};
use windows_sys::Win32::System::SystemServices::IO_REPARSE_TAG_AF_UNIX;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::core::PWSTR;

use crate::{Connection, Listener};

/// The longest socket path, in bytes of UTF-8: `sun_path` holds 108, the
/// last one for the terminating zero.
const MAX_PATH_BYTES: usize = 107;

/// A listening `AF_UNIX` socket.
#[derive(Debug)]
pub struct SystemListener(Async<ListenerSocket>);

impl Listener for SystemListener {
    type Connection = SystemConnection;

    fn bind(path: &Path) -> io::Result<Self> {
        check_length(path)?;
        Self::new(UnixListener::bind(path)?)
    }

    async fn accept(&self) -> io::Result<SystemConnection> {
        // `read_with` takes a connection only once the listener has one, so
        // dropping the future never loses it.
        let (stream, _) = self.0.read_with(|listener| listener.0.accept()).await?;
        SystemConnection::new(stream)
    }
}

impl SystemListener {
    fn new(listener: UnixListener) -> io::Result<Self> {
        Async::new(ListenerSocket(listener)).map(Self)
    }
}

/// The listener, given the `AsSocket` that `async-io` asks for and that
/// `uds_windows` gives its streams only.
#[derive(Debug)]
struct ListenerSocket(UnixListener);

impl AsSocket for ListenerSocket {
    fn as_socket(&self) -> BorrowedSocket<'_> {
        // SAFETY: the socket stays open as long as the listener it is
        // borrowed from.
        unsafe { BorrowedSocket::borrow_raw(self.0.as_raw_socket()) }
    }
}

/// A connected `AF_UNIX` socket.
#[derive(Debug)]
pub struct SystemConnection(Compat<Async<StreamSocket>>);

impl SystemConnection {
    fn new(stream: UnixStream) -> io::Result<Self> {
        Async::new(StreamSocket(stream)).map(|stream| Self(stream.compat()))
    }

    fn stream(&self) -> &UnixStream {
        &self.0.get_ref().get_ref().0
    }
}

impl Connection for SystemConnection {
    async fn connect(path: &Path) -> io::Result<Self> {
        check_length(path)?;
        // Blocking, but brief: a local connect completes once the connection
        // is queued, without waiting for the listener to accept it.
        let stream = UnixStream::connect(path).map_err(|e| match path.parent() {
            // Windows answers `WSAENETDOWN` when the directory is missing,
            // where Linux says the path is not found.
            Some(dir) if e.kind() == io::ErrorKind::NetworkDown && !dir.exists() => io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} does not exist", dir.display()),
            ),
            _ => e,
        })?;
        Self::new(stream)
    }

    fn peer(&self) -> PeerSocket<'_> {
        self.stream().as_socket()
    }
}

/// The stream, marked [`IoSafe`] for `async-io`'s reads and writes.
#[derive(Debug)]
struct StreamSocket(UnixStream);

impl AsSocket for StreamSocket {
    fn as_socket(&self) -> BorrowedSocket<'_> {
        self.0.as_socket()
    }
}

// SAFETY: reading and writing a `UnixStream` never closes or replaces its
// socket, which is what `IoSafe` asks.
unsafe impl IoSafe for StreamSocket {}

impl Read for StreamSocket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl Write for StreamSocket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl AsyncRead for SystemConnection {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().0).poll_read(cx, buf)
    }
}

impl AsyncWrite for SystemConnection {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().0).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().0).poll_flush(cx)
    }

    /// Ends the writing half, as on Linux: `async-io` would only flush.
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(Pin::new(&mut this.0).poll_flush(cx))?;
        Poll::Ready(this.stream().shutdown(Shutdown::Write))
    }
}

/// The service's listening socket, bound before the runtime starts.
#[derive(Debug)]
pub struct ServiceSocket {
    listener: UnixListener,
    bound: BoundFile,
}

impl ServiceSocket {
    /// Binds `path` in a directory only the user can enter, created if
    /// missing, and refused if another user owns it. The socket file
    /// inherits the directory's access list, and Windows asks for write
    /// access to it to connect. The file is removed once the [`BoundFile`]
    /// that [`ServiceSocket::listen`] returns is dropped.
    pub fn bind(path: &Path) -> io::Result<Self> {
        check_length(path)?;
        let dir = path.parent().expect("the socket path has a directory");
        match fs::create_dir(dir) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        check_socket_dir(dir)?;
        // Set on a directory that already existed too, as Linux sets its mode.
        restrict_to_user(dir)?;
        remove_stale(path)?;
        let listener = UnixListener::bind(path)?;
        Ok(Self {
            listener,
            bound: BoundFile::new(path.to_owned())?,
        })
    }

    /// The listener to serve, and the socket file to remove on exit.
    pub fn listen(self) -> io::Result<(SystemListener, Option<BoundFile>)> {
        Ok((SystemListener::new(self.listener)?, Some(self.bound)))
    }
}

/// The socket file the service bound, identified by its volume and file
/// index, and removed when this is dropped: on every exit after the bind.
#[derive(Debug)]
pub struct BoundFile {
    path: PathBuf,
    id: FileId,
}

impl BoundFile {
    fn new(path: PathBuf) -> io::Result<Self> {
        let id = inspect(&path)?.id;
        Ok(Self { path, id })
    }
}

impl Drop for BoundFile {
    /// Removes the file if it is still the one the service bound: another
    /// service may have replaced it since.
    fn drop(&mut self) {
        match inspect(&self.path) {
            Ok(file) if file.id == self.id => {
                if let Err(e) = fs::remove_file(&self.path) {
                    tracing::warn!("cannot remove {}: {e}", self.path.display());
                }
            }
            Ok(_) => tracing::info!("{} was replaced, leaving it", self.path.display()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!("cannot read {}: {e}", self.path.display()),
        }
    }
}

/// Refuses a path longer than a socket address holds, which `NOWCAST_SOCKET`
/// can shorten.
fn check_length(path: &Path) -> io::Result<()> {
    if let Some(text) = path.to_str()
        && text.len() > MAX_PATH_BYTES
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "the socket path {} is {} bytes long, over the {MAX_PATH_BYTES} Windows allows: \
                 set NOWCAST_SOCKET to a shorter path",
                path.display(),
                text.len()
            ),
        ));
    }
    Ok(())
}

/// Refuses a socket directory that is a link or a junction, or not a
/// directory of the user, as Linux does: whoever owns it can open it to
/// others. A directory of the user is owned by the user, or by the default
/// owner of the process's token, which an elevated process gives what it
/// creates (the Administrators group).
fn check_socket_dir(dir: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(dir)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is not a directory", dir.display()),
        ));
    }
    let owner = owner_sid(dir)?;
    if owner != token_sid(TokenUser)? && owner != token_sid(TokenOwner)? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "{0} is owned by another user: make it yours (takeown /f \"{0}\" from an \
                 administrator prompt), or set NOWCAST_SOCKET to a path in a directory of yours",
                dir.display()
            ),
        ));
    }
    Ok(())
}

/// The SID of the owner of `path`, a link itself rather than its target, as
/// a string.
fn owner_sid(path: &Path) -> io::Result<String> {
    let file = OpenOptions::new()
        .access_mode(READ_CONTROL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let mut owner: PSID = ptr::null_mut();
    let mut descriptor = ptr::null_mut();
    // SAFETY: the handle is open for as long as `file` lives, and the two
    // outputs asked for are valid for writes.
    let status = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    // Frees the descriptor `owner` points into once dropped, after the read.
    let descriptor = Descriptor(descriptor);
    // SAFETY: `owner` points into `descriptor`, alive until the call returns.
    let sid = unsafe { sid_string(owner) };
    drop(descriptor);
    sid
}

/// Removes a socket file left by a service that did not exit cleanly.
/// Refuses to take over a socket that something still listens on, and to
/// remove anything that is not a socket.
fn remove_stale(path: &Path) -> io::Result<()> {
    match inspect(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
        Ok(file) if !file.socket => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} exists and is not a socket", path.display()),
            ));
        }
        Ok(_) => {}
    }
    match UnixStream::connect(path) {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!("another process listens on {}", path.display()),
        )),
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
            tracing::info!("removing the stale socket {}", path.display());
            fs::remove_file(path)
        }
        Err(e) => Err(e),
    }
}

/// What tells one file from another: its volume and its index on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileId {
    volume: u32,
    index: u64,
}

/// A file as found at a path, a link itself rather than its target.
struct Inspected {
    id: FileId,
    /// Whether the file is an `AF_UNIX` socket.
    socket: bool,
}

fn inspect(path: &Path) -> io::Result<Inspected> {
    // No access asked: only the file's information is read. The backup flag
    // lets a directory open too.
    let file = OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let handle = file.as_raw_handle();
    // SAFETY: plain data, filled in below.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `handle` is open for as long as `file` lives, and `info` is
    // valid for writes.
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: plain data, filled in below.
    let mut tag: FILE_ATTRIBUTE_TAG_INFO = unsafe { std::mem::zeroed() };
    // SAFETY: `tag` is valid for writes of the size given.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileAttributeTagInfo,
            (&raw mut tag).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    if ok == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(Inspected {
        id: FileId {
            volume: info.dwVolumeSerialNumber,
            index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        },
        socket: tag.ReparseTag == IO_REPARSE_TAG_AF_UNIX,
    })
}

/// Gives `dir` a protected access list granting the user full control, and
/// no one else anything, inherited by what it holds: the `0700` of Linux.
fn restrict_to_user(dir: &Path) -> io::Result<()> {
    let descriptor = Descriptor::from_sddl(&user_only_sddl()?)?;
    let mut present = FALSE;
    let mut defaulted = FALSE;
    let mut dacl: *mut ACL = ptr::null_mut();
    // SAFETY: the descriptor is valid while `descriptor` lives, and the
    // three outputs are valid for writes.
    let ok =
        unsafe { GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut dacl, &mut defaulted) };
    if ok == FALSE {
        return Err(io::Error::last_os_error());
    }
    let name = wide(dir.as_os_str());
    // SAFETY: `name` ends with a zero, and `dacl` points into `descriptor`,
    // alive until the call returns.
    let status = unsafe {
        SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            dacl,
            ptr::null(),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    Ok(())
}

/// The access list [`restrict_to_user`] sets, in SDDL: protected (`P`), one
/// entry allowing (`A`) full access (`FA`) to the user, inherited by files
/// and directories (`OICI`).
fn user_only_sddl() -> io::Result<String> {
    Ok(format!("D:P(A;OICI;FA;;;{})", user_sid()?))
}

/// The SID of the user running the process, as a string.
pub fn user_sid() -> io::Result<String> {
    token_sid(TokenUser)
}

/// A SID of the process's token, as a string: its user ([`TokenUser`]), or
/// the default owner of what it creates ([`TokenOwner`]).
fn token_sid(class: TOKEN_INFORMATION_CLASS) -> io::Result<String> {
    let mut raw = ptr::null_mut();
    // SAFETY: the pseudo-handle of the process needs no closing, and `raw`
    // is valid for writes.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a handle just opened, owned from now on.
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut len = 0;
    // SAFETY: a null buffer of size 0 asks for the size needed; the call
    // fails, giving it.
    unsafe { GetTokenInformation(token.as_raw_handle(), class, ptr::null_mut(), 0, &mut len) };
    // `u64`s keep the buffer aligned for `TOKEN_USER` and `TOKEN_OWNER`.
    let mut buffer = vec![0u64; (len as usize).div_ceil(size_of::<u64>())];
    // SAFETY: `buffer` is valid for writes of `len` bytes.
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            buffer.as_mut_ptr().cast(),
            len,
            &mut len,
        )
    };
    if ok == FALSE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call filled the aligned buffer with the structure of
    // `class`, whose SID points into the buffer.
    let sid = unsafe {
        if class == TokenOwner {
            (*buffer.as_ptr().cast::<TOKEN_OWNER>()).Owner
        } else {
            (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid
        }
    };
    // SAFETY: `sid` points into `buffer`, alive until the call returns.
    unsafe { sid_string(sid) }
}

/// `sid` as a string.
///
/// # Safety
///
/// `sid` points to a valid SID.
unsafe fn sid_string(sid: PSID) -> io::Result<String> {
    let mut text: PWSTR = ptr::null_mut();
    // SAFETY: `sid` is valid per the contract, and `text` is valid for
    // writes.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the system allocated `text` with `LocalAlloc`.
    Ok(unsafe { take_local_string(text) })
}

/// A security descriptor the system allocated, freed when dropped.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Descriptor {
    fn from_sddl(sddl: &str) -> io::Result<Self> {
        let sddl = wide(OsStr::new(sddl));
        let mut descriptor = ptr::null_mut();
        // SAFETY: `sddl` ends with a zero, and `descriptor` is valid for
        // writes.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        };
        if ok == FALSE {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(descriptor))
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: the system allocated the descriptor with `LocalAlloc`.
        unsafe { LocalFree(self.0 as HLOCAL) };
    }
}

/// `text` as UTF-16 ending with a zero, as the system takes it.
fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// The zero-terminated UTF-16 `text`, freed with `LocalFree`.
///
/// # Safety
///
/// `text` is a zero-terminated string the system allocated with `LocalAlloc`.
unsafe fn take_local_string(text: PWSTR) -> String {
    let mut len = 0;
    // SAFETY: the string ends with a zero.
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: `len` units are readable before the zero.
    let string = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
    // SAFETY: allocated with `LocalAlloc`, per the contract.
    unsafe { LocalFree(text as HLOCAL) };
    string
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use windows_sys::Win32::Networking::WinSock::{SIO_AF_UNIX_GETPEERPID, SOCKET, WSAIoctl};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
    };

    use super::*;

    /// The access list of `path`, in SDDL.
    fn dacl_of(path: &Path) -> String {
        let name = wide(path.as_os_str());
        let mut descriptor = ptr::null_mut();
        // SAFETY: `name` ends with a zero, `descriptor` is valid for writes.
        let status = unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(status, ERROR_SUCCESS);
        sddl_of(&Descriptor(descriptor))
    }

    /// `sddl` as the system writes it back, which names well-known SIDs by
    /// their alias (the built-in Administrator's SID is `LA`).
    fn canonical(sddl: &str) -> String {
        sddl_of(&Descriptor::from_sddl(sddl).unwrap())
    }

    /// The access list of `descriptor`, in SDDL.
    fn sddl_of(descriptor: &Descriptor) -> String {
        let mut text = ptr::null_mut();
        // SAFETY: the descriptor is valid, `text` is valid for writes.
        let ok = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor.0,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                ptr::null_mut(),
            )
        };
        assert_ne!(ok, FALSE);
        // SAFETY: allocated by the call above with `LocalAlloc`.
        unsafe { take_local_string(text) }
    }

    /// The pid of the process connected on `socket`.
    fn peer_pid(socket: PeerSocket<'_>) -> u32 {
        let mut pid = 0u32;
        let mut written = 0u32;
        // SAFETY: `pid` and `written` are valid for writes of their size.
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
        assert_eq!(ret, 0);
        pid
    }

    /// A path of `len` bytes in `dir`.
    fn path_of_len(dir: &Path, len: usize) -> PathBuf {
        let prefix = dir.join("s").to_str().unwrap().len();
        dir.join(format!("s{}", "x".repeat(len - prefix)))
    }

    #[tokio::test]
    async fn bytes_flow_both_ways_and_the_peer_is_the_connecting_process() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nowcast.sock");
        let listener = SystemListener::bind(&path).unwrap();
        let mut client = SystemConnection::connect(&path).await.unwrap();
        let mut server = listener.accept().await.unwrap();
        assert_eq!(peer_pid(server.peer()), std::process::id());

        client.write_all(b"ping").await.unwrap();
        let mut buf = [0; 4];
        server.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");

        // Larger than the socket's buffer, so the reader is woken more than
        // once; the shutdown then ends the reader's stream.
        let big = vec![7u8; 1 << 20];
        let writer = tokio::spawn(async move {
            server.write_all(&big).await.unwrap();
            server.shutdown().await.unwrap();
            server
        });
        let mut received = Vec::new();
        client.read_to_end(&mut received).await.unwrap();
        assert_eq!(received.len(), 1 << 20);
        assert!(received.iter().all(|&b| b == 7));
        drop(writer.await.unwrap());
    }

    #[tokio::test]
    async fn dropping_an_accept_loses_no_connection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nowcast.sock");
        let listener = SystemListener::bind(&path).unwrap();
        let waited = tokio::time::timeout(Duration::from_millis(50), listener.accept()).await;
        assert!(waited.is_err());
        let _client = SystemConnection::connect(&path).await.unwrap();
        listener.accept().await.unwrap();
    }

    #[tokio::test]
    async fn connecting_where_nothing_listens_is_refused_or_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nowcast.sock");
        // What `nowcast status` reads as a stopped service.
        let stopped = [io::ErrorKind::NotFound, io::ErrorKind::ConnectionRefused];
        let error = SystemConnection::connect(&path).await.unwrap_err();
        assert!(stopped.contains(&error.kind()), "{error:?}");
        drop(SystemListener::bind(&path).unwrap());
        assert!(path.exists());
        let error = SystemConnection::connect(&path).await.unwrap_err();
        assert!(stopped.contains(&error.kind()), "{error:?}");
    }

    #[tokio::test]
    async fn a_socket_in_a_missing_directory_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing").join("nowcast.sock");
        let error = SystemConnection::connect(&path).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error:?}");
    }

    #[tokio::test]
    async fn a_path_over_107_bytes_is_refused_naming_nowcast_socket() {
        let dir = tempfile::tempdir().unwrap();
        let longest = path_of_len(dir.path(), MAX_PATH_BYTES);
        drop(SystemListener::bind(&longest).unwrap());

        let path = path_of_len(&dir.path().join("nowcast"), MAX_PATH_BYTES + 1);
        let errors = [
            SystemListener::bind(&path).unwrap_err(),
            SystemConnection::connect(&path).await.unwrap_err(),
            ServiceSocket::bind(&path).unwrap_err(),
        ];
        for error in errors {
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            let message = error.to_string();
            assert!(message.contains("108 bytes long"), "{message}");
            assert!(message.contains("NOWCAST_SOCKET"), "{message}");
        }
        assert!(!dir.path().join("nowcast").exists());
    }

    #[tokio::test]
    async fn the_service_socket_is_in_a_directory_only_the_user_can_enter() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("nowcast").join("nowcast.sock");
        let socket = ServiceSocket::bind(&path).unwrap();
        let sid = user_sid().unwrap();
        // Protected (`P`), the user's entry alone, passed on (`OICI`).
        let private = canonical(&format!("D:PAI(A;OICI;FA;;;{sid})"));
        // The user's entry alone, inherited (`ID`).
        let inherited = canonical(&format!("D:AI(A;ID;FA;;;{sid})"));
        assert_eq!(dacl_of(path.parent().unwrap()), private);
        assert_eq!(dacl_of(&path), inherited);
        assert!(inspect(&path).unwrap().socket);

        let (listener, bound) = socket.listen().unwrap();
        let _client = SystemConnection::connect(&path).await.unwrap();
        listener.accept().await.unwrap();
        drop(listener);
        drop(bound);
        assert!(!path.exists());

        // A directory that already existed gets the same access list, and
        // passes it on to what it holds.
        let existing = root.path().join("existing");
        fs::create_dir(&existing).unwrap();
        let config = existing.join("config.toml");
        fs::write(&config, "").unwrap();
        assert_ne!(dacl_of(&config), inherited);
        drop(ServiceSocket::bind(&existing.join("nowcast.sock")).unwrap());
        assert_eq!(dacl_of(&existing), private);
        assert_eq!(dacl_of(&config), inherited);
    }

    #[test]
    fn a_stale_socket_is_replaced() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("nowcast").join("nowcast.sock");
        fs::create_dir(path.parent().unwrap()).unwrap();
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        let socket = ServiceSocket::bind(&path).unwrap();
        assert!(UnixStream::connect(&path).is_ok());
        drop(socket);
    }

    #[test]
    fn a_live_socket_or_another_file_is_left_alone() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("nowcast").join("nowcast.sock");
        fs::create_dir(path.parent().unwrap()).unwrap();
        let other = UnixListener::bind(&path).unwrap();
        let error = ServiceSocket::bind(&path).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AddrInUse);
        assert!(UnixStream::connect(&path).is_ok());
        drop(other);

        fs::remove_file(&path).unwrap();
        fs::write(&path, "not a socket").unwrap();
        let error = ServiceSocket::bind(&path).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&path).unwrap(), "not a socket");
    }

    #[test]
    fn the_bound_file_is_left_when_another_replaced_it() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("nowcast").join("nowcast.sock");
        let ServiceSocket { listener, bound } = ServiceSocket::bind(&path).unwrap();
        drop(listener);
        fs::remove_file(&path).unwrap();
        let _other = UnixListener::bind(&path).unwrap();
        drop(bound);
        assert!(UnixStream::connect(&path).is_ok());
    }

    #[test]
    fn a_socket_directory_of_the_user_is_accepted() {
        let root = tempfile::tempdir().unwrap();
        check_socket_dir(root.path()).unwrap();
    }

    #[test]
    fn a_socket_directory_another_account_owns_is_refused_saying_what_to_do() {
        // The system's directory, owned by TrustedInstaller; only read here.
        let system = std::env::var_os("SystemRoot").unwrap();
        let system = Path::new(&system);
        assert_ne!(owner_sid(system).unwrap(), user_sid().unwrap());
        let error = check_socket_dir(system).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        let message = error.to_string();
        assert!(message.contains("is owned by another user"), "{message}");
        assert!(message.contains("takeown /f"), "{message}");
        assert!(message.contains("NOWCAST_SOCKET"), "{message}");
    }

    #[test]
    fn a_socket_directory_that_is_not_a_directory_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("nowcast");
        fs::write(&dir, "").unwrap();
        let error = ServiceSocket::bind(&dir.join("nowcast.sock")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }
}
