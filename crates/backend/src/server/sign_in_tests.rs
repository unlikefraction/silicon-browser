// Signing in with a stand-in for Accounts which takes each token once, and remembers what it was asked.

use super::*;
use super::copies_contract::wait_until;
use crate::auth::AccountsIdentityProvider;
use std::sync::atomic::{AtomicBool, Ordering};

const ISSUER: &str = "https://accounts.example";
const ACCOUNT: &str = "0080c488-a9e9-4c22-aa91-1c7a639f1d7b";

/// What Accounts does with a token follows from the end of its name.
#[derive(Clone, Default)]
struct Accounts {
    asked: Arc<StdMutex<Vec<String>>>,
    /// Lets one answer about a token ending in `slow` go.
    go: Arc<Notify>,
    /// Whether those tokens are refused in the end.
    refuse_slow: Arc<AtomicBool>,
    /// The access tokens it was asked about.
    inspected: Arc<StdMutex<Vec<String>>>,
}

impl Accounts {
    async fn start(&self) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let accounts = self.clone();
        let app = Router::new().fallback(move |uri: axum::http::Uri, body: String| {
            let accounts = accounts.clone();
            async move { accounts.answer(uri.path(), &body).await }
        });
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        address
    }

    async fn answer(&self, path: &str, body: &str) -> (StatusCode, String) {
        let form: HashMap<_, _> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
        let member = format!("browser:{ACCOUNT}");
        let answer = match path {
            "/.well-known/openid-configuration" => {
                json!({"issuer": ISSUER, "authorization_endpoint": format!("{ISSUER}/authorize")})
            }
            "/v1/oauth/introspect" => {
                self.inspected.lock().unwrap().push(form["token"].clone());
                if form["token"].ends_with(".slow") {
                    self.go.notified().await;
                }
                if form["token"].ends_with(".ended") {
                    return (StatusCode::OK, json!({"active": false}).to_string());
                }
                json!({"active": true, "iss": ISSUER, "sub": ACCOUNT, "aud": "browser", "client_id": "browser",
                    "exp": Utc::now().timestamp() + 900, "kind": "carbon", "id": "c:ada", "membership_id": member,
                    "token_type": "access_token", "scope": "profile"})
            }
            "/v1/oauth/token" => {
                let token = ["slt", "refresh_token", "code"].iter().find_map(|name| form.get(*name)).unwrap().clone();
                let again = {
                    let mut asked = self.asked.lock().unwrap();
                    asked.push(token.clone());
                    asked.iter().filter(|one| **one == token).count() > 1
                };
                let refused = |error: &str| json!({"error": error, "error_description": "why"}).to_string();
                match token.rsplit('_').next().unwrap() {
                    _ if again => return (StatusCode::BAD_REQUEST, refused("invalid_grant")),
                    "slow" => {
                        self.go.notified().await;
                        if self.refuse_slow.load(Ordering::SeqCst) {
                            return (StatusCode::BAD_REQUEST, refused("invalid_grant"));
                        }
                    }
                    "good" | "ended" => {}
                    "lost" => return (StatusCode::BAD_GATEWAY, "the answer got lost".into()),
                    "unreadable" => return (StatusCode::OK, "half an ans".into()),
                    "busy" => return (StatusCode::TOO_MANY_REQUESTS, refused("rate_limited")),
                    "secret" => return (StatusCode::UNAUTHORIZED, refused("invalid_client")),
                    "request" => return (StatusCode::BAD_REQUEST, refused("invalid_request")),
                    _ => return (StatusCode::BAD_REQUEST, refused("invalid_grant")),
                }
                let end = if token.ends_with("_ended") { "ended" } else { "signature" };
                json!({"access_token": format!("header.payload.{end}"), "refresh_token": "sar_new", "token_type": "Bearer",
                    "expires_in": 900, "membership_id": member, "scope": "profile",
                    "account": {"uuid": ACCOUNT, "membership_id": member, "kind": "carbon", "id": "c:ada"}})
            }
            _ => return (StatusCode::NOT_FOUND, "{}".into()),
        };
        (StatusCode::OK, answer.to_string())
    }

    fn times_asked(&self, token: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|one| *one == token).count()
    }

    fn times_inspected(&self, token: &str) -> usize {
        self.inspected.lock().unwrap().iter().filter(|one| *one == token).count()
    }
}

/// The server as people reach it, with the real way to Accounts.
async fn copy(store: Store, accounts: &str) -> (Router, AppState) {
    let identity = AccountsIdentityProvider::connect(accounts, "browser".into(), "sa_app_test".into())
        .await
        .unwrap()
        .with_authorization_cache(Arc::default());
    let browser = Arc::new(FakeBrowser::default());
    let state =
        AppState::new("https://browser.example", store, SecretBox::new(&[7; 32]), Arc::new(identity), browser, None)
            .unwrap();
    (router(state.clone()), state)
}

