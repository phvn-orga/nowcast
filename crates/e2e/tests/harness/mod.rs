//! Runs the real chain for one test: the service as `nowcast daemon`, the
//! test brick it launches, and the `nowcast` tool as its client.
//!
//! Each [`Service`] has a directory of its own for its socket, its bricks and
//! its client kinds, so tests run in parallel. The brick is the test brick,
//! declared as `probe` and driven over its control socket.
//!
//! Client kinds: every kind compiled into the service is switched off, so that
//! a tool started by the test anchors on itself even when the test runs under
//! a real agent, and one kind, `agent`, matches [`Agent`], the stand-in for
//! an agent whose hooks run the tool.
//!
//! What differs between the systems (where the service keeps its files and
//! its socket, how a client finds the socket, the shell) is in the `sys`
//! module, one per system.

#![allow(dead_code)]

// The running system's side of the harness, chosen here once.
#[cfg(not(any(target_os = "linux", windows)))]
compile_error!("nowcast supports Linux and Windows");
#[cfg(any(target_os = "linux", windows))]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod sys;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use nowcast_platform::{Connection, Dirs, SystemConnection};
use nowcast_test_brick::{CONTROL_VAR, Control, ControlledBrick, MODE_VAR, Mode};
use nowcast_types::ServiceMessage;
use serde_json::Value;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as AsyncBufReader, Lines};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::time::{sleep, timeout};

/// The longest wait on anything that should happen at once.
pub const TIMEOUT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(20);

const AGENT: &str = env!("CARGO_BIN_EXE_nowcast-e2e-agent");
/// The session [`Agent`] declares, as an agent's hooks pass its session id.
pub const AGENT_SESSION: &str = "agent-session";

/// The `nowcast` tool and the test brick, binaries of other packages, built
/// once per test run (see [`nowcast_test_brick::build`]).
fn binaries() -> &'static [PathBuf] {
    static BUILT: OnceLock<Vec<PathBuf>> = OnceLock::new();
    BUILT.get_or_init(|| {
        nowcast_test_brick::build(&[
            ("nowcast-cli", "nowcast"),
            (nowcast_test_brick::PROGRAM, nowcast_test_brick::PROGRAM),
        ])
    })
}

pub fn cli_binary() -> PathBuf {
    binaries()[0].clone()
}

/// The `PATH` with the test brick's directory first: its declaration names
/// the bare program.
fn path_with_test_brick() -> std::ffi::OsString {
    let dir = binaries()[1].parent().unwrap().to_path_buf();
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::join_paths(std::iter::once(dir).chain(std::env::split_paths(&path))).unwrap()
}

/// Polls `check` until it gives a value, for [`TIMEOUT`] at most.
pub async fn wait_for<T>(what: &str, mut check: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(value) = check().await {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting: {what}");
        sleep(POLL).await;
    }
}

/// One daemon with the test brick activated.
pub struct Service {
    // Dropped in this order: the daemon, then what it uses, its directory
    // last, which Windows does not remove while a file in it is open.
    daemon: Child,
    control: Control,
    root: TempDir,
}

impl Service {
    pub async fn start() -> Self {
        Self::start_with(Mode::Ready).await
    }

    /// Every brick process the daemon launches runs in `mode`.
    pub async fn start_with(mode: Mode) -> Self {
        binaries();
        let root = TempDir::new().unwrap();
        let config = sys::config_dir(root.path());

        let bricks = config.join("bricks");
        fs::create_dir_all(&bricks).unwrap();
        nowcast_platform::dirs()
            .link(&nowcast_test_brick::manifest(), &bricks.join("probe.toml"))
            .unwrap();

        let clients = config.join("clients");
        fs::create_dir_all(&clients).unwrap();
        for (file, _) in nowcast_discovery::EMBEDDED_CLIENTS {
            let name = file.strip_suffix(".toml").unwrap();
            fs::write(clients.join(file), kind(name, None)).unwrap();
        }
        let agent = sys::exe_pattern(Path::new(AGENT));
        fs::write(clients.join("agent.toml"), kind("agent", Some(&agent))).unwrap();

        sys::prepare(root.path());
        let control = Control::bind(root.path().join("control")).unwrap();
        let log = fs::File::create(root.path().join("daemon.log")).unwrap();
        let mut daemon = Command::new(cli_binary());
        sys::service_env(&mut daemon, root.path());
        let daemon = daemon
            .arg("daemon")
            .env("PATH", path_with_test_brick())
            .env("NOWCAST_LOG", "debug")
            .env(CONTROL_VAR, control.path())
            .env(MODE_VAR, mode.as_str())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut service = Self {
            daemon,
            control,
            root,
        };
        let socket = service.socket();
        wait_for("the daemon accepts connections", async || {
            assert!(
                service.daemon.try_wait().unwrap().is_none(),
                "the daemon exited"
            );
            SystemConnection::connect(&socket).await.ok().map(drop)
        })
        .await;
        service
    }

