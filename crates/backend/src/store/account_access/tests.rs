use super::*;
use chrono::TimeZone;

const OWNER: &str = "0080c488-a9e9-4c22-aa91-1c7a639f1d7b";
const TARGET: &str = "bc0f6684-df51-4d9f-b945-bbdf88e599ad";
const OTHER: &str = "6cfb43ce-3a3f-4f56-85eb-0990e8d93da4";

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 10, 15, 0, 0, 0).unwrap()
}
fn actor(uuid: &str, public_id: &str, kind: IdentityKind) -> Identity {
    Identity { id: uuid.into(), name: public_id.into(), kind, tags: vec![], verified_aliases: vec![] }
}
fn owner() -> Identity {
    actor(OWNER, "c:owner", IdentityKind::Carbon)
}
async fn profile(store: &Store, org: &str, suffix: &str, grants: &[&str]) -> Profile {
    store
        .create_profile(
            org,
            &owner(),
            &ProfileCreate { name: suffix.into(), location: "in".into(), access: AccessList::new(grants).unwrap() },
            &format!("provider-{suffix}"),
            &format!("fingerprint-{suffix}"),
            now(),
        )
        .await
        .unwrap()
}
async fn denied(store: &Store, org: &str, profile: &Profile, viewer: &Identity) {
    assert!(store.profile(org, viewer, &profile.id).await.is_err());
    assert!(store.provider_profile_id(org, viewer, &profile.id).await.is_err());
    assert!(store.profiles(org, viewer).await.unwrap().is_empty());
    let request = SessionCreate::with_profile(
        &profile.id,
        "Denied",
        "Pending share",
        silicon_browser_shared::SessionTtl::Minutes15,
    );
    assert!(store.reserve_session(org, viewer, &request, now()).await.is_err());
}

#[tokio::test]
async fn pending_grants_require_verified_binding_not_labels_display_names_or_aliases() {
    let store = Store::for_test().await;
    store.remember_account("browser", OWNER, "c:owner", IdentityKind::Carbon, now()).await.unwrap();
    let shared = profile(&store, "browser", "pending", &["@c:future"]).await;
    assert_eq!(
        shared.access_grants,
        vec![
            AccessGrant { selector: format!("@{OWNER}"), id: Some("c:owner".into()), pending: false },
            AccessGrant { selector: "@c:future".into(), id: Some("c:future".into()), pending: true },
        ]
    );
    let mut viewer = actor(TARGET, "c:future", IdentityKind::Carbon);
    viewer.verified_aliases.push("c:future".into());
    denied(&store, "browser", &shared, &viewer).await;
    store.remember_account("browser", TARGET, "c:future", IdentityKind::Carbon, now()).await.unwrap();
    denied(&store, "browser", &shared, &viewer).await;
    assert!(store.has_pending_access("browser", "c:future").await.unwrap());
    assert!(store.resolve_pending_access("browser", TARGET, "c:future", IdentityKind::Silicon, now()).await.is_err());
    assert_eq!(
        store.resolve_pending_access("browser", TARGET, "c:future", IdentityKind::Carbon, now()).await.unwrap(),
        1
    );
    let granted = store.profile("browser", &viewer, &shared.id).await.unwrap();
    assert_eq!(granted.access.as_slice(), [format!("@{OWNER}"), format!("@{TARGET}")]);
    assert_eq!(
        granted.access_grants[1],
        AccessGrant { selector: format!("@{TARGET}"), id: Some("c:future".into()), pending: false }
    );
    assert_eq!(granted.owner_id, shared.owner_id);
    assert_eq!(granted.fingerprint, shared.fingerprint);
    assert!(!store.has_pending_access("browser", "c:future").await.unwrap());
    // Postgres writes a new version of a row for each change, even one which changes nothing.
    let versions = || {
        sqlx::query_scalar::<_, Vec<String>>(
            "SELECT ARRAY(SELECT 'p' || ctid::text || xmin::text FROM profiles ORDER BY id) \
             || ARRAY(SELECT 'l' || ctid::text || xmin::text FROM accounts_handle_labels ORDER BY ctid)",
        )
        .fetch_one(store.pool())
    };
    let before = versions().await.unwrap();
    assert!(before.len() >= 2);
    store
        .remember_account("browser", TARGET, "c:future", IdentityKind::Carbon, now() + ChronoDuration::hours(1))
        .await
        .unwrap();
    assert_eq!(
        store.resolve_pending_access("browser", TARGET, "c:future", IdentityKind::Carbon, now()).await.unwrap(),
        0
    );
    assert_eq!(before, versions().await.unwrap(), "stable labels and resolved grants must not rewrite rows");
    store.ensure_accounts_database().await.unwrap();
}

