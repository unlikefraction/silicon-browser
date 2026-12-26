//! Compressed recordings in our own storage: the queue which fills it, and requests from its archive.

use chrono::{DateTime, Utc};
use sqlx::Row;

use super::{RecordingSourceClaim, Store, StoreResult, corrupt, parse_timestamp, timestamp, to_i64};
use crate::recordings::{KEEP_FOR, SOURCE_LASTS};

impl Store {
    pub(crate) fn for_practice(mut self) -> Self {
        self.practice = true;
        self
    }

    pub(crate) fn with_stored_recordings(mut self) -> Self {
        self.stored_recordings = true;
        self
    }

    /// Take the next recording which has to be stored, the newest session first: a person is more likely
    /// to be waiting for it. The claim ends at `lease_until`, so a stopped server loses nothing.
    pub async fn claim_recording_to_store(
        &self,
        now: DateTime<Utc>,
        lease_until: DateTime<Utc>,
    ) -> StoreResult<Option<RecordingSourceClaim>> {
        let mut transaction = self.begin_write().await?;
        let claimed = sqlx::query(
            "UPDATE outbox SET attempts = attempts + 1, next_attempt_at = $1 WHERE id = ( \
               SELECT o.id FROM outbox o \
               JOIN sessions s ON o.id = 'recording.store:' || s.id \
               JOIN recordings r ON r.session_id = s.id \
               WHERE o.event_type = 'recording.store' AND o.done_at IS NULL AND o.next_attempt_at <= $2 \
               AND s.provider_session_id IS NOT NULL AND s.status IN ('ended', 'expired', 'failed') \
               AND r.status = 'pending' \
               ORDER BY s.started_at DESC, o.id LIMIT 1 FOR UPDATE OF o SKIP LOCKED \
             ) RETURNING id, attempts",
        )
        .bind(timestamp(lease_until))
        .bind(timestamp(now))
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(claimed) = claimed else {
            transaction.rollback().await?;
            return Ok(None);
        };
        let event_id: String = claimed.try_get("id")?;
        let attempt = u32::try_from(claimed.try_get::<i64, _>("attempts")?)
            .map_err(|_| corrupt("outbox", "recording storage attempt is outside the supported range"))?;
        let session =
            sqlx::query("SELECT org_id, id, provider_session_id FROM sessions WHERE $1 = 'recording.store:' || id")
                .bind(&event_id)
                .fetch_one(&mut *transaction)
                .await?;
        let claim = RecordingSourceClaim {
            event_id,
            org_id: session.try_get("org_id")?,
            session_id: session.try_get("id")?,
            provider_session_id: session.try_get("provider_session_id")?,
            attempt,
        };
        transaction.commit().await?;
        Ok(Some(claim))
    }

    /// Try again later. False when another worker has taken over.
    pub async fn reschedule_recording_storage(
        &self,
        claim: &RecordingSourceClaim,
        next_attempt_at: DateTime<Utc>,
    ) -> StoreResult<bool> {
        let result = self
            .write(
                sqlx::query(
                    "UPDATE outbox SET next_attempt_at = $1 WHERE id = $2 AND attempts = $3 AND done_at IS NULL",
                )
                .bind(timestamp(next_attempt_at))
                .bind(&claim.event_id)
                .bind(i64::from(claim.attempt)),
            )
            .await?;
        Ok(result.rows_affected() != 0)
    }

    /// Try again later, and do not count this try. False when another worker has taken over.
    pub async fn postpone_recording_storage(
        &self,
        claim: &RecordingSourceClaim,
        next_attempt_at: DateTime<Utc>,
    ) -> StoreResult<bool> {
        let result = self
            .write(
                sqlx::query(
                    "UPDATE outbox SET next_attempt_at = $1, attempts = attempts - 1 \
                     WHERE id = $2 AND attempts = $3 AND done_at IS NULL",
                )
                .bind(timestamp(next_attempt_at))
                .bind(&claim.event_id)
                .bind(i64::from(claim.attempt)),
            )
            .await?;
        Ok(result.rows_affected() != 0)
    }

