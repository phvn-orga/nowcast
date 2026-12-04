//! The Windows service manager: the Task Scheduler. `nowcast setup`
//! registers the user's task `nowcast`, which runs `nowcastd.exe` from
//! beside this binary and has no trigger: a client that finds no service
//! runs it, then waits until the service answers. Windows has no socket
//! activation, and does not start again a service that died: the next
//! client does. `nowcast setup --remove` stops the service and deletes the
//! task.
//!
//! The service stops when asked over its socket (`POST /v1/service/stop`),
//! having no console to hear Ctrl+C from: `reload` asks it, waits until it
//! has exited, and runs the task again.

mod task;

use std::path::Path;
use std::time::{Duration, Instant};

use cliclack::log;
use nowcast_platform::{Connection, SystemConnection};

use self::task::Scheduler;
use super::{ServiceManager, Units};
use crate::client::Client;
use crate::error::CliError;

/// The scheduled task's name, in the root folder of the user's tasks.
const TASK: &str = "nowcast";

/// The service's program, beside this one.
const SERVICE_EXE: &str = "nowcastd.exe";

/// How long a client waits for the service its task starts, within the
/// time it gives a request to be answered.
const START_TIMEOUT: Duration = Duration::from_secs(8);

/// How long a stopping service has to exit: it bounds the stop of its
/// bricks at 12 s.
const STOP_TIMEOUT: Duration = Duration::from_secs(20);

/// How long a task run may take to show as running before it is run again.
const RERUN_AFTER: Duration = Duration::from_secs(1);

const POLL: Duration = Duration::from_millis(50);

/// The Task Scheduler.
pub(crate) struct Manager;

impl ServiceManager for Manager {
    const NAME: &'static str = "the task scheduler";
    const OUTDATED: &'static str = "the scheduled task is outdated";

    /// The path of `nowcastd.exe`.
    type Plan = String;

    fn plan() -> Result<String, CliError> {
        let exe = std::env::current_exe()?.with_file_name(SERVICE_EXE);
        if !exe.is_file() {
            return Err(CliError::Setup(format!(
                "cannot find {}, which the scheduled task runs: it comes with nowcast.exe",
                exe.display()
            )));
        }
        exe.to_str().map(str::to_owned).ok_or_else(|| {
            CliError::Setup(format!(
                "cannot run the service from {}: its path is not valid Unicode",
                exe.display()
            ))
        })
    }

    fn install(exe: &String) -> Result<(), CliError> {
        scheduler()?.register(TASK, &task_xml(exe)).map_err(|e| {
            CliError::Setup(format!("cannot register the scheduled task {TASK}: {e}"))
        })?;
        log::success(format!("Scheduled task {TASK} registered, running {exe}"))?;
        Ok(())
    }

    fn remove(client: &dyn Fn() -> Result<Client, CliError>) -> Result<(), CliError> {
        let scheduler = scheduler()?;
        cliclack::intro("nowcast setup --remove")?;
        if scheduler.task(TASK).map_err(setup)?.is_none() {
            cliclack::outro(format!("No scheduled task {TASK}: nothing to remove"))?;
            return Ok(());
        }
        // Asked first, so that it stops its bricks; ended below otherwise.
        let stopped = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(CliError::Io)
            .and_then(|runtime| runtime.block_on(stop(&client()?)));
        match stopped {
            Ok(true) => log::success("Service stopped")?,
            Ok(false) => {}
            Err(e) => log::warning(e.message())?,
        }
        if let Some(task) = scheduler.task(TASK).map_err(setup)?
            && task.running().map_err(setup)?
        {
            task.end().map_err(setup)?;
            log::success("Service ended")?;
        }
        scheduler.delete(TASK).map_err(setup)?;
        log::success(format!("Scheduled task {TASK} deleted"))?;
        cliclack::outro("The service is stopped and will not start again")?;
        Ok(())
    }

    fn state() -> Option<Units> {
        let exe = Self::plan().ok()?;
        let scheduler = Scheduler::connect().ok()?;
        Some(match scheduler.task(TASK).ok()? {
            None => Units::Missing,
            Some(task) if task.runs_only(&exe).ok()? => Units::Current,
            Some(_) => Units::Outdated,
        })
    }

    /// Never: nothing holds the socket while the service does not run.
    fn waiting() -> bool {
        false
    }

