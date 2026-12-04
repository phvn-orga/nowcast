//! The Windows directories: not written yet.

use std::io;
use std::path::{Path, PathBuf};

use crate::{Dirs, unsupported};

/// The directories of Windows. Each one is an error until they are written.
#[derive(Debug, Clone, Default)]
pub struct SystemDirs;

impl SystemDirs {
    pub fn from_env() -> Self {
        Self
    }
}

fn none() -> io::Error {
    unsupported("finding the directories")
}

impl Dirs for SystemDirs {
    fn config_dir(&self) -> io::Result<PathBuf> {
        Err(none())
    }

    fn bricks_dir(&self) -> io::Result<PathBuf> {
        Err(none())
    }

    fn clients_dir(&self) -> io::Result<PathBuf> {
        Err(none())
    }

    fn native_dir(&self) -> io::Result<PathBuf> {
        Err(none())
    }

    fn state_dir(&self) -> io::Result<PathBuf> {
        Err(none())
    }

    fn socket_path(&self) -> io::Result<PathBuf> {
        Err(none())
    }

    fn home(&self) -> io::Result<PathBuf> {
        Err(none())
    }

    fn link(&self, _target: &Path, _link: &Path) -> io::Result<()> {
        Err(unsupported("linking a brick"))
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::Path;

    use super::SystemDirs;
    use crate::Dirs;

    #[test]
    fn every_directory_is_unsupported() {
        let dirs = SystemDirs::from_env();
        for dir in [
            dirs.config_dir(),
            dirs.bricks_dir(),
            dirs.clients_dir(),
            dirs.native_dir(),
            dirs.state_dir(),
            dirs.socket_path(),
            dirs.home(),
        ] {
            assert_eq!(dir.unwrap_err().kind(), io::ErrorKind::Unsupported);
        }
        let error = dirs.link(Path::new("a"), Path::new("b")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }
}
