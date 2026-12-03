//! The Linux implementations.

mod dirs;
mod programs;
mod transport;

pub use dirs::SystemDirs;
pub use programs::SystemPrograms;
pub use transport::{BoundFile, ServiceSocket, SystemConnection, SystemListener};

/// The XDG Base Directory rules [`SystemDirs`] follows, as pure functions
/// of the variables' values, for the tests that check them.
pub mod xdg {
    pub use super::dirs::{bricks_dir, clients_dir};
}
