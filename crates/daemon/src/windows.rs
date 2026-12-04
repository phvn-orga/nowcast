//! The Windows side of starting and stopping the service.
//!
//! A client that finds no service runs the scheduled task `nowcast setup`
//! registers ([`units::TASK`]), which starts `nowcastd.exe`, a program
//! without a console. The service binds its own socket, and refuses to start
//! when another service answers on it. It exits once idle, the next client
//! starting it again, and stops when a client asks over the socket
//! (`nowcast reload`, an update), or on Ctrl+C when run by hand in a console.
//! Without a console, it logs to daily files under
//! `%LOCALAPPDATA%\nowcast\logs\`, the last week kept.

use std::future::Future;
use std::io::{self, IsTerminal};

use nowcast_platform::ServiceSocket;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::fmt::writer::BoxMakeWriter;

use crate::host::{Host, Logs};

/// The scheduled task `nowcast setup` registers.
pub mod units {
    /// The scheduled task running the service, in the Task Scheduler's XML,
    /// with `@NOWCASTD@` in place of the path of `nowcastd.exe`. It has no
    /// trigger: the clients run it. It runs for as long as the service
    /// does, on battery too, never twice at once, and at normal priority,
    /// where a task defaults to below normal (7).
    pub const TASK: &str = include_str!("../task/nowcast.xml");
}

/// The log files kept, one a day.
const KEPT_LOGS: usize = 7;

/// The service started by its scheduled task, or by hand.
pub(crate) struct System;

impl Host for System {
    /// To stderr when it is a terminal, the service being run by hand in a
    /// console; to files otherwise, as when its task starts `nowcastd.exe`
    /// with no stderr at all. To stderr too when the files cannot be
    /// opened, there being nowhere else to say so.
    fn logs() -> Logs {
        if io::stderr().is_terminal() {
            return Logs::Stderr { stamped: false };
        }
        match files() {
            Ok(files) => Logs::Files(files),
            Err(_) => Logs::Stderr { stamped: false },
        }
    }

    /// Never: no service manager passes a socket on Windows.
    fn inherited_socket() -> io::Result<Option<ServiceSocket>> {
        Ok(None)
    }

    /// Always: the next client starts the service again.
    fn exits_when_idle(_inherited: bool) -> bool {
        true
    }

    /// Ctrl+C, for a service run by hand in a console.
    fn stop_requests() -> io::Result<impl Future<Output = ()>> {
        let mut interrupt = tokio::signal::windows::ctrl_c()?;
        Ok(async move {
            interrupt.recv().await;
            tracing::info!("Ctrl+C received, stopping");
        })
    }

    /// Always: without a console, the service hears no Ctrl+C, and Windows
    /// sends no signal.
    fn stops_on_request() -> bool {
        true
    }
}

/// The daily log files, under `%LOCALAPPDATA%\nowcast\logs\`.
fn files() -> io::Result<BoxMakeWriter> {
    let dir = nowcast_platform::dirs().logs_dir()?;
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("service")
        .filename_suffix("log")
        .max_log_files(KEPT_LOGS)
        .build(dir)
        .map_err(io::Error::other)?;
    Ok(BoxMakeWriter::new(appender))
}

#[cfg(test)]
mod tests {
    use super::units::TASK;

    #[test]
    fn the_task_takes_the_service_path() {
        let task = TASK.replace("@NOWCASTD@", r"C:\b\nowcastd.exe");
        assert!(
            task.contains(r"<Command>C:\b\nowcastd.exe</Command>"),
            "{task}"
        );
        assert!(!task.contains('@'), "{task}");
    }

    #[test]
    fn the_task_has_no_trigger_and_no_time_limit() {
        assert!(!TASK.contains("Trigger"), "{TASK}");
        for setting in [
            "<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>",
            "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>",
            "<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>",
            "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>",
            "<Priority>5</Priority>",
        ] {
            assert!(TASK.contains(setting), "{setting}");
        }
    }
}
