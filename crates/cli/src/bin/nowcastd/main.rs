//! `nowcastd`, the nowcast service as the scheduled task that `nowcast
//! setup` registers on Windows runs it: the code of `nowcast daemon`, in a
//! program without a console, which Windows would otherwise open a window
//! for. On Linux, systemd runs `nowcast daemon`, and this program only says
//! so.

#![windows_subsystem = "windows"]

use std::process::ExitCode;

#[cfg(not(any(target_os = "linux", windows)))]
compile_error!("nowcast supports Linux and Windows");
#[cfg(any(target_os = "linux", windows))]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod sys;

fn main() -> ExitCode {
    sys::main()
}
