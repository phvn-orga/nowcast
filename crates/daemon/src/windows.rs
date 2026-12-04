//! The Windows side of starting and stopping the service: not written yet.
//! Starting the service is an error.

use std::future::{Future, Pending};
use std::io;

use nowcast_platform::{ServiceSocket, unsupported};

use crate::host::{Host, Logs};

/// What the scheduled task needs from the binary. Nothing yet.
pub mod units {}

/// The service started by its scheduled task, which a client runs when it
/// finds no service.
pub(crate) struct System;

impl Host for System {
    fn logs() -> Logs {
        Logs::Stderr { stamped: false }
    }

    fn inherited_socket() -> io::Result<Option<ServiceSocket>> {
        Err(unsupported("starting the service"))
    }

    /// Always: the next client starts the service again.
    fn exits_when_idle(_inherited: bool) -> bool {
        true
    }

    fn stop_requests() -> io::Result<impl Future<Output = ()>> {
        Err::<Pending<()>, _>(unsupported("stopping the service"))
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use crate::host::Host;

    use super::System;

    #[test]
    fn starting_the_service_is_not_supported_yet() {
        let error = System::inherited_socket().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }
}
