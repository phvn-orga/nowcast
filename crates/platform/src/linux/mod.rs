//! The Linux implementations.

mod dirs;

pub use dirs::SystemDirs;

/// The XDG Base Directory rules [`SystemDirs`] follows, as pure functions
/// of the variables' values, for the tests that check them.
pub mod xdg {
    pub use super::dirs::{bricks_dir, clients_dir};
}
