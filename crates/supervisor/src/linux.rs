//! The Linux side of launching a brick: a process group per brick, reached
//! by signals.

use std::io;

use nowcast_traits::BrickDeclaration;
use nowcast_types::BrickName;
use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::process::{Child, Command};
use tracing::warn;

use crate::launcher::SELF;
use crate::system::BrickGroup;

/// The brick's process group: the brick leads it, and what it starts joins
/// it. A group id stays taken while any process is in the group, so the
/// brick's leftovers are still the ones reached once it has exited.
pub(crate) struct Group(Option<Pid>);

impl BrickGroup for Group {
    fn command(program: &str, _brick: &BrickDeclaration) -> io::Result<Command> {
        let mut command = if program == SELF {
            // Resolved by the kernel at exec, in the forked service: the
            // service's own binary, even once an upgrade has replaced the file.
            let mut command = Command::new("/proc/self/exe");
            command.arg0(SELF);
            command
        } else {
            Command::new(program)
        };
        command.process_group(0);
        Ok(command)
    }

    fn of(child: &Child) -> io::Result<Self> {
        // The brick leads its own group: the group id is its pid.
        let group = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(Pid::from_raw);
        Ok(Self(group))
    }

    fn terminate(&self, brick: &BrickName) {
        signal_group(brick, self.0, Signal::TERM);
    }

    fn kill(&self, brick: &BrickName) {
        signal_group(brick, self.0, Signal::KILL);
    }
}

fn signal_group(brick: &BrickName, group: Option<Pid>, signal: Signal) {
    let Some(group) = group else {
        return;
    };
    match kill_process_group(group, signal) {
        // Nobody is left in the group.
        Ok(()) | Err(Errno::SRCH) => {}
        Err(e) => warn!(brick = %brick, "cannot signal the brick's group: {e}"),
    }
}
