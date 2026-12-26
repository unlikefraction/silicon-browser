//! What the running copies of the server share: who does what, and how much a provider was asked.
//!
//! None of this holds a connection between two calls, so a claim can last while a provider answers.
//! Times come from the database, except for the stop claim, which shares its columns with older rows.

use std::collections::HashSet;
use std::time::Duration;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::{Store, StoreResult, not_found, timestamp};
use crate::copies::{LANGUAGE_FREE, LANGUAGE_STOPPED};

/// Quotas are counted often and touch no other table, so they have a line of their own.
const QUOTA_LOCK: i64 = 0x5342_7175_6f74_6173;

/// The answer to one copy's wish to stop a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopClaim {
    Taken,
    /// Somebody is stopping it at this moment.
    Busy,
    /// It is not running, so there is nothing to stop.
    NotRunning,
}

/// A provider key as the quota tables know it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaTurn {
    Granted { key: usize, charge: i64 },
    Wait(Duration),
}

impl Store {
    /// A name for this copy of the server, new at each start.
    pub fn copy_id(&self) -> &str {
        &self.copy_id
    }

    pub(crate) fn new_lease_id(&self) -> String {
        format!("{}:{}", self.copy_id, Uuid::now_v7())
    }

    // Stopping a session

    /// Claim the stop of a session for `lease_id`. The timer which stops expired sessions uses the same columns,
    /// so at most one of all copies talks to the provider about a session.
    pub async fn claim_stop(
        &self,
        org_id: &str,
        session_id: &str,
        lease_id: &str,
        now: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> StoreResult<StopClaim> {
        // Waiting callers ask again and again, so look first without standing in the writers' line.
        let row: Option<(String, Option<String>)> =
            sqlx::query_as("SELECT status, stop_lease_until FROM sessions WHERE org_id = $1 AND id = $2")
                .bind(org_id)
                .bind(session_id)
                .fetch_optional(&self.pool)
                .await?;
        let (status, claimed_until) = row.ok_or_else(|| not_found("session", session_id))?;
        if !matches!(status.as_str(), "active" | "ending") {
            return Ok(StopClaim::NotRunning);
        }
        let now = timestamp(now);
        if claimed_until.is_some_and(|claimed_until| claimed_until > now) {
            return Ok(StopClaim::Busy);
        }
        let result = self
            .write(
                sqlx::query(
                    "UPDATE sessions SET stop_lease_id = $1, stop_lease_until = $2 \
                     WHERE org_id = $3 AND id = $4 AND status IN ('active', 'ending') \
                     AND (stop_lease_until IS NULL OR stop_lease_until <= $5)",
                )
                .bind(lease_id)
                .bind(timestamp(until))
                .bind(org_id)
                .bind(session_id)
                .bind(now),
            )
            .await?;
        // Without a change, somebody was quicker: they are stopping it, or have just finished.
        Ok(if result.rows_affected() == 1 { StopClaim::Taken } else { StopClaim::Busy })
    }

    /// False when the claim has gone to somebody else.
    pub async fn extend_stop(&self, session_id: &str, lease_id: &str, until: DateTime<Utc>) -> StoreResult<bool> {
        let result = self
            .write(
                sqlx::query("UPDATE sessions SET stop_lease_until = $1 WHERE id = $2 AND stop_lease_id = $3")
                    .bind(timestamp(until))
                    .bind(session_id)
                    .bind(lease_id),
            )
            .await?;
        Ok(result.rows_affected() == 1)
    }

    /// This copy is going away. Another one may continue at once with every stop it has not finished:
    /// stopping a browser twice does no harm.
    pub async fn release_stops(&self) -> StoreResult<u64> {
        let result = self
            .write(
                sqlx::query(
                    "UPDATE sessions SET stop_lease_id = NULL, stop_lease_until = NULL \
                     WHERE status IN ('active', 'ending') AND starts_with(stop_lease_id, $1)",
                )
                .bind(format!("{}:", self.copy_id)),
            )
            .await?;
        Ok(result.rows_affected())
    }

    // Timed work

    /// Take or keep a piece of timed work for this copy. False when another copy has it.
    pub async fn claim_work(&self, name: &str, lease: Duration) -> StoreResult<bool> {
        let result = sqlx::query(
            "INSERT INTO work_leases (name, holder, lease_until) \
             VALUES ($1, $2, clock_timestamp() + $3 * INTERVAL '1 second') \
             ON CONFLICT (name) DO UPDATE SET holder = excluded.holder, lease_until = excluded.lease_until \
             WHERE work_leases.holder = excluded.holder OR work_leases.lease_until <= clock_timestamp()",
        )
        .bind(name)
        .bind(&*self.copy_id)
        .bind(lease.as_secs_f64())
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() == 1)
    }

    /// This copy is going away, so another one may do its timed work.
    pub async fn release_work(&self) -> StoreResult<u64> {
        let result =
            sqlx::query("DELETE FROM work_leases WHERE holder = $1").bind(&*self.copy_id).execute(&self.pool).await?;
        Ok(result.rows_affected())
    }

