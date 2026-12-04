//! The Windows side of running a forge's CLI. `Command` alone runs only an
//! `.exe`, while some CLIs install as a `.cmd` (`az`): the program is looked
//! up as Windows does, along `PATHEXT`. A `.cmd` then runs through `cmd.exe`,
//! its arguments escaped for it by the standard library.

use std::path::Path;
use std::process::Command;

use nowcast_platform::{Lookup, Programs, SystemPrograms};

/// The command running `program`, a bare name looked up in `PATH`.
pub fn command(program: &str) -> Command {
    let path = std::env::var("PATH").unwrap_or_default();
    let dir = std::env::current_dir().unwrap_or_default();
    command_in(program, &path, &dir)
}

/// [`command`], looking `program` up in `path`, a relative entry standing
/// for a directory under `dir`.
fn command_in(program: &str, path: &str, dir: &Path) -> Command {
    match SystemPrograms.find(program, path, dir) {
        Ok(Lookup::Found(file)) => Command::new(file),
        // The standard library looks again, and its error tells.
        _ => Command::new(program),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cmd_is_found_and_gets_its_arguments() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tool.cmd"), "@echo %*\r\n").unwrap();
        let path = dir.path().to_str().unwrap();
        let output = command_in("tool", path, dir.path())
            .args(["account", "get-access-token", "--output", "json"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "account get-access-token --output json"
        );
    }

    #[test]
    fn a_program_not_found_keeps_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let command = command_in("nowcast-test-missing", "", dir.path());
        assert_eq!(command.get_program(), "nowcast-test-missing");
    }
}
