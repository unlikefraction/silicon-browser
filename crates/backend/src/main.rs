use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use silicon_browser_backend::auth::AccountsIdentityProvider;
use silicon_browser_backend::auth_cache::AuthorizationCache;
use silicon_browser_backend::aws::Aws;
use silicon_browser_backend::config::{Config, address_flags, database_url};
use silicon_browser_backend::copies::{Message, listen};
use silicon_browser_backend::crypto::SecretBox;
use silicon_browser_backend::language::LanguageKeepers;
use silicon_browser_backend::providers::{BrowserProvider, BrowserUseV3, FairSearchPool, PracticeBrowser};
use silicon_browser_backend::recordings::RecordingStore;
use silicon_browser_backend::store::{Store, migrate};
use silicon_browser_backend::{AppState, production_router, spawn_ttl_reaper, webhook};
use tokio::time::{Instant, timeout_at};

const USAGE: &str = "usage: silicon-browser-backend [serve] [--browser-url URL] [--browser-backend-url URL] \
                     [--accounts-backend-url URL], or silicon-browser-backend migrate";

/// Requests still arrive for a moment after a copy is told to stop, until everybody knows.
const STILL_ANSWERING: Duration = Duration::from_secs(3);
/// Before the connections are closed, for long requests to send what they have.
const LAST_ANSWERS: Duration = Duration::from_secs(2);
/// The last part of `SB_STOP_SECONDS`, when nothing runs any more and claims are given back.
const GIVING_BACK: Duration = Duration::from_secs(4);

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .json()
        .flatten_event(true)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "silicon_browser_backend=info".into()),
        )
        .with_target(false)
        .init();
    // The usual text is not JSON, and its message may repeat what a request contained.
    std::panic::set_hook(Box::new(|panic| {
        let place = panic.location().map(ToString::to_string).unwrap_or_default();
        tracing::error!(place, "a task panicked");
    }));

    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "stopped");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("migrate") if args.len() == 1 => {
            migrate(&database_url()?).await.map_err(|error| error.to_string())?;
            tracing::info!("the database is up to date");
            Ok(())
        }
        Some("migrate") => Err(format!("migrate takes no options. {USAGE}")),
        Some("serve") => serve(&args[1..]).await,
        _ => serve(&args).await,
    }
}

async fn serve(args: &[String]) -> Result<(), String> {
    // First of all: as the first process of a container, a program without this is not stopped by SIGTERM.
    let mut told_to_stop = std::pin::pin!(stop_signal()?);
    let flags = address_flags(args).map_err(|error| format!("{error}. {USAGE}"))?;
    let config = Config::from_env(&flags)?;
    let (state, app) = tokio::select! {
        prepared = prepare(&config) => prepared?,
        () = &mut told_to_stop => return Ok(()),
    };
    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .map_err(|error| format!("could not bind {}: {error}", config.bind))?;
    tracing::info!(address = %config.bind, "Silicon Browser backend listening");
    let mut timers = spawn_ttl_reaper(state.clone(), Duration::from_secs(15));

    let (close, closed) = tokio::sync::oneshot::channel::<()>();
    let mut server = tokio::spawn(
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = closed.await;
            })
            .into_future(),
    );
    tokio::select! {
        () = &mut told_to_stop => {}
        ended = &mut server => {
            return Err(format!("the HTTP server ended by itself: {ended:?}"));
        }
    }

    let deadline = Instant::now() + config.stop_within.saturating_sub(GIVING_BACK);
    tracing::info!("stopping");
    let handing_over = tokio::time::timeout(STILL_ANSWERING, state.stop(deadline - LAST_ANSWERS));
    let _ = tokio::join!(tokio::time::sleep(STILL_ANSWERING), handing_over);
    let _ = close.send(());
    let requests = timeout_at(deadline, &mut server).await.is_ok();
    let work = timeout_at(deadline, &mut timers).await.is_ok();
    // Nothing may run any more when the claims go back.
    server.abort();
    timers.abort();
    if tokio::time::timeout(GIVING_BACK / 2, state.give_back()).await.is_err() {
        tracing::warn!("claims were not given back in time; they end by themselves");
    }
    tracing::info!(requests_finished = requests, timers_finished = work, "stopped");
    Ok(())
}

