//! What depends on the system and is shared by the service, the CLI and the
//! bricks.
//!
//! # Choosing the system
//!
//! Each part that depends on the system is a trait, or a type, with one
//! implementation per system, each in its own module: `linux` and `windows`.
//! A crate chooses the module once, on its declaration, and nowhere else:
//!
//! ```text
//! #[cfg(not(any(target_os = "linux", windows)))]
//! compile_error!("nowcast supports Linux and Windows");
//! #[cfg(any(target_os = "linux", windows))]
//! #[cfg_attr(target_os = "linux", path = "linux/mod.rs")]
//! #[cfg_attr(windows, path = "windows/mod.rs")]
//! mod sys;
//! ```
//!
//! Any other system (macOS, a BSD) fails to compile with that message; the
//! `cfg` on the module keeps the compiler from reporting first a missing
//! `sys.rs`.
//!
//! The rest of the crate names only `sys` and the shared interface, with no
//! `cfg` of its own: a difference between the systems goes through the
//! interface, never through a condition in the middle of a function. A part
//! not yet written for Windows returns [`unsupported`], never panics.
//! Dependencies proper to one system are declared per target in `Cargo.toml`
//! (`[target.'cfg(unix)'.dependencies]`, `[target.'cfg(windows)'.dependencies]`).

use std::io;
use std::sync::OnceLock;

mod dirs;
mod programs;
mod transport;

#[cfg(not(any(target_os = "linux", windows)))]
compile_error!("nowcast supports Linux and Windows");
#[cfg(any(target_os = "linux", windows))]
#[cfg_attr(target_os = "linux", path = "linux/mod.rs")]
#[cfg_attr(windows, path = "windows/mod.rs")]
mod sys;

pub use dirs::Dirs;
pub use programs::{Lookup, Programs};
/// The running system's implementations: [`SystemDirs`], [`SystemPrograms`],
/// [`SystemListener`], [`SystemConnection`], [`ServiceSocket`] and
/// [`BoundFile`] on every system; on Linux the `xdg` module, the rules its
/// directories follow, and on Windows `user_sid`, the SID of the user
/// running the process.
pub use sys::*;
pub use transport::{Connection, Listener};

/// The running system's directories, built from the environment on the
/// first call and kept for the process.
pub fn dirs() -> &'static SystemDirs {
    static DIRS: OnceLock<SystemDirs> = OnceLock::new();
    DIRS.get_or_init(SystemDirs::from_env)
}

/// The error of a `part` not yet written for the running system.
pub fn unsupported(part: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("{part} is not supported on Windows yet"),
    )
}

#[cfg(test)]
mod tests {
    use std::io;

    #[test]
    fn unsupported_names_the_part() {
        let error = super::unsupported("the transport");
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            error.to_string(),
            "the transport is not supported on Windows yet"
        );
    }
}
