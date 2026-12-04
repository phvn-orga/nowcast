//! The harness on Linux: the service follows the XDG directories under the
//! test's directory, and a client finds the socket through
//! `XDG_RUNTIME_DIR`, as from a shell.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use tokio::process::Command;

fn runtime(root: &Path) -> PathBuf {
    root.join("run")
}

/// nowcast's configuration directory, which holds the bricks and client
/// kinds directories.
pub fn config_dir(root: &Path) -> PathBuf {
    root.join("config/nowcast")
}

/// Makes what the service expects to find before it starts.
pub fn prepare(root: &Path) {
    let runtime = runtime(root);
    fs::create_dir(&runtime).unwrap();
    // As private as a real runtime directory, whatever the umask.
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
}

/// The socket the service binds.
pub fn socket(root: &Path) -> PathBuf {
    runtime(root).join("nowcast/nowcast.sock")
}

/// The daemon's environment: started by hand, not by socket activation.
pub fn service_env(command: &mut Command, root: &Path) {
    command
        .env("XDG_RUNTIME_DIR", runtime(root))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("HOME", root)
        .env_remove("LISTEN_PID")
        .env_remove("LISTEN_FDS")
        .env_remove("LISTEN_FDNAMES");
}

/// A client's environment: it finds the socket through `XDG_RUNTIME_DIR`.
pub fn client_env(command: &mut Command, root: &Path) {
    command
        .env("XDG_RUNTIME_DIR", runtime(root))
        .env_remove("NOWCAST_SOCKET");
}

/// The environment of `nowcast bricks`: the daemon's configuration and data
/// directories, the daemon at hand.
pub fn bricks_env(command: &mut Command, root: &Path) {
    command
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("HOME", root)
        .env("XDG_RUNTIME_DIR", runtime(root))
        .env_remove("XDG_DATA_HOME")
        .env_remove("NOWCAST_SOCKET");
}

/// The files the daemon logs to: its stderr.
pub fn logs(root: &Path) -> Vec<PathBuf> {
    vec![root.join("daemon.log")]
}

/// The pattern of a client kind matching the executable `exe`: the path the
/// system reports, links resolved.
pub fn exe_pattern(exe: &Path) -> String {
    fs::canonicalize(exe).unwrap().display().to_string()
}

/// `sh` running `program` with `args`, their output in `out` and `err`, then
/// printing their status and waiting for its stdin to close. `dir` is
/// unused.
pub fn shell(_dir: &Path, program: &OsStr, args: &[&str], out: &Path, err: &Path) -> Command {
    let mut shell = Command::new("sh");
    shell
        .arg("-c")
        .arg(r#""$0" "$@" >"$E2E_OUT" 2>"$E2E_ERR" </dev/null; echo "$?"; read -r _"#)
        .arg(program)
        .args(args)
        .env("E2E_OUT", out)
        .env("E2E_ERR", err);
    shell
}

/// The command an agent runs to have a shell pipe `stdin` into `tool` run
/// with `args`. `dir` is unused.
pub fn with_stdin(_dir: &Path, tool: &Path, args: &[&str], stdin: &str) -> Vec<String> {
    let mut argv = vec![
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        r#"input=$1; shift; printf '%s' "$input" | "$0" "$@""#.to_owned(),
        tool.display().to_string(),
        stdin.to_owned(),
    ];
    argv.extend(args.iter().map(|arg| arg.to_string()));
    argv
}
