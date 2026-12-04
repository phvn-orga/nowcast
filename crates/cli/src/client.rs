//! The client API over HTTP/1.1 on the service's Unix socket.
//!
//! Every request opens its own connection: the service attaches requests to a
//! session by their anchor process, not by their connection.

use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{ACCEPT, CONTENT_TYPE, HOST};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use nowcast_platform::{Connection, SystemConnection};
use serde_json::{Value, json};

use crate::config::Declaration;
use crate::error::CliError;
use crate::service::{Manager, ServiceManager};
use crate::sse::{SseEvent, SseParser};

/// How long a request may wait for its whole answer, or a stream for its
/// headers. A healthy service answers well within it: the slowest call,
/// a subscription, waits at most 5 s for its brick (contract section 4).
/// A start by the service manager comes before it, with its own time (see
/// [`Client::starting`]).
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Client {
    socket: PathBuf,
    session: Declaration,
    timeout: Duration,
    /// Whether to have the service manager start the service when nothing
    /// listens on the socket (see [`Client::starting`]).
    starts: bool,
}

impl Client {
    pub fn new(socket: PathBuf, session: Declaration) -> Self {
        Self {
            socket,
            session,
            timeout: ANSWER_TIMEOUT,
            starts: false,
        }
    }

    /// With `starts`, a request that finds nothing listening on the socket
    /// has the service manager start the service, and is sent once it
    /// answers, where the service manager does not start it on the
    /// connection itself (on Windows). The start has its own time, and the
    /// request its whole answer timeout after it. For the service's own
    /// socket only.
    pub fn starting(self, starts: bool) -> Self {
        Self { starts, ..self }
    }

    /// The socket the service listens on.
    pub fn socket(&self) -> &std::path::Path {
        &self.socket
    }

    /// Fails with [`CliError::Unreachable`] when `future` takes longer than
    /// the answer timeout: a stuck service must not hold a hook forever.
    async fn within<T>(
        &self,
        future: impl Future<Output = Result<T, CliError>>,
    ) -> Result<T, CliError> {
        tokio::time::timeout(self.timeout, future)
            .await
            .unwrap_or_else(|_| {
                Err(self.unreachable(format!("no answer within {} s", self.timeout.as_secs_f32())))
            })
    }

    /// Declares the session. Every other call goes through the returned
    /// handle, so none can come before it. A session that does not replace
    /// leaves the anchor's own, if it has declared one.
    pub async fn declare(&self) -> Result<Session<'_>, CliError> {
        let body = json!({ "id": self.session.id.as_str(), "replace": self.session.replace });
        let reply = self.call(Method::PUT, "/v1/session", Some(body)).await?;
        reply.expect(StatusCode::NO_CONTENT)?;
        Ok(Session { client: self })
    }

    /// `GET /v1/service`: the `PATH` the service runs with, `None` when it
    /// has none. Needs no session.
    pub async fn service_path(&self) -> Result<Option<String>, CliError> {
        let body = self.service().await?;
        match body.get("path") {
            Some(Value::String(path)) => Ok(Some(path.clone())),
            Some(Value::Null) => Ok(None),
            _ => Err(CliError::Protocol(format!(
                "a service description without its path: {body}"
            ))),
        }
    }

    /// `GET /v1/service`: the version the service runs, `None` when it does
    /// not tell it, being older than the field. Needs no session.
    pub async fn service_version(&self) -> Result<Option<String>, CliError> {
        let body = self.service().await?;
        Ok(body
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_owned))
    }

    /// `GET /v1/service`'s body.
    async fn service(&self) -> Result<Value, CliError> {
        let reply = self.call(Method::GET, "/v1/service", None).await?;
        reply.expect(StatusCode::OK)?.json()
    }

    /// `POST /v1/service/stop`, which needs no session: the service stops,
    /// closing its connections, this one included.
    // Asked by the Windows service manager only.
    #[allow(dead_code)]
    pub async fn stop_service(&self) -> Result<(), CliError> {
        let reply = self.call(Method::POST, "/v1/service/stop", None).await?;
        reply.expect(StatusCode::ACCEPTED).map(drop)
    }

    /// `GET /v1/status`, which needs no session; `None` when nothing listens
    /// on the socket, the service being stopped.
    pub async fn status(&self) -> Result<Option<Value>, CliError> {
        // Tried apart from the request, so that a stopped service is told
        // from a broken one by the error's kind rather than its text.
        if let Err(e) = SystemConnection::connect(&self.socket).await
            && is_stopped(&e)
        {
            return Ok(None);
        }
        let reply = self.call(Method::GET, "/v1/status", None).await?;
        if reply.status == StatusCode::NOT_FOUND {
            return Err(CliError::Api {
                code: "service_too_old".into(),
                message: "the running service predates `nowcast status`: run `nowcast reload` \
                          to run the installed version"
                    .into(),
            });
        }
        reply.expect(StatusCode::OK)?.json().map(Some)
    }

    /// Connects to the socket, having the service manager start the service
    /// first when it should (see [`Client::starting`]). A local connection
    /// is made or refused at once: only the start takes time, its own.
    async fn connect(&self) -> Result<SystemConnection, CliError> {
        match SystemConnection::connect(&self.socket).await {
            Ok(stream) => Ok(stream),
            Err(e) if self.starts && is_stopped(&e) && Manager::start(&self.socket).await? => {
                SystemConnection::connect(&self.socket)
                    .await
                    .map_err(|e| self.unreachable(e))
            }
            Err(e) => Err(self.unreachable(e)),
        }
    }

    /// Sends a request on `stream`, a connection [`Client::connect`] made.
    async fn send(
        &self,
        stream: SystemConnection,
        method: Method,
        path: &str,
        body: Option<Value>,
        headers: &[(&str, &str)],
    ) -> Result<Response<Incoming>, CliError> {
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| self.unreachable(e))?;
        tokio::spawn(async move {
            // Errors surface on the request or its body.
            let _ = connection.await;
        });
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, "nowcast");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let body = match body {
            Some(json) => {
                request = request.header(CONTENT_TYPE, "application/json");
                Bytes::from(json.to_string())
            }
            None => Bytes::new(),
        };
        let request = request
            .body(Full::new(body))
            .map_err(|e| CliError::Usage(format!("cannot build the request: {e}")))?;
        sender
            .send_request(request)
            .await
            .map_err(|e| self.unreachable(e))
    }

    /// Sends a request and reads the whole answer.
    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Reply, CliError> {
        let stream = self.connect().await?;
        self.within(async {
            let response = self.send(stream, method, path, body, &[]).await?;
            let status = response.status();
            let body = response
                .into_body()
                .collect()
                .await
                .map_err(|e| self.unreachable(e))?
                .to_bytes();
            Ok(Reply { status, body })
        })
        .await
    }

    fn unreachable(&self, reason: impl ToString) -> CliError {
        CliError::Unreachable {
            socket: self.socket.clone(),
            reason: reason.to_string(),
        }
    }
}

