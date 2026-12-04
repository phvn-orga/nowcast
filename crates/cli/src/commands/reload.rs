//! `nowcast reload`: restarts the service the system's service manager runs,
//! so that it runs the installed binary, and prints its version before and
//! after.
//!
//! The clients take back what a restart loses (the session, the
//! subscriptions) as after an idle stop; systemd holds the socket meanwhile,
//! and on Windows the clients start the service again if it is not yet.

use std::io::Write;
use std::time::Duration;

use serde_json::json;

use crate::client::Client;
use crate::error::CliError;
use crate::service::{Manager, ServiceManager, Units};

/// How long the running service has to tell its version before the restart:
/// one that no longer answers is what a restart is for.
const BEFORE_TIMEOUT: Duration = Duration::from_secs(1);

const UNKNOWN: &str = "an unknown version";

pub async fn reload(
    client: &Client,
    socket_given: bool,
    json: bool,
    out: &mut impl Write,
) -> Result<(), CliError> {
    if socket_given {
        return Err(CliError::Usage(format!(
            "reload restarts the service {} runs, not one on a socket given \
             (--socket, NOWCAST_SOCKET)",
            Manager::NAME
        )));
    }
    match Manager::state() {
        Some(Units::Current) => {}
        Some(Units::Outdated) => {
            return Err(CliError::Setup(format!(
                "{}: run nowcast setup, then nowcast reload",
                Manager::OUTDATED
            )));
        }
        Some(Units::Missing) | None => {
            return Err(CliError::Setup(format!(
                "{} does not run the service: run nowcast setup",
                Manager::NAME
            )));
        }
    }
    if Manager::waiting() {
        if json {
            writeln!(out, "{}", json!({ "before": null, "after": null }))?;
        } else {
            writeln!(
                out,
                "service stopped: the next connection starts the installed version"
            )?;
        }
        return Ok(());
    }
    let before = tokio::time::timeout(BEFORE_TIMEOUT, client.service_version())
        .await
        .ok()
        .and_then(Result::ok)
        .flatten();
    Manager::restart(client).await?;
    let after = client
        .service_version()
        .await
        .map_err(|e| restarted(e, before.as_deref()))?;
    if json {
        writeln!(out, "{}", json!({ "before": before, "after": after }))?;
    } else {
        writeln!(
            out,
            "service restarted: {} → {}",
            before.as_deref().unwrap_or(UNKNOWN),
            after.as_deref().unwrap_or(UNKNOWN)
        )?;
    }
    Ok(())
}

/// `error`, from the service after the service manager restarted it, saying
/// so and which version ran `before`.
fn restarted(error: CliError, before: Option<&str>) -> CliError {
    let note = format!(
        "{} restarted the service, which ran {}",
        Manager::NAME,
        before.unwrap_or(UNKNOWN)
    );
    match error {
        CliError::Unreachable { socket, reason } => CliError::Unreachable {
            socket,
            reason: format!("{reason}; {note}"),
        },
        CliError::Api { code, message } => CliError::Api {
            code,
            message: format!("{message}; {note}"),
        },
        CliError::Protocol(message) => CliError::Protocol(format!("{message}; {note}")),
        other => other,
    }
}
