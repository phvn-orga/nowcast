//! The transport between the clients and the service: a local stream socket
//! at a path, HTTP/1.1 running over it.

use std::future::Future;
use std::io;
use std::path::Path;

use nowcast_traits::PeerSocket;
use tokio::io::{AsyncRead, AsyncWrite};

/// A socket listening at a path, served inside a tokio runtime.
///
/// The service's own socket is opened by the system's `ServiceSocket`, which
/// checks its directory first; [`Listener::bind`] is for sockets in a
/// directory the caller already owns, as the tests' are.
pub trait Listener: Sized + Send + Sync + 'static {
    /// The connections this listener accepts.
    type Connection: Connection;

    /// Listens on `path`, which must not exist yet. Call it inside a tokio
    /// runtime.
    fn bind(path: &Path) -> io::Result<Self>;

    /// Waits for the next connection. Cancel safe: a connection is never
    /// lost when the future is dropped before it completes.
    fn accept(&self) -> impl Future<Output = io::Result<Self::Connection>> + Send;
}

/// One end of a connection: bytes both ways, and the socket the service
/// identifies its peer from.
pub trait Connection: AsyncRead + AsyncWrite + Unpin + Send + Sized + 'static {
    /// Connects to the socket at `path`. Call it inside a tokio runtime.
    fn connect(path: &Path) -> impl Future<Output = io::Result<Self>> + Send;

    /// The connected socket, for [`nowcast_traits::Identity::identify`].
    fn peer(&self) -> PeerSocket<'_>;
}
