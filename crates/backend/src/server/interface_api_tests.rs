use super::*;

const OWNER: Option<(&str, &str)> = Some(("oat_owner", "browser"));
const VIEWER: Option<(&str, &str)> = Some(("oat_viewer", "browser"));

async fn seed(fixture: &Fixture, owner: &Identity, name: &str, started_at: DateTime<Utc>) -> String {
    let request = SessionCreate::incognito(name, "for a list", silicon_browser_shared::SessionTtl::Minutes15);
    fixture.store.reserve_session("browser", owner, &request, started_at).await.unwrap().id
}

fn names(body: &[u8]) -> Vec<String> {
    let items = data(body);
    let name = |item: &Value| item.get("name").or_else(|| item.get("session_name")).unwrap().as_str().unwrap().into();
    items.as_array().unwrap().iter().map(name).collect()
}

fn next_cursor(body: &[u8]) -> Option<String> {
    let body: Value = serde_json::from_slice(body).unwrap();
    body.get("next_cursor").map(|cursor| cursor.as_str().unwrap().to_owned())
}

#[tokio::test]
async fn lists_are_complete_without_a_limit_and_paged_with_one() {
    let fixture = fixture().await;
    let start = Utc::now();
    // Two share an instant, so the order must not depend on time alone.
    for (index, minute) in [0, 1, 1, 2, 3].into_iter().enumerate() {
        seed(&fixture, &owner(), &format!("s{index}"), start + TimeDelta::minutes(minute)).await;
    }
    for path in ["sessions", "recordings", "usage"] {
        let uri = format!("/api/v1/{path}");
        let (status, _, body) = request(&fixture.app, "GET", &uri, OWNER, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(next_cursor(&body), None);
        let all = data(&body);
        assert_eq!(all.as_array().unwrap().len(), 5);

        let mut paged = Vec::new();
        let mut uri = format!("/api/v1/{path}?limit=2");
        let mut sizes = Vec::new();
        loop {
            let (status, _, body) = request(&fixture.app, "GET", &uri, OWNER, None).await;
            assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
            let items = data(&body).as_array().unwrap().clone();
            sizes.push(items.len());
            paged.extend(items);
            match next_cursor(&body) {
                Some(cursor) => uri = format!("/api/v1/{path}?limit=2&cursor={cursor}"),
                None => break,
            }
        }
        assert_eq!(sizes, [2, 2, 1]);
        assert_eq!(Value::from(paged), all, "{path}");
    }
}

#[tokio::test]
async fn a_page_holds_what_the_filter_keeps_and_ends_with_the_list() {
    let fixture = fixture().await;
    let start = Utc::now();
    for index in 0..6 {
        let name = if index % 2 == 0 { "keep" } else { "drop" };
        seed(&fixture, &owner(), &format!("{name} {index}"), start + TimeDelta::minutes(index)).await;
    }
    for path in ["sessions", "recordings"] {
        let uri = format!("/api/v1/{path}?filter=name%3Akeep*&limit=2");
        let (_, _, body) = request(&fixture.app, "GET", &uri, OWNER, None).await;
        assert_eq!(names(&body), ["keep 4", "keep 2"]);
        let cursor = next_cursor(&body).unwrap();
        let (_, _, body) = request(&fixture.app, "GET", &format!("{uri}&cursor={cursor}"), OWNER, None).await;
        assert_eq!(names(&body), ["keep 0"]);
        assert_eq!(next_cursor(&body), None);
        // An exactly full last page has nothing after it.
        let uri = format!("/api/v1/{path}?filter=name%3Akeep*&limit=3");
        let (_, _, body) = request(&fixture.app, "GET", &uri, OWNER, None).await;
        assert_eq!((names(&body).len(), next_cursor(&body)), (3, None));
    }
}

#[tokio::test]
async fn bad_pages_are_refused_with_the_field_at_fault() {
    let fixture = fixture().await;
    let forged = URL_SAFE_NO_PAD.encode("yesterday~session");
    for (query, field) in [
        ("limit=0", "limit"),
        ("limit=201", "limit"),
        ("cursor=abc", "limit"),
        ("limit=5&cursor=abc", "cursor"),
        (&format!("limit=5&cursor={forged}"), "cursor"),
    ] {
        for path in ["profiles", "sessions", "recordings", "usage"] {
            let (status, _, body) = request(&fixture.app, "GET", &format!("/api/v1/{path}?{query}"), OWNER, None).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            let error: ApiErrorEnvelope = serde_json::from_slice(&body).unwrap();
            assert_eq!(error.error.fields[0].field, field, "{path}?{query}");
        }
    }
    let (_, _, body) = request(&fixture.app, "GET", "/api/v1/sessions?limit=many", OWNER, None).await;
    assert_eq!(serde_json::from_slice::<ApiErrorEnvelope>(&body).unwrap().error.code, "invalid_query");
}

#[tokio::test]
async fn lists_never_show_what_belongs_to_someone_else() {
    let fixture = fixture().await;
    let create = |name: &str, access: Value| {
        let body = json!({ "name": name, "location": "in", "access": access });
        let app = fixture.app.clone();
        async move {
            let (status, _, body) = request(&app, "POST", "/api/v1/profiles", OWNER, Some(body)).await;
            assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
            data(&body)["id"].as_str().unwrap().to_owned()
        }
    };
    let private = create("private", json!([])).await;
    let shared = create("shared", json!(["c:viewer-1"])).await;
    for (profile, name) in [(private, "in private"), (shared, "in shared")] {
        let ttl = silicon_browser_shared::SessionTtl::Minutes15;
        let request = SessionCreate::with_profile(profile, name, "x", ttl);
        fixture.store.reserve_session("browser", &owner(), &request, Utc::now()).await.unwrap();
    }
    seed(&fixture, &owner(), "incognito", Utc::now()).await;

    let mut seen = Vec::new();
    for path in ["profiles", "sessions", "recordings"] {
        let (_, _, body) = request(&fixture.app, "GET", &format!("/api/v1/{path}?limit=50"), VIEWER, None).await;
        seen.push(names(&body));
        let (_, _, body) = request(&fixture.app, "GET", &format!("/api/v1/{path}"), OWNER, None).await;
        assert_eq!(names(&body).len(), if path == "profiles" { 2 } else { 3 });
    }
    assert_eq!(seen, [["shared"], ["in shared"], ["in shared"]]);
}

async fn create(app: &Router, uri: &str, bearer: &str, key: Option<&str>, body: &Value) -> (StatusCode, HeaderMap, Value) {
    let mut builder = Request::builder()
        .method("POST")
        .uri(uri)
        .header(AUTHORIZATION, format!("Bearer {bearer}"))
        .header(CONTENT_TYPE, "application/json");
    if let Some(key) = key {
        builder = builder.header("idempotency-key", key);
    }
    let response = app.clone().oneshot(builder.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let (status, headers) = (response.status(), response.headers().clone());
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, headers, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn repeating_a_create_request_with_its_key_starts_one_browser() {
    let fixture = fixture().await;
    let session = json!({ "incognito": true, "name": "one", "description": "once", "ttl": "15m" });
    let uri = "/api/v1/sessions";
    let (status, _, first) = create(&fixture.app, uri, "oat_owner", Some("key-1"), &session).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, again) = create(&fixture.app, uri, "oat_owner", Some("key-1"), &session).await;
    assert_eq!((status, &again["data"]["id"]), (StatusCode::OK, &first["data"]["id"]));
    assert_eq!(fixture.browser.state.lock().unwrap().browsers.len(), 1);

    // A key belongs to one account and one request.
    let mut other = session.clone();
    other["name"] = "two".into();
    let (status, _, body) = create(&fixture.app, uri, "oat_owner", Some("key-1"), &other).await;
    assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::CONFLICT, Some("idempotency_key_reused")));
    let (status, _, theirs) = create(&fixture.app, uri, "oat_viewer", Some("key-1"), &session).await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(theirs["data"]["id"], first["data"]["id"]);
    let (_, _, plain) = create(&fixture.app, uri, "oat_owner", None, &session).await;
    assert_ne!(plain["data"]["id"], first["data"]["id"]);
    assert_eq!(fixture.browser.state.lock().unwrap().browsers.len(), 3);

    let (status, _, body) = create(&fixture.app, uri, "oat_owner", Some("two words"), &session).await;
    assert_eq!((status, &body["error"]["fields"][0]["field"]), (StatusCode::BAD_REQUEST, &json!("Idempotency-Key")));

    let profile = json!({ "name": "mail", "location": "in" });
    let (_, _, first) = create(&fixture.app, "/api/v1/profiles", "oat_owner", Some("key-1"), &profile).await;
    let (_, _, again) = create(&fixture.app, "/api/v1/profiles", "oat_owner", Some("key-1"), &profile).await;
    assert_eq!(first["data"]["id"], again["data"]["id"]);
    assert_eq!(fixture.browser.state.lock().unwrap().profiles.len(), 1);
}

