//! The nowcast daemon: assembles the modules and serves the client API on the
//! service's Unix socket. [`run`] is the whole service; the `nowcast` binary
//! runs it as `nowcast daemon`, and on Windows `nowcastd.exe` runs it too.
//!
//! On Linux, started by systemd on the first connection
//! (`systemd/nowcast.socket`), it takes the listening socket systemd passes.
//! Started by hand, it binds `$XDG_RUNTIME_DIR/nowcast/nowcast.sock` itself.
//! On Windows, it always binds its socket, under `%LOCALAPPDATA%\nowcast\`,
//! started by the scheduled task a client runs when it finds no service, or
//! by hand.
//!
//! It stops on `SIGTERM` or `SIGINT` (Ctrl+C on Windows), on Windows when a
//! client asks it to (`POST /v1/service/stop`), and, when systemd passed the
//! socket or on Windows, once it has had no connection and no subscription
//! for 60 s (`IDLE_TIMEOUT`): the next connection starts it again.
//! `NOWCAST_IDLE_TIMEOUT` sets that delay in seconds (decimals allowed);
//! set, it applies to a daemon started by hand too, which otherwise runs
//! until stopped on Linux. On every stop, the connections close first, then
//! each brick gets `shutdown`, `SIGTERM` 5 s later and `SIGKILL` 5 s after
//! that, the supervisor's delays, until it exits.
//!
//! Logs go to stderr, which the journal collects under systemd, or on Windows
//! when stderr is not a terminal, as for the service its task starts, to daily
//! files under `%LOCALAPPDATA%\nowcast\logs\`, a panic included.
//! `NOWCAST_LOG` sets the filter, in `tracing_subscriber::EnvFilter` syntax,
//! `info` by default.
//!
//! What depends on the system (the socket passed, the stop requests, the
//! idle exit, the logs) goes through the `Host` trait of `host.rs`,
//! implemented once per system.

mod host;

#[cfg(not(any(target_os = "linux", windows)))]
compile_error!("nowcast supports Linux and Windows");
#[cfg(any(target_os = "linux", windows))]
#[cfg_attr(target_os = "linux", path = "linux/mod.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod sys;

/// What the running system's service manager needs from the binary: on
/// Linux, the systemd user units `SOCKET_UNIT` and `SERVICE_UNIT`; on
/// Windows, the scheduled task `TASK`.
pub use sys::units::*;

use std::error::Error;
use std::ffi::OsString;
use std::io::{self, IsTerminal};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use nowcast_discovery::{DiscoveryConfig, FsDiscovery, NativeFiles, refresh_natives};
use nowcast_identity::PeerIdentity;
use nowcast_platform::{Dirs, ServiceSocket};
use nowcast_router::FlowRouter;
use nowcast_server::Server;
use nowcast_sessions::SessionRegistry;
use nowcast_supervisor::{BrickSupervisor, Config, ProcessLauncher};
use nowcast_traits::Discovery;
use tokio::sync::Notify;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;

use crate::host::{Host, Logs};
use crate::sys::System;

/// Worker threads of the runtime: enough that one blocked task does not
/// stall the others, few enough for a mostly idle service.
const WORKER_THREADS: usize = 2;

/// The variable setting the idle delay, in seconds.
const IDLE_VAR: &str = "NOWCAST_IDLE_TIMEOUT";

/// How long a socket-activated daemon runs with no connection and no
/// subscription before exiting. Longer than a brick's grace period and its
/// stop together (30 s, then 5 s and 5 s), so that by then the bricks have
/// stopped on their own and the exit does not wait for them.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// What the bricks get, beyond the supervisor's own stop delays, to exit
/// once `SIGKILL` is sent, before the daemon stops waiting for them.
const STOP_MARGIN: Duration = Duration::from_secs(2);

type Supervisor = BrickSupervisor<FsDiscovery, ProcessLauncher, FlowRouter>;

