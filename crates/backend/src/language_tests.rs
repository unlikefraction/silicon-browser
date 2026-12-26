use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::accept_async;

use super::*;

type Remote = WebSocketStream<TcpStream>;

fn target(cdp_url: &str, language: &str) -> LanguageTarget {
    LanguageTarget {
        session_id: "session".into(),
        cdp_url: cdp_url.into(),
        language: language.parse().unwrap(),
        expires_at: Utc::now() + chrono::Duration::minutes(5),
    }
}

/// A browser which hands each control connection to the test.
async fn browser() -> (String, mpsc::UnboundedReceiver<Remote>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/devtools/browser/id?token=secret", listener.local_addr().unwrap());
    let (sender, connections) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            if let Ok(socket) = accept_async(stream).await
                && sender.send(socket).is_err()
            {
                break;
            }
        }
    });
    (url, connections)
}

async fn command(remote: &mut Remote) -> Value {
    loop {
        match timeout(Duration::from_secs(5), remote.next()).await.expect("the keeper should send a command") {
            Some(Ok(Message::Text(text))) => return serde_json::from_str(&text).unwrap(),
            Some(Ok(_)) => {}
            other => panic!("the keeper closed the connection: {other:?}"),
        }
    }
}

async fn say(remote: &mut Remote, value: Value) {
    remote.send(Message::text(value.to_string())).await.unwrap();
}

async fn attach(remote: &mut Remote, session: &str, kind: &str) -> Vec<Value> {
    say(
        remote,
        json!({ "method": "Target.attachedToTarget", "params": {
            "sessionId": session, "targetInfo": { "type": kind }, "waitingForDebugger": true
        }}),
    )
    .await;
    let mut commands = Vec::new();
    loop {
        let next = command(remote).await;
        assert_eq!(next["sessionId"], session);
        let last = next["method"] == "Runtime.runIfWaitingForDebugger";
        commands.push(next);
        if last {
            return commands;
        }
    }
}

fn methods(commands: &[Value]) -> Vec<&str> {
    commands.iter().map(|command| command["method"].as_str().unwrap()).collect()
}

fn is_ready(keepers: &LanguageKeepers) -> bool {
    *keepers.lock()["session"].ready.borrow()
}

#[tokio::test]
async fn every_target_gets_the_language_before_it_is_released() {
    let (url, mut connections) = browser().await;
    let keepers = LanguageKeepers::for_loopback();
    keepers.keep(target(&url, "en-US")).await;
    keepers.keep(target(&url, "en-US")).await;
    let mut remote = connections.recv().await.unwrap();

    let discover = command(&mut remote).await;
    assert_eq!(discover["method"], "Target.setAutoAttach");
    assert_eq!(discover["params"], json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true }));
    assert!(discover.get("sessionId").is_none());

    let page = attach(&mut remote, "page", "page").await;
    assert_eq!(
        methods(&page),
        [
            "Target.setAutoAttach",
            "Emulation.setUserAgentOverride",
            "Emulation.setLocaleOverride",
            "Fetch.enable",
            "Runtime.runIfWaitingForDebugger"
        ]
    );
    // An empty user agent leaves the browser's own identity and client hints alone.
    assert_eq!(page[1]["params"], json!({ "userAgent": "", "acceptLanguage": "en-US,en" }));
    assert_eq!(page[2]["params"], json!({ "locale": "en-US" }));

    // Callers wait for the pages which were already open, including commands they refuse.
    say(&mut remote, json!({ "id": discover["id"], "result": {} })).await;
    for answered in &page[..4] {
        say(&mut remote, json!({ "id": answered["id"], "error": { "message": "refused" } })).await;
    }
    keepers.ready("session", Duration::from_millis(50)).await;
    assert!(!is_ready(&keepers));
    say(&mut remote, json!({ "id": page[4]["id"], "result": {} })).await;
    keepers.ready("session", Duration::from_secs(5)).await;
    assert!(is_ready(&keepers));

    let worker = attach(&mut remote, "worker", "worker").await;
    assert!(!methods(&worker).contains(&"Fetch.enable"));
    assert!(is_ready(&keepers), "later targets never make a caller wait");

    assert_eq!(keepers.count(), 1);
    assert!(connections.try_recv().is_err(), "a session has one keeper");
    keepers.stop("session").await;
    assert!(timeout(Duration::from_secs(5), remote.next()).await.unwrap().is_none_or(|end| end.is_err()));
}

