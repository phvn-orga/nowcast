//! What [`PeerIdentity`](crate::PeerIdentity) reads from the system: the
//! process connected on a socket, its ancestors, and when each one exits.

use std::future::Future;
use std::io;
use std::path::Path;

use nowcast_traits::PeerSocket;

/// A process the system holds for the service, with what the system said
/// about it when it was read.
///
/// Holding the process keeps its pid from being reused, so that what was read
/// stays true of this process, and is what signals its death.
pub(crate) trait SystemProcess: Sized {
    /// What keeps the process held once its other details are no longer
    /// needed, as long as it is an anchor.
    type Handle: Send + Sync + 'static;

    /// Whether executable paths are compared without regard to case, as the
    /// system's file names are.
    const EXE_IGNORES_CASE: bool;

    /// The process connected on `socket`, the one that called `connect`.
    ///
    /// Fails with [`io::ErrorKind::NotFound`] when that process has already
    /// exited, and with [`io::ErrorKind::Unsupported`] when the system cannot
    /// name it.
    fn peer_of(socket: PeerSocket<'_>) -> io::Result<Self>;

    /// The parent, or `None` at the top of the visible tree, or when the
    /// parent can no longer be read or proven to be this process's parent.
    fn parent(&self) -> Option<Self>;

    /// The executable, or `None` when unreadable: a process of another user,
    /// a kernel thread or a process that has already exited.
    fn exe(&self) -> Option<&Path>;

    /// The pid, as the service sees it.
    fn pid(&self) -> u32;

    /// The start instant, in the system's own unit. With the pid, it names
    /// the process for the lifetime of the system.
    fn start(&self) -> u64;

    /// Keeps only what holds the process.
    fn hold(self) -> Self::Handle;

    /// Whether the process held by `handle` has exited.
    fn has_exited(handle: &Self::Handle) -> bool;

    /// Resolves once the process held by `handle` has exited.
    fn wait_for_exit(handle: &Self::Handle) -> impl Future<Output = ()> + Send;
}

/// The connected process followed by its ancestors, read one step ahead.
pub(crate) struct Ancestors<P> {
    next: Option<P>,
}

impl<P: SystemProcess> Ancestors<P> {
    pub(crate) fn of(process: P) -> Self {
        Self {
            next: Some(process),
        }
    }
}

impl<P: SystemProcess> Iterator for Ancestors<P> {
    type Item = P;

    fn next(&mut self) -> Option<P> {
        let process = self.next.take()?;
        self.next = process.parent();
        Some(process)
    }
}