#[tokio::test]
async fn handle_rename_and_reuse_never_transfer_a_bound_uuid_grant() {
    let store = Store::for_test().await;
    let shared = profile(&store, "browser", "reuse", &["@si:future"]).await;
    store.resolve_pending_access("browser", TARGET, "si:future", IdentityKind::Silicon, now()).await.unwrap();
    store.remember_account("browser", TARGET, "si:renamed", IdentityKind::Silicon, now()).await.unwrap();
    assert_eq!(
        store.resolve_pending_access("browser", OTHER, "si:future", IdentityKind::Silicon, now()).await.unwrap(),
        0
    );
    let target = actor(TARGET, "si:renamed", IdentityKind::Silicon);
    let other = actor(OTHER, "si:future", IdentityKind::Silicon);
    assert_eq!(
        store.profile("browser", &target, &shared.id).await.unwrap().access_grants[1].id.as_deref(),
        Some("si:renamed")
    );
    denied(&store, "browser", &shared, &other).await;
    store.remember_account("browser", OTHER, "si:renamed", IdentityKind::Silicon, now()).await.unwrap();
    let retained = store.profile("browser", &target, &shared.id).await.unwrap();
    assert_eq!(retained.access_grants[1], AccessGrant { selector: format!("@{TARGET}"), id: None, pending: false });
    denied(&store, "browser", &shared, &other).await;
    let pending = profile(&store, "browser", "new-holder", &["@si:renamed"]).await;
    assert!(store.profile("browser", &other, &pending.id).await.is_err());
    assert_eq!(
        store.resolve_pending_access("browser", OTHER, "si:renamed", IdentityKind::Silicon, now()).await.unwrap(),
        1
    );
    assert!(store.profile("browser", &other, &pending.id).await.is_ok());
    assert!(store.profile("browser", &other, &shared.id).await.is_err());
    assert!(store.profile("browser", &target, &shared.id).await.is_ok());
    assert!(store.remember_account("browser", TARGET, "c:changed", IdentityKind::Carbon, now()).await.is_err());
}

#[tokio::test]
async fn binding_is_kind_and_partition_scoped_and_removed_shares_stay_removed() {
    let store = Store::for_test().await;
    let local = profile(&store, "browser", "local", &["@c:future", "@si:future"]).await;
    let isolated = profile(&store, "other-partition", "isolated", &["@c:future"]).await;
    assert_eq!(
        store.resolve_pending_access("browser", TARGET, "c:future", IdentityKind::Carbon, now()).await.unwrap(),
        1
    );
    let local = store.profile("browser", &owner(), &local.id).await.unwrap();
    assert_eq!(
        local.access_grants[2],
        AccessGrant { selector: "@si:future".into(), id: Some("si:future".into()), pending: true }
    );
    assert!(store.has_pending_access("other-partition", "c:future").await.unwrap());
    denied(&store, "other-partition", &isolated, &actor(TARGET, "c:future", IdentityKind::Carbon)).await;
    let removed = profile(&store, "browser", "removed", &["@c:removed"]).await;
    store
        .update_profile(
            "browser",
            &owner(),
            &removed.id,
            &ProfileUpdate { name: None, access: Some(AccessList::default()) },
        )
        .await
        .unwrap();
    assert_eq!(
        store.resolve_pending_access("browser", OTHER, "c:removed", IdentityKind::Carbon, now()).await.unwrap(),
        0
    );
    assert_eq!(store.profile("browser", &owner(), &removed.id).await.unwrap().access.as_slice(), [format!("@{OWNER}")]);
    assert!(store.profile("browser", &actor(OTHER, "c:removed", IdentityKind::Carbon), &removed.id).await.is_err());
}