    // Page languages

    /// Become the one keeper of a session's language. False when another copy is.
    pub(crate) async fn claim_language(&self, session_id: &str, lease: Duration) -> StoreResult<bool> {
        let result = sqlx::query(
            "INSERT INTO language_keepers (session_id, holder, lease_until) \
             VALUES ($1, $2, clock_timestamp() + $3 * INTERVAL '1 second') \
             ON CONFLICT (session_id) DO UPDATE SET holder = excluded.holder, lease_until = excluded.lease_until, \
             ready_at = CASE WHEN language_keepers.holder = excluded.holder THEN language_keepers.ready_at END \
             WHERE language_keepers.holder = excluded.holder OR language_keepers.lease_until <= clock_timestamp()",
        )
        .bind(session_id)
        .bind(&*self.copy_id)
        .bind(lease.as_secs_f64())
        .execute(&self.pool)
        .await?;
        // Left behind by copies which stopped without a word.
        sqlx::query("DELETE FROM language_keepers WHERE lease_until < clock_timestamp() - INTERVAL '1 day'")
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() == 1)
    }

    /// Renew everything this copy keeps, with what is ready. Returns the sessions which are still its own.
    pub(crate) async fn renew_languages(&self, ready: &[String], lease: Duration) -> StoreResult<HashSet<String>> {
        let held: Vec<String> = sqlx::query_scalar(
            "UPDATE language_keepers SET lease_until = clock_timestamp() + $2 * INTERVAL '1 second', \
             ready_at = CASE WHEN session_id = ANY($3) THEN COALESCE(ready_at, clock_timestamp()) END \
             WHERE holder = $1 RETURNING session_id",
        )
        .bind(&*self.copy_id)
        .bind(lease.as_secs_f64())
        .bind(ready)
        .fetch_all(&self.pool)
        .await?;
        Ok(held.into_iter().collect())
    }

    pub(crate) async fn mark_language(&self, session_id: &str, ready: bool) -> StoreResult<()> {
        sqlx::query(
            "UPDATE language_keepers SET ready_at = CASE WHEN $3 THEN clock_timestamp() END \
             WHERE session_id = $1 AND holder = $2",
        )
        .bind(session_id)
        .bind(&*self.copy_id)
        .bind(ready)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Whether the pages of a session have their language. `None` when no copy has to keep one.
    pub(crate) async fn language_ready(&self, session_id: &str) -> StoreResult<Option<bool>> {
        Ok(sqlx::query_scalar(
            "SELECT ready_at IS NOT NULL AND lease_until > clock_timestamp() FROM language_keepers WHERE session_id = $1",
        )
        .bind(session_id)
        .fetch_optional(&self.pool)
        .await?)
    }

    pub(crate) async fn languages_kept_elsewhere(&self) -> StoreResult<HashSet<String>> {
        let sessions: Vec<String> = sqlx::query_scalar(
            "SELECT session_id FROM language_keepers WHERE holder <> $1 AND lease_until > clock_timestamp()",
        )
        .bind(&*self.copy_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(sessions.into_iter().collect())
    }

    /// These sessions are over: no copy has to keep their language any more.
    pub(crate) async fn forget_languages(&self, sessions: &[String]) -> StoreResult<()> {
        let mut transaction = self.pool.begin().await?;
        let forgotten: Vec<String> =
            sqlx::query_scalar("DELETE FROM language_keepers WHERE session_id = ANY($1) RETURNING session_id")
                .bind(sessions)
                .fetch_all(&mut *transaction)
                .await?;
        for session_id in forgotten {
            sqlx::query("SELECT pg_notify($1, $2)")
                .bind(LANGUAGE_STOPPED)
                .bind(session_id)
                .execute(&mut *transaction)
                .await?;
        }
        transaction.commit().await?;
        Ok(())
    }

    /// Ask the other copies to keep this session's language, because this one is going away.
    pub(crate) async fn offer_language(&self, session_id: &str) -> StoreResult<()> {
        let mut transaction = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO language_keepers (session_id, holder, lease_until) VALUES ($1, $2, clock_timestamp()) \
             ON CONFLICT DO NOTHING",
        )
        .bind(session_id)
        .bind(&*self.copy_id)
        .execute(&mut *transaction)
        .await?;
        sqlx::query("SELECT pg_notify($1, '')").bind(LANGUAGE_FREE).execute(&mut *transaction).await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Give up everything this copy keeps and tell the others, so one of them takes over at once.
    pub async fn release_languages(&self) -> StoreResult<u64> {
        let mut transaction = self.pool.begin().await?;
        let released = sqlx::query(
            "UPDATE language_keepers SET lease_until = clock_timestamp(), ready_at = NULL WHERE holder = $1",
        )
        .bind(&*self.copy_id)
        .execute(&mut *transaction)
        .await?
        .rows_affected();
        if released > 0 {
            sqlx::query("SELECT pg_notify($1, '')").bind(LANGUAGE_FREE).execute(&mut *transaction).await?;
        }
        transaction.commit().await?;
        Ok(released)
    }

    // The search provider's limits

    /// Charge `units` to the least used of the provider's keys, or say how long to wait for one.
    pub(crate) async fn take_quota(
        &self,
        kind: &str,
        keys: &[String],
        units: usize,
        max_units: usize,
        window: Duration,
    ) -> StoreResult<QuotaTurn> {
        let units = i64::try_from(units).unwrap_or(i64::MAX);
        let max_units = i64::try_from(max_units).unwrap_or(i64::MAX);
        let mut transaction = self.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)").bind(QUOTA_LOCK).execute(&mut *transaction).await?;
        sqlx::query(
            "DELETE FROM provider_quota_charges WHERE charged_at <= clock_timestamp() - $1 * INTERVAL '1 second'",
        )
        .bind(window.as_secs_f64())
        .execute(&mut *transaction)
        .await?;
        // How long until each charge no longer counts, the oldest first.
        let charges: Vec<(String, i64, f64)> = sqlx::query_as(
            "SELECT key_digest, units, \
             GREATEST(EXTRACT(EPOCH FROM charged_at - clock_timestamp()) + $3, 0)::float8 \
             FROM provider_quota_charges WHERE kind = $1 AND key_digest = ANY($2) ORDER BY charged_at, id",
        )
        .bind(kind)
        .bind(keys)
        .bind(window.as_secs_f64())
        .fetch_all(&mut *transaction)
        .await?;
        let blocks: Vec<(String, f64)> = sqlx::query_as(
            "SELECT key_digest, EXTRACT(EPOCH FROM blocked_until - clock_timestamp())::float8 \
             FROM provider_quota_blocks WHERE kind = $1 AND key_digest = ANY($2) AND blocked_until > clock_timestamp()",
        )
        .bind(kind)
        .bind(keys)
        .fetch_all(&mut *transaction)
        .await?;

        let mut best: Option<(i64, usize)> = None;
        let mut wait: Option<f64> = None;
        for (index, key) in keys.iter().enumerate() {
            let used: i64 = charges.iter().filter(|(charged, ..)| charged == key).map(|(_, units, _)| units).sum();
            let blocked = blocks.iter().find(|(blocked, _)| blocked == key).map(|(_, seconds)| *seconds);
            let excess = used + units - max_units;
            if excess <= 0 && blocked.is_none() {
                if best.is_none_or(|(least, _)| used < least) {
                    best = Some((used, index));
                }
                continue;
            }
            let mut freed = 0;
            let mut until_free = 0.0;
            for (_, units, seconds) in charges.iter().filter(|(charged, ..)| charged == key) {
                if freed >= excess {
                    break;
                }
                freed += units;
                until_free = *seconds;
            }
            let seconds = blocked.unwrap_or(0.0).max(until_free);
            wait = Some(wait.map_or(seconds, |wait: f64| wait.min(seconds)));
        }
        let Some((_, key)) = best else {
            transaction.commit().await?;
            return Ok(QuotaTurn::Wait(Duration::from_secs_f64(wait.unwrap_or(1.0).clamp(0.01, 120.0))));
        };
        let charge = sqlx::query_scalar(
            "INSERT INTO provider_quota_charges (key_digest, kind, units, charged_at) \
             VALUES ($1, $2, $3, clock_timestamp()) RETURNING id",
        )
        .bind(&keys[key])
        .bind(kind)
        .bind(units)
        .fetch_one(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(QuotaTurn::Granted { key, charge })
    }

    /// Give back units which the provider does not count.
    pub(crate) async fn refund_quota(&self, charge: i64, units: usize) -> StoreResult<()> {
        let units = i64::try_from(units).unwrap_or(i64::MAX);
        let mut transaction = self.pool.begin().await?;
        let removed = sqlx::query("DELETE FROM provider_quota_charges WHERE id = $1 AND units <= $2")
            .bind(charge)
            .bind(units)
            .execute(&mut *transaction)
            .await?;
        if removed.rows_affected() == 0 {
            sqlx::query("UPDATE provider_quota_charges SET units = units - $2 WHERE id = $1")
                .bind(charge)
                .bind(units)
                .execute(&mut *transaction)
                .await?;
        }
        transaction.commit().await?;
        Ok(())
    }

    /// The provider refused a request: it does not count, and no copy uses that key for a while.
    pub(crate) async fn block_quota(&self, kind: &str, key: &str, charge: i64, pause: Duration) -> StoreResult<()> {
        let mut transaction = self.pool.begin().await?;
        sqlx::query("DELETE FROM provider_quota_charges WHERE id = $1").bind(charge).execute(&mut *transaction).await?;
        sqlx::query(
            "INSERT INTO provider_quota_blocks (key_digest, kind, blocked_until) \
             VALUES ($1, $2, clock_timestamp() + $3 * INTERVAL '1 second') \
             ON CONFLICT (key_digest, kind) DO UPDATE \
             SET blocked_until = GREATEST(provider_quota_blocks.blocked_until, excluded.blocked_until)",
        )
        .bind(key)
        .bind(kind)
        .bind(pause.as_secs_f64())
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }
}
