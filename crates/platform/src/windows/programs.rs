//! The Windows program lookup: not written yet.

use std::io;
use std::path::Path;

use crate::{Lookup, Programs, unsupported};

/// Finds a program as Windows does. Every lookup is an error until it is
/// written.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemPrograms;

impl Programs for SystemPrograms {
    fn find(&self, _program: &str, _path: &str, _dir: &Path) -> io::Result<Lookup> {
        Err(unsupported("looking a program up"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lookup_is_not_supported_yet() {
        let error = SystemPrograms
            .find("tool", "", Path::new("."))
            .expect_err("a lookup succeeded");
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }
}