#[tokio::test]
async fn a_create_request_still_running_asks_to_wait_and_a_failed_one_frees_its_key() {
    let fixture = fixture().await;
    let body = json!({ "incognito": true, "name": "slow", "description": "x", "ttl": "15m" });
    let typed: SessionCreate = serde_json::from_value(body.clone()).unwrap();
    let key = CreateKey::new("key-1", &typed).unwrap();
    let reserved =
        fixture.store.reserve_session_once("browser", &owner(), &typed, Some(&key), Utc::now()).await.unwrap();
    let (status, headers, answer) = create(&fixture.app, "/api/v1/sessions", "oat_owner", Some("key-1"), &body).await;
    assert_eq!((status, answer["error"]["code"].as_str()), (StatusCode::CONFLICT, Some("request_in_progress")));
    assert_eq!(headers["retry-after"], "1");
    // The race between two copies of one request is decided by the database.
    let twice = fixture.store.reserve_session_once("browser", &owner(), &typed, Some(&key), Utc::now()).await;
    assert!(matches!(twice, Err(crate::store::StoreError::CreateInProgress)));

    fixture.store.fail_session("browser", &reserved.id, "provider failed", Utc::now()).await.unwrap();
    let (status, _, answer) = create(&fixture.app, "/api/v1/sessions", "oat_owner", Some("key-1"), &body).await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(answer["data"]["id"].as_str(), Some(reserved.id.as_str()));
}

