//! The Linux service manager: systemd. `nowcast setup` writes the user
//! units that start the service on the first connection and enables its
//! socket; `nowcast setup --remove` undoes it.
//!
//! The units are this binary's own, so that one written by an older version
//! is rewritten by the next `setup`. The service runs from the path of this
//! binary, or from Homebrew's opt path when it lives in the Cellar: the next
//! `brew upgrade` removes the versioned path.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use cliclack::log;
use nowcast_daemon::{SERVICE_UNIT, SOCKET_UNIT};

use super::{Help, ServiceManager, Units};
use crate::client::Client;
use crate::error::CliError;

const SOCKET: &str = "nowcast.socket";
const SERVICE: &str = "nowcast.service";
/// The link `systemctl enable` makes, relative to the units' directory.
const WANTS: &str = "sockets.target.wants/nowcast.socket";

/// systemd's user instance.
pub(crate) struct Manager;

impl ServiceManager for Manager {
    const NAME: &'static str = "systemd";
    const OUTDATED: &'static str = "the systemd units are outdated";

    const HELP: Help = Help {
        status: "Never starts the service: when systemd holds the socket and nowcast.service is \
                 not running, it says the service is stopped without connecting. It asks systemd \
                 only when the socket is not given (--socket, NOWCAST_SOCKET).\n\
                 \n\
                 Says when `nowcast setup` has to run: its units are missing, or differ from the \
                 ones this binary writes (after an upgrade, for one).",
        reload: "Restart the service systemd runs, so that it runs the installed binary\n\
                 \n\
                 Prints the service's version before and after; it restarts even when they are \
                 the same. Sessions see a short reconnection: systemd holds the socket meanwhile, \
                 and clients declare their session and subscribe again. Each flow's history is \
                 lost.\n\
                 \n\
                 A service stopped while systemd holds its socket is left stopped: the next \
                 connection starts the installed binary. Refused with a socket given (--socket, \
                 NOWCAST_SOCKET), without the units `nowcast setup` writes, or with outdated \
                 ones: run `nowcast setup` first.\n\
                 \n\
                 With --json, prints {\"before\": <version>, \"after\": <version>}, a version \
                 null when the service does not tell it, both null when the service was stopped.",
        setup: "Let systemd start the service on the first connection, and enable native bricks",
        setup_writes: "Writes nowcast.socket and nowcast.service into \
                       $XDG_CONFIG_HOME/systemd/user/, the service running this binary (through \
                       Homebrew's opt path when Homebrew installed it), then enables the socket. \
                       Run again, after an upgrade for one, it rewrites a unit that differs and \
                       changes nothing else.",
        setup_remove: "Stop the service and remove its units instead, before uninstalling \
                       nowcast. The bricks stay as they are",
        daemon: "Run the service, as systemd starts it on the first connection\n\
                 \n\
                 Listens on the socket systemd passes, otherwise binds \
                 $XDG_RUNTIME_DIR/nowcast/nowcast.sock itself. Stops on SIGTERM or SIGINT, and \
                 once unused for 60 s when systemd passed the socket: NOWCAST_IDLE_TIMEOUT sets \
                 that delay in seconds, and also applies when started by hand. Logs go to \
                 stderr, filtered by NOWCAST_LOG (default: info).",
    };

    /// Where the units go, the path the service runs from, and the units.
    type Plan = (PathBuf, String, UnitFiles);

    fn plan() -> Result<Self::Plan, CliError> {
        expected_units()
    }

    fn install((units, exec, expected): &Self::Plan) -> Result<(), CliError> {
        for (name, text) in expected {
            let path = units.join(name);
            let written = write_unit(&path, text)
                .map_err(|e| CliError::Setup(format!("cannot write {}: {e}", path.display())))?;
            match written {
                Written::Created => log::success(format!("{name} written in {}", units.display()))?,
                Written::Rewritten => log::success(format!("{name} rewritten, it differed"))?,
                Written::Unchanged => log::info(format!("{name} up to date"))?,
            }
        }
        systemctl(&["daemon-reload"])?;
        systemctl(&["enable", "--now", SOCKET])?;
        log::success(format!("{SOCKET} enabled, running {exec}"))?;
        Ok(())
    }

