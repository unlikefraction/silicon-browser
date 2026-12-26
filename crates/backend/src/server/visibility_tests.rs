use super::*;

const CALLER: &str = "0080c488-a9e9-4c22-aa91-1c7a639f1d7b";

/// Every call which takes the ID of a profile, a session or its recording, with a body it would accept.
fn calls(profile: &str, session: &str) -> Vec<(&'static str, String, Option<Value>)> {
    vec![
        ("GET", format!("/api/v1/profiles/{profile}"), None),
        ("PATCH", format!("/api/v1/profiles/{profile}"), Some(json!({ "name": "Renamed" }))),
        ("PATCH", format!("/api/v1/profiles/{profile}"), Some(json!({ "access": [] }))),
        ("POST", format!("/api/v1/profiles/{profile}/end"), Some(json!({ "note": "done" }))),
        (
            "POST",
            "/api/v1/sessions".into(),
            Some(json!({ "profile_id": profile, "name": "Work", "description": "A task", "ttl": "15m" })),
        ),
        ("GET", format!("/api/v1/sessions/{session}"), None),
        ("POST", format!("/api/v1/sessions/{session}/end"), Some(json!({ "note": "done" }))),
        ("POST", format!("/api/v1/sessions/{session}/live"), None),
        ("POST", format!("/api/v1/sessions/{session}/live/redeem"), Some(json!({ "grant": "sb1.unknown" }))),
        ("GET", format!("/api/v1/sessions/{session}/connection"), None),
        ("GET", format!("/api/v1/sessions/{session}/logs"), None),
        ("POST", format!("/api/v1/sessions/{session}/commands"), Some(json!({}))),
        ("GET", format!("/api/v1/recordings/{session}"), None),
        ("POST", format!("/api/v1/recordings/{session}/request"), None),
        ("POST", format!("/api/v1/recordings/{session}/trash"), None),
        ("GET", format!("/api/v1/usage/{session}"), None),
        ("GET", format!("/api/v1/sessions?filter=profile:{profile}"), None),
        ("GET", format!("/api/v1/recordings?filter=profile:{profile}"), None),
        ("GET", format!("/api/v1/usage?filter=profile:{profile}"), None),
        ("GET", format!("/api/v1/usage?filter=session:{session}"), None),
    ]
}

async fn answer(fixture: &Fixture, bearer: &str, call: &(&'static str, String, Option<Value>)) -> (StatusCode, String) {
    let (status, _, body) =
        request(&fixture.app, call.0, &call.1, Some((bearer, "browser")), call.2.clone()).await;
    let mut body: Value = serde_json::from_slice(&body).unwrap();
    if let Some(error) = body.get_mut("error").and_then(Value::as_object_mut) {
        error.remove("request_id");
    }
    (status, body.to_string())
}

#[tokio::test]
async fn the_same_answer_for_everything_a_person_cannot_see() {
    let fixture = fixture().await;
    let auth = Some(("oat_owner", "browser"));
    let (_, _, body) = request(
        &fixture.app,
        "POST",
        "/api/v1/profiles",
        auth,
        Some(json!({ "name": "Private", "location": "us" })),
    )
    .await;
    let profile = data(&body)["id"].as_str().unwrap().to_owned();
    let start = json!({ "profile_id": profile, "name": "Private", "description": "A task", "ttl": "15m" });
    let (status, _, body) = request(&fixture.app, "POST", "/api/v1/sessions", auth, Some(start)).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let live = data(&body)["id"].as_str().unwrap().to_owned();
    let ended = seed_pending_recording_resolution(&fixture, "private", Utc::now()).await.id;
    let provisioning = {
        let wanted: ProfileCreate = serde_json::from_value(json!({ "name": "Not ready", "location": "us" })).unwrap();
        fixture.store.reserve_profile("browser", &owner(), &wanted, Utc::now()).await.unwrap().id
    };
    let before = fixture.browser.stopped();

    let mut compared = 0;
    for (hidden_profile, hidden_session) in [(&profile, &live), (&profile, &ended), (&provisioning, &ended)] {
        // An ID of the same kind which was never given to anything.
        let unknown = Uuid::now_v7().to_string();
        for (hidden, unknown) in calls(hidden_profile, hidden_session).iter().zip(calls(&unknown, &unknown)) {
            let seen = answer(&fixture, "oat_viewer", hidden).await;
            let nothing = answer(&fixture, "oat_viewer", &unknown).await;
            assert_eq!(seen, nothing, "{} {}", hidden.0, hidden.1);
            let private = [hidden_profile, hidden_session, &"Private".to_owned(), &"Not ready".to_owned()];
            assert!(private.iter().all(|value| !seen.1.contains(value.as_str())), "{seen:?}");
            compared += 1;
        }
    }
    assert_eq!(compared, 60);
    assert_eq!(fixture.browser.stopped(), before, "nothing was done to them either");
    let owned = fixture.store.profile("browser", &owner(), &profile).await.unwrap();
    assert_eq!((owned.name.as_str(), owned.status), ("Private", ProfileStatus::Active));

    // Somebody who sees a profile but does not own it learns that much.
    sqlx::query("UPDATE profiles SET access_json = $1 WHERE id = $2")
        .bind(json!(["@si:owner-1", "@c:viewer-1"]).to_string())
        .bind(&profile)
        .execute(fixture.store.pool())
        .await
        .unwrap();
    for call in calls(&profile, &live).iter().take(4) {
        let expected = if call.0 == "GET" { StatusCode::OK } else { StatusCode::FORBIDDEN };
        assert_eq!(answer(&fixture, "oat_viewer", call).await.0, expected, "{} {}", call.0, call.1);
    }
}

#[tokio::test]
async fn looking_something_up_never_waits_for_a_change() {
    let fixture = fixture().await;
    let hidden = seed_pending_recording_resolution(&fixture, "waiting", Utc::now()).await.id;
    let changing = fixture.store.begin_write().await.unwrap();
    for id in [hidden.as_str(), CALLER] {
        for call in calls(id, id) {
            let answered = tokio::time::timeout(Duration::from_secs(5), answer(&fixture, "oat_viewer", &call)).await;
            assert!(answered.is_ok(), "{} {}", call.0, call.1);
        }
    }
    changing.rollback().await.unwrap();
}