/// A client whose session is declared.
pub struct Session<'a> {
    client: &'a Client,
}

/// What `POST /v1/subscriptions` answered.
pub struct Subscribed {
    pub flow: String,
    /// The whole body: `subscription`, `flow` and `last`.
    pub body: Value,
}

impl Session<'_> {
    /// `POST /v1/subscriptions`.
    pub async fn subscribe(
        &self,
        brick: &str,
        kind: &str,
        params: &Value,
    ) -> Result<Subscribed, CliError> {
        let body = json!({ "brick": brick, "kind": kind, "params": params });
        let reply = self
            .client
            .call(Method::POST, "/v1/subscriptions", Some(body))
            .await?;
        let body = reply.expect(StatusCode::CREATED)?.json()?;
        let (Some(flow), Some(_)) = (
            body.get("flow").and_then(Value::as_str),
            body.get("subscription").and_then(Value::as_str),
        ) else {
            return Err(CliError::Protocol(format!(
                "a subscription without its id or flow: {body}"
            )));
        };
        Ok(Subscribed {
            flow: flow.to_owned(),
            body,
        })
    }

    /// `GET /v1/flows/{flow}`: the last event, `None` if the flow has none yet.
    pub async fn last(&self, flow: &str) -> Result<Option<Value>, CliError> {
        let path = format!("/v1/flows/{}", percent_encode(flow));
        let reply = self.client.call(Method::GET, &path, None).await?;
        match reply.status {
            StatusCode::OK => reply.json().map(Some),
            StatusCode::NO_CONTENT => Ok(None),
            _ => Err(reply.into_error()),
        }
    }

    /// `GET /v1/flows/{flow}?after=<id>`: the kept events after `after`,
    /// as `{"gap": <bool>, "events": [<event>...]}`.
    pub async fn history(&self, flow: &str, after: u64) -> Result<Value, CliError> {
        let path = format!("/v1/flows/{}?after={after}", percent_encode(flow));
        let reply = self.client.call(Method::GET, &path, None).await?;
        let body = reply.expect(StatusCode::OK)?.json()?;
        let events = body.get("events").and_then(Value::as_array);
        if !events.is_some_and(|events| events.iter().all(Value::is_object))
            || !body.get("gap").is_some_and(Value::is_boolean)
        {
            return Err(CliError::Protocol(format!(
                "a history without its events or gap: {body}"
            )));
        }
        Ok(body)
    }

    /// `POST /v1/flows/{flow}/refresh`: the service relays it to the brick.
    pub async fn refresh(&self, flow: &str) -> Result<(), CliError> {
        let path = format!("/v1/flows/{}/refresh", percent_encode(flow));
        let reply = self.client.call(Method::POST, &path, None).await?;
        reply.expect(StatusCode::ACCEPTED)?;
        Ok(())
    }

    /// `POST /v1/bricks/{brick}/refresh`: every live flow of the brick, or of
    /// `kind`, or what `scope` touches.
    pub async fn refresh_brick(
        &self,
        brick: &str,
        kind: Option<&str>,
        scope: Option<Value>,
    ) -> Result<(), CliError> {
        let path = format!("/v1/bricks/{}/refresh", percent_encode(brick));
        let mut fields = serde_json::Map::new();
        if let Some(kind) = kind {
            fields.insert("kind".into(), kind.into());
        }
        if let Some(scope) = scope {
            fields.insert("scope".into(), scope);
        }
        let body = (!fields.is_empty()).then_some(Value::Object(fields));
        let reply = self.client.call(Method::POST, &path, body).await?;
        reply.expect(StatusCode::ACCEPTED)?;
        Ok(())
    }

    /// `POST /v1/flows/{flow}/input`: the service checks the detail and
    /// relays it to the brick.
    pub async fn input(&self, flow: &str, detail: Value) -> Result<(), CliError> {
        let path = format!("/v1/flows/{}/input", percent_encode(flow));
        let reply = self.client.call(Method::POST, &path, Some(detail)).await?;
        reply.expect(StatusCode::ACCEPTED)?;
        Ok(())
    }

    /// `GET /v1/stream`, resuming after `last_event_id` if given.
    pub async fn stream(&self, last_event_id: Option<&str>) -> Result<EventStream, CliError> {
        let mut headers = vec![(ACCEPT.as_str(), "text/event-stream")];
        if let Some(id) = last_event_id {
            headers.push(("last-event-id", id));
        }
        self.client.open_stream("/v1/stream", &headers).await
    }
}

