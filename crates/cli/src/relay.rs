//! A loopback relay between the local controller and a remote browser.
//!
//! The browser is often a quarter of a second away, and the controller waits for
//! each answer before asking its next question. Many of those answers are already
//! known: it asks for the browser's version before every command to see whether the
//! connection works, and turns on features which are still on. A click waits for
//! the pointer to move, then to press, then to release.
//!
//! The relay answers what it knows and lets a click's steps travel together.
//! Everything else passes through unchanged and in order. It asks the browser to
//! compress what it sends, which the controller cannot: a page's accessibility tree
//! shrinks more than tenfold. It also notices a dead
//! connection within seconds, and a tab which closed before it answered, where the
//! controller would wait for a whole command to time out.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Utc};
use flate2::{Decompress, FlushDecompress, Status};
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::value::RawValue;
use soketto::base::Header;
use soketto::connection::{Builder, Receiver, Sender};
use soketto::data::ByteSlice125;
use soketto::extension::{Extension, Param};
use soketto::handshake::{Client, Server, ServerResponse, server};
use soketto::{Data, Incoming as Received, Storage};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::task::{JoinError, JoinHandle, JoinSet};
use tokio_rustls::{TlsConnector, rustls};
use tokio_util::compat::{Compat, TokioAsyncReadCompatExt};

/// A relay without a controller has no purpose.
const IDLE: Duration = Duration::from_secs(20);
const CONNECT: Duration = Duration::from_secs(20);
const PING: Duration = Duration::from_secs(5);
/// No answer to several pings means the connection is gone.
const SILENCE: Duration = Duration::from_secs(20);
/// How recently the browser must have been heard for the relay to vouch for it.
const VOUCH: Duration = Duration::from_secs(10);
/// Full-page captures and accessibility trees arrive as one message.
const MESSAGE_LIMIT: usize = 256 * 1024 * 1024;

/// A plain or an encrypted connection.
trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

type Socket = Builder<Compat<Box<dyn Stream>>>;

/// Serve one browser until its session expires or its controller has been gone for a while.
/// `endpoint` resolves to its WebSocket while the controller is still starting.
pub async fn serve(
    listener: TcpListener,
    token: String,
    endpoint: impl Future<Output = Result<Result<String, silicon_browser::Error>, JoinError>> + Send + 'static,
    expires_at: DateTime<Utc>,
) -> io::Result<()> {
    let path = format!("/{token}");
    let lifetime = expires_at.signed_duration_since(Utc::now()).to_std().unwrap_or_default();
    let mut expiry = std::pin::pin!(tokio::time::sleep(lifetime));
    let (found, browser) = watch::channel(None);
    let mut early = Some(tokio::spawn(async move {
        let browser = endpoint.await.ok().and_then(Result::ok).ok_or(())?;
        found.send_replace(Some(browser.clone()));
        connect(browser).await
    }));
    let mut bridges = JoinSet::new();
    loop {
        let alone = bridges.is_empty();
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                bridges.spawn(attend(stream, path.clone(), browser.clone(), early.take()));
            }
            Some(_) = bridges.join_next(), if !alone => {}
            () = tokio::time::sleep(IDLE), if alone => return Ok(()),
            () = &mut expiry => return Ok(()),
        }
    }
}

/// Bridge one controller connection. Only a caller who knows the token gets a browser.
async fn attend(
    stream: TcpStream,
    path: String,
    mut browser: watch::Receiver<Option<String>>,
    early: Option<JoinHandle<Result<Socket, ()>>>,
) -> Option<()> {
    stream.set_nodelay(true).ok()?;
    let controller = tokio::time::timeout(CONNECT, accept(stream, &path)).await.ok()??;
    let early = match early {
        Some(connection) => connection.await.ok().and_then(Result::ok),
        None => None,
    };
    let upstream = match early {
        Some(upstream) => upstream,
        None => {
            let browser = browser.wait_for(Option::is_some).await.ok()?.clone()?;
            connect(browser).await.ok()?
        }
    };
    bridge(controller, upstream).await;
    Some(())
}

async fn accept(stream: TcpStream, path: &str) -> Option<Socket> {
    let mut server = Server::new((Box::new(stream) as Box<dyn Stream>).compat());
    let request = server.receive_request().await.ok()?;
    let known = request.path() == path;
    let key = request.key();
    let response = if known {
        server::Response::Accept { key, protocol: None }
    } else {
        server::Response::Reject { status_code: 404 }
    };
    server.send_response(&response).await.ok()?;
    known.then(|| server.into_builder())
}

