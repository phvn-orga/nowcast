//! `nowcast setup`: has the system's service manager start the service (on
//! Linux, systemd on the first connection; on Windows, a scheduled task the
//! clients run), and enables the native bricks
//! chosen. `nowcast setup --remove` undoes the service manager's part.

use std::io::{self, IsTerminal};

use cliclack::log;

use crate::client::Client;
use crate::commands::bricks;
use crate::error::CliError;
use crate::native::{self, NATIVES, Native};
use crate::service::{Manager, ServiceManager};

/// Sets the service up, then enables the native bricks named in `chosen`.
/// With none, and a terminal to ask in, asks which native bricks to enable.
pub fn setup(
    chosen: &[String],
    client: &dyn Fn() -> Result<Client, CliError>,
) -> Result<(), CliError> {
    let mut wanted = Vec::new();
    for name in chosen {
        let native = native::find(name).ok_or_else(|| {
            CliError::Usage(format!(
                "no native brick {name:?}: setup enables the native bricks only, \
                 `nowcast bricks enable` any other"
            ))
        })?;
        wanted.push((native, true));
    }
    let plan = Manager::plan()?;
    let ask = chosen.is_empty() && io::stdin().is_terminal() && io::stderr().is_terminal();

    cliclack::intro("nowcast setup")?;
    if ask {
        // Cancelled, the prompt has said so already: nothing changed.
        match choose()? {
            Some(choice) => wanted = choice,
            None => return Ok(()),
        }
    }

    Manager::install(&plan)?;

    for (native, enable) in &wanted {
        let name = native.files.name;
        if *enable {
            bricks::enable(name, false, Some(client()))?;
            log::success(format!("Brick {name} enabled"))?;
        } else {
            bricks::disable(name)?;
            log::success(format!("Brick {name} disabled"))?;
        }
    }
    if !ask && wanted.is_empty() {
        log::info("No brick enabled by this run: name them, or run setup in a terminal to choose")?;
    }
    cliclack::outro(format!(
        "The service starts on the first connection, through {}: `nowcast status` tells what runs",
        Manager::NAME
    ))?;
    Ok(())
}

/// Asks which native bricks to enable, the enabled ones checked. Returns the
/// bricks whose state changes, and whether each one is to be enabled; `None`
/// when the question is cancelled.
fn choose() -> Result<Option<Vec<(&'static Native, bool)>>, CliError> {
    let mut enabled = Vec::new();
    for native in NATIVES {
        if bricks::is_enabled(native.files.name)? {
            enabled.push(native.files.name);
        }
    }
    let mut prompt = cliclack::multiselect("Bricks to enable (space to check, enter to confirm)")
        .required(false)
        .initial_values(enabled.clone());
    for native in NATIVES {
        prompt = prompt.item(native.files.name, native.files.name, native.description);
    }
    let checked = match prompt.interact() {
        Ok(checked) => checked,
        Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    Ok(Some(
        NATIVES
            .iter()
            .map(|n| (n, checked.contains(&n.files.name)))
            .filter(|(n, enable)| *enable != enabled.contains(&n.files.name))
            .collect(),
    ))
}

/// Stops the service and removes what `setup` installed. The bricks stay as
/// they are.
pub fn remove(client: &dyn Fn() -> Result<Client, CliError>) -> Result<(), CliError> {
    Manager::remove(client)
}
