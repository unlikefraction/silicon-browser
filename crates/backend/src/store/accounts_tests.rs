use super::*;
#[tokio::test]
async fn records_of_the_retired_identity_service_are_refused_and_left_alone() {
    for legacy in [
        "INSERT INTO identity_projection VALUES ('org-1','legacy-owner','si:legacy','silicon','now')",
        "INSERT INTO login_attempts(id,identity_kind,state_digest,expires_at) VALUES ('old-login','carbon','digest',1)",
        "INSERT INTO recording_obo_authorizations(id,org_id,principal_id,membership_id,actor_id,retry_key,request_cipher,state_cipher,state_digest,expires_at) VALUES ('old-authorization','o','p','m','a','r','c','c','d',1)",
        "INSERT INTO recording_obo_grants(org_id,principal_id,membership_id,actor_id,tokens_cipher) VALUES ('o','p','m','a','c')",
        "INSERT INTO delivery_credentials(id,org_id,actor_id,principal_id,membership_id,actor_kind,enabled,state,enrollment_digest,encrypted_payload,created_at,updated_at) VALUES ('old','o','a','p','m','silicon',1,'ready','d','c',1,1)",
        "INSERT INTO iam_webhook_receipts VALUES ('event','type','aggregate',1,'now')",
        "INSERT INTO testing_environments VALUES ('old-world','id','credentials')",
        "INSERT INTO public_identifier_schema VALUES (1,'old-schema',NULL)",
        "INSERT INTO discovery_log(id,org_id,actor_id,kind,purpose,item_count,created_at) VALUES ('other-workspace','org-1','0080c488-a9e9-4c22-aa91-1c7a639f1d7b','search','history',1,'now')",
    ] {
        let store = Store::for_test().await;
        store.ensure_accounts_database().await.unwrap();
        sqlx::query(legacy).execute(store.pool()).await.unwrap();
        let refused = store.ensure_accounts_database().await.unwrap_err().to_string();
        assert!(refused.contains("IAM-owned"), "{legacy}: {refused}");
    }
}
#[tokio::test]
async fn native_recording_links_require_visibility_and_safe_provider_urls() {
    let store = Store::for_test().await;
    let secrets = SecretBox::new(&[7; 32]);
    let owner = Identity {
        id: "0080c488-a9e9-4c22-aa91-1c7a639f1d7b".into(),
        name: "c:ada".into(),
        kind: IdentityKind::Carbon,
        tags: vec![],
        verified_aliases: vec![],
    };
    let other = Identity {
        id: "bc0f6684-df51-4d9f-b945-bbdf88e599ad".into(),
        name: "si:worker".into(),
        kind: IdentityKind::Silicon,
        tags: vec![],
        verified_aliases: vec![],
    };
    let request = SessionCreate::incognito(
        "Accounts recording",
        "native provider replay",
        silicon_browser_shared::SessionTtl::Minutes15,
    );
    let reserved = store.reserve_session("browser", &owner, &request, Utc::now()).await.unwrap();
    let provider = ProviderSession {
        id: "remote-browser".into(),
        cdp_url: "wss://provider.example/cdp".into(),
        live_url: "https://provider.example/live".into(),
        recording_url: Some("https://provider.example/video?capability=private".into()),
    };
    store.activate_session("browser", &reserved.id, &provider, &secrets, Utc::now()).await.unwrap();
    store
        .begin_end_session("browser", &owner, &reserved.id, &SessionEnd { note: "done".into() }, &secrets)
        .await
        .unwrap();
    store.mark_recording_pending("browser", &reserved.id, 1000, 0).await.unwrap();
    store.finalize_end_session("browser", &reserved.id, Utc::now()).await.unwrap();
    let recording = store.recording("browser", &owner, &reserved.id, &secrets).await.unwrap();
    assert_eq!(recording.status, RecordingStatus::Available);
    assert_eq!(recording.briefcase_link.as_deref(), Some("https://provider.example/video?capability=private"));
    assert!(recording.briefcase_path.is_empty());
    assert!(store.recording("browser", &other, &reserved.id, &secrets).await.is_err());
    for unsafe_url in [
        "http://provider.example/video",
        "https://127.0.0.1/video",
        "https://user:secret@provider.example/video",
        "javascript:alert(1)",
    ] {
        store.remember_provider_recording_url("browser", &reserved.id, unsafe_url, &secrets).await.unwrap();
        let recording = store.recording("browser", &owner, &reserved.id, &secrets).await.unwrap();
        assert!(recording.briefcase_link.is_none());
        assert_eq!(recording.status, RecordingStatus::Pending);
    }
    store.ensure_accounts_database().await.unwrap();
}

