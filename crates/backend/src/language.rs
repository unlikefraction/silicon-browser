//! Keeps every page of a remote browser in its session's language.
//!
//! The browser provider picks the language from the exit location and offers no
//! setting for it, so a browser in Germany asks every website for German. The
//! only place to change that is the browser itself. A keeper holds one control
//! connection for the life of a session and gives each new tab, frame and
//! worker the session's language before it loads anything.
//!
//! Google ignores that setting and answers in the language of the address, so
//! its own pages also get the `hl` parameter Google provides for this.
//!
//! A keeper reads no page content: it learns that targets exist, and the address
//! of a Google page being opened. If its connection drops, pages carry on in the
//! location's language until it returns.
//!
//! Only one copy of the server keeps a session's language. It says so in the database with a claim
//! which it renews every few seconds, so another copy takes over when this one is gone.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures_util::{SinkExt as _, StreamExt as _};
use reqwest::header::{CONNECTION, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, SEC_WEBSOCKET_VERSION, UPGRADE};
use serde::Deserialize;
use serde_json::{Value, json};
use silicon_browser_shared::PageLanguage;
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio::time::{Instant, timeout};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::client::generate_key;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;
use url::Url;

use crate::store::Store;
use crate::url_policy::has_forbidden_host;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const PING_INTERVAL: Duration = Duration::from_secs(20);
const SILENCE_LIMIT: Duration = Duration::from_secs(50);
const FIRST_RETRY: Duration = Duration::from_millis(250);
const LAST_RETRY: Duration = Duration::from_secs(10);
const DISCOVERY_LIMIT: usize = 64 * 1024;
/// How long a session stays with a copy which says nothing any more.
const LEASE: Duration = Duration::from_secs(12);
/// Three tries fit into one claim.
pub(crate) const RENEW_EVERY: Duration = Duration::from_secs(4);
/// Without a renewed claim, a copy lets go before another one may take over.
const LET_GO_AFTER: Duration = Duration::from_secs(9);
const ANSWER_LIMIT: Duration = Duration::from_secs(3);
/// How often to ask whether the pages of a session kept elsewhere are ready.
const LOOK_EVERY: Duration = Duration::from_millis(150);

type Socket = WebSocketStream<reqwest::Upgraded>;

/// A live browser and the language its pages should use.
#[derive(Clone)]
pub struct LanguageTarget {
    pub session_id: String,
    pub cdp_url: String,
    pub language: PageLanguage,
    pub expires_at: DateTime<Utc>,
}

/// Browsers without a foreign exit already ask for US English.
pub fn needs_keeper(language: &PageLanguage, location: Option<&str>) -> bool {
    match language.tag() {
        None => false,
        Some(tag) => tag != "en-US" || location.is_some_and(|code| !code.eq_ignore_ascii_case("us")),
    }
}

/// One keeper per live session, shared by every request handler and, through the store, by every copy.
#[derive(Clone)]
pub struct LanguageKeepers {
    http: reqwest::Client,
    keepers: Arc<Mutex<HashMap<String, Keeper>>>,
    allow_loopback: bool,
    /// Without it, this is the only copy.
    store: Option<Store>,
    renewed: Arc<Mutex<Instant>>,
    leaving: Arc<AtomicBool>,
}

struct Keeper {
    ready: watch::Receiver<bool>,
    task: AbortHandle,
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl LanguageKeepers {
    pub fn new() -> Result<Self, String> {
        // WebSocket upgrades exist only in HTTP/1.1.
        let http = reqwest::Client::builder()
            .http1_only()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| "could not create the page language client")?;
        Ok(Self {
            http,
            keepers: Arc::default(),
            allow_loopback: false,
            store: None,
            renewed: Arc::new(Mutex::new(Instant::now())),
            leaving: Arc::default(),
        })
    }

    /// Share the work with every copy of the server which uses the same database.
    pub fn with_store(mut self, store: Store) -> Self {
        self.store = Some(store);
        self
    }

    #[cfg(test)]
    pub(crate) fn for_loopback() -> Self {
        Self { allow_loopback: true, ..Self::new().unwrap() }
    }