    /// Enables a brick with `nowcast bricks enable`, in the daemon's
    /// configuration and data directories.
    pub async fn enable(&self, brick: &str) {
        let ran = self.bricks(&["enable", brick]).await;
        assert_eq!(ran.status, Some(0), "{ran:?}");
    }

    /// Runs `nowcast bricks` with `args`, in the daemon's configuration and
    /// data directories, the daemon at hand.
    pub async fn bricks(&self, args: &[&str]) -> Ran {
        let mut command = Command::new(cli_binary());
        sys::bricks_env(&mut command, self.root.path());
        let output = command.arg("bricks").args(args).output().await.unwrap();
        Ran::from(output)
    }

    pub fn socket(&self) -> PathBuf {
        sys::socket(self.root.path())
    }

    /// The `nowcast` tool, finding the socket as `sys::client_env` says,
    /// with no session given.
    pub fn cli(&self) -> Command {
        let mut command = Command::new(cli_binary());
        sys::client_env(&mut command, self.root.path());
        command
            .env_remove("NOWCAST_SESSION")
            .stdin(Stdio::null())
            .kill_on_drop(true);
        command
    }

    /// Runs `nowcast` with `args` to its end.
    pub async fn run(&self, args: &[&str]) -> Ran {
        Ran::from(run_to_end(self.cli().args(args)).await)
    }

    /// Runs `nowcast` with `args` through the system's shell, as typed in a
    /// terminal. The shell outlives the tool: it stays until the [`Shell`]
    /// is dropped, so that a test can tell the tool's anchor from its
    /// parent's.
    pub async fn run_from_shell(&self, args: &[&str]) -> (Ran, Shell) {
        // Kept until the service's directory goes: the shell may still read
        // a script from it.
        let outputs = TempDir::new_in(self.root.path()).unwrap().keep();
        let (out, err) = (outputs.join("out"), outputs.join("err"));
        let mut command = self.cli();
        let command = command.as_std_mut();
        let mut shell = sys::shell(&outputs, command.get_program(), args, &out, &err);
        shell
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        for (name, value) in command.get_envs() {
            match value {
                Some(value) => shell.env(name, value),
                None => shell.env_remove(name),
            };
        }
        let mut child = shell.spawn().unwrap();
        let mut stdout = AsyncBufReader::new(child.stdout.take().unwrap()).lines();
        let status = timeout(TIMEOUT * 2, stdout.next_line())
            .await
            .expect("the tool ends")
            .unwrap()
            .expect("the shell prints the tool's status");
        let ran = Ran {
            status: Some(status.trim().parse().unwrap()),
            stdout: fs::read_to_string(out).unwrap(),
            stderr: fs::read_to_string(err).unwrap(),
        };
        (ran, Shell(child))
    }

    /// Starts `nowcast --json watch` with one `--subscribe probe item` per
    /// id.
    pub fn watch(&self, ids: &[&str]) -> Watch {
        let mut command = self.cli();
        command.args(["--json", "watch"]);
        for id in ids {
            command.args(["--subscribe", "probe", "item", &params(id)]);
        }
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = AsyncBufReader::new(child.stdout.take().unwrap()).lines();
        let stderr = AsyncBufReader::new(child.stderr.take().unwrap()).lines();
        Watch {
            child,
            stdout,
            stderr,
        }
    }

    /// Starts an [`Agent`].
    pub fn agent(&self) -> Agent {
        let mut agent = Command::new(AGENT);
        sys::client_env(&mut agent, self.root.path());
        let mut child = agent
            .env("NOWCAST_SESSION", AGENT_SESSION)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = AsyncBufReader::new(child.stdout.take().unwrap()).lines();
        Agent {
            child,
            stdin,
            stdout,
            scratch: self.root.path().to_owned(),
        }
    }

    /// The next brick process the daemon launches.
    pub async fn brick(&self) -> ControlledBrick {
        timeout(TIMEOUT, self.control.accept())
            .await
            .expect("the daemon launches the brick")
            .unwrap()
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        // Ended and waited for, so that its logs are whole and its files
        // closed before its directory goes.
        if self.daemon.start_kill().is_ok() {
            let deadline = Instant::now() + TIMEOUT;
            while matches!(self.daemon.try_wait(), Ok(None)) && Instant::now() < deadline {
                std::thread::sleep(POLL);
            }
        }
        // The daemon's logs go with a failure, in the test's own output.
        if std::thread::panicking() {
            for file in sys::logs(self.root.path()) {
                if let Ok(log) = fs::read_to_string(&file) {
                    let file = file.display();
                    eprintln!("--- daemon log {file} ---\n{log}--- end of daemon log ---");
                }
            }
        }
    }
}

/// A client kind declaration: matching the pattern `exe`, or no process at
/// all, which switches off an embedded kind of the same name.
fn kind(name: &str, exe: Option<&str>) -> String {
    let patterns = exe.map(|exe| format!("{exe:?}")).unwrap_or_default();
    format!("name = {name:?}\ndescription = \"End-to-end tests\"\n\n[anchor]\nexe = [{patterns}]\n")
}