#[tokio::test]
async fn pending_and_active_metadata_persist_across_restart_without_legacy_projection() {
    let store = Store::for_test().await;
    let shared = profile(&store, "browser", "persistent", &["@si:future", &format!("@{OTHER}")]).await;
    assert_eq!(shared.access_grants[2], AccessGrant { selector: format!("@{OTHER}"), id: None, pending: false });
    store.remember_account("browser", OTHER, "c:existing", IdentityKind::Carbon, now()).await.unwrap();
    let writer = store.begin_write().await.unwrap();
    tokio::time::timeout(
        Duration::from_secs(1),
        store.remember_account("browser", OTHER, "c:existing", IdentityKind::Carbon, now() + ChronoDuration::hours(1)),
    )
    .await
    .expect("unchanged labels must not wait for a database write lock")
    .unwrap();
    writer.rollback().await.unwrap();
    let restarted = store.second_copy().await;
    store.pool.close().await;
    let store = restarted;
    store.ensure_accounts_database().await.unwrap();
    let restored = store.profile("browser", &owner(), &shared.id).await.unwrap();
    assert_eq!(restored.access_grants[2].id.as_deref(), Some("c:existing"));
    assert!(restored.access_grants[1].pending);
    store.resolve_pending_access("browser", TARGET, "si:future", IdentityKind::Silicon, now()).await.unwrap();
    let restarted = store.second_copy().await;
    store.pool.close().await;
    let store = restarted;
    assert!(store.profile("browser", &actor(TARGET, "si:future", IdentityKind::Silicon), &shared.id).await.is_ok());
    assert!(!store.has_pending_access("browser", "si:future").await.unwrap());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM identity_projection").fetch_one(store.pool()).await.unwrap(),
        0
    );
    store.ensure_accounts_database().await.unwrap();
}

#[tokio::test]
async fn failed_claim_rolls_back_labels_and_binding_deduplicates_without_changing_owner() {
    let store = Store::for_test().await;
    let broken = profile(&store, "browser", "broken", &["@c:future"]).await;
    store.remember_account("browser", TARGET, "c:previous", IdentityKind::Carbon, now()).await.unwrap();
    store.remember_account("browser", OTHER, "c:future", IdentityKind::Carbon, now()).await.unwrap();
    sqlx::query("UPDATE profiles SET access_json='[\"@c:future\",42]' WHERE id=$1")
        .bind(&broken.id)
        .execute(store.pool())
        .await
        .unwrap();
    assert!(store.resolve_pending_access("browser", TARGET, "c:future", IdentityKind::Carbon, now()).await.is_err());
    let labels: Vec<(String, String)> =
        sqlx::query_as("SELECT account_uuid,public_id FROM accounts_handle_labels ORDER BY account_uuid")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert!(labels.contains(&(TARGET.into(), "c:previous".into())));
    assert!(labels.contains(&(OTHER.into(), "c:future".into())));
    sqlx::query("DELETE FROM profiles WHERE id=$1").bind(&broken.id).execute(store.pool()).await.unwrap();
    let shared = profile(&store, "browser", "dedup", &[&format!("@{TARGET}"), "@c:future"]).await;
    store.resolve_pending_access("browser", TARGET, "c:future", IdentityKind::Carbon, now()).await.unwrap();
    let shared = store.profile("browser", &owner(), &shared.id).await.unwrap();
    assert_eq!(shared.access.as_slice(), [format!("@{OWNER}"), format!("@{TARGET}")]);
    assert_eq!(shared.owner_id, OWNER);
}

#[tokio::test]
async fn synthetic_handle_owners_are_not_pending_and_are_never_rekeyed() {
    let store = Store::for_test().await;
    let legacy = actor("si:legacy", "si:legacy", IdentityKind::Silicon);
    let shared = store
        .create_profile(
            "browser",
            &legacy,
            &ProfileCreate { name: "Legacy fixture".into(), location: "in".into(), access: AccessList::default() },
            "provider-legacy",
            "fingerprint-legacy",
            now(),
        )
        .await
        .unwrap();
    assert_eq!(
        shared.access_grants,
        vec![AccessGrant { selector: "@si:legacy".into(), id: Some("si:legacy".into()), pending: false }]
    );
    assert!(!store.has_pending_access("browser", "si:legacy").await.unwrap());
    assert_eq!(
        store.resolve_pending_access("browser", TARGET, "si:legacy", IdentityKind::Silicon, now()).await.unwrap(),
        0
    );
    let retained = store.profile("browser", &legacy, &shared.id).await.unwrap();
    assert_eq!(retained.owner_id, legacy.id);
    assert_eq!(retained.access.as_slice(), ["@si:legacy"]);
    assert!(store.profile("browser", &actor(TARGET, "si:legacy", IdentityKind::Silicon), &shared.id).await.is_err());
}
