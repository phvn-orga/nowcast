//! The Linux side of running a forge's CLI: the system finds it in `PATH`.

use std::process::Command;

/// The command running `program`, a bare name looked up in `PATH`.
pub fn command(program: &str) -> Command {
    Command::new(program)
}
