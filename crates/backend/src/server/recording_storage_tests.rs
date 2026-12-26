use super::*;
use crate::aws::Aws;
use crate::recordings::{KEEP_FOR, RecordingStore, SOURCE_LASTS};
use silicon_browser_shared::{RecordingStatus, RecordingStorage};

#[derive(Default)]
struct FakeAws {
    /// Object key, its age and its restore header.
    objects: HashMap<String, (DateTime<Utc>, Option<String>)>,
    compressions: Vec<Value>,
    restores: Vec<String>,
    broken: bool,
    /// Our rights are missing.
    denied: bool,
    /// The function cannot handle the video.
    fails: bool,
}

/// A stand-in for S3 and Lambda, and a state which stores recordings in it.
async fn storing() -> (Fixture, Arc<StdMutex<FakeAws>>) {
    let aws = Arc::new(StdMutex::new(FakeAws::default()));
    let app = Router::new().fallback({
        let aws = aws.clone();
        move |method: Method, uri: axum::http::Uri, headers: HeaderMap, body: axum::body::Bytes| async move {
            assert!(headers[AUTHORIZATION].to_str().unwrap().starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"));
            let mut aws = aws.lock().unwrap();
            let path = uri.path().trim_start_matches('/');
            // The bucket comes first on a stand-in.
            let key = path.strip_prefix("videos/").unwrap_or(path).to_owned();
            let answer = Response::builder();
            if aws.denied {
                return answer.status(403).body(Body::from("<Error><Code>AccessDenied</Code></Error>")).unwrap();
            }
            if aws.fails && key.starts_with("2015-03-31/") {
                let answer = answer.header("x-amz-function-error", "Unhandled");
                return answer.body(Body::from(r#"{"errorType":"CompressionFailed"}"#)).unwrap();
            }
            if aws.broken {
                return answer.status(503).body(Body::from("<Error><Code>SlowDown</Code></Error>")).unwrap();
            }
            if key == "2015-03-31/functions/compress/invocations" {
                let request: Value = serde_json::from_slice(&body).unwrap();
                aws.objects.insert(request["archive_key"].as_str().unwrap().into(), (Utc::now(), None));
                aws.compressions.push(request);
                return answer.body(Body::from(r#"{"source_bytes":9000000,"compressed":true,"seconds":61.5}"#)).unwrap();
            }
            let Some((stored_at, restore)) = aws.objects.get(&key).cloned() else {
                return answer.status(404).body(Body::empty()).unwrap();
            };
            if method == Method::POST {
                assert_eq!(uri.query(), Some("restore="));
                assert!(String::from_utf8_lossy(&body).contains("<Days>7</Days>"));
                aws.restores.push(key.clone());
                aws.objects.insert(key, (stored_at, Some("ongoing-request=\"true\"".into())));
                return answer.status(202).body(Body::empty()).unwrap();
            }
            let answer = answer.header("content-length", "250000").header("last-modified", stored_at.to_rfc2822());
            let answer = restore.into_iter().fold(answer, |answer, restore| answer.header("x-amz-restore", restore));
            answer.body(Body::from(vec![0; 250_000])).unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut fixture = fixture().await;
    let recordings = RecordingStore::new(Aws::for_tests(&endpoint), "videos".into(), "compress".into());
    fixture.state = fixture.state.clone().with_recording_store(recordings);
    fixture.app = router(fixture.state.clone());
    (fixture, aws)
}

/// A session which has ended and whose recording waits to be stored.
async fn ended(fixture: &Fixture, suffix: &str) -> String {
    let now = Utc::now();
    let session = seed_pending_recording_resolution(fixture, suffix, now).await;
    let provider = format!("provider-recording-{suffix}");
    let link = Some("https://recordings.example/original.mp4?signature=new".into());
    fixture.browser.state.lock().unwrap().browsers.get_mut(&provider).unwrap().recording_url = link;
    assert_eq!(fixture.state.reconcile_recording_sources_once(now).await.unwrap(), 1);
    session.id
}

async fn read(fixture: &Fixture, method: &'static str, path: &str) -> (StatusCode, Value) {
    let (status, _, body) = request(&fixture.app, method, path, Some(("oat_owner", "browser")), None).await;
    (status, serde_json::from_slice(&body).unwrap())
}

async fn age(fixture: &Fixture, session_id: &str, by: TimeDelta) {
    let then = |time: DateTime<Utc>| (time - by).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    sqlx::query("UPDATE recordings SET stored_at = $1, purge_after = $2 WHERE session_id = $3")
        .bind(then(Utc::now()))
        .bind(then(Utc::now() + KEEP_FOR))
        .bind(session_id)
        .execute(fixture.store.pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_recording_is_compressed_stored_and_watched_with_a_fresh_link_each_time() {
    let (fixture, aws) = storing().await;
    let id = ended(&fixture, "stored").await;
    let path = format!("/api/v1/recordings/{id}");
    let (_, before) = read(&fixture, "GET", &path).await;
    assert_eq!(before["data"]["status"], "pending", "the provider's link is not handed out");
    assert!(before["data"].get("briefcase_link").is_none());

    assert!(fixture.state.store_next_recording(Utc::now()).await.unwrap());
    assert!(!fixture.state.store_next_recording(Utc::now()).await.unwrap(), "once is enough");
    let sent = aws.lock().unwrap().compressions.clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["source"], "https://recordings.example/original.mp4?signature=new");
    assert_eq!(sent[0]["ready_key"], format!("recordings/ready/{id}.mp4"));

    let (_, after) = read(&fixture, "GET", &path).await;
    let recording = &after["data"];
    assert_eq!((&recording["status"], &recording["storage"]), (&json!("available"), &json!("ready")));
    assert_eq!(recording["size_bytes"], 250_000);
    let link = recording["briefcase_link"].as_str().unwrap();
    assert!(link.contains(&format!("/videos/recordings/ready/{id}.mp4?")) && link.contains("X-Amz-Expires=3600"));
    let (_, list) = read(&fixture, "GET", "/api/v1/recordings").await;
    assert!(list["data"][0]["briefcase_link"].is_string());
    // Requesting what can be watched already changes nothing.
    let (status, same) = read(&fixture, "POST", &format!("{path}/request")).await;
    assert_eq!((status, &same["data"]["storage"]), (StatusCode::OK, &json!("ready")));
    assert!(aws.lock().unwrap().restores.is_empty());
}

#[tokio::test]
async fn an_archived_recording_comes_back_on_request() {
    let (fixture, aws) = storing().await;
    let id = ended(&fixture, "archived").await;
    fixture.state.store_next_recording(Utc::now()).await.unwrap();
    age(&fixture, &id, TimeDelta::days(3)).await;
    let path = format!("/api/v1/recordings/{id}");
    let archived = read(&fixture, "GET", &path).await.1["data"].clone();
    assert_eq!((&archived["status"], &archived["storage"]), (&json!("available"), &json!("archived")));
    assert!(archived.get("briefcase_link").is_none() && archived.get("ready_until").is_none());

    for _ in 0..2 {
        let (status, asked) = read(&fixture, "POST", &format!("{path}/request")).await;
        assert_eq!((status, &asked["data"]["storage"]), (StatusCode::OK, &json!("requested")));
        assert!(asked["data"]["requested_at"].is_string());
    }
    assert_eq!(aws.lock().unwrap().restores.len(), 1, "asking twice requests once");
    fixture.state.refresh_stored_recordings_once(Utc::now()).await.unwrap();
    assert_eq!(read(&fixture, "GET", &path).await.1["data"]["storage"], "requested", "still on its way");

    let until = Utc::now() + TimeDelta::days(7);
    let header = format!("ongoing-request=\"false\", expiry-date=\"{}\"", until.to_rfc2822());
    aws.lock().unwrap().objects.get_mut(&format!("recordings/archive/{id}.mp4")).unwrap().1 = Some(header);
    fixture.state.refresh_stored_recordings_once(Utc::now()).await.unwrap();
    let back = read(&fixture, "GET", &path).await.1["data"].clone();
    assert_eq!(back["storage"], "ready");
    assert!(back["briefcase_link"].as_str().unwrap().contains(&format!("/recordings/archive/{id}.mp4?")));
}

#[tokio::test]
async fn trouble_is_retried_and_a_stored_video_is_never_made_twice() {
    let (fixture, aws) = storing().await;
    let id = ended(&fixture, "trouble").await;
    aws.lock().unwrap().broken = true;
    assert!(fixture.state.store_next_recording(Utc::now()).await.unwrap());
    assert!(!fixture.state.store_next_recording(Utc::now()).await.unwrap(), "it waits before the next try");
    aws.lock().unwrap().broken = false;
    // The earlier try had stored the video, but its answer was lost.
    aws.lock().unwrap().objects.insert(format!("recordings/archive/{id}.mp4"), (Utc::now(), None));
    assert!(fixture.state.store_next_recording(Utc::now() + TimeDelta::minutes(6)).await.unwrap());
    assert!(aws.lock().unwrap().compressions.is_empty());
    let recording = fixture.store.recording("browser", &owner(), &id, &fixture.state.secrets).await.unwrap();
    assert_eq!(recording.storage, Some(RecordingStorage::Ready));

    // The archive is down when someone asks.
    age(&fixture, &id, TimeDelta::days(2)).await;
    aws.lock().unwrap().broken = true;
    let (status, body) = read(&fixture, "POST", &format!("/api/v1/recordings/{id}/request")).await;
    assert_eq!((status, &body["error"]["code"]), (StatusCode::SERVICE_UNAVAILABLE, &json!("archive_unavailable")));
    assert_eq!(read(&fixture, "GET", &format!("/api/v1/recordings/{id}")).await.1["data"]["storage"], "archived");
}

#[tokio::test]
async fn recordings_end_when_the_provider_or_the_archive_has_deleted_them() {
    let (fixture, _aws) = storing().await;
    let (kept, lost) = (ended(&fixture, "kept").await, ended(&fixture, "lost").await);
    let long_ago = (Utc::now() - SOURCE_LASTS - TimeDelta::hours(1)).to_rfc3339();
    sqlx::query("UPDATE sessions SET ended_at = $1 WHERE id = $2")
        .bind(long_ago)
        .bind(&lost)
        .execute(fixture.store.pool())
        .await
        .unwrap();
    fixture.state.refresh_stored_recordings_once(Utc::now()).await.unwrap();
    let (status, gone) = read(&fixture, "GET", &format!("/api/v1/recordings/{lost}")).await;
    assert_eq!((status, &gone["data"]["status"]), (StatusCode::OK, &json!("failed")));
    assert_eq!(gone["data"]["delivery_error"], "recording_expired");
    let (status, refused) = read(&fixture, "POST", &format!("/api/v1/recordings/{lost}/request")).await;
    assert_eq!((status, &refused["error"]["code"]), (StatusCode::CONFLICT, &json!("invalid_state")));

    let old = ended(&fixture, "old").await;
    sqlx::query("UPDATE sessions SET provider_recording_url_enc = 'sealed', started_at = '2999-01-01T00:00:00Z' WHERE id = $1")
        .bind(&old)
        .execute(fixture.store.pool())
        .await
        .unwrap();
    let claim = fixture.store.claim_recording_to_store(Utc::now(), Utc::now() + TimeDelta::minutes(20)).await.unwrap().unwrap();
    assert_eq!(claim.session_id, old, "the newest session comes first");
    assert!(fixture.store.fail_recording_storage(&claim, "native_recording_unavailable", Utc::now()).await.unwrap());
    let reason: String = sqlx::query_scalar("SELECT last_error FROM recording_artifacts WHERE session_id = $1 AND kind = 'video'")
        .bind(&old)
        .fetch_one(fixture.store.pool())
        .await
        .unwrap();
    assert_eq!(reason, "recording_expired", "the provider had it once");

    assert!(fixture.state.store_next_recording(Utc::now()).await.unwrap(), "only the lost one is given up");
    age(&fixture, &kept, KEEP_FOR).await;
    fixture.state.refresh_stored_recordings_once(Utc::now()).await.unwrap();
    let recording = fixture.store.recording("browser", &owner(), &kept, &fixture.state.secrets).await.unwrap();
    assert_eq!((recording.status, recording.storage), (RecordingStatus::Trashed, None));
}

#[tokio::test]
async fn trouble_on_our_side_never_costs_a_recording() {
    let (fixture, aws) = storing().await;
    let id = ended(&fixture, "patient").await;
    let tries = async || -> i64 {
        sqlx::query_scalar("SELECT attempts FROM outbox WHERE id = $1")
            .bind(format!("recording.store:{id}"))
            .fetch_one(fixture.store.pool())
            .await
            .unwrap()
    };
    let mut now = Utc::now();
    let mut later = || {
        now += TimeDelta::hours(13);
        now
    };
    let away = |fixture: &Fixture, away: bool| fixture.browser.state.lock().unwrap().unreachable = away;
    for turn in 0..24 {
        aws.lock().unwrap().denied = turn < 12;
        away(&fixture, turn >= 12);
        assert!(fixture.state.store_next_recording(later()).await.unwrap(), "it is still waiting after {turn}");
        assert_eq!(tries().await, 0);
    }
    // What is wrong with the recording itself does count.
    away(&fixture, false);
    aws.lock().unwrap().fails = true;
    for turn in 1..=9 {
        assert!(fixture.state.store_next_recording(later()).await.unwrap());
        assert_eq!(tries().await, turn);
    }
    aws.lock().unwrap().fails = false;
    assert!(fixture.state.store_next_recording(later()).await.unwrap());
    let recording = fixture.store.recording("browser", &owner(), &id, &fixture.state.secrets).await.unwrap();
    assert_eq!(recording.storage, Some(RecordingStorage::Ready));

    let hopeless = ended(&fixture, "hopeless").await;
    aws.lock().unwrap().fails = true;
    for _ in 0..10 {
        assert!(fixture.state.store_next_recording(later()).await.unwrap());
    }
    assert!(!fixture.state.store_next_recording(later()).await.unwrap(), "ten tries are enough");
    let recording = fixture.store.recording("browser", &owner(), &hopeless, &fixture.state.secrets).await.unwrap();
    assert_eq!(recording.status, RecordingStatus::Failed);
}
