//! Fills recording storage in the background, and answers requests for archived recordings.

use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, TimeDelta, Utc};
use silicon_browser_shared::{Recording, RecordingStorage};

use super::{ApiFailure, AppState, Scope, success, validated_terminal_provider_session};
use crate::aws::{AwsError, Restore, Stored};
use crate::recordings::{RecordingStore, retry_after};
use crate::store::{RecordingSourceClaim, StoreError};

/// Longer than the longest compression, so two workers never compress the same video.
const LEASE: TimeDelta = TimeDelta::minutes(20);
const MAX_ATTEMPTS: u32 = 10;
/// A little longer than the time between two looks at the archive.
const ARCHIVE_CLAIM: Duration = Duration::from_secs(6 * 60);
/// How many videos may be compressed at once.
pub(super) const WORKERS: usize = 3;

enum Outcome {
    Stored(Stored),
    /// Nobody will ever get this video.
    Lost(&'static str),
    Later(String),
}

impl AppState {
    /// Store recordings instead of handing out the provider's links, which stop working after an hour.
    pub fn with_recording_store(mut self, recordings: RecordingStore) -> Self {
        self.recordings = Some(std::sync::Arc::new(recordings));
        self.store = self.store.with_stored_recordings();
        self
    }

    /// Store one recording. False when none is waiting.
    pub async fn store_next_recording(&self, now: DateTime<Utc>) -> Result<bool, StoreError> {
        let Some(recordings) = &self.recordings else { return Ok(false) };
        let Some(claim) = self.store.claim_recording_to_store(now, now + LEASE).await? else { return Ok(false) };
        let session_id = claim.session_id.as_str();
        // Compressing can take 15 minutes, and goes on without this call. So a copy which stops leaves it, and
        // leaves the claim as it is: until it ends nobody starts a second run, and whoever is next looks for
        // the finished video first.
        let outcome = tokio::select! {
            biased;
            () = self.stopped() => return Ok(false),
            outcome = self.store_recording(recordings, &claim) => outcome,
        };
        match outcome {
            Outcome::Stored(video) => {
                self.store.complete_recording_storage(&claim, video.size_bytes, video.stored_at, Utc::now()).await?;
                tracing::info!(session_id, bytes = video.size_bytes, "recording stored");
            }
            Outcome::Lost(reason) => {
                self.store.fail_recording_storage(&claim, reason, now).await?;
                tracing::warn!(session_id, reason, "recording lost");
            }
            Outcome::Later(reason) if claim.attempt >= MAX_ATTEMPTS => {
                self.store.fail_recording_storage(&claim, "recording_not_stored", now).await?;
                tracing::error!(session_id, reason, attempts = claim.attempt, "gave up storing a recording");
            }
            Outcome::Later(reason) => {
                self.store.reschedule_recording_storage(&claim, Utc::now() + retry_after(claim.attempt)).await?;
                tracing::warn!(session_id, reason, attempt = claim.attempt, "recording will be stored later");
            }
        }
        Ok(true)
    }

    async fn store_recording(&self, recordings: &RecordingStore, claim: &RecordingSourceClaim) -> Outcome {
        // An earlier worker may have stopped after the video was stored.
        match recordings.stored(&claim.session_id).await {
            Ok(Some(video)) => return Outcome::Stored(video),
            Ok(None) => {}
            Err(error) => return Outcome::Later(error.to_string()),
        }
        // The provider signs a new link each time. The one saved earlier has probably stopped working.
        let provider = self
            .browser
            .get_browser(&claim.provider_session_id)
            .await
            .and_then(|provider| validated_terminal_provider_session(provider, &claim.provider_session_id));
        let source = match provider {
            Ok(provider) => match provider.recording_url {
                Some(source) => source,
                None if provider.recording_available == Some(false) => {
                    return Outcome::Lost("native_recording_unavailable");
                }
                None => return Outcome::Later("the provider has no link yet".into()),
            },
            Err(error) => return Outcome::Later(format!("provider: {}", super::provider_error_kind(&error))),
        };
        match recordings.compress(&claim.session_id, &source).await {
            Ok(made) if made.compressed => tracing::info!(
                session_id = %claim.session_id,
                source_bytes = made.source_bytes,
                seconds = made.seconds,
                "recording compressed"
            ),
            Ok(made) => tracing::warn!(
                session_id = %claim.session_id,
                source_bytes = made.source_bytes,
                "recording stored as it came; the function's log says why"
            ),
            // The connection can break while the function finishes its work, so look before deciding.
            Err(AwsError::Transport(_)) => {}
            Err(error) => return Outcome::Later(error.to_string()),
        }
        match recordings.stored(&claim.session_id).await {
            Ok(Some(video)) => Outcome::Stored(video),
            Ok(None) => Outcome::Later("the compressed video is missing".into()),
            Err(error) => Outcome::Later(error.to_string()),
        }
    }