#[tokio::test]
async fn a_dropped_connection_is_restored() {
    let (url, mut connections) = browser().await;
    let keepers = LanguageKeepers::for_loopback();
    keepers.keep(target(&url, "ja")).await;
    for _ in 0..2 {
        let mut remote = timeout(Duration::from_secs(5), connections.recv()).await.unwrap().unwrap();
        let discover = command(&mut remote).await;
        say(&mut remote, json!({ "id": discover["id"], "result": {} })).await;
        keepers.ready("session", Duration::from_secs(5)).await;
        let page = attach(&mut remote, "page", "page").await;
        assert_eq!(page[1]["params"]["acceptLanguage"], "ja,en-US,en");
    }
}

#[tokio::test]
async fn held_google_pages_always_continue() {
    let (url, mut connections) = browser().await;
    let keepers = LanguageKeepers::for_loopback();
    keepers.keep(target(&url, "en-US")).await;
    let mut remote = connections.recv().await.unwrap();
    command(&mut remote).await;
    for (method, address, expected) in [
        ("GET", "https://www.google.com/search?q=a%20b", Some("https://www.google.com/search?q=a%20b&hl=en")),
        ("GET", "https://www.google.com/?hl=de", None),
        ("POST", "https://www.google.com/search?q=a", None),
        ("GET", "https://www.google.evil.example/", None),
    ] {
        say(
            &mut remote,
            json!({ "method": "Fetch.requestPaused", "sessionId": "page", "params": {
                "requestId": "held", "request": { "method": method, "url": address }
            }}),
        )
        .await;
        let answer = command(&mut remote).await;
        assert_eq!((&answer["method"], &answer["sessionId"]), (&json!("Fetch.continueRequest"), &json!("page")));
        assert_eq!(answer["params"]["requestId"], "held");
        assert_eq!(answer["params"].get("url").and_then(Value::as_str), expected, "{method} {address}");
    }
}

#[tokio::test]
async fn reconciling_follows_live_sessions() {
    let (url, mut connections) = browser().await;
    let keepers = LanguageKeepers::for_loopback();
    keepers.reconcile(vec![target(&url, "en-US")]).await;
    let _remote = connections.recv().await.unwrap();
    keepers.reconcile(vec![target(&url, "en-US")]).await;
    assert_eq!(keepers.count(), 1);
    keepers.reconcile(Vec::new()).await;
    assert_eq!(keepers.count(), 0);
}

