//! The Windows transport: not written yet. Every way to get a listener or a
//! connection is an error, so the types below have no value.
//!
//! Each type holds a private `Never` rather than being an empty enum: an
//! empty public type would make the callers' code after a successful
//! `connect` unreachable, and the compiler warn about it.

use std::io::{self, IoSlice};
use std::path::Path;
use std::pin::Pin;
use std::task::{Context, Poll};

use nowcast_traits::PeerSocket;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::{Connection, Listener, unsupported};

/// No value: what makes the types below impossible to build.
#[derive(Debug)]
enum Never {}

fn none() -> io::Error {
    unsupported("the transport")
}

/// A listening socket. None exists until the transport is written.
#[derive(Debug)]
pub struct SystemListener(Never);

impl Listener for SystemListener {
    type Connection = SystemConnection;

    fn bind(_path: &Path) -> io::Result<Self> {
        Err(none())
    }

    async fn accept(&self) -> io::Result<SystemConnection> {
        match self.0 {}
    }
}

/// A connected socket. None exists until the transport is written.
#[derive(Debug)]
pub struct SystemConnection(Never);

impl Connection for SystemConnection {
    async fn connect(_path: &Path) -> io::Result<Self> {
        Err(none())
    }

    fn peer(&self) -> PeerSocket<'_> {
        match self.0 {}
    }
}

impl AsyncRead for SystemConnection {
    fn poll_read(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        _buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.0 {}
    }
}

impl AsyncWrite for SystemConnection {
    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        _buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.0 {}
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        _bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        match self.0 {}
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.0 {}
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.0 {}
    }
}

/// The service's listening socket. None exists until the transport is
/// written.
#[derive(Debug)]
pub struct ServiceSocket(Never);

impl ServiceSocket {
    /// Binds the service's socket at `path`.
    pub fn bind(_path: &Path) -> io::Result<Self> {
        Err(none())
    }

    /// Whether the service bound the socket itself, rather than being given
    /// it by the service manager.
    pub fn is_bound(&self) -> bool {
        match self.0 {}
    }

    /// The listener to serve, and the socket file to remove on exit.
    pub fn listen(self) -> io::Result<(SystemListener, Option<BoundFile>)> {
        match self.0 {}
    }
}

/// The socket file the service bound, removed when this is dropped.
#[derive(Debug)]
pub struct BoundFile(Never);

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::Path;

    use super::{ServiceSocket, SystemConnection, SystemListener};
    use crate::{Connection, Listener};

    #[tokio::test]
    async fn the_transport_is_unsupported() {
        let path = Path::new("nowcast.sock");
        let errors = [
            SystemListener::bind(path).unwrap_err(),
            SystemConnection::connect(path).await.unwrap_err(),
            ServiceSocket::bind(path).unwrap_err(),
        ];
        for error in errors {
            assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        }
    }
}
