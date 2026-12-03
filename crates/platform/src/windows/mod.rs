//! The Windows implementations.

mod dirs;
mod transport;

pub use dirs::SystemDirs;
pub use transport::{BoundFile, ServiceSocket, SystemConnection, SystemListener};
