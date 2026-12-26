// Two copies of the server on one database.

use super::*;
use crate::copies::{Message, listen};

impl Fixture {
    /// Another copy of the server: the same database and providers, nothing else in common.
    async fn second_copy(&self) -> Self {
        let store = self.store.second_copy().await;
        let state = AppState::new(
            "https://browser.example",
            store.clone(),
            SecretBox::new(&[7; 32]),
            Arc::new(self.identity.clone()),
            self.browser.clone(),
            None,
        )
        .unwrap();
        Self {
            app: router(state.clone()),
            identity: self.identity.clone(),
            browser: self.browser.clone(),
            store,
            state,
        }
    }
}

async fn end(fixture: &Fixture, session_id: &str) -> (StatusCode, Value) {
    let (status, _, body) = request(
        &fixture.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/end"),
        Some(("oat_owner", "browser")),
        Some(json!({ "note": "done" })),
    )
    .await;
    (status, serde_json::from_slice(&body).unwrap())
}

fn incognito(name: &str) -> SessionCreate {
    SessionCreate::incognito(name, "two copies", silicon_browser_shared::SessionTtl::Minutes15)
}

pub(super) async fn wait_until(what: &str, mut done: impl AsyncFnMut() -> bool) {
    let started = tokio::time::Instant::now();
    while !done().await {
        assert!(started.elapsed() < Duration::from_secs(20), "{what} did not happen");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_expired_session_is_stopped_by_exactly_one_copy() {
    let one = fixture().await;
    let two = one.second_copy().await;
    for number in 0..20 {
        seed_expired_incognito(&one, &format!("shared-{number}")).await;
    }
    let (first, second) = tokio::join!(one.state.reap_expired_sessions_once(), two.state.reap_expired_sessions_once());
    assert_eq!(first.unwrap() + second.unwrap(), 20);
    let mut stopped = one.browser.stopped();
    stopped.sort();
    let all = stopped.len();
    stopped.dedup();
    assert_eq!((all, stopped.len()), (20, 20), "no browser is stopped twice");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_recording_is_claimed_by_one_copy() {
    let one = fixture().await;
    let two = one.second_copy().await;
    let now = Utc::now();
    for number in 0..10 {
        seed_pending_recording_resolution(&one, &format!("shared-{number}"), now - TimeDelta::minutes(1)).await;
    }
    let mut claims = tokio::task::JoinSet::new();
    for number in 0..10 {
        let store = if number % 2 == 0 { one.store.clone() } else { two.store.clone() };
        claims.spawn(async move {
            store.claim_recording_source_resolutions(now, now + TimeDelta::minutes(5), 3).await.unwrap()
        });
    }
    let mut claimed: Vec<String> =
        claims.join_all().await.into_iter().flatten().map(|claim| claim.session_id).collect();
    claimed.sort();
    let all = claimed.len();
    claimed.dedup();
    assert_eq!((all, claimed.len()), (10, 10));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_same_request_on_two_copies_starts_one_browser() {
    let one = fixture().await;
    let two = one.second_copy().await;
    let key = CreateKey::new("key", &"request").unwrap();
    let mut racing = tokio::task::JoinSet::new();
    for number in 0..12 {
        let (store, key) = (if number % 2 == 0 { one.store.clone() } else { two.store.clone() }, key.clone());
        racing.spawn(async move {
            store.reserve_session_once("browser", &owner(), &incognito("retried"), Some(&key), Utc::now()).await
        });
    }
    let results = racing.join_all().await;
    let reserved: Vec<_> = results.iter().filter_map(|result| result.as_ref().ok()).collect();
    assert_eq!(reserved.len(), 1);
    assert!(
        results.iter().filter_map(|result| result.as_ref().err()).all(|error| matches!(error, StoreError::CreateInProgress))
    );
    let provider = provider_session(&fake_provider_browser("provider-retried", false)).unwrap();
    one.store.activate_session("browser", &reserved[0].id, &provider, &one.state.secrets, Utc::now()).await.unwrap();
    let found = two.store.created_before("si:owner-1", "session", &key).await.unwrap();
    assert_eq!(found.as_deref(), Some(reserved[0].id.as_str()), "a retry on the other copy gets the same session");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_profile_never_has_two_live_sessions() {
    let one = fixture().await;
    let two = one.second_copy().await;
    let (status, _, body) = request(
        &one.app,
        "POST",
        "/api/v1/profiles",
        Some(("oat_owner", "browser")),
        Some(json!({ "name": "Shared", "location": "us" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let profile = data(&body)["id"].as_str().unwrap().to_owned();
    let mut racing = tokio::task::JoinSet::new();
    for number in 0..12 {
        let store = if number % 2 == 0 { one.store.clone() } else { two.store.clone() };
        let wanted = SessionCreate { profile_id: Some(profile.clone()), incognito: false, ..incognito("exclusive") };
        racing.spawn(async move { store.reserve_session("browser", &owner(), &wanted, Utc::now()).await });
    }
    let results = racing.join_all().await;
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .filter_map(|result| result.as_ref().err())
            .all(|error| matches!(error, StoreError::ProfileBusy { .. }))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ending_a_session_on_two_copies_stops_its_browser_once() {
    let one = fixture().await;
    let two = one.second_copy().await;
    let session = one.store.reserve_session("browser", &owner(), &incognito("ended twice"), Utc::now()).await.unwrap();
    let provider = fake_provider_browser("provider-ended-twice", false);
    one.browser.state.lock().unwrap().browsers.insert(provider.id.clone(), provider.clone());
    let runtime = provider_session(&provider).unwrap();
    one.store.activate_session("browser", &session.id, &runtime, &one.state.secrets, Utc::now()).await.unwrap();

    let claim = one.state.claim_stop("browser", &session.id).await.ok().flatten().expect("nobody else is stopping it");
    let waiting = {
        let (two, session_id) = (two.second_copy().await, session.id.clone());
        tokio::spawn(async move { end(&two, &session_id).await })
    };
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!waiting.is_finished() && one.browser.stopped().is_empty(), "the claim holds in every copy");
    claim.release().await;
    let (status, answer) = waiting.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{answer}");

    let ((first, _), (second, _)) = tokio::join!(end(&one, &session.id), end(&two, &session.id));
    assert_eq!((first, second), (StatusCode::CONFLICT, StatusCode::CONFLICT), "it has ended already");
    assert_eq!(one.browser.stopped(), ["provider-ended-twice"]);
    let lease: Option<String> = sqlx::query_scalar("SELECT stop_lease_id FROM sessions WHERE id = $1")
        .bind(&session.id)
        .fetch_one(one.store.pool())
        .await
        .unwrap();
    assert_eq!(lease, None, "nothing stays claimed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_claim_on_a_stop_ends_with_its_request_and_with_its_copy() {
    let one = fixture().await;
    let two = one.second_copy().await;
    let session = one.store.reserve_session("browser", &owner(), &incognito("interrupted"), Utc::now()).await.unwrap();
    let runtime = provider_session(&fake_provider_browser("provider-interrupted", false)).unwrap();
    one.store.activate_session("browser", &session.id, &runtime, &one.state.secrets, Utc::now()).await.unwrap();
    let claim = async |copy: &Fixture| {
        let (id, now) = (copy.store.new_lease_id(), Utc::now());
        copy.store.claim_stop("browser", &session.id, &id, now, now + TimeDelta::minutes(5)).await.unwrap()
    };

    // The caller hangs up, which drops the request and its claim.
    drop(one.state.claim_stop("browser", &session.id).await.ok().flatten().unwrap());
    wait_until("the release", async || claim(&two).await == crate::store::StopClaim::Taken).await;
    assert_eq!(claim(&one).await, crate::store::StopClaim::Busy);
    // The other copy stops, and gives back only its own claims.
    one.state.give_back().await;
    assert_eq!(claim(&one).await, crate::store::StopClaim::Busy);
    two.state.give_back().await;
    assert_eq!(claim(&one).await, crate::store::StopClaim::Taken);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_of_access_clears_the_sign_ins_of_every_copy() {
    use hmac::Mac as _;
    let one = fixture().await;
    let two = one.second_copy().await;
    let caches = [Arc::new(crate::auth_cache::AuthorizationCache::default()), Arc::default()];
    let mut listening = tokio::task::JoinSet::new();
    let heard = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for (store, cache) in [&one.store, &two.store].into_iter().zip(&caches) {
        let (cache, heard) = (cache.clone(), heard.clone());
        listening.spawn(listen(store.clone(), move |message| {
            if matches!(message, Message::AccountsChanged | Message::Missed) {
                cache.invalidate();
                heard.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }));
    }
    let count = || heard.load(std::sync::atomic::Ordering::SeqCst);
    wait_until("both copies listening", async || count() == 2).await;

    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let sign_in = async |cache: &crate::auth_cache::AuthorizationCache| {
        cache
            .resolve("oat_owner", || {
                asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async { Ok(principal("si:owner-1", IdentityKind::Silicon, true)) }
            })
            .await
            .unwrap();
        asked.load(std::sync::atomic::Ordering::SeqCst)
    };
    assert_eq!(sign_in(&caches[1]).await, 1);
    assert_eq!(sign_in(&caches[1]).await, 1, "the second time comes from memory");

    let (id, now) = (Uuid::new_v4().to_string(), Utc::now());
    let body = json!({ "event_id": id, "type": "membership.access_removed", "app_id": "browser", "silicon": null,
        "occurred_at": now.to_rfc3339() })
    .to_string();
    let mut mac = hmac::Hmac::<sha2_10::Sha256>::new_from_slice(b"whsec_test_secret").unwrap();
    mac.update(format!("{}.{body}", now.timestamp()).as_bytes());
    let event = Request::post("/webhooks/accounts")
        .header("x-accounts-event-id", &id)
        .header("x-accounts-event-type", "membership.access_removed")
        .header("x-accounts-timestamp", now.timestamp().to_string())
        .header("x-accounts-signature", format!("v1={}", hex::encode(mac.finalize().into_bytes())))
        .body(Body::from(body))
        .unwrap();
    let webhook =
        crate::webhook::router(one.store.clone(), caches[0].clone(), "whsec_test_secret", "browser").unwrap();
    assert_eq!(webhook.oneshot(event).await.unwrap().status(), StatusCode::OK);
    wait_until("both copies hearing of it", async || count() == 4).await;
    assert_eq!(sign_in(&caches[1]).await, 2, "the copy which got no webhook asks Accounts again");

    // A copy which may have missed a message trusts nothing it learned before.
    sqlx::query(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
         WHERE datname = current_database() AND pid <> pg_backend_pid() AND query LIKE 'LISTEN%'",
    )
    .execute(one.store.pool())
    .await
    .unwrap();
    wait_until("both copies noticing the lost connection", async || count() >= 6).await;
    assert_eq!(sign_in(&caches[1]).await, 3);
    sqlx::query("SELECT pg_notify('sb_accounts_changed', '')").execute(one.store.pool()).await.unwrap();
    wait_until("both copies listening again", async || count() >= 8).await;
}

#[tokio::test]
async fn timed_work_belongs_to_one_copy_until_it_stops() {
    let one = fixture().await;
    let two = one.second_copy().await;
    let lease = Duration::from_secs(60);
    assert!(one.store.claim_work("work", lease).await.unwrap());
    assert!(!two.store.claim_work("work", lease).await.unwrap());
    assert!(one.store.claim_work("work", Duration::ZERO).await.unwrap(), "its own claim it may change");
    assert!(two.store.claim_work("work", lease).await.unwrap(), "a claim ends by itself");
    assert!(!one.store.claim_work("work", lease).await.unwrap());
    two.state.give_back().await;
    assert!(one.store.claim_work("work", lease).await.unwrap());
}

#[tokio::test]
async fn readiness_follows_the_database_and_the_order_to_stop() {
    let one = fixture().await;
    let two = one.second_copy().await;
    let ready = async |copy: &Fixture| request(&copy.app, "GET", "/readyz", None, None).await.0;
    assert_eq!((ready(&one).await, ready(&two).await), (StatusCode::OK, StatusCode::OK));
    one.state.stop(tokio::time::Instant::now()).await;
    assert_eq!((ready(&one).await, ready(&two).await), (StatusCode::SERVICE_UNAVAILABLE, StatusCode::OK));
    two.store.pool().close().await;
    assert_eq!(ready(&two).await, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(request(&two.app, "GET", "/healthz", None, None).await.0, StatusCode::OK, "it asks nobody");
    let reaper = spawn_ttl_reaper(one.state.clone(), Duration::from_millis(10));
    tokio::time::timeout(Duration::from_secs(2), reaper).await.expect("a stopping copy starts no timers").unwrap();
}

/// A running session with a profile of its own. Its browser is `provider-NAME`.
async fn running(fixture: &Fixture, name: &str) -> Session {
    let create = json!({ "name": name, "location": "us" });
    let (_, _, body) =
        request(&fixture.app, "POST", "/api/v1/profiles", Some(("oat_owner", "browser")), Some(create)).await;
    let wanted = SessionCreate {
        profile_id: Some(data(&body)["id"].as_str().unwrap().to_owned()),
        incognito: false,
        ..incognito(name)
    };
    let session = fixture.store.reserve_session("browser", &owner(), &wanted, Utc::now()).await.unwrap();
    let provider = fake_provider_browser(&format!("provider-{name}"), false);
    fixture.browser.state.lock().unwrap().browsers.insert(provider.id.clone(), provider.clone());
    let runtime = provider_session(&provider).unwrap();
    fixture
        .store
        .activate_session("browser", &session.id, &runtime, &fixture.state.secrets, Utc::now())
        .await
        .unwrap()
}

/// What is left of a session: its status, its note, its recording's status and the work which waits for it.
async fn remains(fixture: &Fixture, session: &Session) -> (String, String, String, Vec<String>) {
    let pool = fixture.store.pool();
    let (status, note, recording): (String, String, String) = sqlx::query_as(
        "SELECT s.status, s.end_note, r.status FROM sessions s JOIN recordings r ON r.session_id = s.id WHERE s.id = $1",
    )
    .bind(&session.id)
    .fetch_one(pool)
    .await
    .unwrap();
    let work: Vec<String> = sqlx::query_scalar("SELECT event_type FROM outbox WHERE payload_json LIKE $1 ORDER BY event_type")
        .bind(format!("%{}%", session.id))
        .fetch_all(pool)
        .await
        .unwrap();
    (status, note, recording, work)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_end_whose_copy_was_killed_is_finished_by_another_copy() {
    let one = fixture().await;
    let two = one.second_copy().await;
    let (usual, cut_off) = (running(&one, "usual").await, running(&one, "cut-off").await);
    assert_eq!(end(&one, &usual.id).await.0, StatusCode::OK);

    // The first copy has recorded the wish and asked the provider. Nothing is heard of it any more.
    let (lease_id, now) = (one.store.new_lease_id(), Utc::now());
    let claim = one.store.claim_stop("browser", &cut_off.id, &lease_id, now, now + TimeDelta::seconds(40)).await;
    assert_eq!(claim.unwrap(), crate::store::StopClaim::Taken);
    let note = SessionEnd { note: "done".into() };
    one.store.begin_end_session("browser", &owner(), &cut_off.id, &note, &one.state.secrets).await.unwrap();
    assert_eq!(two.state.reap_expired_sessions_once().await.unwrap(), 0, "its claim holds");
    one.store.extend_stop(&cut_off.id, &lease_id, now - TimeDelta::seconds(20)).await.unwrap();
    assert_eq!(two.state.reap_expired_sessions_once().await.unwrap(), 0, "it may only be slow");
    let wanted = SessionCreate { profile_id: cut_off.profile_id.clone(), incognito: false, ..incognito("next") };
    assert!(two.store.reserve_session("browser", &owner(), &wanted, Utc::now()).await.is_err());

    one.store.extend_stop(&cut_off.id, &lease_id, now - TimeDelta::minutes(2)).await.unwrap();
    let (first, second) = tokio::join!(one.state.reap_expired_sessions_once(), two.state.reap_expired_sessions_once());
    assert_eq!(first.unwrap() + second.unwrap(), 1, "exactly one copy does it");
    assert_eq!(one.browser.stopped(), ["provider-usual", "provider-cut-off"]);
    let left = remains(&two, &cut_off).await;
    assert_eq!((left.0.as_str(), left.1.as_str(), left.3.len()), ("ended", "done", 1), "{left:?}");
    assert_eq!(left, remains(&two, &usual).await, "the same as after any other end");
    assert!(two.store.reserve_session("browser", &owner(), &wanted, Utc::now()).await.is_ok(), "the profile is free");
    assert_eq!(two.state.reap_expired_sessions_once().await.unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_end_which_the_provider_refused_is_repeated_by_the_timer() {
    let one = fixture().await;
    let two = one.second_copy().await;
    let session = running(&one, "refused").await;
    one.browser.state.lock().unwrap().unconfirmed_browser_stop = true;
    assert_ne!(end(&one, &session.id).await.0, StatusCode::OK);
    assert_eq!(two.state.reap_expired_sessions_once().await.unwrap(), 1);
    assert_eq!(remains(&two, &session).await.0, "ending", "nothing is over before the provider says so");
    one.browser.state.lock().unwrap().unconfirmed_browser_stop = false;
    assert_eq!(two.state.reap_expired_sessions_once().await.unwrap(), 1);
    let left = remains(&two, &session).await;
    assert_eq!((left.0.as_str(), left.1.as_str()), ("ended", "done"));
}

/// The time of a session can run out while its end is cut off. It was still a person who ended it.
#[tokio::test]
async fn an_end_which_is_finished_after_the_time_was_over_keeps_its_note() {
    let one = fixture().await;
    let session = seed_expired_incognito(&one, "late").await;
    let note = SessionEnd { note: "done".into() };
    one.store.begin_end_session("browser", &owner(), &session.id, &note, &one.state.secrets).await.unwrap();
    assert_eq!(one.state.reap_expired_sessions_once().await.unwrap(), 1);
    let left = remains(&one, &session).await;
    assert_eq!((left.0.as_str(), left.1.as_str()), ("ended", "done"));
}

/// Start a session with a profile, and with a key which makes a retry safe.
async fn start(app: Router, profile: String) -> (StatusCode, Value) {
    let wanted = json!({ "profile_id": profile, "name": "Cut off", "description": "A task", "ttl": "30m" });
    let start = Request::post("/api/v1/sessions")
        .header(AUTHORIZATION, "Bearer oat_owner")
        .header(CONTENT_TYPE, "application/json")
        .header("idempotency-key", "one-start")
        .body(Body::from(wanted.to_string()))
        .unwrap();
    let response = app.oneshot(start).await.unwrap();
    let status = response.status();
    (status, serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap()).unwrap())
}

/// Two copies, a profile, and a provider which answers an order only after the bell.
async fn slow_starts(browser_exists: bool) -> (Fixture, Fixture, String, Arc<Notify>) {
    let one = fixture().await;
    let two = one.second_copy().await;
    let create = json!({ "name": "Shop", "location": "us" });
    let (_, _, body) =
        request(&one.app, "POST", "/api/v1/profiles", Some(("oat_owner", "browser")), Some(create)).await;
    let bell = Arc::new(Notify::new());
    {
        let mut provider = one.browser.state.lock().unwrap();
        provider.finds_orders = true;
        provider.slow_start = Some((bell.clone(), browser_exists));
    }
    (one, two, data(&body)["id"].as_str().unwrap().to_owned(), bell)
}

async fn status_of_the_only_session(fixture: &Fixture) -> String {
    sqlx::query_scalar("SELECT status FROM sessions").fetch_one(fixture.store.pool()).await.unwrap()
}

fn much_later() -> DateTime<Utc> {
    Utc::now() + TimeDelta::minutes(8)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_whose_copy_was_killed_is_finished_by_another_copy() {
    let (one, two, profile, _bell) = slow_starts(true).await;
    let killed = tokio::spawn(start(one.app.clone(), profile.clone()));
    wait_until("the order", async || one.browser.state.lock().unwrap().orders.len() == 1).await;
    killed.abort();
    assert!(killed.await.unwrap_err().is_cancelled());

    let (status, answer) = start(two.app.clone(), profile.clone()).await;
    assert_eq!((status, &answer["error"]["code"]), (StatusCode::CONFLICT, &json!("request_in_progress")));
    assert_eq!(two.state.finish_cut_off_starts_once(Utc::now()).await.unwrap(), 0, "it could still be running");
    assert_eq!(status_of_the_only_session(&one).await, "starting");
    let (first, second) = tokio::join!(
        one.state.finish_cut_off_starts_once(much_later()),
        two.state.finish_cut_off_starts_once(much_later())
    );
    assert_eq!(first.unwrap() + second.unwrap(), 1, "exactly one copy does it");

    let (status, answer) = start(two.app.clone(), profile).await;
    assert_eq!((status, &answer["data"]["status"]), (StatusCode::OK, &json!("active")), "{answer}");
    assert_eq!(one.browser.state.lock().unwrap().orders.len(), 1, "a retry orders no second browser");
    assert_eq!(end(&two, answer["data"]["id"].as_str().unwrap()).await.0, StatusCode::OK);
    assert_eq!(one.browser.stopped(), ["provider-browser-1"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_whose_caller_hung_up_is_finished_all_the_same() {
    use tokio::io::AsyncWriteExt as _;
    let (one, two, profile, _bell) = slow_starts(true).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut caller = tokio::net::TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
    let server = tokio::spawn(axum::serve(listener, one.app.clone()).into_future());
    let wanted =
        json!({ "profile_id": profile, "name": "Cut off", "description": "A task", "ttl": "30m" }).to_string();
    let start = format!(
        "POST /api/v1/sessions HTTP/1.1\r\nhost: browser.test\r\nauthorization: Bearer oat_owner\r\n\
         content-type: application/json\r\ncontent-length: {}\r\n\r\n{wanted}",
        wanted.len()
    );
    caller.write_all(start.as_bytes()).await.unwrap();
    wait_until("the order", async || one.browser.state.lock().unwrap().orders.len() == 1).await;
    drop(caller);

    assert_eq!(two.state.finish_cut_off_starts_once(much_later()).await.unwrap(), 1);
    assert_eq!(status_of_the_only_session(&one).await, "active");
    assert!(one.browser.stopped().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_which_is_still_running_and_its_repair_never_both_win() {
    // The browser exists: both end with the same one.
    let (one, two, profile, bell) = slow_starts(true).await;
    let running = tokio::spawn(start(one.app.clone(), profile));
    wait_until("the order", async || one.browser.state.lock().unwrap().orders.len() == 1).await;
    assert_eq!(two.state.finish_cut_off_starts_once(much_later()).await.unwrap(), 1);
    bell.notify_one();
    let (status, answer) = running.await.unwrap();
    assert_eq!((status, &answer["data"]["status"]), (StatusCode::OK, &json!("active")), "{answer}");
    assert!(one.browser.stopped().is_empty());

    // The provider had not even heard of it: the session has failed, so its late browser is stopped.
    let (one, two, profile, bell) = slow_starts(false).await;
    let running = tokio::spawn(start(one.app.clone(), profile.clone()));
    let reserved = async || {
        sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM sessions)")
            .fetch_one(one.store.pool())
            .await
            .unwrap()
    };
    wait_until("the reservation", reserved).await;
    assert_eq!(two.state.finish_cut_off_starts_once(much_later()).await.unwrap(), 1);
    assert_eq!(status_of_the_only_session(&one).await, "failed");
    bell.notify_one();
    assert_ne!(running.await.unwrap().0, StatusCode::OK);
    assert_eq!(one.browser.stopped(), ["provider-browser-1"]);
    assert_eq!(status_of_the_only_session(&one).await, "failed");
    one.browser.state.lock().unwrap().slow_start = None;
    let (status, answer) = start(two.app.clone(), profile).await;
    assert_eq!(status, StatusCode::OK, "the profile and the key are free again: {answer}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cut_off_start_waits_until_the_provider_gives_a_clear_answer() {
    let (one, two, profile, _bell) = slow_starts(true).await;
    let killed = tokio::spawn(start(one.app.clone(), profile));
    wait_until("the order", async || one.browser.state.lock().unwrap().orders.len() == 1).await;
    killed.abort();
    one.browser.state.lock().unwrap().unreachable = true;
    for _ in 0..3 {
        assert_eq!(two.state.finish_cut_off_starts_once(much_later()).await.unwrap(), 0);
        assert_eq!(status_of_the_only_session(&one).await, "starting");
    }
    one.browser.state.lock().unwrap().unreachable = false;
    assert_eq!(two.state.finish_cut_off_starts_once(much_later()).await.unwrap(), 1);
    assert_eq!(status_of_the_only_session(&one).await, "active");
}

#[tokio::test]
async fn a_cut_off_start_whose_browser_is_gone_already_frees_its_profile() {
    let (one, two, profile, _bell) = slow_starts(true).await;
    let killed = tokio::spawn(start(one.app.clone(), profile));
    wait_until("the order", async || one.browser.state.lock().unwrap().orders.len() == 1).await;
    killed.abort();
    let gone = fake_provider_browser("provider-browser-1", true);
    one.browser.state.lock().unwrap().browsers.insert(gone.id.clone(), gone);
    assert_eq!(two.state.finish_cut_off_starts_once(much_later()).await.unwrap(), 1);
    assert_eq!(status_of_the_only_session(&one).await, "failed");
}
