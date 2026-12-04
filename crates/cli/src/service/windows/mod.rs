//! The Windows service manager: the Task Scheduler. `nowcast setup`
//! registers the user's task, `\nowcast\<the user's SID>`, so that each
//! Windows account has its own. It runs `nowcastd.exe` from beside this
//! binary and has no trigger: a client that finds no service runs it, then
//! waits until the service answers, with a time of its own before the
//! request's. Windows has no socket activation, and does not start again a
//! service that died: the next client does. `nowcast setup --remove` stops
//! the service and deletes the task, and its folder when no other user's
//! task is left in it.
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
use super::{Help, ServiceManager, Units};
use crate::client::Client;
use crate::error::CliError;

/// The Task Scheduler folder of nowcast's tasks, one per user.
const FOLDER: &str = r"\nowcast";

/// The service's program, beside this one.
const SERVICE_EXE: &str = "nowcastd.exe";

/// How long a stopping service has to exit: it bounds the stop of its
/// bricks at 12 s.
const STOP_TIMEOUT: Duration = Duration::from_secs(20);

/// How long a client waits for the service its task starts, before the
/// time it gives the request to be answered: long enough for a service
/// stopping once idle, which the task waits for, to exit first.
const START_TIMEOUT: Duration = STOP_TIMEOUT;

/// How long a task run may take to show as running before it is run again.
const RERUN_AFTER: Duration = Duration::from_secs(1);

const POLL: Duration = Duration::from_millis(50);

/// The Task Scheduler.
pub(crate) struct Manager;

impl ServiceManager for Manager {
    const NAME: &'static str = "the task scheduler";
    const OUTDATED: &'static str = "the scheduled task is outdated";

    const HELP: Help = Help {
        status: "Never starts the service: when none answers on the socket, it says the service \
                 is stopped.\n\
                 \n\
                 Says when `nowcast setup` has to run: its scheduled task is missing, or differs \
                 from the one this binary registers (after an upgrade, for one).",
        reload: "Restart the service the task scheduler runs, so that it runs the installed \
                 binary\n\
                 \n\
                 Prints the service's version before and after; it restarts even when they are \
                 the same. It asks the service to stop, waits until it has exited, then runs its \
                 scheduled task. Sessions see a short reconnection: clients declare their session \
                 and subscribe again. Each flow's history is lost.\n\
                 \n\
                 A stopped service is started, running the installed binary, as the next client \
                 would start it anyway. Refused with a socket given (--socket, NOWCAST_SOCKET), \
                 without the scheduled task `nowcast setup` registers, or with an outdated one: \
                 run `nowcast setup` first.\n\
                 \n\
                 With --json, prints {\"before\": <version>, \"after\": <version>}, a version \
                 null when the service does not tell it or was stopped.",
        setup: "Let the task scheduler start the service when a client finds none, and enable \
                native bricks",
        setup_writes: "Registers the user's scheduled task, \\nowcast\\<the user's SID>, running \
                       nowcastd.exe from beside this binary. It has no trigger: a client that \
                       finds no service runs it. Run again, after an upgrade for one, it \
                       registers the task again.",
        setup_remove: "Stop the service and delete its scheduled task instead, before \
                       uninstalling nowcast. The bricks stay as they are",
        daemon: "Run the service, as its scheduled task runs nowcastd.exe\n\
                 \n\
                 Binds %LOCALAPPDATA%\\nowcast\\nowcast.sock. Stops on Ctrl+C, when a client asks \
                 it to (nowcast reload, nowcast setup --remove), and once unused for 60 s: \
                 NOWCAST_IDLE_TIMEOUT sets that delay in seconds. Logs go to stderr in a \
                 console, otherwise to daily files under %LOCALAPPDATA%\\nowcast\\logs\\, \
                 filtered by NOWCAST_LOG (default: info).",
    };

    type Plan = Plan;

    fn plan() -> Result<Plan, CliError> {
        let task = task_path().map_err(unnamed)?;
        let exe = std::env::current_exe()?.with_file_name(SERVICE_EXE);
        if !exe.is_file() {
            return Err(CliError::Setup(format!(
                "cannot find {}, which the scheduled task runs: it comes with nowcast.exe",
                exe.display()
            )));
        }
        let exe = exe.to_str().map(str::to_owned).ok_or_else(|| {
            CliError::Setup(format!(
                "cannot run the service from {}: its path is not valid Unicode",
                exe.display()
            ))
        })?;
        Ok(Plan { task, exe })
    }

    fn install(Plan { task, exe }: &Plan) -> Result<(), CliError> {
        scheduler()?.register(task, &task_xml(exe)).map_err(|e| {
            CliError::Setup(format!("cannot register the scheduled task {task}: {e}"))
        })?;
        log::success(format!("Scheduled task {task} registered, running {exe}"))?;
        Ok(())
    }

    fn remove(client: &dyn Fn() -> Result<Client, CliError>) -> Result<(), CliError> {
        let scheduler = scheduler()?;
        let path = task_path().map_err(unnamed)?;
        let setup = |error| setup(&path, error);
        cliclack::intro("nowcast setup --remove")?;
        if scheduler.task(&path).map_err(setup)?.is_none() {
            cliclack::outro(format!("No scheduled task {path}: nothing to remove"))?;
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
        if let Some(task) = scheduler.task(&path).map_err(setup)?
            && task.running().map_err(setup)?
        {
            task.end().map_err(setup)?;
            log::success("Service ended")?;
        }
        scheduler.delete(&path).map_err(setup)?;
        log::success(format!("Scheduled task {path} deleted"))?;
        cliclack::outro("The service is stopped and will not start again")?;
        Ok(())
    }

    fn state() -> Option<Units> {
        let Plan { task, exe } = Self::plan().ok()?;
        let scheduler = Scheduler::connect().ok()?;
        Some(match scheduler.task(&task).ok()? {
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
                        "the service did not answer within {} s of running its scheduled \
                         task{}",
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

/// What `setup` writes: the user's task, running the service's program.
pub(crate) struct Plan {
    task: String,
    exe: String,
}

/// The path of the user's scheduled task: in [`FOLDER`], named by the
/// user's SID.
fn task_path() -> std::io::Result<String> {
    Ok(format!(r"{FOLDER}\{}", nowcast_platform::user_sid()?))
}

fn unnamed(error: std::io::Error) -> CliError {
    CliError::Setup(format!("cannot name the user's scheduled task: {error}"))
}

fn setup(task: &str, error: std::io::Error) -> CliError {
    CliError::Setup(format!("the scheduled task {task}: {error}"))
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
        unreachable(
            socket,
            format!("cannot run the service's scheduled task: {e}"),
        )
    };
    let path = task_path().map_err(failed)?;
    let scheduler = Scheduler::connect().map_err(failed)?;
    let Some(task) = scheduler.task(&path).map_err(failed)? else {
        return Err(unreachable(
            socket,
            format!(
                "no service answers, and the scheduled task {path} that starts it is missing: run nowcast setup"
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
    let Ok(path) = task_path() else {
        return false;
    };
    Scheduler::connect()
        .and_then(|scheduler| match scheduler.task(&path)? {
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