async fn prepare(config: &Config) -> Result<(AppState, Router), String> {
    let store =
        Store::connect(&config.database_url, config.database_connections).await.map_err(|error| error.to_string())?;
    store.ensure_accounts_database().await.map_err(|error| error.to_string())?;
    let cache = Arc::new(AuthorizationCache::default());
    let webhook = config
        .accounts_webhook_secret
        .as_deref()
        .map(|secret| webhook::router(store.clone(), cache.clone(), secret, &config.accounts_app_id))
        .transpose()?;
    let identity = AccountsIdentityProvider::connect(
        &config.accounts_backend_url,
        config.accounts_app_id.clone(),
        config.accounts_app_secret.clone(),
    )
    .await
    .map_err(|error| error.to_string())?
    .with_authorization_cache(cache.clone())
    .with_store(store.clone());
    let browser: Arc<dyn BrowserProvider> = if config.practice_copy {
        Arc::new(PracticeBrowser)
    } else {
        Arc::new(
            BrowserUseV3::with_base_url(&config.browser_use_api_key, &config.browser_use_api_url)
                .map_err(|error| error.to_string())?,
        )
    };
    let search = if config.practice_copy {
        None
    } else if config.tinyfish_api_keys.is_empty() {
        tracing::warn!("TinyFish is not configured; search and fetch endpoints will return 503");
        None
    } else {
        Some(Arc::new(
            FairSearchPool::from_tinyfish_api_keys(
                &config.tinyfish_api_keys,
                &config.tinyfish_search_url,
                &config.tinyfish_fetch_url,
                Some(&store),
            )
            .map_err(|error| error.to_string())?,
        ))
    };
    let state = AppState::new(
        &config.origin,
        store.clone(),
        SecretBox::new(&config.encryption_key),
        Arc::new(identity),
        browser,
        search,
    )?
    .with_backend_url(&config.backend_url);
    let state = if config.practice_copy {
        tracing::warn!(
            "this is a practice copy: apart from sign-in with Accounts it calls no outside service, connects to no \
             browser, runs no timer and reads no stored secret"
        );
        state.for_practice()
    } else {
        state.with_language_keepers(LanguageKeepers::new()?.with_store(store.clone()))
    };
    let state = match &config.recordings {
        _ if config.practice_copy => state,
        Some(settings) => {
            let aws = Aws::new(&settings.region, |name| std::env::var(name).ok())?
                .with_endpoints(settings.s3_url.as_deref(), settings.lambda_url.as_deref())?;
            aws.check().await;
            state.with_recording_store(RecordingStore::new(aws, settings.bucket.clone(), settings.compressor.clone()))
        }
        None => {
            tracing::warn!("recordings are not stored; links to them stop working after an hour");
            state
        }
    };
    tokio::spawn(listen(store, {
        let state = state.clone();
        move |message| {
            if matches!(message, Message::AccountsChanged | Message::Missed) {
                cache.invalidate();
            }
            state.hear(&message);
        }
    }));
    let mut app = production_router(state.clone());
    if let Some(webhook) = webhook {
        app = app.merge(webhook);
    }
    Ok((state, app))
}

/// Listens from the moment this is called, not from the first wait.
#[cfg(unix)]
fn stop_signal() -> Result<impl Future<Output = ()>, String> {
    use tokio::signal::unix::{SignalKind, signal};
    let listen = |kind| signal(kind).map_err(|error| format!("could not listen for the stop signal: {error}"));
    let (mut terminate, mut interrupt) = (listen(SignalKind::terminate())?, listen(SignalKind::interrupt())?);
    Ok(async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
    })
}

#[cfg(not(unix))]
fn stop_signal() -> Result<impl Future<Output = ()>, String> {
    Ok(async {
        let _ = tokio::signal::ctrl_c().await;
    })
}
