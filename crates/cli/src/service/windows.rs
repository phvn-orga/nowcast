//! The Windows service manager: not written yet. Setting the service up,
//! removing it and restarting it are errors.

use nowcast_platform::unsupported;

use super::{ServiceManager, Units};
use crate::error::CliError;

/// The task scheduler. Nothing is written yet.
pub(crate) struct Manager;

/// No value: what makes a [`Plan`] impossible to build.
enum Never {}

/// None exists until setting the service up is written. The private field
/// keeps the code after `Manager::plan()?` reachable for the compiler.
pub(crate) struct Plan(Never);

fn none() -> CliError {
    CliError::Setup(unsupported("the service manager").to_string())
}

impl ServiceManager for Manager {
    type Plan = Plan;

    fn plan() -> Result<Plan, CliError> {
        Err(none())
    }

    fn install(plan: &Plan) -> Result<(), CliError> {
        match plan.0 {}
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