async fn connect(browser: String) -> Result<Socket, ()> {
    tokio::time::timeout(CONNECT, reach(&browser)).await.ok().flatten().ok_or(())
}

async fn reach(browser: &str) -> Option<Socket> {
    let url = url::Url::parse(browser).ok()?;
    let name = url.host_str()?;
    let stream = TcpStream::connect((name.trim_matches(['[', ']']), url.port_or_known_default()?)).await.ok()?;
    stream.set_nodelay(true).ok()?;
    let stream: Box<dyn Stream> = if url.scheme() == "wss" {
        // Name the TLS implementation: the process default is ambiguous when another
        // dependency brings its own.
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .ok()?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(name.to_owned()).ok()?;
        Box::new(TlsConnector::from(Arc::new(tls)).connect(name, stream).await.ok()?)
    } else {
        Box::new(stream)
    };
    let host = match url.port() {
        Some(port) => format!("{name}:{port}"),
        None => name.to_owned(),
    };
    let resource = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    };
    let mut client = Client::new(stream.compat(), &host, &resource);
    client.add_extension(Box::new(Inflate::default()));
    match client.handshake().await.ok()? {
        ServerResponse::Accepted { .. } => Some(client.into_builder()),
        _ => None,
    }
}

/// Accepts compressed messages (RFC 7692) and sends plain ones: requests are small.
#[derive(Debug)]
struct Inflate {
    agreed: bool,
    /// The message being received in fragments is compressed.
    fragmented: bool,
    /// Kept between messages, since a message may refer back to earlier ones.
    window: Decompress,
}

impl Default for Inflate {
    fn default() -> Self {
        Self { agreed: false, fragmented: false, window: Decompress::new(false) }
    }
}

impl Inflate {
    fn inflate(&mut self, compressed: &[u8]) -> io::Result<Vec<u8>> {
        let mut message = Vec::with_capacity(compressed.len().saturating_mul(4).min(MESSAGE_LIMIT));
        // Every message ends with an empty block, which the sender leaves out.
        for mut input in [compressed, &[0, 0, 0xff, 0xff]] {
            loop {
                let (read, written) = (self.window.total_in(), message.len());
                let status = self.window.decompress_vec(input, &mut message, FlushDecompress::Sync)?;
                input = &input[usize::try_from(self.window.total_in() - read).map_err(io::Error::other)?..];
                if status == Status::StreamEnd {
                    // The sender finished its stream, so the next message starts another.
                    self.window.reset(false);
                    return Ok(message);
                }
                if message.len() > MESSAGE_LIMIT {
                    return Err(io::Error::other("the message is too large"));
                }
                if message.len() == message.capacity() {
                    message.reserve(message.len().max(4096));
                } else if input.is_empty() {
                    break;
                } else if message.len() == written {
                    return Err(io::ErrorKind::InvalidData.into());
                }
            }
        }
        Ok(message)
    }
}

type Refusal = Box<dyn std::error::Error + Send + Sync>;

impl Extension for Inflate {
    fn is_enabled(&self) -> bool {
        self.agreed
    }
    fn name(&self) -> &'static str {
        "permessage-deflate"
    }
    fn params(&self) -> &[Param<'_>] {
        &[]
    }
    fn configure(&mut self, _: &[Param]) -> Result<(), Refusal> {
        // Every window size and either way of using it can be read.
        self.agreed = true;
        Ok(())
    }
    fn encode(&mut self, _: &mut Header, _: &mut Storage) -> Result<(), Refusal> {
        Ok(())
    }
    fn decode(&mut self, header: &mut Header, data: &mut Vec<u8>) -> Result<(), Refusal> {
        // Only the first fragment is marked, and the last one brings the whole message.
        let compressed = header.is_rsv1() || self.fragmented;
        self.fragmented = compressed && !header.is_fin();
        if compressed && header.is_fin() {
            *data = self.inflate(data)?;
            header.set_rsv1(false);
            header.set_payload_len(data.len());
        }
        Ok(())
    }
    fn reserved_bits(&self) -> (bool, bool, bool) {
        (true, false, false)
    }
}

