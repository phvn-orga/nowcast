//! The Windows processes: not written yet. Naming the peer of a socket is an
//! error, so the types below have no value.
//!
//! Each type holds a private `Never` rather than being an empty enum: an
//! empty type would make the code after a successful `peer_of` unreachable,
//! and the compiler warn about it.

use std::io;
use std::path::Path;

use nowcast_platform::unsupported;
use nowcast_traits::PeerSocket;

use crate::system::SystemProcess;

/// No value: what makes the types below impossible to build.
enum Never {}

/// A process. None exists until the peer identity is written.
pub(crate) struct Process(Never);

/// A held process. None exists until the peer identity is written.
pub(crate) struct Held(Never);

impl SystemProcess for Process {
    type Handle = Held;

    fn peer_of(_socket: PeerSocket<'_>) -> io::Result<Self> {
        Err(unsupported("identifying the peer"))
    }

    fn parent(&self) -> Option<Self> {
        match self.0 {}
    }

    fn exe(&self) -> Option<&Path> {
        match self.0 {}
    }

    fn pid(&self) -> u32 {
        match self.0 {}
    }

    fn start(&self) -> u64 {
        match self.0 {}
    }

    fn hold(self) -> Held {
        match self.0 {}
    }

    fn has_exited(handle: &Held) -> bool {
        match handle.0 {}
    }

    async fn wait_for_exit(handle: &Held) {
        match handle.0 {}
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::net::UdpSocket;
    use std::os::windows::io::AsSocket;

    use super::*;

    #[test]
    fn the_peer_is_not_supported_yet() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let error = Process::peer_of(socket.as_socket())
            .err()
            .expect("a process was named");
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }
}
