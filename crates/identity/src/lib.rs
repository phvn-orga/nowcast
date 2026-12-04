//! Peer identity: the anchor process and client kind of a connection.
//!
//! For each connection on the service's Unix socket, [`PeerIdentity`] has the
//! system name and hold the connected process, walks up its ancestors, and
//! anchors the connection on the nearest process whose executable matches a
//! declared client kind, the connected process included. When none matches,
//! the connected process anchors itself, with no kind. The anchor stays held,
//! which signals its death.
//!
//! What reads the system is behind one interface, with a module per system:
//! on Linux, a pidfd from the kernel (`SO_PEERPIDFD`) and `/proc`; on
//! Windows, the pid from the socket (`SIO_AF_UNIX_GETPEERPID`) and a process
//! handle. Matching the kinds and issuing the anchors are written once.
//!
//! The client kinds are read again for each connection, so that a kind the
//! user changes while the service runs applies from the next connection.
//!
//! This identity tells processes of the same user apart, it does not
//! authenticate them: a program of that user can launch an agent or replace
//! its executable (`00-cadrage.md`, the accepted security limit).
//!
//! Linux 6.5 or later, Windows 10 1803 or later.

mod kinds;
mod peer;
// The system's processes, chosen here once (see `nowcast_platform`).
#[cfg(not(any(target_os = "linux", windows)))]
compile_error!("nowcast supports Linux and Windows");
#[cfg(any(target_os = "linux", windows))]
#[cfg_attr(target_os = "linux", path = "linux/mod.rs")]
#[cfg_attr(windows, path = "windows/mod.rs")]
mod sys;
mod system;

pub use kinds::KindMatcher;
pub use peer::PeerIdentity;