    async fn start(socket: &Path) -> Result<bool, CliError> {
        let deadline = Instant::now() + START_TIMEOUT;
        let mut last_run: Option<Instant> = None;
        loop {
            if answers(socket).await {
                return Ok(true);
            }
            // A service stopping once idle keeps its task running until it
            // exits, and the task ignores a run meanwhile: it is run again
            // once the service has exited.
            if last_run.is_none_or(|run| run.elapsed() >= RERUN_AFTER) && run_task(socket)? {
                last_run = Some(Instant::now());
            }
            if Instant::now() >= deadline {
                return Err(unreachable(
                    socket,
                    format!(
                        "the service did not answer within {} s of running the scheduled task \
                         {TASK}{}",
                        START_TIMEOUT.as_secs(),
                        logs_hint()
                    ),
                ));
            }
            tokio::time::sleep(POLL).await;
        }
    }

    async fn restart(client: &Client) -> Result<(), CliError> {
        stop(client).await?;
        Self::start(client.socket()).await.map(drop)
    }
}

fn scheduler() -> Result<Scheduler, CliError> {
    Scheduler::connect()
        .map_err(|e| CliError::Setup(format!("cannot reach the task scheduler: {e}")))
}

fn setup(error: std::io::Error) -> CliError {
    CliError::Setup(format!("the scheduled task {TASK}: {error}"))
}

fn unreachable(socket: &Path, reason: String) -> CliError {
    CliError::Unreachable {
        socket: socket.to_owned(),
        reason,
    }
}

/// The task's XML, running `exe`.
fn task_xml(exe: &str) -> String {
    let mut escaped = String::with_capacity(exe.len());
    for c in exe.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(c),
        }
    }
    nowcast_daemon::TASK.replace("@NOWCASTD@", &escaped)
}

/// Runs the task unless it runs already, and tells whether it ran it. Its
/// COM objects are released before returning, never held across an await.
fn run_task(socket: &Path) -> Result<bool, CliError> {
    let failed = |e: std::io::Error| {
        unreachable(socket, format!("cannot run the scheduled task {TASK}: {e}"))
    };
    let scheduler = Scheduler::connect().map_err(failed)?;
    let Some(task) = scheduler.task(TASK).map_err(failed)? else {
        return Err(unreachable(
            socket,
            format!(
                "no service answers, and the scheduled task {TASK} that starts it is missing: run nowcast setup"
            ),
        ));
    };
    if task.running().map_err(failed)? {
        return Ok(false);
    }
    task.run().map_err(failed)?;
    Ok(true)
}

/// Whether an instance of the task runs; `false` when it cannot be told.
fn task_runs() -> bool {
    Scheduler::connect()
        .and_then(|scheduler| match scheduler.task(TASK)? {
            Some(task) => task.running(),
            None => Ok(false),
        })
        .unwrap_or(false)
}

/// Whether a service answers on `socket`.
async fn answers(socket: &Path) -> bool {
    SystemConnection::connect(socket).await.is_ok()
}

/// Asks the service `client` reaches to stop, and waits until it has
/// exited; `false` when none answered.
async fn stop(client: &Client) -> Result<bool, CliError> {
    let socket = client.socket();
    if !answers(socket).await {
        return Ok(false);
    }
    match client.stop_service().await {
        // The connection may close as the service stops, before its answer.
        Ok(()) | Err(CliError::Unreachable { .. }) => {}
        Err(e) => return Err(e),
    }
    let deadline = Instant::now() + STOP_TIMEOUT;
    let late = |what: &str| {
        unreachable(
            socket,
            format!(
                "the service {what} {} s after being asked to stop{}",
                STOP_TIMEOUT.as_secs(),
                logs_hint()
            ),
        )
    };
    // It stops listening at once.
    while answers(socket).await {
        if Instant::now() >= deadline {
            return Err(late("still answers"));
        }
        tokio::time::sleep(POLL).await;
    }
    // Then it stops its bricks, and removes its socket as it exits.
    loop {
        match SystemConnection::connect(socket).await {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(true),
            // A client started the next one already.
            Ok(_) => return Ok(true),
            // Not started by the task, or killed before removing its socket.
            Err(_) if !task_runs() => return Ok(true),
            Err(_) => {}
        }
        if Instant::now() >= deadline {
            return Err(late("has not exited"));
        }
        tokio::time::sleep(POLL).await;
    }
}

/// Where the service's logs are, for an error message.
fn logs_hint() -> String {
    nowcast_platform::dirs()
        .logs_dir()
        .map(|dir| format!(": its logs are in {}", dir.display()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_task_runs_the_service_path_escaped() {
        let xml = task_xml(r"C:\A&B <x>\nowcastd.exe");
        assert!(
            xml.contains(r"<Command>C:\A&amp;B &lt;x&gt;\nowcastd.exe</Command>"),
            "{xml}"
        );
    }
}