    /// Start keeping a session's language, unless a keeper is already running here or in another copy.
    pub async fn keep(&self, target: LanguageTarget) {
        let Some(languages) = target.language.preferences() else { return };
        if self.keeps(&target.session_id) {
            return;
        }
        if let Some(store) = &self.store {
            let session_id = &target.session_id;
            let claimed = if self.leaving.load(Ordering::SeqCst) {
                store.offer_language(session_id).await.map(|()| false)
            } else {
                store.claim_language(session_id, LEASE).await
            };
            match claimed {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    tracing::warn!(%session_id, %error, "could not claim a page language; the next look tries again");
                    return;
                }
            }
            if self.leaving.load(Ordering::SeqCst) {
                self.leave().await;
                return;
            }
        }
        self.start(target, languages);
    }

    fn keeps(&self, session_id: &str) -> bool {
        self.lock().get(session_id).is_some_and(|keeper| !keeper.task.is_finished())
    }

    fn start(&self, target: LanguageTarget, languages: Vec<String>) {
        let mut keepers = self.lock();
        if keepers.get(&target.session_id).is_some_and(|keeper| !keeper.task.is_finished()) {
            return;
        }
        let (ready, observed) = watch::channel(false);
        let keeping = keep_language(self.http.clone(), target.clone(), languages, ready, self.allow_loopback);
        let telling = tell_others(self.store.clone(), target.session_id.clone(), observed.clone());
        let task = tokio::spawn(async move {
            tokio::select! {
                () = keeping => {}
                () = telling => {}
            }
        });
        keepers.insert(target.session_id, Keeper { ready: observed, task: task.abort_handle() });
    }

    /// Wait until open pages have the language, so the first page a caller opens is already right.
    /// A browser is always more useful than a perfect language, so this gives up after `limit`.
    pub async fn ready(&self, session_id: &str, limit: Duration) {
        let here = self.lock().get(session_id).map(|keeper| keeper.ready.clone());
        let confirmed = match (here, &self.store) {
            (Some(mut ready), _) => timeout(limit, ready.wait_for(|ready| *ready)).await.is_ok(),
            (None, Some(store)) => timeout(limit, ready_elsewhere(store, session_id)).await.is_ok(),
            (None, None) => return,
        };
        if !confirmed {
            tracing::warn!(%session_id, "page language was not confirmed in time; continuing without it");
        }
    }

    /// The session is over, for every copy.
    pub async fn stop(&self, session_id: &str) {
        self.drop_keeper(session_id);
        self.forget(&[session_id.to_owned()]).await;
    }

    /// Another copy has seen the end of this session.
    pub fn drop_keeper(&self, session_id: &str) {
        self.lock().remove(session_id);
    }

    async fn forget(&self, sessions: &[String]) {
        if let Some(store) = &self.store
            && !sessions.is_empty()
            && let Err(error) = store.forget_languages(sessions).await
        {
            tracing::warn!(%error, "could not tell the other copies that sessions are over");
        }
    }

    /// Match running keepers to live sessions, and take over sessions which no copy keeps any more.
    pub async fn reconcile(&self, targets: Vec<LanguageTarget>) {
        let live: HashSet<&str> = targets.iter().map(|target| target.session_id.as_str()).collect();
        let over: Vec<String> = {
            let mut keepers = self.lock();
            let over: Vec<String> = keepers.keys().filter(|id| !live.contains(id.as_str())).cloned().collect();
            keepers.retain(|session_id, _| live.contains(session_id.as_str()));
            over
        };
        self.forget(&over).await;
        if self.leaving.load(Ordering::SeqCst) {
            return;
        }
        let waiting: Vec<_> = targets.into_iter().filter(|target| !self.keeps(&target.session_id)).collect();
        let elsewhere = match &self.store {
            Some(store) if !waiting.is_empty() => match store.languages_kept_elsewhere().await {
                Ok(elsewhere) => elsewhere,
                Err(error) => {
                    tracing::warn!(%error, "could not see which page languages other copies keep");
                    return;
                }
            },
            _ => HashSet::new(),
        };
        for target in waiting {
            if !elsewhere.contains(&target.session_id) {
                self.keep(target).await;
            }
        }
    }

    /// Keep the claims alive. Call it every [`RENEW_EVERY`].
    pub async fn renew(&self) {
        let Some(store) = &self.store else { return };
        // Only sessions kept before the question are judged by its answer: a claim made meanwhile is not in it.
        let mut kept = Vec::new();
        let mut ready = Vec::new();
        for (session_id, keeper) in self.lock().iter() {
            kept.push(session_id.clone());
            if *keeper.ready.borrow() {
                ready.push(session_id.clone());
            }
        }
        if kept.is_empty() {
            *self.renewed.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
            return;
        }
        let asked = Instant::now();
        match timeout(ANSWER_LIMIT, store.renew_languages(&ready, LEASE)).await {
            Ok(Ok(held)) => {
                *self.renewed.lock().unwrap_or_else(PoisonError::into_inner) = asked;
                self.lock().retain(|session_id, _| held.contains(session_id) || !kept.contains(session_id));
            }
            _ => {
                let renewed = *self.renewed.lock().unwrap_or_else(PoisonError::into_inner);
                if renewed.elapsed() + RENEW_EVERY > LET_GO_AFTER {
                    tracing::warn!("page languages could not be claimed again; another copy may keep them now");
                    self.lock().clear();
                }
            }
        }
    }

    /// This copy is going away: let go of everything, and tell the others at once.
    pub async fn leave(&self) {
        self.leaving.store(true, Ordering::SeqCst);
        self.lock().clear();
        if let Some(store) = &self.store
            && let Err(error) = store.release_languages().await
        {
            tracing::warn!(%error, "could not hand over page languages; other copies notice within seconds");
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Keeper>> {
        self.keepers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.lock().values().filter(|keeper| !keeper.task.is_finished()).count()
    }
}

/// Let callers of every copy see when the pages of a session are ready.
async fn tell_others(store: Option<Store>, session_id: String, mut ready: watch::Receiver<bool>) {
    let Some(store) = store else { return std::future::pending().await };
    while ready.changed().await.is_ok() {
        let is_ready = *ready.borrow_and_update();
        // The next renewal says it again.
        if let Err(error) = store.mark_language(&session_id, is_ready).await {
            tracing::warn!(%session_id, %error, "could not note the state of a page language");
        }
    }
    std::future::pending().await
}

/// Returns when the pages are ready, or when no copy has to keep a language for them.
async fn ready_elsewhere(store: &Store, session_id: &str) {
    loop {
        match store.language_ready(session_id).await {
            Ok(Some(false)) => tokio::time::sleep(LOOK_EVERY).await,
            Ok(Some(true) | None) => return,
            Err(error) => {
                tracing::warn!(%session_id, %error, "could not see whether a page language is ready");
                return;
            }
        }
    }
}

async fn keep_language(
    http: reqwest::Client,
    target: LanguageTarget,
    languages: Vec<String>,
    ready: watch::Sender<bool>,
    allow_loopback: bool,
) {
    let mut retry = FIRST_RETRY;
    while target.expires_at > Utc::now() {
        let reason = match timeout(CONNECT_TIMEOUT, connect(&http, &target.cdp_url, allow_loopback)).await {
            Ok(Ok(socket)) => {
                let reason = hold(socket, &languages, &ready).await;
                if ready.send_replace(false) {
                    retry = FIRST_RETRY;
                }
                reason
            }
            Ok(Err(reason)) => reason,
            Err(_) => "connecting took too long",
        };
        // Reasons are fixed text: the endpoint is a secret capability and must never reach a log.
        tracing::debug!(session_id = %target.session_id, reason, "page language connection closed");
        tokio::time::sleep(retry).await;
        retry = (retry * 2).min(LAST_RETRY);
    }
}

#[derive(Deserialize)]
struct Discovery {
    #[serde(rename = "webSocketDebuggerUrl")]
    websocket: String,
}

async fn connect(http: &reqwest::Client, cdp_url: &str, allow_loopback: bool) -> Result<Socket, &'static str> {
    let endpoint = endpoint(cdp_url, allow_loopback)?;
    let websocket = if matches!(endpoint.scheme(), "https" | "http") {
        let mut discovery = endpoint.clone();
        discovery.set_path(&format!("{}/json/version", endpoint.path().trim_end_matches('/')));
        let mut response = http.get(discovery).send().await.map_err(|_| "browser discovery failed")?;
        if !response.status().is_success() {
            return Err("browser discovery was refused");
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "browser discovery failed")? {
            body.extend_from_slice(&chunk);
            if body.len() > DISCOVERY_LIMIT {
                return Err("browser discovery was too large");
            }
        }
        let found: Discovery = serde_json::from_slice(&body).map_err(|_| "browser discovery was invalid")?;
        let found = self::endpoint(&found.websocket, allow_loopback)?;
        if !matches!(found.scheme(), "wss" | "ws") {
            return Err("browser discovery was invalid");
        }
        found
    } else {
        endpoint
    };
    // The HTTP client performs the upgrade, so one TLS stack serves every outbound connection.
    let mut url = websocket.to_string();
    url.replace_range(..2, "http");
    let key = generate_key();
    let response = http
        .get(url)
        .header(CONNECTION, "Upgrade")
        .header(UPGRADE, "websocket")
        .header(SEC_WEBSOCKET_VERSION, "13")
        .header(SEC_WEBSOCKET_KEY, &key)
        .send()
        .await
        .map_err(|_| "browser connection failed")?;
    let accepted =
        response.headers().get(SEC_WEBSOCKET_ACCEPT).is_some_and(|value| value == &derive_accept_key(key.as_bytes()));
    if response.status() != reqwest::StatusCode::SWITCHING_PROTOCOLS || !accepted {
        return Err("browser refused the connection");
    }
    let stream = response.upgrade().await.map_err(|_| "browser connection failed")?;
    Ok(WebSocketStream::from_raw_socket(stream, Role::Client, None).await)
}

