//! Starts which nobody finished: the copy was killed, or the caller hung up, after the browser was ordered.
//!
//! The browser carries the ID of its session, so any copy can find it and finish the start. Then a retry
//! with the same Idempotency-Key gets the session, and the person can see it and end it.

use super::*;

/// No start takes longer. The provider has 70 seconds for each of three requests: the order and, after an
/// unclear answer, the search for the browser and its details. The two changes to the records may each wait
/// 10 seconds for a connection, 10 for their turn and 30 for Postgres. The other 110 seconds are to spare.
const LONGEST_START: TimeDelta = TimeDelta::seconds(420);
/// Two requests to find the browser, two to stop one which cannot be used, and the records.
const ITEM_LIMIT: Duration = Duration::from_secs(330);
const CLAIM_SPARE: Duration = Duration::from_secs(10);
const CONCURRENCY: usize = 8;

impl AppState {
    pub async fn finish_cut_off_starts_once(&self, now: DateTime<Utc>) -> Result<usize, StoreError> {
        let cut_off = self.store.unfinished_starts(now - LONGEST_START, now).await?;
        let mut finished = 0;
        for batch in cut_off.chunks(CONCURRENCY) {
            // One copy does it. Its claim covers this batch and its next turn.
            if self.is_stopping() || !self.store.claim_work("cut-off starts", ITEM_LIMIT + CLAIM_SPARE).await? {
                break;
            }
            let mut workers = tokio::task::JoinSet::new();
            for (org_id, session) in batch {
                let (state, org_id, session) = (self.clone(), org_id.clone(), session.clone());
                workers.spawn(async move {
                    tokio::time::timeout(ITEM_LIMIT, state.finish_cut_off_start(&org_id, &session)).await
                });
            }
            while let Some(result) = workers.join_next().await {
                finished += usize::from(matches!(result, Ok(Ok(true))));
            }
        }
        Ok(finished)
    }

    /// A start which is still running after all does no harm: only one of the two can change a `starting`
    /// session, both take the same browser, and a browser for a failed session is stopped by its start.
    async fn finish_cut_off_start(&self, org_id: &str, session: &Session) -> bool {
        let session_id = session.id.as_str();
        let found = tokio::select! {
            // The search changes nothing, so a copy which stops leaves it to another one.
            biased;
            () = self.stopped() => return false,
            found = self.browser.find_browser_by_session_id(session_id) => found,
        };
        let result = match found {
            Ok(Some(browser)) => match provider_session(&browser) {
                Ok(runtime) => {
                    match self.store.activate_session(org_id, session_id, &runtime, &self.secrets, Utc::now()).await {
                        Ok(session) => {
                            self.keep_language(&session, &runtime.cdp_url).await;
                            tracing::info!(session_id, "a start which was cut off has its browser now");
                            Ok(true)
                        }
                        // Somebody else was faster, or its time is over and the timer stops the browser.
                        Err(StoreError::SessionState { .. }) => Ok(false),
                        Err(error) => Err(error),
                    }
                }
                Err(_) => {
                    let reason = "the browser of a start which was cut off cannot be used";
                    recover_failed_session_start(self, org_id, session, &browser.id, None, reason).await;
                    Ok(true)
                }
            },
            // Only this clear answer means that there is no browser. An error or silence never does.
            Ok(None) => {
                let reason = "the start was cut off before there was a browser";
                self.store.fail_unfinished_start(org_id, session_id, reason, Utc::now()).await
            }
            Err(error) => {
                let error_kind = provider_error_kind(&error);
                tracing::warn!(session_id, error_kind, "a start which was cut off is looked at again later");
                Ok(false)
            }
        };
        result.unwrap_or_else(|error| {
            tracing::error!(session_id, cause = error.cause(), "could not finish a start which was cut off");
            false
        })
    }
}