    fn remove(_client: &dyn Fn() -> Result<Client, CliError>) -> Result<(), CliError> {
        let units = units_dir()?;
        cliclack::intro("nowcast setup --remove")?;
        let present: Vec<&str> = [SOCKET, SERVICE]
            .into_iter()
            .filter(|name| fs::symlink_metadata(units.join(name)).is_ok())
            .collect();
        let wants = units.join(WANTS);
        if present.is_empty() && fs::symlink_metadata(&wants).is_err() {
            cliclack::outro(format!(
                "No nowcast unit in {}: nothing to remove",
                units.display()
            ))?;
            return Ok(());
        }
        // A unit whose link the last upgrade broke may not stop: it is removed
        // all the same.
        if !present.is_empty() {
            let mut stop = vec!["stop"];
            stop.extend(&present);
            if let Err(e) = systemctl(&stop) {
                log::warning(e.message())?;
            }
        }
        for path in std::iter::once(wants).chain(present.iter().map(|name| units.join(name))) {
            match fs::remove_file(&path) {
                Ok(()) => log::success(format!("{} removed", path.display()))?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(CliError::Setup(format!(
                        "cannot remove {}: {e}",
                        path.display()
                    )));
                }
            }
        }
        systemctl(&["daemon-reload"])?;
        cliclack::outro("The service is stopped and will not start again")?;
        Ok(())
    }

    fn state() -> Option<Units> {
        units_state()
    }

    fn waiting() -> bool {
        waits_for_a_connection(&systemd_states())
    }

    /// Never: systemd starts it on the first connection, when its socket is
    /// enabled.
    async fn start(_socket: &Path) -> Result<bool, CliError> {
        Ok(false)
    }

    async fn restart(_client: &Client) -> Result<(), CliError> {
        systemctl(&["restart", SERVICE])
    }
}