/// The params of the probe's subscription to `id`.
pub fn params(id: &str) -> String {
    serde_json::json!({ "id": id }).to_string()
}

async fn run_to_end(command: &mut Command) -> std::process::Output {
    let child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    timeout(TIMEOUT * 2, child.wait_with_output())
        .await
        .expect("the tool ends")
        .unwrap()
}

/// What a run of the tool gave.
#[derive(Debug)]
pub struct Ran {
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl From<std::process::Output> for Ran {
    fn from(output: std::process::Output) -> Self {
        Self {
            status: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

impl Ran {
    /// The one JSON value printed on stdout, after a success.
    pub fn json(&self) -> Value {
        assert_eq!(self.status, Some(0), "{self:?}");
        serde_json::from_str(&self.stdout).unwrap_or_else(|e| panic!("{e}: {self:?}"))
    }

    /// The error code printed with `--json`, after a failure.
    pub fn error_code(&self) -> String {
        assert_eq!(self.status, Some(1), "{self:?}");
        let error: Value =
            serde_json::from_str(&self.stderr).unwrap_or_else(|e| panic!("{e}: {self:?}"));
        error["error"]["code"].as_str().unwrap().to_owned()
    }
}

/// A running `nowcast --json watch`.
pub struct Watch {
    child: Child,
    stdout: Lines<AsyncBufReader<ChildStdout>>,
    stderr: Lines<AsyncBufReader<ChildStderr>>,
}

impl Watch {
    /// Waits for the tool to report its subscription to `flow` on stderr.
    pub async fn subscribed(&mut self, flow: &str) {
        let expected = format!("nowcast: subscribed to {flow}");
        loop {
            let line = timeout(TIMEOUT, self.stderr.next_line())
                .await
                .expect("watch reports its subscription")
                .unwrap()
                .expect("watch is running");
            if line == expected {
                return;
            }
        }
    }

    /// The next event printed, as `{"event": <name>, "data": <data>}`. The
    /// connection status lines, `{"status": ...}`, are skipped.
    pub async fn next(&mut self) -> Value {
        loop {
            let line = timeout(TIMEOUT, self.stdout.next_line())
                .await
                .expect("watch prints an event")
                .unwrap()
                .expect("watch is running");
            let printed: Value = serde_json::from_str(&line).unwrap();
            if printed.get("status").is_none() {
                return printed;
            }
        }
    }

    pub async fn kill(&mut self) {
        self.child.kill().await.unwrap();
    }
}

/// The shell that ran the tool, alive until dropped.
pub struct Shell(Child);

impl Shell {
    pub fn is_alive(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

/// A stand-in for an agent: the tool it runs is anchored on it.
pub struct Agent {
    child: Child,
    stdin: ChildStdin,
    stdout: Lines<AsyncBufReader<ChildStdout>>,
    /// Where a run keeps what it writes: the service's directory, which
    /// outlives the agent.
    scratch: PathBuf,
}

impl Agent {
    /// Runs `nowcast` with `args` as a child of the agent, like a hook.
    pub async fn run(&mut self, args: &[&str]) -> Ran {
        let mut argv = vec![cli_binary().display().to_string()];
        argv.extend(args.iter().map(|arg| arg.to_string()));
        self.run_argv(&argv).await
    }

    /// Runs `nowcast` with `args` like [`Self::run`], `stdin` fed to it by
    /// a shell, itself a child of the agent.
    pub async fn run_with_stdin(&mut self, args: &[&str], stdin: &str) -> Ran {
        let argv = sys::with_stdin(&self.scratch, &cli_binary(), args, stdin);
        self.run_argv(&argv).await
    }

    async fn run_argv(&mut self, argv: &[String]) -> Ran {
        let mut line = serde_json::to_vec(&argv).unwrap();
        line.push(b'\n');
        self.stdin.write_all(&line).await.unwrap();
        self.stdin.flush().await.unwrap();
        let line = timeout(TIMEOUT * 2, self.stdout.next_line())
            .await
            .expect("the hook ends")
            .unwrap()
            .expect("the agent is running");
        let ran: Value = serde_json::from_str(&line).unwrap();
        Ran {
            status: ran["status"].as_i64().map(|status| status as i32),
            stdout: ran["stdout"].as_str().unwrap().to_owned(),
            stderr: ran["stderr"].as_str().unwrap().to_owned(),
        }
    }

    /// The agent's pid.
    pub fn pid(&self) -> u32 {
        self.child.id().expect("the agent is running")
    }

    /// Kills the agent and waits for its end.
    pub async fn kill(&mut self) -> ExitStatus {
        self.child.kill().await.unwrap();
        self.child.wait().await.unwrap()
    }
}

/// Waits until the brick has received a message `matches` accepts, and
/// returns everything it received.
pub async fn received(
    brick: &mut ControlledBrick,
    what: &str,
    matches: impl Fn(&ServiceMessage) -> bool,
) -> Vec<ServiceMessage> {
    wait_for(what, async || {
        let messages = brick.received().await.unwrap();
        messages.iter().any(&matches).then_some(messages)
    })
    .await
}
