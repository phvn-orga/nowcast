//! The listening socket: the one systemd passes on socket activation, or one
//! the daemon binds itself at the system's default path.

use std::io;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixListener;

use nowcast_platform::{Dirs, ServiceSocket};
use rustix::io::{FdFlags, fcntl_setfd};

/// The first descriptor systemd passes (`SD_LISTEN_FDS_START`).
const LISTEN_FDS_START: RawFd = 3;

/// The variables of the socket activation protocol, removed once read so
/// that the processes the daemon launches do not see them.
const ACTIVATION_VARS: [&str; 4] = [
    "LISTEN_PID",
    "LISTEN_FDS",
    "LISTEN_FDNAMES",
    "LISTEN_PIDFDID",
];

/// Takes the socket systemd passed, or binds the default one of `dirs`, where
/// the command line tool looks too.
///
/// Edits the environment: call it before any other thread starts.
pub fn open(dirs: &dyn Dirs) -> io::Result<ServiceSocket> {
    if let Some(listener) = from_systemd()? {
        tracing::info!("listening on the socket passed by systemd");
        return Ok(ServiceSocket::activated(listener));
    }
    let path = dirs.socket_path()?;
    let socket = ServiceSocket::bind(&path)?;
    tracing::info!("listening on {}", path.display());
    Ok(socket)
}

/// The socket systemd passed, `None` when the daemon was not activated.
fn from_systemd() -> io::Result<Option<UnixListener>> {
    let pid = std::env::var("LISTEN_PID").ok();
    let fds = std::env::var("LISTEN_FDS").ok();
    let count = activated_fds(pid.as_deref(), fds.as_deref(), std::process::id());
    for var in ACTIVATION_VARS {
        // SAFETY: `open` runs before any other thread exists, so nothing
        // reads the environment concurrently.
        unsafe { std::env::remove_var(var) };
    }
    match count? {
        0 => Ok(None),
        1 => {
            // SAFETY: systemd passed this descriptor to this process, and
            // nothing else in it owns the descriptor.
            let fd = unsafe { OwnedFd::from_raw_fd(LISTEN_FDS_START) };
            // Bricks launched later must not inherit the socket.
            fcntl_setfd(&fd, FdFlags::CLOEXEC)?;
            let listener = UnixListener::from(fd);
            // Fails unless the descriptor is a Unix socket.
            listener.local_addr()?;
            Ok(Some(listener))
        }
        n => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("systemd passed {n} sockets, the daemon expects one"),
        )),
    }
}

/// How many descriptors systemd passed to the process `pid`, from
/// `LISTEN_PID` and `LISTEN_FDS`. Zero when they are unset or meant for
/// another process, as `sd_listen_fds` does.
fn activated_fds(
    listen_pid: Option<&str>,
    listen_fds: Option<&str>,
    pid: u32,
) -> io::Result<usize> {
    let invalid = |var: &str, value: &str| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{var} is not a number: {value:?}"),
        )
    };
    let Some(listen_pid) = listen_pid else {
        return Ok(0);
    };
    let listen_pid: u32 = listen_pid
        .parse()
        .map_err(|_| invalid("LISTEN_PID", listen_pid))?;
    if listen_pid != pid {
        return Ok(0);
    }
    match listen_fds {
        None => Ok(0),
        Some(fds) => fds.parse().map_err(|_| invalid("LISTEN_FDS", fds)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_counts_the_sockets_passed_to_this_process() {
        assert_eq!(activated_fds(Some("42"), Some("1"), 42).unwrap(), 1);
        assert_eq!(activated_fds(Some("42"), Some("2"), 42).unwrap(), 2);
    }

    #[test]
    fn no_activation_without_the_variables() {
        assert_eq!(activated_fds(None, None, 42).unwrap(), 0);
        assert_eq!(activated_fds(None, Some("1"), 42).unwrap(), 0);
        assert_eq!(activated_fds(Some("42"), None, 42).unwrap(), 0);
    }

    #[test]
    fn sockets_meant_for_another_process_are_ignored() {
        assert_eq!(activated_fds(Some("7"), Some("1"), 42).unwrap(), 0);
    }

    #[test]
    fn malformed_variables_are_errors() {
        assert!(activated_fds(Some("x"), Some("1"), 42).is_err());
        assert!(activated_fds(Some("42"), Some("one"), 42).is_err());
    }
}
