//! What launching a brick asks of the system: the command that runs it, and
//! a hold on the brick with everything it starts, to stop them together.

use std::io;

use nowcast_traits::BrickDeclaration;
use nowcast_types::BrickName;
use tokio::process::{Child, Command};

/// The processes of one brick: the brick and everything it starts, stopped
/// together, so that a brick launched through a wrapper (`sh -c`, `npx`,
/// `uv run`) stops with all it started.
pub(crate) trait BrickGroup: Sized + Send + 'static {
    /// The command that runs `program`, the first word of `brick`'s command,
    /// [`SELF`](crate::SELF) standing for the service's own executable,
    /// prepared so that what it spawns gets a group of its own. An error
    /// when the system can tell the program cannot run, of the kind a spawn
    /// would fail with.
    fn command(program: &str, brick: &BrickDeclaration) -> io::Result<Command>;

    /// The group of `child`, just spawned from [`Self::command`]. The
    /// command may hold the child until it is in its group: once this
    /// returns, it runs.
    fn of(child: &Child) -> io::Result<Self>;

    /// Asks every process of the group to exit.
    fn terminate(&self, brick: &BrickName);

    /// Kills every process of the group. Also called once the brick has
    /// exited, for what it left behind: a group already empty is no error.
    fn kill(&self, brick: &BrickName);
}
