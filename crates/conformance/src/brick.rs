//! Contract section 4, the brick's side: a brick executable, in any language,
//! driven over its standard input and output as the service would. Its output
//! is read with [`crate::reference`], strictly: anything but well-formed frames
//! on standard output fails the suite.

use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use nowcast_types::{
    AnchorProcess, BrickMessage, BrickName, FlowId, PROTOCOL_VERSION, READY_TIMEOUT, RequestId,
    ServiceMessage,
};
use tokio::io::AsyncWriteExt;
use tokio::process::{Child, ChildStdin};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{Instant, timeout};

use crate::reference;

/// A brick executable and a subscription it can serve.
pub trait BrickSubject {
    /// The command launching the brick. The suite pipes its input and output.
    fn command() -> std::process::Command;
    fn name() -> BrickName;
    /// A subscription kind and JSON params the brick serves.
    fn subscription() -> (String, Vec<u8>);
    /// A refresh scope matching the schema the brick declares, as JSON
    /// bytes; `None` for a brick that declares none, which is never sent a
    /// `refresh-scope`.
    fn scope() -> Option<Vec<u8>> {
        None
    }
}

/// How long a brick has to answer anything but `hello`, or to exit.
const ANSWER: Duration = Duration::from_secs(10);

struct Running {
    child: Child,
    /// The brick's input, `None` once closed.
    stdin: Option<ChildStdin>,
    /// The frames of standard output, read by a task so that waiting on them
    /// with a timeout never cuts a frame. Closes at the end of the output.
    frames: UnboundedReceiver<Result<Vec<u8>, String>>,
}

impl Running {
    fn launch<S: BrickSubject>() -> Self {
        let mut child = tokio::process::Command::from(S::command())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .expect("the brick launches");
        let stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (tx, frames) = unbounded_channel();
        tokio::spawn(async move {
            while let Some(frame) = reference::read_frame(&mut stdout).await.transpose() {
                let failed = frame.is_err();
                if tx.send(frame).is_err() || failed {
                    break;
                }
            }
        });
        Self {
            child,
            stdin: Some(stdin),
            frames,
        }
    }

    /// Launches the brick and completes `hello`.
    async fn ready<S: BrickSubject>() -> Self {
        let mut brick = Self::launch::<S>();
        brick.send(&hello::<S>()).await;
        assert_eq!(brick.recv(READY_TIMEOUT).await, BrickMessage::Ready);
        brick
    }

    async fn send(&mut self, msg: &ServiceMessage) {
        let stdin = self.stdin.as_mut().expect("the brick's input is open");
        stdin
            .write_all(&reference::encode_service(msg))
            .await
            .expect("the brick reads its input");
        stdin.flush().await.unwrap();
    }

    /// Closes the brick's input.
    fn close_input(&mut self) {
        self.stdin = None;
    }

    /// The next message, `None` once the output is closed.
    async fn try_recv(&mut self, within: Duration) -> Option<BrickMessage> {
        let frame = timeout(within, self.frames.recv())
            .await
            .unwrap_or_else(|_| panic!("no message within {within:?}"))?
            .unwrap_or_else(|e| panic!("unreadable output: {e}"));
        Some(reference::decode_brick(&frame).unwrap_or_else(|e| panic!("invalid message: {e}")))
    }

    /// Reads the output until it closes, within [`ANSWER`] in all: a brick
    /// that keeps writing fails rather than holding the suite forever.
    async fn drain(&mut self) {
        timeout(ANSWER, async {
            while self.try_recv(ANSWER).await.is_some() {}
        })
        .await
        .unwrap_or_else(|_| panic!("the output still open after {ANSWER:?}"));
    }

    async fn recv(&mut self, within: Duration) -> BrickMessage {
        self.try_recv(within)
            .await
            .expect("the brick closed its output")
    }

    /// The next message that is not a `publish`, acknowledging publishes on the
    /// way as the service would.
    async fn recv_answer(&mut self) -> BrickMessage {
        loop {
            match self.recv(ANSWER).await {
                BrickMessage::Publish { req, .. } => self.send(&ServiceMessage::Ack { req }).await,
                other => return other,
            }
        }
    }

    async fn subscribe<S: BrickSubject>(&mut self, req: u64) -> FlowId {
        let (kind, params) = S::subscription();
        let req = RequestId(req);
        self.send(&ServiceMessage::Subscribe {
            req,
            kind,
            params,
            anchor: this_process(),
        })
        .await;
        match self.recv_answer().await {
            BrickMessage::Subscribed {
                req: answered,
                flow,
            } => {
                assert_eq!(answered, req, "subscribed echoes the req");
                flow
            }
            other => panic!("expected subscribed, got {other:?}"),
        }
    }

    async fn exit(mut self) -> ExitStatus {
        timeout(ANSWER, self.child.wait())
            .await
            .expect("the brick exits")
            .unwrap()
    }
}

fn hello<S: BrickSubject>() -> ServiceMessage {
    ServiceMessage::Hello {
        name: S::name(),
        protocol: PROTOCOL_VERSION,
    }
}

