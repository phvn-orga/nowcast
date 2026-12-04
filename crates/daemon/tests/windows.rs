//! Runs the service as its scheduled task does, `nowcastd.exe`, in a
//! `%LOCALAPPDATA%` of its own: its logs, its stop on request, its idle stop
//! and its refusal to take over a socket another service answers on.

// The service of Windows: nowcastd, its stop request and its log files.
#![cfg(windows)]

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::OnceLock;
use std::thread::sleep;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use uds_windows::UnixStream;

const TIMEOUT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(20);

/// A `%LOCALAPPDATA%` and a `%USERPROFILE%` of their own for one service.
struct Dirs {
    root: TempDir,
}

impl Dirs {
    fn new() -> Self {
        Self {
            root: TempDir::new().unwrap(),
        }
    }

    fn nowcast(&self) -> PathBuf {
        self.root.path().join("nowcast")
    }

    fn socket(&self) -> PathBuf {
        self.nowcast().join("nowcast.sock")
    }

    /// The log files written so far, read whole.
    fn logs(&self) -> String {
        let Ok(files) = fs::read_dir(self.nowcast().join("logs")) else {
            return String::new();
        };
        files
            .map(|file| fs::read_to_string(file.unwrap().path()).unwrap())
            .collect()
    }

    /// `nowcastd` with no terminal, as its task starts it.
    fn service(&self) -> Command {
        let mut command = Command::new(nowcastd());
        command
            .env("LOCALAPPDATA", self.root.path())
            .env("USERPROFILE", self.root.path())
            .env("NOWCAST_LOG", "debug")
            .env_remove("NOWCAST_IDLE_TIMEOUT")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }
}

/// `nowcastd`, built once per test run.
fn nowcastd() -> &'static Path {
    static BUILT: OnceLock<Vec<PathBuf>> = OnceLock::new();
    &BUILT.get_or_init(|| nowcast_test_brick::build(&[("nowcast-cli", "nowcastd")]))[0]
}

/// A process killed when the test ends, whatever its outcome.
struct Running(Child);

impl Running {
    fn wait(&mut self) -> ExitStatus {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "the process did not exit");
            sleep(POLL);
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        sleep(POLL);
    }
}

/// Sends a request with no body, and gives the answer's status, `None` when
/// the connection closed first.
fn request(socket: &Path, method: &str, path: &str) -> Option<u16> {
    let mut stream = UnixStream::connect(socket).unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: nowcast\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    answer
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse().ok())
}

fn answers(socket: &Path) -> bool {
    UnixStream::connect(socket).is_ok()
}

#[test]
fn the_service_logs_to_files_and_stops_when_asked() {
    let dirs = Dirs::new();
    let mut service = Running(dirs.service().spawn().unwrap());
    wait_until("the service answers", || answers(&dirs.socket()));
    assert_eq!(request(&dirs.socket(), "GET", "/v1/service"), Some(200));

    let stopped = request(&dirs.socket(), "POST", "/v1/service/stop");
    // The connection may close before the answer is sent.
    assert!(matches!(stopped, Some(202) | None), "{stopped:?}");
    assert!(service.wait().success());
    assert!(!dirs.socket().exists(), "the socket is removed on exit");

    let logs = dirs.logs();
    // Idle stop on by default.
    assert!(
        logs.contains("exits after 60s with no connection"),
        "{logs}"
    );
    assert!(
        logs.contains("a client asked the service to stop"),
        "{logs}"
    );
    assert!(logs.contains("every brick stopped"), "{logs}");
}

#[test]
fn an_idle_service_exits() {
    let dirs = Dirs::new();
    let mut service = Running(
        dirs.service()
            .env("NOWCAST_IDLE_TIMEOUT", "0.5")
            .spawn()
            .unwrap(),
    );
    assert!(service.wait().success());
    assert!(!dirs.socket().exists());
    assert!(dirs.logs().contains("no connection and no subscription"));
}

#[test]
fn a_service_does_not_start_when_another_answers() {
    let dirs = Dirs::new();
    let _first = Running(dirs.service().spawn().unwrap());
    wait_until("the first service answers", || answers(&dirs.socket()));

    let mut second = Running(dirs.service().spawn().unwrap());
    assert!(!second.wait().success());
    assert_eq!(request(&dirs.socket(), "GET", "/v1/service"), Some(200));
    assert!(
        dirs.logs().contains("another process listens"),
        "{}",
        dirs.logs()
    );
}