/// Runs the service until it is stopped or idle, and returns its exit status.
///
/// `natives` are the native bricks the binary embeds: those written once
/// in the native bricks directory are rewritten to match them before
/// the bricks directory is read.
///
/// Reads the environment and edits it while taking the socket: call it from
/// the main thread, before any other thread starts.
pub fn run(natives: &[NativeFiles]) -> ExitCode {
    init_logging();
    let idle = match idle_setting(std::env::var_os(IDLE_VAR)) {
        Ok(idle) => idle,
        Err(e) => {
            tracing::error!("{e}");
            return ExitCode::FAILURE;
        }
    };
    // Before the runtime starts any thread: taking the socket edits the
    // environment.
    let dirs = nowcast_platform::dirs();
    let (socket, inherited) = match open(dirs) {
        Ok(opened) => opened,
        Err(e) => {
            tracing::error!("cannot open the socket: {e}");
            return ExitCode::FAILURE;
        }
    };
    // A delay set applies whatever the system says.
    let idle = idle.or(System::exits_when_idle(inherited).then_some(IDLE_TIMEOUT));
    match idle {
        Some(idle) => tracing::info!("exits after {idle:?} with no connection and no subscription"),
        None => tracing::info!("runs until stopped"),
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(WORKER_THREADS)
        .enable_all()
        .build();
    let result = match runtime {
        Ok(runtime) => runtime.block_on(serve(socket, idle, natives, dirs)),
        Err(e) => Err(format!("cannot start the runtime: {e}").into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Takes the socket the service manager passed, or binds the default one of
/// `dirs`, where the command line tool looks too. The flag tells whether the
/// socket was passed.
///
/// Edits the environment: call it before any other thread starts.
fn open(dirs: &dyn Dirs) -> io::Result<(ServiceSocket, bool)> {
    if let Some(socket) = System::inherited_socket()? {
        return Ok((socket, true));
    }
    let path = dirs.socket_path()?;
    let socket = ServiceSocket::bind(&path)?;
    tracing::info!("listening on {}", path.display());
    Ok((socket, false))
}

/// The idle delay [`IDLE_VAR`] sets, `None` when unset or empty.
fn idle_setting(value: Option<OsString>) -> Result<Option<Duration>, String> {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let invalid = || format!("{IDLE_VAR} must be a number of seconds, not {value:?}");
    let seconds: f64 = value
        .to_str()
        .ok_or_else(invalid)?
        .trim()
        .parse()
        .map_err(|_| invalid())?;
    // Refuses a negative, infinite or oversized number.
    Duration::try_from_secs_f64(seconds)
        .map(Some)
        .map_err(|_| invalid())
}

fn init_logging() {
    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .with_env_var("NOWCAST_LOG")
        .from_env_lossy();
    match System::logs() {
        Logs::Stderr { stamped } => {
            let logs = tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_writer(std::io::stderr)
                .with_ansi(std::io::stderr().is_terminal());
            if stamped {
                logs.without_time().init();
            } else {
                logs.init();
            }
        }
        Logs::Files(files) => {
            tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_writer(files)
                .with_ansi(false)
                .init();
            // Its default message would go to a stderr that goes nowhere.
            std::panic::set_hook(Box::new(|panic| {
                let backtrace = std::backtrace::Backtrace::force_capture();
                tracing::error!("{panic}\n{backtrace}");
            }));
        }
    }
}

async fn serve(
    socket: ServiceSocket,
    idle: Option<Duration>,
    natives: &[NativeFiles],
    dirs: &dyn Dirs,
) -> Result<(), Box<dyn Error>> {
    // Dropped last, when `serve` returns, whether it succeeds or fails.
    let (listener, _bound) = socket.listen()?;
    // Registered before serving, so that a stop request is never missed.
    let stop = System::stop_requests()?;
    let asked = System::stops_on_request().then(|| Arc::new(Notify::new()));

    match dirs.native_dir() {
        Ok(dir) => refresh_natives(&dir, natives),
        Err(e) => tracing::warn!("native bricks left as is: {e}"),
    }
    let config = DiscoveryConfig::from_dirs(dirs)?;
    let discovery = Arc::new(
        FsDiscovery::start(config).map_err(|e| format!("cannot start the discovery: {e}"))?,
    );
    let identity = {
        let discovery = Arc::clone(&discovery);
        Arc::new(PeerIdentity::new(move || discovery.client_kinds()))
    };
    let router = Arc::new(FlowRouter::new());
    let delays = Config::default();
    let (supervisor, sessions) =
        supervisor_and_sessions(&router, &discovery, &identity, delays.clone());
    let server = Server {
        router,
        supervisor: Arc::clone(&supervisor),
        discovery,
        identity,
        sessions,
        started_at: SystemTime::now(),
        validators: Default::default(),
        stop: asked.clone(),
    };
    let serving = async move {
        match idle {
            Some(idle) => server.serve_until_idle(listener, idle).await,
            None => server.serve(listener).await,
        }
    };

    let asked = async move {
        match asked {
            Some(asked) => asked.notified().await,
            None => std::future::pending().await,
        }
    };

    tokio::select! {
        () = serving => {}
        () = stop => {}
        () = asked => tracing::info!("asked to stop, stopping"),
    }
    // The server is dropped by now, and every connection closed with it: no
    // subscription can launch a brick any more. A stop request arriving from
    // here on changes nothing, the stop being bounded.
    let bound = delays.terminate_after + delays.kill_after + STOP_MARGIN;
    if tokio::time::timeout(bound, supervisor.shutdown())
        .await
        .is_err()
    {
        // Their process handles kill them when the runtime shuts down.
        tracing::warn!("bricks still running after {bound:?}, killing them");
    } else {
        tracing::info!("every brick stopped");
    }
    Ok(())
}

/// The brick supervisor and the session registry. Both spawn their tasks on
/// the runtime this runs in.
fn supervisor_and_sessions(
    router: &Arc<FlowRouter>,
    discovery: &Arc<FsDiscovery>,
    identity: &Arc<PeerIdentity>,
    delays: Config,
) -> (Arc<Supervisor>, Arc<SessionRegistry>) {
    let supervisor = BrickSupervisor::start(
        Arc::clone(discovery),
        Arc::new(ProcessLauncher),
        Arc::clone(router),
        delays,
    );
    let sessions = SessionRegistry::new(Arc::clone(identity), Arc::clone(router));
    (Arc::new(supervisor), Arc::new(sessions))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_idle_delay_outlasts_a_brick_stop() {
        let delays = Config::default();
        assert!(IDLE_TIMEOUT > delays.grace + delays.terminate_after + delays.kill_after);
    }

    #[test]
    fn the_idle_delay_is_a_number_of_seconds() {
        let set = |value: &str| idle_setting(Some(value.into()));
        assert_eq!(idle_setting(None), Ok(None));
        assert_eq!(set(""), Ok(None));
        assert_eq!(set("90"), Ok(Some(Duration::from_secs(90))));
        assert_eq!(set(" 0.5 "), Ok(Some(Duration::from_millis(500))));
        assert_eq!(set("0"), Ok(Some(Duration::ZERO)));
        for bad in ["-1", "1s", "inf", "NaN", "1e300", "x"] {
            assert!(set(bad).is_err(), "{bad} accepted");
        }
    }
}