/// The brick answers `hello` with `ready` within 5 s.
pub async fn answers_hello_with_ready<S: BrickSubject>() {
    Running::ready::<S>().await;
}

/// `subscribe` is answered with `subscribed`, same `req`, and a flow id of at
/// most 256 bytes.
pub async fn answers_subscribe_with_its_req<S: BrickSubject>() {
    let mut brick = Running::ready::<S>().await;
    brick.subscribe::<S>(41).await;
}

/// The same subscription content gives the same flow id, including after a
/// restart of the brick.
pub async fn flow_ids_are_deterministic<S: BrickSubject>() {
    let mut brick = Running::ready::<S>().await;
    let first = brick.subscribe::<S>(1).await;
    assert_eq!(brick.subscribe::<S>(2).await, first);
    drop(brick);
    let mut restarted = Running::ready::<S>().await;
    assert_eq!(restarted.subscribe::<S>(1).await, first);
}

/// After `refresh`, the brick publishes on the flow: `req`, the flow, the
/// type, and a JSON detail.
pub async fn publishes_after_a_refresh<S: BrickSubject>() {
    let mut brick = Running::ready::<S>().await;
    let flow = brick.subscribe::<S>(1).await;
    // Acknowledge what the brick publishes on its own before asking, for a
    // bounded time: a brick that publishes on its own forever must not hang
    // the suite.
    let deadline = Instant::now() + ANSWER;
    while Instant::now() < deadline
        && let Ok(frame) = timeout(Duration::from_millis(500), brick.frames.recv()).await
    {
        let frame = frame.expect("the brick keeps its output open").unwrap();
        if let BrickMessage::Publish { req, .. } = reference::decode_brick(&frame).unwrap() {
            brick.send(&ServiceMessage::Ack { req }).await;
        }
    }
    brick
        .send(&ServiceMessage::Refresh { flow: flow.clone() })
        .await;
    match brick.recv(ANSWER).await {
        BrickMessage::Publish {
            req,
            flow: published,
            data_type,
            detail,
        } => {
            assert_eq!(published, flow);
            assert!(!data_type.is_empty());
            serde_json::from_slice::<serde_json::Value>(&detail).expect("the detail is JSON");
            brick.send(&ServiceMessage::Ack { req }).await;
        }
        other => panic!("expected publish, got {other:?}"),
    }
}

/// `release` gets no answer; the brick keeps serving.
pub async fn release_gets_no_answer<S: BrickSubject>() {
    let mut brick = Running::ready::<S>().await;
    let flow = brick.subscribe::<S>(1).await;
    brick
        .send(&ServiceMessage::Release { flow: flow.clone() })
        .await;
    assert_eq!(brick.subscribe::<S>(2).await, flow);
}

/// `refresh-scope` gets no answer but publications; the brick keeps serving.
/// Skipped for a brick that declares no refresh scope.
pub async fn refresh_scope_gets_no_answer<S: BrickSubject>() {
    let Some(scope) = S::scope() else { return };
    let mut brick = Running::ready::<S>().await;
    let flow = brick.subscribe::<S>(1).await;
    brick.send(&ServiceMessage::RefreshScope { scope }).await;
    // A publication the scope caused is acknowledged on the way.
    assert_eq!(brick.subscribe::<S>(2).await, flow);
}

/// On `shutdown` the brick exits, its output holding nothing but frames.
pub async fn shutdown_ends_the_brick<S: BrickSubject>() {
    let mut brick = Running::ready::<S>().await;
    brick.subscribe::<S>(1).await;
    brick.send(&ServiceMessage::Shutdown).await;
    brick.drain().await;
    brick.exit().await;
}

/// At the end of its input, without `shutdown`, the brick exits as on
/// `shutdown`.
pub async fn end_of_input_ends_the_brick<S: BrickSubject>() {
    let mut brick = Running::ready::<S>().await;
    brick.subscribe::<S>(1).await;
    brick.close_input();
    brick.drain().await;
    brick.exit().await;
}

/// Runs the brick-side rules of contract section 4 against a brick executable.
#[macro_export]
macro_rules! brick_suite {
    ($subject:ty) => {
        mod brick_suite {
            #[allow(unused_imports)]
            use super::*;
            $crate::__tests!(
                block_on,
                brick,
                $subject,
                [
                    answers_hello_with_ready,
                    answers_subscribe_with_its_req,
                    flow_ids_are_deterministic,
                    publishes_after_a_refresh,
                    release_gets_no_answer,
                    refresh_scope_gets_no_answer,
                    shutdown_ends_the_brick,
                    end_of_input_ends_the_brick,
                ]
            );
        }
    };
}

/// This process, as the anchor of the harness's subscriptions: a live process
/// a brick can measure.
fn this_process() -> AnchorProcess {
    let stat = std::fs::read_to_string("/proc/self/stat").expect("/proc/self/stat");
    let fields: Vec<&str> = stat[stat.rfind(')').expect("a stat line") + 2..]
        .split_ascii_whitespace()
        .collect();
    AnchorProcess {
        pid: std::process::id(),
        // Field 22, the third after the name being field 3.
        start: fields[19].parse().expect("a start time"),
    }
}