fn endpoint(value: &str, allow_loopback: bool) -> Result<Url, &'static str> {
    let url = Url::parse(value).map_err(|_| "browser endpoint is invalid")?;
    let secure = matches!(url.scheme(), "wss" | "https") && !has_forbidden_host(&url);
    if secure || (allow_loopback && url.host_str() == Some("127.0.0.1")) {
        Ok(url)
    } else {
        Err("browser endpoint is not allowed")
    }
}

/// Follow the browser's targets until the connection ends, and return why it ended.
async fn hold(mut socket: Socket, languages: &[String], ready: &watch::Sender<bool>) -> &'static str {
    let mut commands = Commands { next: 0, languages };
    // Pages which are already open are reported before this command is acknowledged,
    // so an empty set afterwards means that every one of them has the language.
    let (first, message) = commands.auto_attach(None);
    let mut waiting = HashSet::from([first]);
    if socket.send(message).await.is_err() {
        return "browser connection closed";
    }
    let mut ping = tokio::time::interval_at(Instant::now() + PING_INTERVAL, PING_INTERVAL);
    let mut heard = Instant::now();
    loop {
        let message = tokio::select! {
            message = socket.next() => message,
            _ = ping.tick() => {
                if heard.elapsed() > SILENCE_LIMIT {
                    return "browser stopped answering";
                }
                if socket.send(Message::Ping(Vec::new().into())).await.is_err() {
                    return "browser connection closed";
                }
                continue;
            }
        };
        let text = match message {
            Some(Ok(Message::Text(text))) => text,
            Some(Ok(Message::Close(_)) | Err(_)) | None => return "browser connection closed",
            Some(Ok(_)) => {
                heard = Instant::now();
                continue;
            }
        };
        heard = Instant::now();
        let Ok(event) = serde_json::from_str::<Event>(&text) else { continue };
        if let Some(id) = event.id {
            waiting.remove(&id);
        } else if event.method.as_deref() == Some("Target.attachedToTarget")
            && let Some(session) = event.params.get("sessionId").and_then(Value::as_str)
        {
            let page = event.params.pointer("/targetInfo/type").and_then(Value::as_str) == Some("page");
            for (id, message) in commands.apply(session, page) {
                if !*ready.borrow() {
                    waiting.insert(id);
                }
                if socket.feed(message).await.is_err() {
                    return "browser connection closed";
                }
            }
            if socket.flush().await.is_err() {
                return "browser connection closed";
            }
        } else if event.method.as_deref() == Some("Fetch.requestPaused") {
            // This page is waiting for an answer, so every such event must get one.
            let Some((_, message)) = commands.google(&event) else { continue };
            if socket.send(message).await.is_err() {
                return "browser connection closed";
            }
        }
        if waiting.is_empty() && !*ready.borrow() {
            ready.send_replace(true);
        }
    }
}

