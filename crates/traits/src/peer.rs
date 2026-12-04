//! The connected socket [`Identity`](crate::Identity) reads its peer from.

/// A borrowed connected socket, of the system's own type: a file descriptor
/// on Linux, a socket handle on Windows.
pub use crate::sys::PeerSocket;