/// Read messages until the connection ends. `None` is a sign of life without a message.
/// Reading is a task of its own because a message must not be abandoned halfway.
fn read(mut from: Receiver<Compat<Box<dyn Stream>>>) -> (mpsc::UnboundedReceiver<Option<String>>, JoinHandle<()>) {
    let (sender, messages) = mpsc::unbounded_channel();
    let reader = tokio::spawn(async move {
        loop {
            let mut message = Vec::new();
            let message = match from.receive(&mut message).await {
                Ok(Received::Data(Data::Text(_))) => match String::from_utf8(message) {
                    Ok(message) => Some(message),
                    Err(_) => return,
                },
                Ok(Received::Pong(_)) => None,
                // The protocol has no binary messages.
                Ok(Received::Data(Data::Binary(_)) | Received::Closed(_)) | Err(_) => return,
            };
            if sender.send(message).is_err() {
                return;
            }
        }
    });
    (messages, reader)
}

async fn say(to: &mut Sender<Compat<Box<dyn Stream>>>, message: String) -> Result<(), soketto::connection::Error> {
    to.send_text_owned(message).await?;
    to.flush().await
}

async fn bridge(mut controller: Socket, mut browser: Socket) {
    for socket in [&mut controller, &mut browser] {
        socket.set_max_message_size(MESSAGE_LIMIT);
        socket.set_max_frame_size(MESSAGE_LIMIT);
    }
    let (mut to_controller, from_controller) = controller.finish();
    let (mut to_browser, from_browser) = browser.finish();
    let (mut requests, controller_reader) = read(from_controller);
    let (mut answers, browser_reader) = read(from_browser);
    // Its error only says that one side is gone, and both are closed either way.
    let _ = relay(&mut requests, &mut to_browser, &mut answers, &mut to_controller).await;
    // Closing the controller's side tells it to reconnect instead of waiting for an answer.
    let _ = tokio::time::timeout(Duration::from_secs(1), async {
        let _ = tokio::join!(to_controller.close(), to_browser.close());
    })
    .await;
    controller_reader.abort();
    browser_reader.abort();
}

async fn relay(
    requests: &mut mpsc::UnboundedReceiver<Option<String>>,
    browser: &mut Sender<Compat<Box<dyn Stream>>>,
    answers: &mut mpsc::UnboundedReceiver<Option<String>>,
    controller: &mut Sender<Compat<Box<dyn Stream>>>,
) -> Result<(), soketto::connection::Error> {
    let mut known = Known::default();
    let mut ping = tokio::time::interval(PING);
    let mut heard = Instant::now();
    // Some clocks stop while a computer sleeps. Wall time shows that a quiet connection is old.
    let mut heard_at = SystemTime::now();
    loop {
        tokio::select! {
            request = requests.recv() => {
                let Some(request) = request else { return Ok(()) };
                let Some(request) = request else { continue };
                known.vouch = heard_at.elapsed().is_ok_and(|age| age < VOUCH);
                let (forward, answer) = known.outgoing(&request);
                if forward {
                    say(browser, request).await?;
                }
                if let Some(answer) = answer {
                    say(controller, answer).await?;
                }
            }
            answer = answers.recv() => {
                let Some(answer) = answer else { return Ok(()) };
                heard = Instant::now();
                heard_at = SystemTime::now();
                let Some(answer) = answer else { continue };
                if known.incoming(&answer) {
                    say(controller, answer).await?;
                }
                for failure in known.closed.drain(..) {
                    say(controller, failure).await?;
                }
            }
            _ = ping.tick() => {
                if heard.elapsed() > SILENCE {
                    return Ok(());
                }
                browser.send_ping(ByteSlice125::try_from(&[][..]).expect("empty")).await?;
                browser.flush().await?;
            }
        }
    }
}

/// What the relay has learned about this connection.
#[derive(Default)]
struct Known {
    /// The browser was heard moments ago, so an old answer about its health still holds.
    vouch: bool,
    version: Option<Box<RawValue>>,
    version_asked: HashSet<u64>,
    /// Features which are on, by browser session.
    enabled: HashSet<(String, String)>,
    enabling: HashMap<u64, (String, String)>,
    /// Requests answered here, whose real answers must not arrive as well.
    answered: HashSet<u64>,
    /// Requests a tab has not answered yet.
    waiting: HashMap<u64, String>,
    /// Failures for tabs which closed before they answered.
    closed: Vec<String>,
}

