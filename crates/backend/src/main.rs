use std::sync::Arc;
use std::time::Duration;

use silicon_browser_backend::auth::AccountsIdentityProvider;
use silicon_browser_backend::aws::Aws;
use silicon_browser_backend::config::{Config, address_flags};
use silicon_browser_backend::crypto::SecretBox;
use silicon_browser_backend::language::LanguageKeepers;
use silicon_browser_backend::providers::{BrowserUseV3, FairSearchPool};
use silicon_browser_backend::recordings::RecordingStore;
use silicon_browser_backend::store::Store;
use silicon_browser_backend::{AppState, production_router, spawn_ttl_reaper};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "silicon_browser_backend=info".into()),
        )
        .with_target(false)
        .compact()
        .init();

    if let Err(error) = run().await {
        tracing::error!(%error, "server stopped");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "--migrate-account-uuids") {
        return migrate_account_uuids(&args).await;
    }
    let flags = address_flags(&args).map_err(|error| {
        format!(
            "{error}. usage: silicon-browser-backend [--browser-url URL] [--browser-backend-url URL] \
             [--accounts-backend-url URL], or silicon-browser-backend --migrate-account-uuids MAP.csv \
             [--apply --writers-stopped]; IAM adoption is not supported."
        )
    })?;
    let config = Config::from_env(&flags)?;
    Store::preflight_accounts_database(&config.database_url).await.map_err(|error| error.to_string())?;
    let store = Store::connect(&config.database_url).await.map_err(|error| error.to_string())?;
    let cache = Arc::new(silicon_browser_backend::auth_cache::AuthorizationCache::default());
    store.ensure_accounts_database().await.map_err(|error| error.to_string())?;
    let webhook = config
        .accounts_webhook_secret
        .as_deref()
        .map(|secret| {
            silicon_browser_backend::webhook::router(store.clone(), cache.clone(), secret, &config.accounts_app_id)
        })
        .transpose()?;
    let identity = AccountsIdentityProvider::connect(
        &config.accounts_backend_url,
        config.accounts_app_id.clone(),
        config.accounts_app_secret.clone(),
    )
    .await
    .map_err(|error| error.to_string())?
    .with_authorization_cache(cache)
    .with_store(store.clone());
    let browser = BrowserUseV3::new(&config.browser_use_api_key).map_err(|error| error.to_string())?;
    let search = if config.tinyfish_api_keys.is_empty() {
        tracing::warn!("TinyFish is not configured; search and fetch endpoints will return 503");
        None
    } else {
        Some(Arc::new(
            FairSearchPool::from_tinyfish_api_keys(&config.tinyfish_api_keys).map_err(|error| error.to_string())?,
        ))
    };
    let state = AppState::new(
        &config.origin,
        store,
        SecretBox::new(&config.encryption_key),
        Arc::new(identity),
        Arc::new(browser),
        search,
    )?
    .with_backend_url(&config.backend_url)
    .with_language_keepers(LanguageKeepers::new()?);
    let state = match &config.recordings {
        Some(settings) => state.with_recording_store(RecordingStore::new(
            Aws::new(&settings.region, |name| std::env::var(name).ok())?,
            settings.bucket.clone(),
            settings.compressor.clone(),
        )),
        None => {
            tracing::warn!("recordings are not stored; links to them stop working after an hour");
            state
        }
    };
    let mut app = production_router(state.clone());
    if let Some(webhook) = webhook {
        app = app.merge(webhook);
    }
    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .map_err(|error| format!("could not bind {}: {error}", config.bind))?;
    tracing::info!(address = %config.bind, "Silicon Browser backend listening");
    let reaper = spawn_ttl_reaper(state, Duration::from_secs(15));
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|error| format!("HTTP server failed: {error}"));
    reaper.abort();
    result
}

async fn shutdown_signal() {
    let control_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "could not install Ctrl-C handler");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => tracing::error!(%error, "could not install termination handler"),
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = control_c => {},
        () = terminate => {},
    }
}

/// This offline path needs no Accounts/provider network access or credentials.
async fn migrate_account_uuids(args: &[String]) -> Result<(), String> {
    let apply = args.len() == 4 && args[2] == "--apply" && args[3] == "--writers-stopped";
    if args.len() != 2 && !apply {
        return Err("usage: silicon-browser-backend --migrate-account-uuids MAP.csv [--apply --writers-stopped]; use deploy/migrate_account_uuids.py for the guarded backup/apply/replay procedure".into());
    }
    let database = std::env::var("SB_DATABASE_URL")
        .map_err(|_| "SB_DATABASE_URL must explicitly name the existing Accounts database")?;
    let key =
        std::env::var("SB_ENCRYPTION_KEY").map_err(|_| "SB_ENCRYPTION_KEY is required to authenticate command logs")?;
    let mut decoded = [0_u8; 32];
    hex::decode_to_slice(key, &mut decoded).map_err(|_| "SB_ENCRYPTION_KEY must be 64 hexadecimal characters")?;
    let csv = std::fs::read(&args[1]).map_err(|error| format!("cannot read mapping: {error}"))?;
    let report =
        silicon_browser_backend::store::account_uuids::migrate(&database, &csv, &SecretBox::new(&decoded), apply)
            .await
            .map_err(|error| error.to_string())?;
    println!("{}", serde_json::to_string(&report).map_err(|error| error.to_string())?);
    Ok(())
}
