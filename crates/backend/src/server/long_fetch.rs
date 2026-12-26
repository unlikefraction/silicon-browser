//! Reading many pages can take minutes, and proxies give up on a connection which stays silent.
//!
//! Done soon, the answer is an ordinary one with its status. Otherwise the status 200 goes out first, then
//! a space from time to time, which JSON ignores, and the answer at the end. From then on the request cannot
//! fail as a whole any more, so whatever goes wrong becomes the error of the pages it concerns.

use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::body::{Body, Bytes};
use silicon_browser_shared::{FetchItem, FetchStatus};

use super::*;
use crate::providers::FetchResultBudget;

/// How long a request stays silent.
pub(super) const PATIENCE: Duration = Duration::from_secs(15);

type Loading = Pin<Box<dyn Future<Output = Result<FetchResponse, ApiFailure>> + Send>>;

pub(super) async fn fetch(
    State(state): State<AppState>,
    scope: Scope,
    payload: Result<Json<FetchRequest>, JsonRejection>,
) -> Result<Response, ApiFailure> {
    let request = json_payload(payload)?;
    request.validate().map_err(ApiFailure::validation)?;
    state.needs_the_real_thing()?;
    let pool = state.search.clone().ok_or_else(ApiFailure::discovery_unavailable)?;
    let patience = state.fetch_patience;
    let begun = Arc::new(AtomicBool::new(false));
    // It belongs to this request, not to a task of its own: when the caller is gone, it is dropped and loads no more.
    let mut loading: Loading = Box::pin(load(state, pool, actor_key(&scope), request, begun.clone()));
    if let Ok(answer) = tokio::time::timeout(patience, &mut loading).await {
        return Ok(success(answer?).into_response());
    }
    begun.store(true, Ordering::Relaxed);

    let space = || Ok::<_, std::convert::Infallible>(Bytes::from_static(b" "));
    let body = futures_util::stream::unfold((Some(loading), true), move |(loading, first)| async move {
        let mut loading = loading?;
        if first {
            return Some((space(), (Some(loading), false)));
        }
        match tokio::time::timeout(patience, &mut loading).await {
            Ok(answer) => Some((Ok(encode(answer)), (None, false))),
            Err(_) => Some((space(), (Some(loading), false))),
        }
    });
    let headers = [
        ("content-type", "application/json"),
        // Both ask proxies to pass every space on at once.
        ("cache-control", "no-store, no-transform"),
        ("x-accel-buffering", "no"),
    ];
    Ok((headers, Body::from_stream(body)).into_response())
}

fn encode(answer: Result<FetchResponse, ApiFailure>) -> Bytes {
    let encoded = match answer {
        Ok(pages) => serde_json::to_vec(&Envelope::new(pages)),
        // `load` gives no error any more once the answer has begun.
        Err(failure) => serde_json::to_vec(&ApiErrorEnvelope { error: failure.into_api_error() }),
    };
    encoded.expect("pages and errors are plain JSON").into()
}

async fn load(
    state: AppState,
    pool: Arc<FairSearchPool>,
    actor: String,
    request: FetchRequest,
    begun: Arc<AtomicBool>,
) -> Result<FetchResponse, ApiFailure> {
    pool.check_fetch(&actor, &request)?;
    let has_begun = || begun.load(Ordering::Relaxed);
    let mut items = Vec::with_capacity(request.urls.len());
    let mut budget = FetchResultBudget::default();
    let mut queued_ms = 0_u64;
    for (number, urls) in request.urls.chunks(FetchRequest::UPSTREAM_BATCH_SIZE).enumerate() {
        // A copy which stops begins no new group. One which only waits for its turn has not begun.
        let give_up = async {
            state.stopped().await;
            while !has_begun() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        let loaded = if has_begun() && state.is_stopping() {
            Ok(None)
        } else {
            tokio::select! {
                biased;
                // It has too little time left for the group it is loading. The others are kept.
                () = state.out_of_time() => Ok(None),
                loaded = pool.fetch_group(&actor, &request, urls, give_up) => loaded,
            }
        };
        match loaded {
            Ok(Some(pages)) => {
                queued_ms = queued_ms.saturating_add(pages.queued_ms);
                for page in pages.items {
                    match budget.add(&page) {
                        Ok(()) => items.push(page),
                        Err(error) if !has_begun() => return Err(error.into()),
                        Err(_) => items.push(without(
                            &page.url,
                            ApiFailure::new(
                                StatusCode::BAD_GATEWAY,
                                "answer_full",
                                "this answer has no room left for the page; ask for it in a request of its own",
                            )
                            .into_api_error(),
                        )),
                    }
                }
            }
            Ok(None) => {
                let mut failure = ApiFailure::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "not_loaded",
                    "the server is restarting, so this page was not loaded; try again",
                );
                failure.retry_after_ms = Some(1_000);
                let error = failure.into_api_error();
                let missing = &request.urls[number * FetchRequest::UPSTREAM_BATCH_SIZE..];
                items.extend(missing.iter().map(|url| without(url, error.clone())));
                break;
            }
            Err(error) if !has_begun() => return Err(error.into()),
            Err(error) => {
                let error_kind = provider_error_kind(&error);
                let error = ApiFailure::from(error).into_api_error();
                tracing::warn!(request_id = error.request_id, error_kind, "a group of pages could not be loaded");
                items.extend(urls.iter().map(|url| without(url, error.clone())));
            }
        }
    }
    Ok(FetchResponse { items, queued_ms })
}

fn without(url: &str, error: ApiError) -> FetchItem {
    FetchItem {
        url: url.into(),
        status: FetchStatus::Error,
        content: None,
        links: Vec::new(),
        image_links: Vec::new(),
        error: Some(error),
        cached: false,
    }
}
