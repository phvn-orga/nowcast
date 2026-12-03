//! The Linux transport: a Unix socket.

use std::fs::{self, DirBuilder, Permissions};
use std::io::{self, IoSlice};
use std::os::fd::AsFd;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener as StdUnixListener, UnixStream as StdUnixStream};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll};

use nowcast_traits::PeerSocket;
use rustix::fs::Mode;
use rustix::process::{geteuid, umask};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{UnixListener, UnixStream};

use crate::{Connection, Listener};

/// A listening Unix socket.
#[derive(Debug)]
pub struct SystemListener(UnixListener);

impl Listener for SystemListener {
    type Connection = SystemConnection;

    fn bind(path: &Path) -> io::Result<Self> {
        UnixListener::bind(path).map(Self)
    }

    async fn accept(&self) -> io::Result<SystemConnection> {
        let (stream, _) = self.0.accept().await?;
        Ok(SystemConnection(stream))
    }
}

/// A connected Unix socket.
#[derive(Debug)]
pub struct SystemConnection(UnixStream);

impl Connection for SystemConnection {
    async fn connect(path: &Path) -> io::Result<Self> {
        UnixStream::connect(path).await.map(Self)
    }

    fn peer(&self) -> PeerSocket<'_> {
        self.0.as_fd()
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

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().0).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.0.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().0).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().0).poll_shutdown(cx)
    }
}

/// The service's listening socket, opened before the runtime starts: the
/// one systemd passes on socket activation, or one the service binds itself.
#[derive(Debug)]
pub struct ServiceSocket {
    listener: StdUnixListener,
    /// The socket file to remove on exit: set only when the service bound it
    /// itself, since a socket passed by systemd belongs to systemd.
    bound: Option<BoundFile>,
}

impl ServiceSocket {
    /// Binds `path` in a directory only the user can enter, as a socket only
    /// the user can open. The file is removed once the [`BoundFile`] that
    /// [`ServiceSocket::listen`] returns is dropped.
    ///
    /// Sets the process's umask for the time of the bind: call it before any
    /// other thread starts.
    pub fn bind(path: &Path) -> io::Result<Self> {
        let listener = bind(path)?;
        Ok(Self {
            listener,
            bound: Some(BoundFile::new(path.to_owned())?),
        })
    }

    /// The socket systemd passed: left in place on exit.
    pub fn activated(listener: StdUnixListener) -> Self {
        Self {
            listener,
            bound: None,
        }
    }

    /// Whether the service bound the socket itself, rather than being given
    /// it by the service manager.
    pub fn is_bound(&self) -> bool {
        self.bound.is_some()
    }

    /// The listener to serve, and the socket file to remove on exit, if the
    /// service bound it. Call it inside a tokio runtime.
    pub fn listen(self) -> io::Result<(SystemListener, Option<BoundFile>)> {
        let Self { listener, bound } = self;
        listener.set_nonblocking(true)?;
        let listener = UnixListener::from_std(listener)?;
        Ok((SystemListener(listener), bound))
    }
}

/// The socket file the service bound, identified by its device and inode,
/// and removed when this is dropped: on every exit after the bind.
#[derive(Debug)]
pub struct BoundFile {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl BoundFile {
    fn new(path: PathBuf) -> io::Result<Self> {
        let metadata = fs::symlink_metadata(&path)?;
        Ok(Self {
            path,
            dev: metadata.dev(),
            ino: metadata.ino(),
        })
    }
}

impl Drop for BoundFile {
    /// Removes the file if it is still the one the service bound. Another
    /// process may have replaced it since, `nowcast.socket` for one: its
    /// socket is then left alone.
    fn drop(&mut self) {
        match fs::symlink_metadata(&self.path) {
            Ok(m) if (m.dev(), m.ino()) == (self.dev, self.ino) => {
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

/// Binds `path` in a directory only the user can enter, as a socket only the
/// user can open.
///
/// Sets the process's umask for the time of the bind: call it before any
/// other thread starts.
fn bind(path: &Path) -> io::Result<StdUnixListener> {
    let dir = path.parent().expect("the socket path has a directory");
    let runtime_dir = dir.parent().expect("the socket directory has a parent");
    check_runtime_dir(runtime_dir)?;
    match DirBuilder::new().mode(0o700).create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    check_socket_dir(dir)?;
    // A directory that already existed keeps its mode unless set again.
    fs::set_permissions(dir, Permissions::from_mode(0o700))?;
    remove_stale(path)?;
    // Created under this mask, the socket is never open to others, not even
    // before the chmod. The mask is restored at once, and no other thread
    // exists yet to create a file under it meanwhile.
    let previous = umask(Mode::from_raw_mode(0o077));
    let bound = StdUnixListener::bind(path);
    umask(previous);
    let listener = bound?;
    fs::set_permissions(path, Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Refuses a runtime directory another user owns or may write in: whoever
/// can write there can swap the socket directory.
fn check_runtime_dir(dir: &Path) -> io::Result<()> {
    let metadata = fs::metadata(dir)?;
    if !metadata.is_dir() {
        return Err(unsafe_path(dir, "is not a directory"));
    }
    if metadata.uid() != geteuid().as_raw() {
        return Err(unsafe_path(dir, "is owned by another user"));
    }
    if metadata.mode() & 0o022 != 0 {
        return Err(unsafe_path(dir, "is writable by other users"));
    }
    Ok(())
}

/// Refuses a socket directory that is a link, or not a directory of the user.
fn check_socket_dir(dir: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(dir)?;
    if !metadata.file_type().is_dir() {
        return Err(unsafe_path(dir, "is not a directory"));
    }
    if metadata.uid() != geteuid().as_raw() {
        return Err(unsafe_path(dir, "is owned by another user"));
    }
    Ok(())
}

fn unsafe_path(path: &Path, why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("{} {why}", path.display()),
    )
}

/// Removes a socket file left by a service that did not exit cleanly.
/// Refuses to take over a socket that something still listens on, and to
/// remove anything that is not a socket.
fn remove_stale(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
        Ok(metadata) if !metadata.file_type().is_socket() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} exists and is not a socket", path.display()),
            ));
        }
        Ok(_) => {}
    }
    match StdUnixStream::connect(path) {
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
