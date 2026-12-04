//! The Windows program lookup: a file whose extension `PATHEXT` lists, as
//! `cmd.exe` finds it, since Windows has no execute bit.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use crate::{Lookup, Programs};

/// The extensions looked for when `PATHEXT` is not set: the programs Windows
/// starts without another one.
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// Finds a program as `cmd.exe` does, run in the brick's working directory:
/// in each place, the name as given, then the name followed by each
/// extension of `PATHEXT`, in its order. A file is executable when its
/// extension is one of `PATHEXT`. A program with a directory part (`bin\x`,
/// `C:\x`) is not looked up in the `PATH`: it is the file at that path, under
/// the working directory when relative.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemPrograms;

impl Programs for SystemPrograms {
    fn find(&self, program: &str, path: &str, dir: &Path) -> io::Result<Lookup> {
        let pathext = std::env::var("PATHEXT")
            .ok()
            .filter(|pathext| !pathext.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_PATHEXT.to_owned());
        Ok(find(program, path, dir, &pathext))
    }
}

/// [`SystemPrograms::find`], with the `PATHEXT` in force.
fn find(program: &str, path: &str, dir: &Path, pathext: &str) -> Lookup {
    let extensions: Vec<&str> = pathext
        .split(';')
        .map(str::trim)
        .filter(|extension| !extension.is_empty())
        .collect();
    let executable = |file: &Path| {
        file.extension().is_some_and(|found| {
            extensions.iter().any(|extension| {
                let extension = extension.strip_prefix('.').unwrap_or(extension);
                found.eq_ignore_ascii_case(extension)
            })
        })
    };
    let places: Vec<PathBuf> = if Path::new(program).components().count() > 1 {
        vec![dir.join(program)]
    } else {
        std::env::split_paths(path)
            .map(|entry| dir.join(entry).join(program))
            .collect()
    };
    let mut first = None;
    for place in places {
        let candidates = std::iter::once(place.clone()).chain(
            extensions
                .iter()
                .map(|extension| with_extension(&place, extension)),
        );
        for candidate in candidates {
            if candidate.is_file() {
                if executable(&candidate) {
                    return Lookup::Found(candidate);
                }
                first.get_or_insert(candidate);
            }
        }
    }
    first.map_or(Lookup::NotFound, Lookup::NotExecutable)
}

/// `file` followed by `extension`, the name kept whole: `az` and `.CMD` give
/// `az.CMD`, `python3.12` and `.EXE` give `python3.12.EXE`.
fn with_extension(file: &Path, extension: &str) -> PathBuf {
    let mut name = OsString::from(file);
    name.push(extension);
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

    fn file(path: &Path) {
        std::fs::write(path, "").unwrap();
    }

    fn find_program(program: &str, path: &str, dir: &Path) -> Lookup {
        find(program, path, dir, PATHEXT)
    }

    #[test]
    fn a_program_is_looked_up_in_order_and_must_have_an_executable_extension() {
        let root = tempfile::tempdir().unwrap();
        let (a, b) = (root.path().join("a"), root.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        file(&a.join("tool"));
        file(&a.join("tool.txt"));
        let path = std::env::join_paths([&a, &b]).unwrap();
        let path = path.to_str().unwrap();
        let dir = root.path();
        assert_eq!(
            find_program("tool", path, dir),
            Lookup::NotExecutable(a.join("tool"))
        );
        assert_eq!(
            find_program("tool.txt", path, dir),
            Lookup::NotExecutable(a.join("tool.txt"))
        );
        file(&b.join("tool.cmd"));
        assert_eq!(
            find_program("tool", path, dir),
            Lookup::Found(b.join("tool.CMD"))
        );
        assert_eq!(find_program("other", path, dir), Lookup::NotFound);
    }

    #[test]
    fn extensions_are_tried_in_the_order_of_pathext() {
        let root = tempfile::tempdir().unwrap();
        file(&root.path().join("tool.cmd"));
        file(&root.path().join("tool.exe"));
        let path = root.path().to_str().unwrap();
        assert_eq!(
            find_program("tool", path, root.path()),
            Lookup::Found(root.path().join("tool.EXE"))
        );
        assert_eq!(
            find("tool", path, root.path(), ".cmd;.exe"),
            Lookup::Found(root.path().join("tool.cmd"))
        );
    }

    #[test]
    fn a_name_with_its_extension_is_found_as_given() {
        let root = tempfile::tempdir().unwrap();
        file(&root.path().join("az.cmd"));
        let path = root.path().to_str().unwrap();
        assert_eq!(
            find_program("az.cmd", path, root.path()),
            Lookup::Found(root.path().join("az.cmd"))
        );
        assert_eq!(
            find_program("AZ.CMD", path, root.path()),
            Lookup::Found(root.path().join("AZ.CMD"))
        );
    }

    #[test]
    fn a_name_with_dots_gets_the_extension_after_them() {
        let root = tempfile::tempdir().unwrap();
        file(&root.path().join("python3.12.exe"));
        let path = root.path().to_str().unwrap();
        assert_eq!(
            find_program("python3.12", path, root.path()),
            Lookup::Found(root.path().join("python3.12.EXE"))
        );
    }

    #[test]
    fn an_empty_or_relative_entry_is_under_the_working_directory() {
        let root = tempfile::tempdir().unwrap();
        file(&root.path().join("tool.exe"));
        std::fs::create_dir(root.path().join("bin")).unwrap();
        file(&root.path().join("bin").join("other.bat"));
        assert_eq!(
            find_program("tool", r"C:\nonexistent;", root.path()),
            Lookup::Found(root.path().join("tool.EXE"))
        );
        assert_eq!(
            find_program("tool", r"C:\nonexistent", root.path()),
            Lookup::NotFound
        );
        assert_eq!(
            find_program("other", "bin", root.path()),
            Lookup::Found(root.path().join("bin").join("other.BAT"))
        );
    }

    #[test]
    fn a_program_with_a_directory_part_is_not_looked_up_in_the_path() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        file(&bin.join("tool.cmd"));
        let elsewhere = tempfile::tempdir().unwrap();
        assert_eq!(
            find_program(r"bin\tool", "", root.path()),
            Lookup::Found(bin.join("tool.CMD"))
        );
        let absolute = bin.join("tool");
        assert_eq!(
            find_program(absolute.to_str().unwrap(), "", elsewhere.path()),
            Lookup::Found(bin.join("tool.CMD"))
        );
        assert_eq!(
            find_program(r"other\tool", bin.to_str().unwrap(), root.path()),
            Lookup::NotFound
        );
    }

    #[test]
    fn the_pathext_in_force_is_read_from_the_environment() {
        // Every Windows sets PATHEXT, with .EXE in it.
        let root = tempfile::tempdir().unwrap();
        file(&root.path().join("tool.exe"));
        let path = root.path().to_str().unwrap();
        assert!(matches!(
            SystemPrograms.find("tool", path, root.path()).unwrap(),
            Lookup::Found(file) if file.starts_with(root.path())
        ));
    }
}