#[tokio::test]
async fn account_ids_from_before_the_change_to_uuids_are_refused() {
    let store = Store::for_test().await;
    sqlx::query("INSERT INTO discovery_log(id,org_id,actor_id,kind,purpose,item_count,created_at) VALUES('legacy','browser','Ab1','search','history',1,'now')").execute(store.pool()).await.unwrap();
    assert!(store.ensure_accounts_database().await.is_err());
    sqlx::query("UPDATE discovery_log SET actor_id='0080c488-a9e9-4c22-aa91-1c7a639f1d7b'")
        .execute(store.pool())
        .await
        .unwrap();
    store.ensure_accounts_database().await.unwrap();
}

#[tokio::test]
async fn a_server_starts_only_on_a_database_with_its_migrations() {
    let database = test_database::TestDatabase::new().await;
    let refused = Store::connect(&database.url, 5).await.err().unwrap().to_string();
    assert!(refused.contains("lacks migration 1 ") && refused.contains("silicon-browser-backend migrate"), "{refused}");
    migrate(&database.url).await.unwrap();
    migrate(&database.url).await.unwrap();
    let store = Store::connect(&database.url, 5).await.unwrap();
    // A newer release has been here. Its additions neither stop this one nor get undone by it.
    sqlx::query(
        "INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(9999,'newer',TRUE,'\\x00',1)",
    )
    .execute(store.pool())
    .await
    .unwrap();
    Store::connect(&database.url, 5).await.unwrap();
    migrate(&database.url).await.unwrap();
    sqlx::query("UPDATE _sqlx_migrations SET checksum='\\x00' WHERE version=1").execute(store.pool()).await.unwrap();
    let refused = Store::connect(&database.url, 5).await.err().unwrap().to_string();
    assert!(refused.contains("is not the one this release knows"), "{refused}");
    store.pool.close().await;
}

#[tokio::test]
async fn only_postgres_addresses_are_accepted_and_none_is_repeated() {
    for (address, reason) in [
        ("sqlite://silicon-browser-accounts.db?mode=rwc", "Postgres now"),
        ("sqlite::memory:", "Postgres now"),
        ("mysql://user:hidden@db.example/browser", "must be a postgres:// address"),
        ("hidden", "must be a postgres:// address"),
        ("postgres://user:hidden@db.example:notaport/browser", "not a valid postgres:// address"),
    ] {
        for refused in [Store::connect(address, 5).await.err().unwrap(), migrate(address).await.unwrap_err()] {
            let refused = refused.to_string();
            assert!(refused.contains(reason) && !refused.contains("hidden"), "{address}: {refused}");
        }
    }
    assert!(Store::connect("postgres://db.example/browser", 1).await.is_err(), "one connection only listens");
}

#[tokio::test]
async fn sessions_ask_for_english_unless_told_otherwise() {
    let store = Store::for_test().await;
    let secrets = SecretBox::new(&[7; 32]);
    let owner = Identity {
        id: "11111111-1111-4111-8111-111111111115".into(),
        name: "Owner".into(),
        kind: IdentityKind::Silicon,
        tags: Vec::new(),
        verified_aliases: Vec::new(),
    };
    let now = Utc::now();
    let mut wanted = Vec::new();
    for (language, keeper) in [(None, false), (Some("fr-FR"), true), (Some("location"), false)] {
        let mut request = SessionCreate::incognito("language", "page language", SessionTtl::Minutes15);
        request.language = language.map(|value| value.parse().unwrap());
        let session = store.reserve_session("browser", &owner, &request, now).await.unwrap();
        assert_eq!(session.language.as_ref().unwrap().as_str(), language.unwrap_or("en-US"));
        let runtime = ProviderSession {
            id: format!("provider-{}", session.id),
            cdp_url: format!("wss://remote.example/{}", session.id),
            live_url: "https://live.example".into(),
            recording_url: None,
        };
        // A browser that has not started yet has nothing to connect to.
        assert_eq!(store.language_targets(&secrets, now).await.unwrap().len(), wanted.len());
        store.activate_session("browser", &session.id, &runtime, &secrets, now).await.unwrap();
        if keeper {
            wanted.push((session.id, runtime.cdp_url));
        }
    }
    let targets = store.language_targets(&secrets, now).await.unwrap();
    let found: Vec<_> = targets.into_iter().map(|target| (target.session_id, target.cdp_url)).collect();
    assert_eq!(found, wanted);
    assert!(store.language_targets(&secrets, now + ChronoDuration::hours(1)).await.unwrap().is_empty());
    // Sessions from before this was recorded are shown without a language and left alone.
    sqlx::query("UPDATE sessions SET language = NULL").execute(&store.pool).await.unwrap();
    assert!(store.language_targets(&secrets, now).await.unwrap().is_empty());
    assert!(store.sessions("browser", &owner).await.unwrap().iter().all(|session| session.language.is_none()));
}