impl Client {
    /// `GET /v1/observe`: every flow's events, as no subscriber. Needs no
    /// session.
    pub async fn observe(&self) -> Result<EventStream, CliError> {
        let headers = [(ACCEPT.as_str(), "text/event-stream")];
        match self.open_stream("/v1/observe", &headers).await {
            Err(CliError::Api { code, .. }) if code == "not_found" => Err(CliError::Api {
                code: "service_too_old".into(),
                message: "the running service predates `nowcast live`: run `nowcast reload` \
                          to run the installed version"
                    .into(),
            }),
            opened => opened,
        }
    }

    /// Opens an event stream at `path`.
    async fn open_stream(
        &self,
        path: &str,
        headers: &[(&str, &str)],
    ) -> Result<EventStream, CliError> {
        // Only the headers and an error body are bounded: an open stream
        // may stay quiet for as long as no flow publishes.
        let stream = self.connect().await?;
        let response = self
            .within(async {
                let response = self.send(stream, Method::GET, path, None, headers).await?;
                if response.status() == StatusCode::OK {
                    return Ok(response);
                }
                let status = response.status();
                let body = response
                    .into_body()
                    .collect()
                    .await
                    .map_err(|e| self.unreachable(e))?
                    .to_bytes();
                Err(Reply { status, body }.into_error())
            })
            .await?;
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        if !content_type.starts_with("text/event-stream") {
            return Err(CliError::Protocol(format!(
                "the stream has content type {content_type:?}"
            )));
        }
        Ok(EventStream {
            socket: self.socket.clone(),
            body: response.into_body(),
            parser: SseParser::default(),
            ready: VecDeque::new(),
        })
    }
}

/// An open event stream: a session's, or the observer's.
pub struct EventStream {
    socket: PathBuf,
    body: Incoming,
    parser: SseParser,
    ready: VecDeque<SseEvent>,
}

impl EventStream {
    /// The next event, `None` once the service closes the stream.
    pub async fn next(&mut self) -> Result<Option<SseEvent>, CliError> {
        loop {
            if let Some(event) = self.ready.pop_front() {
                return Ok(Some(event));
            }
            let Some(frame) = self.body.frame().await else {
                return Ok(None);
            };
            let frame = frame.map_err(|e| CliError::Unreachable {
                socket: self.socket.clone(),
                reason: e.to_string(),
            })?;
            if let Ok(data) = frame.into_data() {
                let mut events = Vec::new();
                self.parser.feed(&data, &mut events);
                self.ready.extend(events);
            }
        }
    }
}

struct Reply {
    status: StatusCode,
    body: Bytes,
}

