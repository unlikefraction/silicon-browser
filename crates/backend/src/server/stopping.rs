//! One stop at a time for each session, across all copies of the server.
//!
//! The claim is a pair of columns in the session's row, so nothing holds a database connection while
//! the provider answers. The timer which stops expired sessions uses the same claim, and finishes the
//! stops which nobody claims any more.

use std::time::Duration;

use axum::http::StatusCode;
use chrono::{DateTime, TimeDelta, Utc};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use super::{ApiFailure, AppState};
use crate::store::{StopClaim, Store};

/// How long a stop stays claimed by a copy which says nothing any more.
const LEASE: TimeDelta = TimeDelta::seconds(40);
const RENEW_EVERY: Duration = Duration::from_secs(10);
/// Stopping a browser can take two provider timeouts of 70 seconds.
const PATIENCE: Duration = Duration::from_secs(150);
const FIRST_LOOK: Duration = Duration::from_millis(100);
const LAST_LOOK: Duration = Duration::from_secs(1);

/// The right to stop one session. It ends with this value, or soon after this copy has crashed.
pub(super) struct StopGuard {
    store: Store,
    org_id: String,
    session_id: String,
    lease_id: String,
    renewing: AbortHandle,
    released: bool,
}

impl AppState {
    /// Wait until nobody else is stopping this session. `None` when it is not running, which needs no claim.
    pub(super) async fn claim_stop(&self, org_id: &str, session_id: &str) -> Result<Option<StopGuard>, ApiFailure> {
        let lease_id = self.store.new_lease_id();
        let started = Instant::now();
        let mut pause = FIRST_LOOK;
        loop {
            let now = Utc::now();
            match self.store.claim_stop(org_id, session_id, &lease_id, now, now + LEASE).await? {
                StopClaim::Taken => return Ok(Some(StopGuard::new(&self.store, org_id, session_id, lease_id))),
                StopClaim::NotRunning => return Ok(None),
                StopClaim::Busy if started.elapsed() > PATIENCE => {
                    let mut failure = ApiFailure::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "session_stopping",
                        "this session is already being stopped, and the browser provider has not answered yet",
                    );
                    failure.retry_after_ms = Some(30_000);
                    return Err(failure);
                }
                StopClaim::Busy => tokio::time::sleep(pause).await,
            }
            pause = (pause * 2).min(LAST_LOOK);
        }
    }
}

/// A new claim and its end, for a stop which is recorded together with its session's change to `ending`.
pub(super) fn new_claim(store: &Store) -> (String, DateTime<Utc>) {
    (store.new_lease_id(), Utc::now() + LEASE)
}

impl StopGuard {
    pub(super) fn new(store: &Store, org_id: &str, session_id: &str, lease_id: String) -> Self {
        let renewing = {
            let (store, session_id, lease_id) = (store.clone(), session_id.to_owned(), lease_id.clone());
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(RENEW_EVERY).await;
                    let until: DateTime<Utc> = Utc::now() + LEASE;
                    match store.extend_stop(&session_id, &lease_id, until).await {
                        Ok(true) => {}
                        // Somebody else took over. Two stops of one browser do no harm.
                        Ok(false) => return,
                        Err(error) => tracing::warn!(%session_id, %error, "could not renew the claim on a stop"),
                    }
                }
            })
            .abort_handle()
        };
        Self {
            store: store.clone(),
            org_id: org_id.into(),
            session_id: session_id.into(),
            lease_id,
            renewing,
            released: false,
        }
    }

    pub(super) async fn release(mut self) {
        self.renewing.abort();
        if let Err(error) = self.store.release_expired_claim(&self.org_id, &self.session_id, &self.lease_id).await {
            tracing::warn!(session_id = %self.session_id, %error, "could not release the claim on a stop");
        }
        self.released = true;
    }
}

impl Drop for StopGuard {
    /// Also when the request ends early, because its caller hung up.
    fn drop(&mut self) {
        self.renewing.abort();
        if self.released {
            return;
        }
        let (store, org_id) = (self.store.clone(), std::mem::take(&mut self.org_id));
        let (session_id, lease_id) = (std::mem::take(&mut self.session_id), std::mem::take(&mut self.lease_id));
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Err(error) = store.release_expired_claim(&org_id, &session_id, &lease_id).await {
                    tracing::warn!(%session_id, %error, "could not release the claim on a stop");
                }
            });
        }
    }
}
