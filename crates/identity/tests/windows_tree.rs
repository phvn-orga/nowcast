//! The attachment rule and the death notification on a real Windows process
//! tree: a launcher, a copy of this test binary placed where a kind's pattern
//! matches it, starts this test binary again as the connecting process (see
//! [`connector`]). The test accepts its connection and identifies it.

// Real process trees, identified through AF_UNIX sockets and process handles.
#![cfg(windows)]

use std::io::Read;
use std::os::windows::io::AsSocket;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use nowcast_identity::PeerIdentity;
use nowcast_traits::{ClientKind, Identity};
use nowcast_types::ClientKindName;
use tempfile::TempDir;
use tokio::time::timeout;
use uds_windows::{UnixListener, UnixStream};

/// Set on the launcher: the executable to start as the connecting process.
const LAUNCH: &str = "NOWCAST_IDENTITY_TEST_LAUNCH";

/// Set on the connecting process: the socket to connect to.
const CONNECT: &str = "NOWCAST_IDENTITY_TEST_CONNECT";

/// Long enough for a loaded CI runner to start a process.
const PATIENCE: Duration = Duration::from_secs(30);

/// How long a future that must not resolve is given to do so anyway.
const GRACE: Duration = Duration::from_millis(300);

/// Not a test of its own: the launcher and the connecting process of a tree,
/// this binary run again with [`LAUNCH`] or [`CONNECT`] set. The launcher
/// waits for the connecting process, which stays connected until the test
/// closes its end of the connection.
#[test]
fn connector() {
    if let Some(exe) = std::env::var_os(LAUNCH) {
        let _ = Command::new(exe)
            .args(["connector", "--exact", "--test-threads=1"])
            .env_remove(LAUNCH)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status();
        return;
    }
    let Some(socket) = std::env::var_os(CONNECT) else {
        return;
    };
    let mut stream = UnixStream::connect(socket).expect("connect to the test");
    let _ = stream.read(&mut [0]);
}

struct Tree {
    /// The launcher's copy and the socket.
    _dir: TempDir,
    launcher: Child,
    /// The test's end of the connection.
    stream: UnixStream,
}

impl Tree {
    /// Starts a launcher at `launcher`, a path relative to a fresh directory,
    /// and returns once its connecting process has connected.
    fn spawn(launcher: &str) -> Self {
        let dir = TempDir::new().unwrap();
        let socket = dir.path().join("socket");
        let listener = UnixListener::bind(&socket).unwrap();
        let this = std::env::current_exe().unwrap();
        let copy = dir.path().join(launcher);
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::copy(&this, &copy).unwrap();
        let launcher = Command::new(&copy)
            .args(["connector", "--exact", "--test-threads=1"])
            .env(LAUNCH, &this)
            .env(CONNECT, &socket)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let (accepted, received) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = accepted.send(listener.accept().map(|(stream, _)| stream));
        });
        let stream = received
            .recv_timeout(PATIENCE)
            .expect("the connector did not connect in time")
            .unwrap();
        Self {
            _dir: dir,
            launcher,
            stream,
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        // The copy can be removed only once the launcher has exited.
        let _ = self.launcher.kill();
        let _ = self.launcher.wait();
    }
}

fn claude_code() -> ClientKind {
    ClientKind {
        name: ClientKindName::new("claude-code").unwrap(),
        description: String::new(),
        exe: vec!["*/.local/bin/claude.exe".into()],
    }
}

/// The launcher anchors the connection, its path matched with `\`
/// separators and whatever its case, and its death is signalled.
#[tokio::test]
async fn the_launcher_anchors_and_its_death_is_signalled() {
    let mut tree = Tree::spawn(r"User\.local\bin\Claude.EXE");
    let identity = PeerIdentity::fixed(vec![claude_code()]);
    let anchor = identity.identify(tree.stream.as_socket()).unwrap();
    assert_eq!(
        anchor.kind.map(|k| k.to_string()),
        Some("claude-code".into())
    );
    assert_eq!(anchor.process.pid, tree.launcher.id());
    assert_eq!(identity.pid(anchor.id), Some(tree.launcher.id()));

    assert!(timeout(GRACE, identity.exited(anchor.id)).await.is_err());
    tree.launcher.kill().unwrap();
    timeout(PATIENCE, identity.exited(anchor.id))
        .await
        .expect("the anchor's death was signalled");
    assert_eq!(identity.pid(anchor.id), None);
}

/// With no matching ancestor, the connecting process anchors itself.
#[tokio::test]
async fn with_no_match_the_connecting_process_anchors() {
    let tree = Tree::spawn(r"User\bin\launcher.exe");
    let identity = PeerIdentity::fixed(vec![claude_code()]);
    let anchor = identity.identify(tree.stream.as_socket()).unwrap();
    assert_eq!(anchor.kind, None);
    assert_ne!(anchor.process.pid, tree.launcher.id());
    assert_ne!(anchor.process.pid, std::process::id());
    // A second connection from the same process gets the same anchor.
    assert_eq!(
        identity.identify(tree.stream.as_socket()).unwrap().id,
        anchor.id
    );
}
