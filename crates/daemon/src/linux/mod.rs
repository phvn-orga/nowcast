//! The Linux side of starting and stopping the service: systemd's socket
//! activation and user units, the stop signals, and the journal.

mod socket;

use std::fs::File;
use std::future::Future;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;

use nowcast_platform::ServiceSocket;
use tokio::signal::unix::{SignalKind, signal};

use crate::host::{Host, Logs};

/// The systemd user units `nowcast setup` writes.
pub mod units {
    /// The systemd user unit holding the service's socket, as `nowcast setup`
    /// writes it.
    pub const SOCKET_UNIT: &str = include_str!("../../systemd/nowcast.socket");

    /// The systemd user unit running the service, with `@NOWCAST@` in place of
    /// the binary's path.
    pub const SERVICE_UNIT: &str = include_str!("../../systemd/nowcast.service");
}

/// The service started by systemd on the first connection, or by hand.
pub(crate) struct System;

impl Host for System {
    fn logs() -> Logs {
        // The journal stamps each line itself.
        Logs::Stderr {
            stamped: stderr_is_journal(),
        }
    }

    fn inherited_socket() -> io::Result<Option<ServiceSocket>> {
        socket::activated()
    }

    /// Exiting is safe only when systemd holds the socket and starts the
    /// daemon again: a daemon started by hand runs until stopped.
    fn exits_when_idle(inherited: bool) -> bool {
        inherited
    }

    /// `SIGTERM` or `SIGINT`.
    fn stop_requests() -> io::Result<impl Future<Output = ()>> {
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        Ok(async move {
            tokio::select! {
                _ = terminate.recv() => tracing::info!("SIGTERM received, stopping"),
                _ = interrupt.recv() => tracing::info!("SIGINT received, stopping"),
            }
        })
    }

    /// Never: systemd stops it with `SIGTERM`.
    fn stops_on_request() -> bool {
        false
    }
}

/// Whether stderr is connected to the journal: systemd then sets
/// `JOURNAL_STREAM` to its `<device>:<inode>`. Comparing them tells the
/// journal apart from a variable inherited by a process started from a shell.
fn stderr_is_journal() -> bool {
    let Some(stream) = std::env::var_os("JOURNAL_STREAM") else {
        return false;
    };
    let stderr = std::io::stderr().as_fd().try_clone_to_owned();
    let Ok(metadata) = stderr.map(File::from).and_then(|file| file.metadata()) else {
        return false;
    };
    stream.to_str() == Some(format!("{}:{}", metadata.dev(), metadata.ino()).as_str())
}