    /// Notice requested videos which are back, and recordings which no longer exist.
    pub async fn refresh_stored_recordings_once(&self, now: DateTime<Utc>) -> Result<(), StoreError> {
        let Some(recordings) = &self.recordings else { return Ok(()) };
        // One copy does this for all, and keeps the claim until its next turn.
        if !self.store.claim_work("recording archive", ARCHIVE_CLAIM).await? {
            return Ok(());
        }
        let lost = self.store.fail_expired_recordings(now).await?;
        let deleted = self.store.retire_deleted_recordings(now).await?;
        if lost > 0 || deleted > 0 {
            tracing::info!(lost, deleted, "recordings retired");
        }
        for (session_id, requested_at) in self.store.requested_recordings().await? {
            match recordings.stored(&session_id).await {
                Ok(Some(Stored { restore: Restore::ReadyUntil(until), .. })) => {
                    self.store.mark_recording_restored(&session_id, until).await?;
                    tracing::info!(
                        session_id,
                        waited_minutes = (now - requested_at).num_minutes(),
                        "recording is back"
                    );
                }
                Ok(Some(Stored { restore: Restore::None, .. })) => {
                    self.store.forget_recording_request(&session_id).await?;
                    tracing::warn!(session_id, "the archive knows nothing of this request");
                }
                Ok(Some(Stored { restore: Restore::Ongoing, .. })) => {}
                Ok(None) => tracing::error!(session_id, "a requested recording is missing from storage"),
                Err(error) => {
                    tracing::warn!(session_id, %error, "could not ask the archive");
                    break;
                }
            }
        }
        Ok(())
    }

    pub(super) async fn with_link(&self, mut recording: Recording) -> Recording {
        if let Some(recordings) = &self.recordings {
            recordings.link(&mut recording, Utc::now()).await;
        }
        recording
    }
}

pub(super) async fn request_recording(
    State(state): State<AppState>,
    scope: Scope,
    Path(session_id): Path<String>,
) -> Result<impl IntoResponse, ApiFailure> {
    let read = async || state.store.recording(&scope.org_id, &scope.identity, &session_id, &state.secrets).await;
    let recording = read().await?;
    let recording = match (recording.storage, &state.recordings) {
        (Some(RecordingStorage::Archived), Some(recordings)) => {
            recordings.request(&session_id).await.map_err(|error| {
                tracing::error!(session_id, %error, "could not request a recording from the archive");
                ApiFailure::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "archive_unavailable",
                    "the archive did not take the request, so try again in a few minutes",
                )
            })?;
            state.store.mark_recording_requested(&session_id, &scope.identity.id, Utc::now()).await?;
            read().await?
        }
        // Asking again changes nothing.
        (Some(_), _) => recording,
        (None, _) => {
            let status = serde_json::to_value(recording.status).ok().and_then(|value| Some(value.as_str()?.to_owned()));
            return Err(StoreError::SessionState { session_id, status: status.unwrap_or_default() }.into());
        }
    };
    Ok(success(state.with_link(recording).await))
}
