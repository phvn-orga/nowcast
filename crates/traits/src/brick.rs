use std::io;

use nowcast_types::{BrickMessage, ServiceMessage};
use tokio::sync::mpsc;

use crate::BrickDeclaration;

/// Stops a running brick process and what it started, in the system's own
/// way: on Linux, a signal to its process group; on Windows, the end of its job
/// object.
pub trait BrickProcess: Send + 'static {
    /// Asks the brick to exit: `SIGTERM` on Linux, which the brick may handle;
    /// the end of its job object on Windows, which has no such request.
    fn terminate(&mut self);

    /// Ends the brick, which cannot prevent it: `SIGKILL` on Linux, the end of
    /// its job object on Windows.
    fn kill(&mut self);

    /// The process id, `None` when unknown.
    fn pid(&self) -> Option<u32>;
}

/// A running brick, seen as protocol messages.
///
/// `from_brick` closes when the brick's output closes, whether it exited or
/// crashed: the supervisor tells the two apart by whether it asked it to stop.
pub struct BrickConnection {
    pub to_brick: mpsc::UnboundedSender<ServiceMessage>,
    pub from_brick: mpsc::UnboundedReceiver<BrickMessage>,
    pub process: Box<dyn BrickProcess>,
}

/// Launches brick processes and speaks the brick protocol with them.
pub trait BrickLauncher: Send + Sync + 'static {
    /// Runs `brick.command` in `brick.dir`, a bare program name looked up in
    /// `PATH`, with `brick.env` added to the service's environment.
    fn launch(&self, brick: &BrickDeclaration) -> io::Result<BrickConnection>;
}