/// Google's home and results pages. Nothing else is ever held.
const GOOGLE_PAGES: [&str; 3] = ["https://www.google.*/", "https://www.google.*/?*", "https://www.google.*/search?*"];

fn google_in(address: &str, language: &str) -> Option<String> {
    let mut url = Url::parse(address).ok()?;
    let country = url.host_str()?.strip_prefix("www.google.")?;
    // Google's own domains end in one or two short labels: com, de, co.uk, com.br.
    let google = country.split('.').count() <= 2 && country.split('.').all(|label| (2..=3).contains(&label.len()));
    if !google || !matches!(url.path(), "/" | "/search") || url.query_pairs().any(|(name, _)| name == "hl") {
        return None;
    }
    // Google names most languages without a region: en, not en-US.
    let base = language.split('-').next().unwrap_or(language);
    url.query_pairs_mut().append_pair("hl", if matches!(base, "zh" | "pt") { language } else { base });
    Some(url.into())
}

#[derive(Deserialize)]
struct Event {
    id: Option<u64>,
    method: Option<String>,
    #[serde(default)]
    params: Value,
    #[serde(rename = "sessionId")]
    session: Option<String>,
}

struct Commands<'a> {
    next: u64,
    languages: &'a [String],
}

impl Commands<'_> {
    /// Everything one new target needs, in order. The target was paused when it
    /// was created, so its first request already carries the language. Answers
    /// are not awaited: a worker without a locale setting must still be resumed.
    fn apply(&mut self, session: &str, page: bool) -> Vec<(u64, Message)> {
        let session = Some(session);
        let mut commands = vec![
            self.auto_attach(session),
            // An empty user agent keeps the browser's own, along with its client hints.
            self.command(
                session,
                "Emulation.setUserAgentOverride",
                json!({ "userAgent": "", "acceptLanguage": self.languages.join(",") }),
            ),
            self.command(session, "Emulation.setLocaleOverride", json!({ "locale": self.languages[0] })),
        ];
        if page {
            let patterns = GOOGLE_PAGES.map(|page| json!({ "urlPattern": page, "resourceType": "Document" }));
            commands.push(self.command(session, "Fetch.enable", json!({ "patterns": patterns })));
        }
        commands.push(self.command(session, "Runtime.runIfWaitingForDebugger", json!({})));
        commands
    }

    /// Let a held Google page continue, naming the language unless its address already does.
    /// The page still sees the address it asked for.
    fn google(&mut self, event: &Event) -> Option<(u64, Message)> {
        let request = event.params.get("requestId")?;
        let mut params = json!({ "requestId": request });
        let address = event.params.pointer("/request/url").and_then(Value::as_str).unwrap_or_default();
        if event.params.pointer("/request/method").and_then(Value::as_str) == Some("GET")
            && let Some(address) = google_in(address, &self.languages[0])
        {
            params["url"] = address.into();
        }
        Some(self.command(event.session.as_deref(), "Fetch.continueRequest", params))
    }

    fn auto_attach(&mut self, session: Option<&str>) -> (u64, Message) {
        self.command(
            session,
            "Target.setAutoAttach",
            json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true }),
        )
    }

    fn command(&mut self, session: Option<&str>, method: &str, params: Value) -> (u64, Message) {
        self.next += 1;
        let mut command = json!({ "id": self.next, "method": method, "params": params });
        if let Some(session) = session {
            command["sessionId"] = session.into();
        }
        (self.next, Message::text(command.to_string()))
    }
}

#[cfg(test)]
#[path = "language_tests.rs"]
mod tests;
