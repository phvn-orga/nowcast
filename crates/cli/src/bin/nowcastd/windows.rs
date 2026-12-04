//! The service, with the native bricks `nowcast` embeds.

use std::process::ExitCode;

// The same list as `nowcast`'s, of which only the files are needed here.
#[allow(dead_code)]
#[path = "../../native.rs"]
mod native;

pub fn main() -> ExitCode {
    nowcast_daemon::run(&native::files())
}