/// Turning these on again changes nothing, and the controller does so for every snapshot.
const FEATURES: [&str; 3] = ["DOM.enable", "Accessibility.enable", "Page.enable"];

#[derive(Deserialize)]
struct Outgoing<'a> {
    id: u64,
    #[serde(borrow)]
    method: Cow<'a, str>,
    #[serde(borrow, rename = "sessionId")]
    session: Option<Cow<'a, str>>,
    #[serde(borrow)]
    params: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Incoming<'a> {
    id: Option<u64>,
    #[serde(borrow)]
    method: Option<Cow<'a, str>>,
    #[serde(borrow)]
    params: Option<&'a RawValue>,
    #[serde(borrow)]
    result: Option<&'a RawValue>,
    error: Option<IgnoredAny>,
}

impl Known {
    /// Whether to send a request on, and the answer to give now if there is one.
    fn outgoing(&mut self, text: &str) -> (bool, Option<String>) {
        let Ok(request) = serde_json::from_str::<Outgoing>(text) else { return (true, None) };
        let session = request.session.as_deref().unwrap_or_default();
        let answer = |result: &str| {
            let mut answer = format!("{{\"id\":{},\"result\":{result}", request.id);
            if let Some(session) = &request.session {
                answer.push_str(",\"sessionId\":");
                answer.push_str(&serde_json::Value::from(session.as_ref()).to_string());
            }
            answer.push('}');
            Some(answer)
        };
        let empty = request.params.is_none_or(|params| params.get().trim() == "{}");
        match request.method.as_ref() {
            "Browser.getVersion" if session.is_empty() => {
                if self.vouch
                    && let Some(version) = &self.version
                {
                    return (false, answer(version.get()));
                }
                self.version_asked.insert(request.id);
            }
            method if empty && FEATURES.contains(&method) => {
                let feature = (session.to_owned(), method.to_owned());
                if self.enabled.contains(&feature) {
                    return (false, answer("{}"));
                }
                self.enabling.insert(request.id, feature);
            }
            method if method.ends_with(".disable") => {
                let enable = method.replace(".disable", ".enable");
                let feature = (session.to_owned(), enable);
                self.enabled.remove(&feature);
                self.enabling.retain(|_, enabling| *enabling != feature);
            }
            "Input.dispatchMouseEvent" => {
                #[derive(Deserialize)]
                struct Mouse<'a> {
                    #[serde(borrow, rename = "type")]
                    kind: Cow<'a, str>,
                }
                // The browser handles these in the order they arrive. Its answer to the
                // release, which always follows, still says when the click is done.
                let mouse = request.params.and_then(|params| serde_json::from_str::<Mouse>(params.get()).ok());
                if mouse.is_some_and(|mouse| matches!(mouse.kind.as_ref(), "mouseMoved" | "mousePressed")) {
                    self.answered.insert(request.id);
                    return (true, answer("{}"));
                }
            }
            _ => {}
        }
        if !session.is_empty() {
            self.waiting.insert(request.id, session.to_owned());
        }
        (true, None)
    }

    /// Whether the controller should see this message.
    fn incoming(&mut self, text: &str) -> bool {
        let Ok(message) = serde_json::from_str::<Incoming>(text) else { return true };
        if let Some(id) = message.id {
            if self.answered.remove(&id) {
                return false;
            }
            self.waiting.remove(&id);
            if self.version_asked.remove(&id) && message.error.is_none() {
                self.version = message.result.map(ToOwned::to_owned);
            }
            if let Some(feature) = self.enabling.remove(&id)
                && message.error.is_none()
            {
                self.enabled.insert(feature);
            }
        } else if message.method.as_deref() == Some("Target.detachedFromTarget") {
            #[derive(Deserialize)]
            struct Detached<'a> {
                #[serde(borrow, rename = "sessionId")]
                session: Cow<'a, str>,
            }
            if let Some(gone) = message.params.and_then(|params| serde_json::from_str::<Detached>(params.get()).ok()) {
                self.enabled.retain(|(session, _)| *session != gone.session);
                let closed = &mut self.closed;
                self.waiting.retain(|id, session| {
                    if *session != gone.session {
                        return true;
                    }
                    let error = serde_json::json!({ "code": -32000, "message": "Target closed" });
                    closed.push(serde_json::json!({ "id": id, "error": error, "sessionId": session }).to_string());
                    false
                });
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "relay_tests.rs"]
mod tests;