#[tokio::test]
async fn interfaces_may_call_from_any_origin_but_not_begin_a_website_sign_in() {
    let app = production_router(fixture().await.state);
    let preflight = |origin: &'static str, uri: &'static str| {
        let request = Request::builder()
            .method("OPTIONS")
            .uri(uri)
            .header("origin", origin)
            .header("access-control-request-method", "POST")
            .header("access-control-request-headers", "authorization,content-type,idempotency-key")
            .body(Body::empty())
            .unwrap();
        let app = app.clone();
        async move { app.oneshot(request).await.unwrap().headers().clone() }
    };
    let headers = preflight("https://interface.example", "/api/v1/sessions").await;
    assert_eq!(headers["access-control-allow-origin"], "https://interface.example");
    assert_eq!(headers["access-control-max-age"], "7200");
    assert!(headers["access-control-allow-headers"].to_str().unwrap().contains("idempotency-key"));
    // Nothing the browser attaches by itself may ever authorize a call.
    assert!(!headers.contains_key("access-control-allow-credentials"));
    assert!(headers["vary"].to_str().unwrap().to_lowercase().contains("origin"));

    for uri in ["/api/v1/auth/attempts", "/api/v1/auth/attempts/id/exchange"] {
        assert!(!preflight("https://interface.example", uri).await.contains_key("access-control-allow-origin"));
        let headers = preflight("https://browser.example", uri).await;
        assert_eq!(headers["access-control-allow-origin"], "https://browser.example");
    }
}

#[derive(Clone, Default)]
struct Log(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn an_internal_failure_names_its_cause_in_the_log_and_nowhere_else() {
    let fixture = fixture().await;
    let auth = Some(("oat_owner", "browser"));
    let create = json!({ "name": "Broken", "location": "us" });
    let (_, _, body) = request(&fixture.app, "POST", "/api/v1/profiles", auth, Some(create)).await;
    let id = data(&body)["id"].as_str().unwrap().to_owned();
    sqlx::query("UPDATE profiles SET access_json = '[\"@si:owner-1\", private-value' WHERE id = $1")
        .bind(&id)
        .execute(fixture.store.pool())
        .await
        .unwrap();

    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().json().with_writer(move || writer.clone()).finish();
    let logging = tracing::subscriber::set_default(subscriber);
    let (status, headers, body) = request(&fixture.app, "GET", &format!("/api/v1/profiles/{id}"), auth, None).await;
    drop(logging);
    let (body, log) = (String::from_utf8(body).unwrap(), String::from_utf8(log.0.lock().unwrap().clone()).unwrap());
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body.contains("an internal data operation failed") && !body.contains("access_json"), "{body}");
    let line = log.lines().find(|line| line.contains(headers["x-request-id"].to_str().unwrap())).expect("a log line");
    assert!(line.contains("ERROR") && line.contains("profiles.access_json"), "{line}");
    assert!(!log.contains("private-value"), "{log}");

    let twice = sqlx::query("INSERT INTO profiles SELECT * FROM profiles").execute(fixture.store.pool()).await;
    let cause = StoreError::from(twice.unwrap_err()).cause();
    assert!(cause.contains("23505") && cause.contains("constraint profiles_"), "{cause}");
    assert!(!cause.contains(&id), "{cause}");
}