async fn sign_in(app: &Router, token: &str) -> (StatusCode, String) {
    let (path, field) = match &token[..4] {
        "slt_" => ("/api/v1/auth/exchange", "short_lived_token"),
        _ => ("/api/v1/auth/refresh", "refresh_token"),
    };
    let (status, _, body) = request(app, "POST", path, None, Some(json!({ field: token }))).await;
    let body: Value = serde_json::from_slice(&body).unwrap();
    (status, body["error"]["code"].as_str().unwrap_or_default().to_owned())
}

async fn places(store: &Store) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM accounts_token_operations").fetch_one(store.pool()).await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tokens_which_accounts_refuses_leave_nothing_behind() {
    let (accounts, store) = (Accounts::default(), Store::for_test().await);
    let (app, _) = copy(store.clone(), &accounts.start().await).await;
    for batch in 0..10 {
        let tries = (0..20).map(|number| {
            let token = format!("{}{batch}_{number}_unknown", if number % 2 == 0 { "slt_" } else { "sar_" });
            let app = app.clone();
            async move { sign_in(&app, &token).await.0 }
        });
        for status in futures_util::future::join_all(tries).await {
            assert_eq!(status, StatusCode::UNAUTHORIZED);
        }
    }
    assert_eq!(accounts.asked.lock().unwrap().len(), 200);
    assert_eq!(places(&store).await, 0);
    assert_eq!(sign_in(&app, "slt_good").await.0, StatusCode::OK);
    assert_eq!(sign_in(&app, "sar_good").await.0, StatusCode::OK);
    assert_eq!(places(&store).await, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_code_leaves_nothing_behind() {
    let (accounts, store) = (Accounts::default(), Store::for_test().await);
    let (app, _) = copy(store.clone(), &accounts.start().await).await;
    for (code, expected, kept) in [
        ("sac_unknown", StatusCode::UNAUTHORIZED, 0),
        ("sac_good", StatusCode::OK, 1),
        ("sac_lost", StatusCode::SERVICE_UNAVAILABLE, 2),
    ] {
        let begin = Some(json!({"identity_kind": "carbon"}));
        let (_, _, body) = request(&app, "POST", "/api/v1/auth/attempts", None, begin).await;
        let attempt = data(&body);
        let path = format!("/api/v1/auth/attempts/{}/exchange", attempt["attempt_id"].as_str().unwrap());
        let payload = json!({"state": attempt["state"], "code": code, "contract_version": 2});
        assert_eq!(request(&app, "POST", &path, None, Some(payload)).await.0, expected, "{code}");
        assert_eq!(places(&store).await, kept, "{code}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_token_which_accounts_took_or_may_have_taken_is_never_sent_again() {
    let (accounts, store) = (Accounts::default(), Store::for_test().await);
    let address = accounts.start().await;
    let (one, _) = copy(store.clone(), &address).await;
    let (two, _) = copy(store.second_copy().await, &address).await;
    let endings = [
        ("good", StatusCode::OK),
        // Accounts took it, and then said that the new sign-in has ended already.
        ("ended", StatusCode::UNAUTHORIZED),
        ("lost", StatusCode::SERVICE_UNAVAILABLE),
        ("unreadable", StatusCode::SERVICE_UNAVAILABLE),
        ("busy", StatusCode::TOO_MANY_REQUESTS),
        ("secret", StatusCode::UNAUTHORIZED),
        ("request", StatusCode::BAD_GATEWAY),
    ];
    for prefix in ["slt_", "sar_"] {
        for (ending, first) in endings {
            let token = format!("{prefix}{ending}");
            assert_eq!(sign_in(&one, &token).await.0, first, "{token}");
            for app in [&one, &two] {
                let again = (StatusCode::CONFLICT, "accounts_token_already_submitted".to_owned());
                assert_eq!(sign_in(app, &token).await, again, "{token}");
            }
            assert_eq!(accounts.times_asked(&token), 1, "{token}");
        }
    }
    assert_eq!(places(&store).await, 14);
    assert_eq!(accounts.inspected.lock().unwrap().len(), 4, "only the tokens which were taken got that far");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_copies_with_one_token_ask_accounts_once() {
    let (accounts, store) = (Accounts::default(), Store::for_test().await);
    let address = accounts.start().await;
    let (one, _) = copy(store.clone(), &address).await;
    let (two, _) = copy(store.second_copy().await, &address).await;
    for number in 0..10 {
        let token = format!("sar_{number}_good");
        let tries = (0..8).map(|number| {
            let (app, token) = (if number % 2 == 0 { one.clone() } else { two.clone() }, token.clone());
            tokio::spawn(async move { sign_in(&app, &token).await.0 })
        });
        let answers: Vec<_> = futures_util::future::join_all(tries).await.into_iter().map(Result::unwrap).collect();
        assert_eq!(answers.iter().filter(|status| **status == StatusCode::OK).count(), 1, "{answers:?}");
        assert_eq!(answers.iter().filter(|status| **status == StatusCode::CONFLICT).count(), 7, "{answers:?}");
        assert_eq!(accounts.times_asked(&token), 1);
    }
}

/// The caller goes away while Accounts still thinks about the token.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_caller_who_hangs_up_changes_nothing_about_the_place() {
    let (accounts, store) = (Accounts::default(), Store::for_test().await);
    let (app, _) = copy(store.clone(), &accounts.start().await).await;
    for (token, left) in [("slt_unknown_slow", 0), ("slt_good_slow", 1)] {
        let refuse = left == 0;
        let calling = tokio::spawn({
            let app = app.clone();
            async move { sign_in(&app, token).await }
        });
        wait_until("the question to Accounts", async || accounts.times_asked(token) == 1).await;
        assert_eq!(places(&store).await, 1);
        calling.abort();
        assert!(calling.await.unwrap_err().is_cancelled());
        accounts.refuse_slow.store(refuse, Ordering::SeqCst);
        let inspected = accounts.inspected.lock().unwrap().len();
        accounts.go.notify_one();
        if refuse {
            wait_until("the end of the place", async || places(&store).await == 0).await;
        } else {
            wait_until("the end of the sign-in", async || {
                accounts.inspected.lock().unwrap().len() == inspected + 1
            })
            .await;
        }
        assert_eq!(places(&store).await, left);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_number_of_kept_tokens_has_no_limit_and_old_ones_are_forgotten() {
    let (accounts, store) = (Accounts::default(), Store::for_test().await);
    let address = accounts.start().await;
    let (app, state) = copy(store.clone(), &address).await;
    let (_, other) = copy(store.second_copy().await, &address).await;
    let now = Utc::now();
    for (name, days, count) in [("old", 902, 3), ("new", 900, 100_001)] {
        sqlx::query(
            "INSERT INTO accounts_token_operations (token_digest, operation, submitted_at) \
             SELECT $1 || number, 'refresh', $2 FROM generate_series(1, $3) AS number",
        )
        .bind(name)
        .bind((now - TimeDelta::days(days)).timestamp())
        .bind(count)
        .execute(store.pool())
        .await
        .unwrap();
    }
    assert_eq!(sign_in(&app, "slt_good").await.0, StatusCode::OK);
    assert_eq!(sign_in(&app, "sar_good").await.0, StatusCode::OK);
    assert_eq!(places(&store).await, 100_006);
    assert_eq!(state.forget_old_tokens_once(now).await.unwrap(), 3);
    assert_eq!(other.forget_old_tokens_once(now + TimeDelta::days(10)).await.unwrap(), 0, "one copy does it for all");
    assert_eq!(places(&store).await, 100_003);
    assert_eq!(sign_in(&app, "slt_good").await.0, StatusCode::CONFLICT);
}

async fn me(app: &Router, token: &str) -> StatusCode {
    request(app, "GET", "/api/v1/me", Some((token, "browser")), None).await.0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn made_up_refresh_tokens_disturb_nobody_who_is_signed_in() {
    let accounts = Accounts::default();
    let (app, _) = copy(Store::for_test().await, &accounts.start().await).await;
    let person = "header.payload.person";
    assert_eq!(me(&app, person).await, StatusCode::OK);

    let made_up = tokio::spawn({
        let app = app.clone();
        async move {
            for number in 0..100 {
                assert_eq!(sign_in(&app, &format!("sar_{number}_unknown")).await.0, StatusCode::UNAUTHORIZED);
            }
        }
    });
    while !made_up.is_finished() {
        assert_eq!(me(&app, person).await, StatusCode::OK);
    }
    made_up.await.unwrap();
    assert_eq!(accounts.times_inspected(person), 1, "the sign-in is still remembered");

    // Somebody whose sign-in is being looked at in this moment.
    let slow = "header.payload.slow";
    let looking = tokio::spawn({
        let app = app.clone();
        async move { me(&app, slow).await }
    });
    wait_until("the question to Accounts", async || accounts.times_inspected(slow) == 1).await;
    for number in 100..105 {
        assert_eq!(sign_in(&app, &format!("sar_{number}_unknown")).await.0, StatusCode::UNAUTHORIZED);
    }
    accounts.go.notify_one();
    assert_eq!(looking.await.unwrap(), StatusCode::OK);
    assert_eq!(accounts.times_inspected(slow), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refresh_which_may_have_worked_forgets_the_remembered_sign_ins() {
    let accounts = Accounts::default();
    let (app, _) = copy(Store::for_test().await, &accounts.start().await).await;
    let person = "header.payload.person";
    assert_eq!(me(&app, person).await, StatusCode::OK);
    let mut looked = 1;
    for ending in ["good", "ended", "lost", "unreadable", "busy", "secret", "request"] {
        sign_in(&app, &format!("sar_{ending}")).await;
        looked += 1;
        for _ in 0..2 {
            assert_eq!(me(&app, person).await, StatusCode::OK);
            assert_eq!(accounts.times_inspected(person), looked, "{ending}");
        }
    }
}
