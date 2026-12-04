//! The harness on Windows: `LOCALAPPDATA` and `USERPROFILE` point the
//! service at the test's directory, and a client is given the socket
//! through `NOWCAST_SOCKET`.
//!
//! A client given its socket never runs the scheduled task that starts the
//! service, which would be the user's own: the test starts its service
//! directly. The service exits after 60 s with no connection and no
//! subscription, longer than any scenario leaves it unused, which also ends
//! one that a killed test run leaves behind.
//!
//! The shell is `cmd.exe`, running a batch file the harness writes.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use tokio::process::Command;

/// `%LOCALAPPDATA%\nowcast\`, `LOCALAPPDATA` being the test's directory.
fn nowcast(root: &Path) -> PathBuf {
    root.join("nowcast")
}

/// nowcast's configuration directory, which holds the bricks and client
/// kinds directories.
pub fn config_dir(root: &Path) -> PathBuf {
    nowcast(root).join("config")
}

/// Nothing to make: the service makes its directory private itself.
pub fn prepare(_root: &Path) {}

/// The socket the service binds.
pub fn socket(root: &Path) -> PathBuf {
    nowcast(root).join("nowcast.sock")
}

/// The daemon's environment.
pub fn service_env(command: &mut Command, root: &Path) {
    command.env("LOCALAPPDATA", root).env("USERPROFILE", root);
}

/// A client's environment: the socket given, so that it never starts a
/// service.
pub fn client_env(command: &mut Command, root: &Path) {
    command.env("NOWCAST_SOCKET", socket(root));
}

/// The environment of `nowcast bricks`: the daemon's directories, the daemon
/// at hand.
pub fn bricks_env(command: &mut Command, root: &Path) {
    service_env(command, root);
    client_env(command, root);
}

/// The files the daemon logs to: its daily files, stderr not being a
/// terminal, and its stderr, for what comes before them.
pub fn logs(root: &Path) -> Vec<PathBuf> {
    let mut files = vec![root.join("daemon.log")];
    if let Ok(entries) = fs::read_dir(nowcast(root).join("logs")) {
        files.extend(entries.filter_map(|entry| Some(entry.ok()?.path())));
    }
    files
}

/// The pattern of a client kind matching the executable `exe`: its path
/// with `/` as the separator, as the service compares it.
pub fn exe_pattern(exe: &Path) -> String {
    exe.display().to_string().replace('\\', "/")
}

/// `cmd.exe` running `program` with `args`, their output in `out` and
/// `err`, then printing their status and waiting for its stdin to close.
/// The batch file it runs is written in `dir`.
pub fn shell(dir: &Path, program: &OsStr, args: &[&str], out: &Path, err: &Path) -> Command {
    let script = dir.join("shell.cmd");
    let command = command_line(Path::new(program), args);
    let (out, err) = (
        quote(&out.display().to_string()),
        quote(&err.display().to_string()),
    );
    fs::write(
        &script,
        format!("@{command} >{out} 2>{err} <NUL\r\n@echo %ERRORLEVEL%\r\n@set /p _=\r\n"),
    )
    .unwrap();
    // Run through `cmd.exe` by the standard library, as a batch file.
    Command::new(script)
}

/// The command an agent runs to have a shell feed `stdin` to `tool` run
/// with `args`: a batch file, written in a new directory under `scratch`,
/// that redirects a file holding `stdin`.
pub fn with_stdin(scratch: &Path, tool: &Path, args: &[&str], stdin: &str) -> Vec<String> {
    let dir = TempDir::new_in(scratch).unwrap().keep();
    let input = dir.join("stdin");
    fs::write(&input, stdin).unwrap();
    let script = dir.join("hook.cmd");
    let command = command_line(tool, args);
    let input = quote(&input.display().to_string());
    fs::write(
        &script,
        format!("@{command} <{input}\r\n@exit %ERRORLEVEL%\r\n"),
    )
    .unwrap();
    vec![script.display().to_string()]
}

/// `program` and `args` as one line of a batch file.
fn command_line(program: &Path, args: &[&str]) -> String {
    let mut line = quote(&program.display().to_string());
    for arg in args {
        line.push(' ');
        line.push_str(&quote(arg));
    }
    line
}

/// `arg` quoted for the program's own parsing of its command line, the
/// Microsoft C runtime's rules. `cmd.exe` reads the line first: an
/// argument holding one of its special characters is refused rather than
/// escaped, as no scenario needs one.
fn quote(arg: &str) -> String {
    assert!(
        !arg.contains(['%', '!', '^', '&', '|', '<', '>']),
        "{arg:?} holds a character cmd.exe reads"
    );
    let mut quoted = String::from('"');
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                quoted.push_str(&"\\".repeat(backslashes * 2 + 1));
                quoted.push('"');
                backslashes = 0;
            }
            _ => {
                quoted.push_str(&"\\".repeat(backslashes));
                quoted.push(c);
                backslashes = 0;
            }
        }
    }
    quoted.push_str(&"\\".repeat(backslashes * 2));
    quoted.push('"');
    quoted
}
