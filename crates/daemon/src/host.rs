//! How the service is started and stopped on this system: the socket the
//! service manager passes, if any, the stop requests the service obeys,
//! whether it exits when idle, and where its logs go.

use std::future::Future;
use std::io;

use nowcast_platform::ServiceSocket;
use tracing_subscriber::fmt::writer::BoxMakeWriter;

/// Where the service's logs go.
pub(crate) enum Logs {
    /// To stderr. `stamped` when what collects it stamps each line itself,
    /// the lines then carrying no time of their own.
    Stderr { stamped: bool },
    /// To files, for a service with no stderr to write to: a panic is
    /// logged there too, having nowhere else to go.
    // Built on Windows only.
    #[allow(dead_code)]
    Files(BoxMakeWriter),
}

/// How the service is started and stopped on this system.
pub(crate) trait Host {
    /// Where the logs go. Asked first, before anything is logged.
    fn logs() -> Logs;

    /// The socket the service manager passed, `None` when the service was
    /// started without one: it then binds its own.
    ///
    /// May edit the environment: call it before any other thread starts.
    fn inherited_socket() -> io::Result<Option<ServiceSocket>>;

    /// Whether the service exits once idle when no delay is set, `inherited`
    /// telling whether the service manager passed the socket: only safe when
    /// something starts it again on the next connection.
    fn exits_when_idle(inherited: bool) -> bool;

    /// The stop requests, heard from this call on: resolves at the first.
    /// Call it inside the runtime, before serving, so that none is missed.
    fn stop_requests() -> io::Result<impl Future<Output = ()>>;

    /// Whether a client may ask the service to stop over the socket
    /// (`POST /v1/service/stop`): where nothing else can ask it gracefully.
    fn stops_on_request() -> bool;
}