    /// The video is safe in storage. The provider's link is dropped: nothing needs it any more.
    pub async fn complete_recording_storage(
        &self,
        claim: &RecordingSourceClaim,
        size_bytes: u64,
        stored_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> StoreResult<()> {
        let mut transaction = self.begin_write().await?;
        sqlx::query("UPDATE outbox SET done_at = COALESCE(done_at, $1) WHERE id = $2")
            .bind(timestamp(now))
            .bind(&claim.event_id)
            .execute(&mut *transaction)
            .await?;
        // A recording which was hidden meanwhile stays hidden, and is still deleted on time.
        sqlx::query(
            "UPDATE recordings SET status = CASE status WHEN 'trashed' THEN status ELSE 'available' END, \
             size_bytes = $1, stored_at = $2, purge_after = $3 WHERE session_id = $4",
        )
        .bind(to_i64(size_bytes, "recording.size_bytes")?)
        .bind(timestamp(stored_at))
        .bind(timestamp(stored_at + KEEP_FOR))
        .bind(&claim.session_id)
        .execute(&mut *transaction)
        .await?;
        sqlx::query("UPDATE sessions SET provider_recording_url_enc = NULL WHERE id = $1")
            .bind(&claim.session_id)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Give up on a recording, with a reason people can be told.
    pub async fn fail_recording_storage(
        &self,
        claim: &RecordingSourceClaim,
        reason: &'static str,
        now: DateTime<Utc>,
    ) -> StoreResult<bool> {
        let mut transaction = self.begin_write().await?;
        let owned = sqlx::query("UPDATE outbox SET done_at = $1 WHERE id = $2 AND attempts = $3 AND done_at IS NULL")
            .bind(timestamp(now))
            .bind(&claim.event_id)
            .bind(i64::from(claim.attempt))
            .execute(&mut *transaction)
            .await?;
        if owned.rows_affected() == 0 {
            transaction.rollback().await?;
            return Ok(false);
        }
        // The provider had this video once, so it was made, and then deleted before it was stored.
        let had_video: bool =
            sqlx::query_scalar("SELECT provider_recording_url_enc IS NOT NULL FROM sessions WHERE id = $1")
                .bind(&claim.session_id)
                .fetch_one(&mut *transaction)
                .await?;
        let reason = if had_video && reason == "native_recording_unavailable" { "recording_expired" } else { reason };
        mark_lost(&mut transaction, &claim.session_id, reason, now).await?;
        transaction.commit().await?;
        Ok(true)
    }

    /// The provider has deleted its copy by now, so what was not stored is gone.
    pub async fn fail_expired_recordings(&self, now: DateTime<Utc>) -> StoreResult<usize> {
        let mut transaction = self.begin_write().await?;
        let lost: Vec<String> = sqlx::query_scalar(
            "UPDATE outbox SET done_at = $1 WHERE id = ANY(ARRAY( \
               SELECT o.id FROM outbox o \
               JOIN sessions s ON o.id = 'recording.store:' || s.id \
               JOIN recordings r ON r.session_id = s.id \
               WHERE o.event_type = 'recording.store' AND o.done_at IS NULL AND o.next_attempt_at <= $2 \
               AND r.status = 'pending' AND s.status IN ('ended', 'expired', 'failed') \
               AND COALESCE(s.ended_at, s.expires_at) <= $3 LIMIT 1000 FOR UPDATE OF o SKIP LOCKED \
             )) RETURNING substr(id, length('recording.store:') + 1)",
        )
        .bind(timestamp(now))
        .bind(timestamp(now))
        .bind(timestamp(now - SOURCE_LASTS))
        .fetch_all(&mut *transaction)
        .await?;
        for session_id in &lost {
            mark_lost(&mut transaction, session_id, "recording_expired", now).await?;
        }
        transaction.commit().await?;
        Ok(lost.len())
    }

    /// Someone asked the archive for this video. A request which is still running stays as it is.
    pub async fn mark_recording_requested(
        &self,
        session_id: &str,
        actor_id: &str,
        now: DateTime<Utc>,
    ) -> StoreResult<()> {
        self.write(
            sqlx::query(
                "UPDATE recordings SET requested_at = $1, requested_by = $2, restored_until = NULL \
             WHERE session_id = $3 AND status = 'available' AND stored_at IS NOT NULL \
             AND (requested_at IS NULL OR restored_until <= $4)",
            )
            .bind(timestamp(now))
            .bind(actor_id)
            .bind(session_id)
            .bind(timestamp(now)),
        )
        .await?;
        Ok(())
    }

    /// Sessions whose video was requested and has not come back yet, the longest wait first.
    pub async fn requested_recordings(&self) -> StoreResult<Vec<(String, DateTime<Utc>)>> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT session_id, requested_at FROM recordings \
             WHERE requested_at IS NOT NULL AND restored_until IS NULL AND status = 'available' \
             ORDER BY requested_at LIMIT 200",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(|(id, at)| Ok((id, parse_timestamp(&at, "recording.requested_at")?))).collect()
    }

    pub async fn mark_recording_restored(&self, session_id: &str, until: DateTime<Utc>) -> StoreResult<()> {
        self.write(
            sqlx::query(
                "UPDATE recordings SET restored_until = $1 \
             WHERE session_id = $2 AND requested_at IS NOT NULL AND restored_until IS NULL",
            )
            .bind(timestamp(until))
            .bind(session_id),
        )
        .await?;
        Ok(())
    }

    /// The archive knows nothing of this request, so the video can be requested again.
    pub async fn forget_recording_request(&self, session_id: &str) -> StoreResult<()> {
        self.write(
            sqlx::query(
                "UPDATE recordings SET requested_at = NULL, requested_by = NULL \
             WHERE session_id = $1 AND restored_until IS NULL",
            )
            .bind(session_id),
        )
        .await?;
        Ok(())
    }

    /// Storage deletes videos by itself after `KEEP_FOR`. Stop listing them then.
    pub async fn retire_deleted_recordings(&self, now: DateTime<Utc>) -> StoreResult<u64> {
        let result = self
            .write(
                sqlx::query(
                    "UPDATE recordings SET status = 'trashed', trashed_at = purge_after \
             WHERE stored_at IS NOT NULL AND status <> 'trashed' AND purge_after <= $1",
                )
                .bind(timestamp(now)),
            )
            .await?;
        Ok(result.rows_affected())
    }
}

async fn mark_lost(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    session_id: &str,
    reason: &'static str,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query("UPDATE recordings SET status = 'failed' WHERE session_id = $1 AND status = 'pending'")
        .bind(session_id)
        .execute(&mut **transaction)
        .await?;
    sqlx::query(
        "INSERT INTO recording_artifacts (session_id, kind, state, next_attempt_at, last_error) \
         VALUES ($1, 'video', 'failed', $2, $3) \
         ON CONFLICT (session_id, kind) DO UPDATE SET state = 'failed', last_error = excluded.last_error",
    )
    .bind(session_id)
    .bind(timestamp(now))
    .bind(reason)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}
