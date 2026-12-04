//! How a brick's program is found.

use std::io;
use std::path::{Path, PathBuf};

/// What looking a program up found.
#[derive(Debug, PartialEq, Eq)]
pub enum Lookup {
    /// A candidate the system can run: the file found.
    Found(PathBuf),
    /// No candidate can be run; the first one found.
    NotExecutable(PathBuf),
    /// No candidate at all.
    NotFound,
}

/// How the running system finds a program named by a bare name, as a
/// brick's launch does: what `nowcast bricks enable` checks, and what the
/// service tells when a launch finds nothing.
pub trait Programs {
    /// Looks `program` up in `path`, in order, a relative entry (the empty
    /// one included) standing for a directory under `dir`, the brick's
    /// working directory.
    fn find(&self, program: &str, path: &str, dir: &Path) -> io::Result<Lookup>;
}
