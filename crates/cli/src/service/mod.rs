//! The service manager that starts the service on this system: what
//! `nowcast setup` installs and removes, what `status` and `live` ask before
//! connecting, and what `reload` restarts.

#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod sys;

pub(crate) use sys::Manager;

use crate::error::CliError;

/// Whether the units in place are the ones `setup` would write.
// Built by the Linux manager only, until the Windows one is written.
#[allow(dead_code)]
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

/// The system's service manager, as the commands use it.
pub(crate) trait ServiceManager {
    /// What [`ServiceManager::install`] writes, worked out first, so that a
    /// service that cannot be set up fails before any question.
    type Plan;

    /// Works out what [`ServiceManager::install`] writes.
    fn plan() -> Result<Self::Plan, CliError>;

    /// Installs and enables the service as `plan` says, reporting each
    /// step.
    fn install(plan: &Self::Plan) -> Result<(), CliError>;

    /// Stops the service and removes what `install` wrote, reporting each
    /// step. The bricks stay as they are.
    fn remove() -> Result<(), CliError>;

    /// The state of what `install` writes, `None` when it cannot be told.
    fn state() -> Option<Units>;

    /// Whether the service manager holds the service's socket while the
    /// service does not run, or is stopping: a connection would start it.
    /// `false` when the service manager cannot be asked.
    fn waiting() -> bool;

    /// Restarts the service, so that it runs the installed binary.
    fn restart() -> Result<(), CliError>;
}
