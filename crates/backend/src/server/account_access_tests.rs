use super::*;
use crate::auth::AccountIdentity;

const OWNER: &str = "0080c488-a9e9-4c22-aa91-1c7a639f1d7b";
const CARBON: &str = "bc0f6684-df51-4d9f-b945-bbdf88e599ad";
const WORKER: &str = "11111111-1111-4111-8111-111111111111";
const OTHER: &str = "22222222-2222-4222-8222-222222222222";

fn account(uuid: &str, id: &str, kind: IdentityKind) -> AccountIdentity {
    AccountIdentity { uuid: uuid.into(), public_id: id.into(), kind }
}

fn sign_in(fixture: &Fixture, token: &str, account: &AccountIdentity) {
    let mut identity = principal(&account.uuid, account.kind, false);
    identity.public_id = Some(account.public_id.clone());
    fixture.identity.allow_identity(token, identity);
}

async fn accounts_fixture() -> Fixture {
    let fixture = fixture().await;
    sign_in(&fixture, "oat_owner", &account(OWNER, "si:owner", IdentityKind::Silicon));
    fixture
}

async fn create(fixture: &Fixture, access: Value) -> Value {
    let (status, _, body) = request(
        &fixture.app, "POST", "/api/v1/profiles", Some(("oat_owner", "browser")),
        Some(json!({"name":"Shared profile","location":"in","access":access})),
    ).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    data(&body)
}

#[tokio::test]
async fn ids_resolve_globally_and_pending_ids_bind_once_on_verified_sign_in() {
    let fixture = accounts_fixture().await;
    let carbon = account(CARBON, "c:alice", IdentityKind::Carbon);
    fixture.identity.set_account_lookup("c:alice", Ok(Some(carbon.clone())));
    let profile = create(&fixture, json!(["c:alice", "@c:alice", "si:future"])).await;
    let path = format!("/api/v1/profiles/{}", profile["id"].as_str().unwrap());
    assert_eq!(profile["access"], json!([format!("@{OWNER}"), format!("@{CARBON}"), "@si:future"]));
    assert_eq!(profile["access_grants"][1], json!({"selector":format!("@{CARBON}"),"id":"c:alice","pending":false}));
    assert_eq!(profile["access_grants"][2], json!({"selector":"@si:future","id":"si:future","pending":true}));
    sign_in(&fixture, "carbon", &carbon);
    assert_eq!(request(&fixture.app, "GET", &path, Some(("carbon", "browser")), None).await.0, StatusCode::OK);

    let worker = account(WORKER, "si:future", IdentityKind::Silicon);
    sign_in(&fixture, "worker", &worker);
    // A token's display ID alone is insufficient to claim pending authority.
    assert_eq!(request(&fixture.app, "GET", &path, Some(("worker", "browser")), None).await.0, StatusCode::NOT_FOUND);
    fixture.identity.set_account_lookup(WORKER, Ok(Some(worker.clone())));
    let (status, _, body) = request(&fixture.app, "GET", &path, Some(("worker", "browser")), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data(&body)["access"], json!([format!("@{OWNER}"), format!("@{CARBON}"), format!("@{WORKER}")]));
    assert_eq!(data(&body)["access_grants"][2]["pending"], false);

    let renamed = account(WORKER, "si:renamed", IdentityKind::Silicon);
    sign_in(&fixture, "worker", &renamed);
    assert_eq!(request(&fixture.app, "GET", &path, Some(("worker", "browser")), None).await.0, StatusCode::OK);
    let replacement = account(OTHER, "si:future", IdentityKind::Silicon);
    sign_in(&fixture, "other", &replacement);
    fixture.identity.set_account_lookup(OTHER, Ok(Some(replacement)));
    assert_eq!(request(&fixture.app, "GET", &path, Some(("other", "browser")), None).await.0, StatusCode::NOT_FOUND);
    let (_, _, body) = request(&fixture.app, "GET", &path, Some(("oat_owner", "browser")), None).await;
    assert_eq!(data(&body)["access_grants"][2]["id"], "si:renamed");
}

#[tokio::test]
async fn stale_display_ids_and_accounts_outages_cannot_claim_pending_access() {
    let fixture = accounts_fixture().await;
    let pending = create(&fixture, json!(["si:reserved"])).await;
    let path = format!("/api/v1/profiles/{}", pending["id"].as_str().unwrap());
    let worker = account(WORKER, "si:reserved", IdentityKind::Silicon);
    sign_in(&fixture, "worker", &worker);
    fixture.identity.set_account_lookup(WORKER, Ok(Some(account(WORKER, "si:renamed", IdentityKind::Silicon))));
    assert_eq!(request(&fixture.app, "GET", &path, Some(("worker", "browser")), None).await.0, StatusCode::NOT_FOUND);
    let available = create(&fixture, json!([WORKER])).await;
    fixture.identity.set_account_lookup(WORKER, Err(IdentityError::Upstream {
        kind: UpstreamFailure::Unavailable, request_id: None, retry_after: None,
    }));
    assert_eq!(request(&fixture.app, "GET", &path, Some(("worker", "browser")), None).await.0, StatusCode::NOT_FOUND);
    let available_path = format!("/api/v1/profiles/{}", available["id"].as_str().unwrap());
    assert_eq!(request(&fixture.app, "GET", &available_path, Some(("worker", "browser")), None).await.0, StatusCode::OK);
    // An upstream failure during creation cannot leave a pending grant or create a provider profile.
    fixture.identity.set_account_lookup("si:outage", Err(IdentityError::Upstream {
        kind: UpstreamFailure::RateLimited, request_id: None, retry_after: None,
    }));
    let count = fixture.browser.state.lock().unwrap().profiles.len();
    let (status, _, _) = request(&fixture.app, "POST", "/api/v1/profiles", Some(("oat_owner", "browser")),
        Some(json!({"name":"Must fail","location":"in","access":["si:outage"]}))).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(fixture.browser.state.lock().unwrap().profiles.len(), count);
    assert!(!fixture.store.has_pending_access(WORKSPACE, "si:outage").await.unwrap());
}

#[tokio::test]
async fn removing_a_pending_grant_before_join_prevents_later_access() {
    let fixture = accounts_fixture().await;
    let profile = create(&fixture, json!(["c:later"])).await;
    let path = format!("/api/v1/profiles/{}", profile["id"].as_str().unwrap());
    assert_eq!(request(&fixture.app, "PATCH", &path, Some(("oat_owner", "browser")), Some(json!({"access":[]}))).await.0, StatusCode::OK);
    let carbon = account(CARBON, "c:later", IdentityKind::Carbon);
    sign_in(&fixture, "carbon", &carbon);
    fixture.identity.set_account_lookup(CARBON, Ok(Some(carbon)));
    assert_eq!(request(&fixture.app, "GET", &path, Some(("carbon", "browser")), None).await.0, StatusCode::NOT_FOUND);
}