impl Reply {
    fn expect(self, status: StatusCode) -> Result<Self, CliError> {
        if self.status == status {
            Ok(self)
        } else {
            Err(self.into_error())
        }
    }

    fn json(&self) -> Result<Value, CliError> {
        serde_json::from_slice(&self.body).map_err(|e| {
            CliError::Protocol(format!(
                "the body is not JSON ({e}): {}",
                String::from_utf8_lossy(&self.body)
            ))
        })
    }

    /// An error answer in the contract's shape, `{"error": {"code", "message"}}`.
    fn into_error(self) -> CliError {
        let error = serde_json::from_slice::<Value>(&self.body)
            .ok()
            .and_then(|body| {
                let error = body.get("error")?;
                let code = error.get("code")?.as_str()?.to_owned();
                let message = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                Some((code, message))
            });
        match error {
            Some((code, message)) if !self.status.is_success() => CliError::Api { code, message },
            _ => CliError::Protocol(format!(
                "status {}, body {:?}",
                self.status.as_u16(),
                String::from_utf8_lossy(&self.body)
            )),
        }
    }
}

/// Whether connecting failed for want of a service: no socket, or nothing
/// listening on it.
fn is_stopped(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )
}

/// Percent-encodes everything but unreserved characters, so that a flow id,
/// which may hold `/`, stays one path segment.
pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use nowcast_platform::{Listener, SystemListener};

    use super::*;

    fn reply(status: u16, body: &str) -> Reply {
        Reply {
            status: StatusCode::from_u16(status).unwrap(),
            body: Bytes::from(body.to_owned()),
        }
    }

    fn session() -> Declaration {
        Declaration {
            id: nowcast_types::SessionId::new("s"),
            replace: true,
        }
    }

    /// A service that accepts connections and never answers.
    fn stuck_service() -> (tempfile::TempDir, Client) {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("nowcast.sock");
        let listener = SystemListener::bind(&socket).unwrap();
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok(stream) = listener.accept().await {
                held.push(stream);
            }
        });
        let mut client = Client::new(socket, session());
        client.timeout = Duration::from_millis(100);
        (dir, client)
    }

    #[tokio::test]
    async fn a_stopped_service_has_no_status() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("nowcast.sock");
        let client = Client::new(socket.clone(), session());
        assert!(client.status().await.unwrap().is_none());
        // The socket a service left behind.
        drop(SystemListener::bind(&socket).unwrap());
        assert!(socket.exists());
        assert!(client.status().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_stuck_service_times_out() {
        let (_dir, client) = stuck_service();
        let error = tokio::time::timeout(Duration::from_secs(5), client.declare())
            .await
            .expect("the call gives up by itself")
            .err()
            .unwrap();
        assert!(
            matches!(error, CliError::Unreachable { ref reason, .. } if reason.contains("no answer")),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn a_stream_that_never_opens_times_out() {
        let (_dir, client) = stuck_service();
        let session = Session { client: &client };
        let error = tokio::time::timeout(Duration::from_secs(5), session.stream(None))
            .await
            .expect("the stream gives up by itself")
            .err()
            .unwrap();
        assert!(matches!(error, CliError::Unreachable { .. }), "{error:?}");
    }

    #[test]
    fn flow_ids_stay_one_segment() {
        assert_eq!(
            percent_encode("forge/github.com/org/repo#main"),
            "forge%2Fgithub.com%2Forg%2Frepo%23main"
        );
        assert_eq!(percent_encode("a b%é"), "a%20b%25%C3%A9");
        assert_eq!(percent_encode("Az09-._~"), "Az09-._~");
    }

    #[test]
    fn errors_in_the_contract_shape_keep_their_code() {
        let error = reply(
            404,
            r#"{"error":{"code":"unknown_flow","message":"not subscribed"}}"#,
        )
        .into_error();
        let CliError::Api { code, message } = error else {
            panic!("{error:?}");
        };
        assert_eq!((&*code, &*message), ("unknown_flow", "not subscribed"));
    }

    #[test]
    fn other_answers_are_protocol_errors() {
        for (status, body) in [
            (500, "boom"),
            (404, "{}"),
            (400, r#"{"error":{"code":3}}"#),
            (200, r#"{"error":{"code":"x","message":"y"}}"#),
        ] {
            let error = reply(status, body).into_error();
            assert!(
                matches!(error, CliError::Protocol(_)),
                "{status} {body}: {error:?}"
            );
        }
    }

    #[test]
    fn a_missing_message_is_tolerated() {
        let error = reply(400, r#"{"error":{"code":"invalid_params"}}"#).into_error();
        assert!(matches!(error, CliError::Api { ref code, .. } if code == "invalid_params"));
    }
}