#[tokio::test]
async fn waiting_is_bounded_when_the_browser_is_unreachable() {
    let keepers = LanguageKeepers::for_loopback();
    keepers.ready("missing", Duration::from_secs(60)).await;
    keepers.keep(target("ws://127.0.0.1:9/", "en-US")).await;
    let started = Instant::now();
    keepers.ready("session", Duration::from_millis(100)).await;
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn discovery_may_not_redirect_a_keeper_to_a_private_address() {
    let http = LanguageKeepers::new().unwrap().http;
    for url in
        ["ws://remote.example/", "wss://127.0.0.1/", "https://169.254.169.254/", "https://localhost/", "nonsense"]
    {
        assert!(endpoint(url, false).is_err(), "{url}");
        assert!(connect(&http, url, false).await.is_err(), "{url}");
    }
    assert!(endpoint("wss://browser.example/devtools?token=secret", false).is_ok());
}

#[test]
fn only_browsers_that_would_choose_another_language_need_a_keeper() {
    let language = |value: &str| value.parse::<PageLanguage>().unwrap();
    assert!(needs_keeper(&PageLanguage::default(), Some("de")));
    assert!(!needs_keeper(&PageLanguage::default(), Some("us")));
    assert!(!needs_keeper(&PageLanguage::default(), None));
    assert!(needs_keeper(&language("fr-FR"), None));
    assert!(!needs_keeper(&PageLanguage::from_location(), Some("de")));
}

#[test]
fn google_is_recognised_by_its_own_domains_only() {
    assert_eq!(google_in("https://www.google.co.uk/", "en-US").as_deref(), Some("https://www.google.co.uk/?hl=en"));
    assert_eq!(
        google_in("https://www.google.com.br/", "pt-BR").as_deref(),
        Some("https://www.google.com.br/?hl=pt-BR")
    );
    for address in [
        "https://www.google.com/maps",
        "https://www.google.com.attacker.example/",
        "https://google.com/",
        "https://www.google.example.com/search?q=a",
    ] {
        assert_eq!(google_in(address, "en-US"), None, "{address}");
    }
}

/// Two copies of the server with one database.
async fn two_copies() -> (Store, LanguageKeepers, LanguageKeepers) {
    let store = Store::for_test().await;
    let two = LanguageKeepers::for_loopback().with_store(store.second_copy().await);
    (store.clone(), LanguageKeepers::for_loopback().with_store(store), two)
}

#[tokio::test]
async fn one_copy_keeps_a_language_and_another_takes_over_when_it_leaves() {
    let (url, mut connections) = browser().await;
    let (store, one, two) = two_copies().await;
    one.keep(target(&url, "ja")).await;
    let mut remote = connections.recv().await.unwrap();
    two.keep(target(&url, "ja")).await;
    two.reconcile(vec![target(&url, "ja")]).await;
    assert_eq!((one.count(), two.count()), (1, 0));

    // Callers of the other copy wait for the same pages.
    let waiting = {
        let two = two.clone();
        tokio::spawn(async move {
            let started = Instant::now();
            two.ready("session", Duration::from_secs(10)).await;
            started.elapsed()
        })
    };
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!waiting.is_finished());
    let discover = command(&mut remote).await;
    say(&mut remote, json!({ "id": discover["id"], "result": {} })).await;
    let waited = timeout(Duration::from_secs(5), waiting).await.unwrap().unwrap();
    assert!(waited >= Duration::from_millis(400));
    one.renew().await;
    assert_eq!((one.count(), store.language_ready("session").await.unwrap()), (1, Some(true)));

    // On its way out, the first copy lets go at once and keeps nothing new.
    one.leave().await;
    assert_eq!(store.language_ready("session").await.unwrap(), Some(false), "nobody has set the language again yet");
    one.keep(target(&url, "ja")).await;
    assert_eq!(one.count(), 0);
    two.reconcile(vec![target(&url, "ja")]).await;
    assert_eq!(two.count(), 1);
    let mut remote = timeout(Duration::from_secs(5), connections.recv()).await.unwrap().unwrap();
    command(&mut remote).await;

    // The end of a session is the end for every copy.
    two.stop("session").await;
    assert_eq!((two.count(), store.language_ready("session").await.unwrap()), (0, None));
}

#[tokio::test]
async fn a_copy_which_goes_silent_loses_its_sessions() {
    let (url, mut connections) = browser().await;
    let (store, one, two) = two_copies().await;
    one.keep(target(&url, "ja")).await;
    let _remote = connections.recv().await.unwrap();
    // As if it had renewed nothing for a while.
    sqlx::query("UPDATE language_keepers SET lease_until = clock_timestamp() - INTERVAL '1 second'")
        .execute(store.pool())
        .await
        .unwrap();
    two.reconcile(vec![target(&url, "ja")]).await;
    assert_eq!(two.count(), 1);
    one.renew().await;
    assert_eq!(one.count(), 0, "it notices that another copy has taken over");
    two.renew().await;
    assert_eq!(two.count(), 1);
}

#[tokio::test]
async fn a_copy_without_a_database_lets_go_before_others_take_over() {
    let (url, mut connections) = browser().await;
    let (store, one, _two) = two_copies().await;
    one.keep(target(&url, "ja")).await;
    let _remote = connections.recv().await.unwrap();
    store.pool().close().await;
    one.renew().await;
    assert_eq!(one.count(), 1, "one failure is no reason yet");
    *one.renewed.lock().unwrap() = Instant::now() - (LET_GO_AFTER - RENEW_EVERY + Duration::from_millis(1));
    one.renew().await;
    assert_eq!(one.count(), 0);
}
