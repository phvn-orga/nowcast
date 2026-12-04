//! The Windows service manager: not written yet. Setting the service up,
//! removing it and restarting it are errors.

use std::convert::Infallible;

use nowcast_platform::unsupported;

use super::{ServiceManager, Units};
use crate::error::CliError;

/// The task scheduler. Nothing is written yet.
pub(crate) struct Manager;

fn none() -> CliError {
    CliError::Setup(unsupported("the service manager").to_string())
}

impl ServiceManager for Manager {
    /// None exists until setting the service up is written.
    type Plan = Infallible;

    fn plan() -> Result<Infallible, CliError> {
        Err(none())
    }

    fn install(plan: &Infallible) -> Result<(), CliError> {
        match *plan {}
    }

    fn remove() -> Result<(), CliError> {
        Err(none())
    }

    fn state() -> Option<Units> {
        None
    }

    fn waiting() -> bool {
        false
    }

    fn restart() -> Result<(), CliError> {
        Err(none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_service_manager_is_not_supported_yet() {
        for result in [
            Manager::plan().map(drop),
            Manager::remove(),
            Manager::restart(),
        ] {
            let error = result.unwrap_err();
            assert!(matches!(error, CliError::Setup(_)), "{error:?}");
            assert_eq!(
                error.message(),
                "the service manager is not supported on Windows yet"
            );
        }
    }
}
