//! Where nowcast keeps its files, and how a brick is activated.

use std::io;
use std::path::{Path, PathBuf};

/// The directories of the running system, shared by the service, the
/// command line tool and the bricks: [`crate::dirs()`] builds them from the
/// environment once. A directory the environment does not give is an error,
/// raised only when that directory is asked for.
pub trait Dirs {
    /// nowcast's configuration directory: it holds the bricks and client
    /// kinds directories, and the bricks' own configuration.
    fn config_dir(&self) -> io::Result<PathBuf>;

    /// The bricks directory, where a link `<name>.toml` activates a brick.
    fn bricks_dir(&self) -> io::Result<PathBuf>;

    /// The user's client kinds directory.
    fn clients_dir(&self) -> io::Result<PathBuf>;

    /// Where the native bricks' files are written.
    fn native_dir(&self) -> io::Result<PathBuf>;

    /// nowcast's state directory, where the bricks keep what outlives them.
    fn state_dir(&self) -> io::Result<PathBuf>;

    /// The service's socket when none is given.
    fn socket_path(&self) -> io::Result<PathBuf>;

    /// The user's home directory.
    fn home(&self) -> io::Result<PathBuf>;

    /// Makes `link` a link to `target`: how a brick is activated.
    fn link(&self, target: &Path, link: &Path) -> io::Result<()>;
}
