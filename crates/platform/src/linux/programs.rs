//! The Linux program lookup: a file with an execute bit.

use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use crate::{Lookup, Programs};

/// Finds a program as `execvp` does, run in the brick's working directory.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemPrograms;

impl Programs for SystemPrograms {
    fn find(&self, program: &str, path: &str, dir: &Path) -> io::Result<Lookup> {
        let mut first = None;
        for entry in std::env::split_paths(path) {
            let candidate = dir.join(entry).join(program);
            match std::fs::metadata(&candidate) {
                Ok(meta) if meta.is_file() && meta.permissions().mode() & 0o111 != 0 => {
                    return Ok(Lookup::Found(candidate));
                }
                Ok(meta) if meta.is_file() => {
                    first.get_or_insert(candidate);
                }
                _ => {}
            }
        }
        Ok(first.map_or(Lookup::NotFound, Lookup::NotExecutable))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &Path, mode: u32) {
        std::fs::write(path, "").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn find_program(program: &str, path: &str, dir: &Path) -> Lookup {
        SystemPrograms.find(program, path, dir).unwrap()
    }

    #[test]
    fn a_program_is_looked_up_in_order_and_must_be_executable() {
        let root = tempfile::tempdir().unwrap();
        let (a, b) = (root.path().join("a"), root.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        file(&a.join("tool"), 0o644);
        let path = std::env::join_paths([&a, &b]).unwrap();
        let path = path.to_str().unwrap();
        let dir = root.path();
        assert_eq!(
            find_program("tool", path, dir),
            Lookup::NotExecutable(a.join("tool"))
        );
        file(&b.join("tool"), 0o755);
        assert_eq!(
            find_program("tool", path, dir),
            Lookup::Found(b.join("tool"))
        );
        assert_eq!(find_program("other", path, dir), Lookup::NotFound);
    }

    #[test]
    fn an_empty_entry_stands_for_the_working_directory() {
        let root = tempfile::tempdir().unwrap();
        file(&root.path().join("tool"), 0o755);
        assert_eq!(
            find_program("tool", "/nonexistent:", root.path()),
            Lookup::Found(root.path().join("tool"))
        );
        assert_eq!(
            find_program("tool", "/nonexistent", root.path()),
            Lookup::NotFound
        );
    }

    #[test]
    fn a_relative_entry_is_under_the_working_directory() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("bin")).unwrap();
        file(&root.path().join("bin/tool"), 0o755);
        assert_eq!(
            find_program("tool", "bin", root.path()),
            Lookup::Found(root.path().join("bin/tool"))
        );
    }
}
