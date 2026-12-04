//! The service manager that starts the service on this system: what
//! `nowcast setup` installs and removes, what `status` and `live` ask before
//! connecting, what a client runs when it finds no service, and what
//! `reload` restarts.

#[cfg(not(any(target_os = "linux", windows)))]
compile_error!("nowcast supports Linux and Windows");
#[cfg(any(target_os = "linux", windows))]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows/mod.rs")]
mod sys;

pub(crate) use sys::Manager;

use std::path::Path;

use crate::client::Client;
use crate::error::CliError;

/// Whether the units in place are the ones `setup` would write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Units {
    Current,
    /// One is missing, differs or is a link (an upgrade changed them, or an
    /// install by hand linked them), or the socket is not enabled.
    Outdated,
    /// Neither is there: `setup` never ran.
    Missing,
}

impl Units {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Outdated => "outdated",
            Self::Missing => "missing",
        }
    }
}

/// The parts of the commands' help that depend on the service manager,
/// each paragraph on one line, paragraphs apart by a blank line.
pub(crate) struct Help {
    /// `status`: how it tells a stopped service, and when it says that
    /// `setup` has to run.
    pub status: &'static str,
    /// `reload`, whole.
    pub reload: &'static str,
    /// `setup`'s summary.
    pub setup: &'static str,
    /// What `setup` writes.
    pub setup_writes: &'static str,
    /// `setup --remove`.
    pub setup_remove: &'static str,
    /// `daemon`, up to the client options it refuses.
    pub daemon: &'static str,
}

/// The system's service manager, as the commands use it.
pub(crate) trait ServiceManager {
    /// The service manager, as messages name it.
    const NAME: &'static str;

    /// What `setup` writes, outdated, as messages say it.
    const OUTDATED: &'static str;

    /// The commands' help, where it depends on the service manager.
    const HELP: Help;

    /// What [`ServiceManager::install`] writes, worked out first, so that a
    /// service that cannot be set up fails before any question.
    type Plan;

    /// Works out what [`ServiceManager::install`] writes.
    fn plan() -> Result<Self::Plan, CliError>;

    /// Installs and enables the service as `plan` says, reporting each
    /// step.
    fn install(plan: &Self::Plan) -> Result<(), CliError>;

    /// Stops the service and removes what `install` wrote, reporting each
    /// step. The bricks stay as they are. `client` reaches the service, for
    /// a service manager that asks it to stop.
    fn remove(client: &dyn Fn() -> Result<Client, CliError>) -> Result<(), CliError>;

    /// The state of what `install` writes, `None` when it cannot be told.
    fn state() -> Option<Units>;

    /// Whether the service manager holds the service's socket while the
    /// service does not run, or is stopping: a connection would start it.
    /// `false` when the service manager cannot be asked.
    fn waiting() -> bool;

    /// Starts the service a client found no answer from on `socket`, and
    /// waits until it answers. `false` when the service manager does not
    /// start it this way: systemd starts it on the connection itself.
    async fn start(socket: &Path) -> Result<bool, CliError>;

    /// Restarts the service `client` reaches, so that it runs the installed
    /// binary.
    async fn restart(client: &Client) -> Result<(), CliError>;
}