/// The state of the units in place, `None` when it cannot be told: no home
/// directory, or a binary `setup` would refuse to run the service from.
fn units_state() -> Option<Units> {
    let (units, _, expected) = expected_units().ok()?;
    let mut present = 0;
    let mut current = 0;
    for (name, text) in &expected {
        let path = units.join(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                present += 1;
                let same = !meta.file_type().is_symlink()
                    && fs::read(&path).is_ok_and(|held| held == text.as_bytes());
                current += usize::from(same);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(match (present, current) {
        (0, _) => Units::Missing,
        (p, c)
            if p == expected.len() && c == p && fs::symlink_metadata(units.join(WANTS)).is_ok() =>
        {
            Units::Current
        }
        _ => Units::Outdated,
    })
}

/// Each unit's file name and text.
type UnitFiles = [(&'static str, String); 2];

/// Where the units go, the path the service runs from, and the units.
fn expected_units() -> Result<(PathBuf, String, UnitFiles), CliError> {
    let units = units_dir()?;
    let exec = exec_path(&service_executable(&std::env::current_exe()?))?;
    let service = SERVICE_UNIT.replace("@NOWCAST@", &exec);
    Ok((
        units,
        exec,
        [(SOCKET, SOCKET_UNIT.to_owned()), (SERVICE, service)],
    ))
}

/// `$XDG_CONFIG_HOME/systemd/user/`, where systemd reads the user's units.
fn units_dir() -> Result<PathBuf, CliError> {
    nowcast_platform::dirs()
        .config_home()
        .map(|config| config.join("systemd/user"))
        .map_err(|e| CliError::Usage(e.to_string()))
}

/// The path the service runs from: Homebrew's opt path for a binary in its
/// Cellar (`<prefix>/Cellar/<formula>/<version>/bin/<binary>`), the
/// binary's own path otherwise.
fn service_executable(exe: &Path) -> PathBuf {
    let parts: Vec<Component> = exe.components().collect();
    if let [prefix @ .., cellar, formula, _version, bin, binary] = parts.as_slice()
        && cellar.as_os_str() == "Cellar"
        && bin.as_os_str() == "bin"
    {
        let prefix: PathBuf = prefix.iter().collect();
        return prefix.join("opt").join(formula).join("bin").join(binary);
    }
    exe.to_path_buf()
}

/// `path` as `ExecStart` takes it. A path systemd would read otherwise (a
/// space, a quote, a `%` specifier, a `$` variable) is refused.
fn exec_path(path: &Path) -> Result<String, CliError> {
    let text = path.to_str().unwrap_or_default();
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._+-@".contains(c);
    if text.is_empty() || !text.chars().all(plain) {
        return Err(CliError::Setup(format!(
            "cannot run the service from {}: systemd needs a path made of \
             letters, digits and /._+-@",
            path.display()
        )));
    }
    Ok(text.to_owned())
}

#[derive(Debug, PartialEq, Eq)]
enum Written {
    Created,
    /// The file differed, or was a link: an install by hand linked the units.
    Rewritten,
    Unchanged,
}

/// Writes `text` at `path` as a regular file, unless it already holds it.
fn write_unit(path: &Path, text: &str) -> io::Result<Written> {
    let written = match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            // Writing through the link would change its target.
            fs::remove_file(path)?;
            Written::Rewritten
        }
        Ok(_) if fs::read(path)? == text.as_bytes() => return Ok(Written::Unchanged),
        Ok(_) => Written::Rewritten,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Written::Created,
        Err(e) => return Err(e),
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, text)?;
    Ok(written)
}

/// Runs `systemctl --user` with `args`, its failure carrying its message.
fn systemctl(args: &[&str]) -> Result<(), CliError> {
    let command = format!("systemctl --user {}", args.join(" "));
    let output = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .map_err(|e| CliError::Setup(format!("cannot run {command}: {e}")))?;
    if output.status.success() {
        return Ok(());
    }
    let reason = String::from_utf8_lossy(&output.stderr);
    Err(CliError::Setup(format!(
        "{command} failed ({}): {}",
        output.status,
        reason.trim()
    )))
}

/// What `systemctl --user is-active` says of the socket and the service, one
/// line each; empty when systemd cannot be asked.
fn systemd_states() -> String {
    Command::new("systemctl")
        .args(["--user", "is-active", "nowcast.socket", "nowcast.service"])
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default()
}

/// Whether systemd holds the socket while the service does not run, or is
/// stopping: a connection would start it.
fn waits_for_a_connection(states: &str) -> bool {
    let mut lines = states.lines();
    let (socket, service) = (lines.next(), lines.next());
    socket == Some("active") && matches!(service, Some("inactive" | "failed" | "deactivating"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cellar_binary_runs_from_the_opt_path() {
        let exe = Path::new("/home/linuxbrew/.linuxbrew/Cellar/nowcast/0.1.0-alpha.6/bin/nowcast");
        assert_eq!(
            service_executable(exe),
            Path::new("/home/linuxbrew/.linuxbrew/opt/nowcast/bin/nowcast")
        );
    }

    #[test]
    fn any_other_binary_runs_from_its_own_path() {
        for exe in [
            "/home/u/.local/bin/nowcast",
            "/opt/Cellar/bin/nowcast",
            "/x/Cellar/nowcast/1.0/libexec/nowcast",
        ] {
            assert_eq!(service_executable(Path::new(exe)), Path::new(exe));
        }
    }

    #[test]
    fn a_path_systemd_would_read_otherwise_is_refused() {
        let ok = "/home/linuxbrew/.linuxbrew/opt/nowcast/bin/nowcast";
        assert_eq!(exec_path(Path::new(ok)).unwrap(), ok);
        for bad in [
            "/home/a b/nowcast",
            "/x/%h/nowcast",
            "/x/$HOME/nowcast",
            "/x/\"/nowcast",
        ] {
            assert!(
                matches!(exec_path(Path::new(bad)), Err(CliError::Setup(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_service_unit_takes_the_binary_path() {
        let unit = SERVICE_UNIT.replace("@NOWCAST@", "/b/nowcast");
        assert!(
            unit.lines().any(|l| l == "ExecStart=/b/nowcast daemon"),
            "{unit}"
        );
        assert!(!unit.contains('@'), "{unit}");
    }

    #[test]
    fn a_unit_is_written_rewritten_or_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("user/a.service");
        assert_eq!(write_unit(&path, "one").unwrap(), Written::Created);
        assert_eq!(write_unit(&path, "one").unwrap(), Written::Unchanged);
        assert_eq!(write_unit(&path, "two").unwrap(), Written::Rewritten);
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
    }

    #[test]
    fn a_linked_unit_becomes_a_file_and_its_target_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.service");
        fs::write(&target, "old").unwrap();
        let path = dir.path().join("a.service");
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert_eq!(write_unit(&path, "old").unwrap(), Written::Rewritten);
        assert!(
            !fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "old");
    }

    #[test]
    fn a_socket_held_by_systemd_without_its_service_waits_for_a_connection() {
        assert!(waits_for_a_connection("active\ninactive\n"));
        assert!(waits_for_a_connection("active\nfailed\n"));
        // Stopping once idle: systemd would start it again for the connection.
        assert!(waits_for_a_connection("active\ndeactivating\n"));
        assert!(!waits_for_a_connection("active\nactive\n"));
        assert!(!waits_for_a_connection("active\nactivating\n"));
        // No socket unit: nothing starts the service on a connection.
        assert!(!waits_for_a_connection("inactive\ninactive\n"));
        // systemd could not be asked.
        assert!(!waits_for_a_connection(""));
    }
}
