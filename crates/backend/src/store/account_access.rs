use super::*;
use silicon_browser_shared::{AccessGrant, actor_id};
use std::collections::HashSet;

fn validate_account(uuid: &str, public_id: &str, kind: IdentityKind) -> StoreResult<()> {
    // Accounts validates UUID authority; store-only domain fixtures also use synthetic string principals.
    safe_id(uuid, "account_uuid")?;
    if actor_id(public_id, "public_id").map_err(invalid)? != kind {
        return Err(StoreError::Invalid("account kind does not match its public ID".into()));
    }
    Ok(())
}

async fn remember_label(
    connection: &mut sqlx::SqliteConnection,
    org_id: &str,
    uuid: &str,
    public_id: &str,
    kind: IdentityKind,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    let existing: Option<String> =
        sqlx::query_scalar("SELECT kind FROM accounts_handle_labels WHERE org_id = ? AND account_uuid = ?")
            .bind(org_id)
            .bind(uuid)
            .fetch_optional(&mut *connection)
            .await?;
    if existing.is_some_and(|existing| existing != identity_kind(kind)) {
        return Err(StoreError::Invalid("account kind changed for a known UUID".into()));
    }
    sqlx::query("UPDATE accounts_handle_labels SET public_id = NULL, updated_at = ? WHERE org_id = ? AND public_id = ? AND account_uuid <> ?")
        .bind(timestamp(now)).bind(org_id).bind(public_id).bind(uuid).execute(&mut *connection).await?;
    sqlx::query("INSERT INTO accounts_handle_labels (org_id, account_uuid, public_id, kind, updated_at) VALUES (?, ?, ?, ?, ?) ON CONFLICT(org_id, account_uuid) DO UPDATE SET public_id = excluded.public_id, updated_at = excluded.updated_at WHERE accounts_handle_labels.public_id IS NOT excluded.public_id")
        .bind(org_id).bind(uuid).bind(public_id).bind(identity_kind(kind)).bind(timestamp(now)).execute(&mut *connection).await?;
    Ok(())
}

impl Store {
    pub async fn has_pending_access(&self, org_id: &str, public_id: &str) -> StoreResult<bool> {
        safe_id(org_id, "org_id")?;
        actor_id(public_id, "public_id").map_err(invalid)?;
        Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM profiles WHERE org_id = ? AND owner_id <> ? AND EXISTS(SELECT 1 FROM json_each(profiles.access_json) WHERE value = ?))")
            .bind(org_id).bind(public_id).bind(format!("@{public_id}")).fetch_one(&self.pool).await?)
    }

    /// Remember a verified display label without changing any owner or ACL.
    pub async fn remember_account(
        &self,
        org_id: &str,
        uuid: &str,
        public_id: &str,
        kind: IdentityKind,
        now: DateTime<Utc>,
    ) -> StoreResult<()> {
        safe_id(org_id, "org_id")?;
        validate_account(uuid, public_id, kind)?;
        let current: Option<(Option<String>, String)> =
            sqlx::query_as("SELECT public_id, kind FROM accounts_handle_labels WHERE org_id = ? AND account_uuid = ?")
                .bind(org_id)
                .bind(uuid)
                .fetch_optional(&self.pool)
                .await?;
        if let Some((label, stored_kind)) = current {
            if stored_kind != identity_kind(kind) {
                return Err(StoreError::Invalid("account kind changed for a known UUID".into()));
            }
            if label.as_deref() == Some(public_id) {
                return Ok(());
            }
        }
        let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        remember_label(&mut transaction, org_id, uuid, public_id, kind, now).await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Bind only still-pending grants after fresh Accounts verification of the authenticated UUID.
    pub async fn resolve_pending_access(
        &self,
        org_id: &str,
        uuid: &str,
        public_id: &str,
        kind: IdentityKind,
        now: DateTime<Utc>,
    ) -> StoreResult<usize> {
        safe_id(org_id, "org_id")?;
        validate_account(uuid, public_id, kind)?;
        let pending = format!("@{public_id}");
        let active = format!("@{uuid}");
        let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        remember_label(&mut transaction, org_id, uuid, public_id, kind, now).await?;
        if pending == active {
            transaction.commit().await?;
            return Ok(0);
        }
        let rows: Vec<(String, String)> = sqlx::query_as("SELECT id, access_json FROM profiles WHERE org_id = ? AND owner_id <> ? AND EXISTS(SELECT 1 FROM json_each(profiles.access_json) WHERE value = ?)")
            .bind(org_id).bind(public_id).bind(&pending).fetch_all(&mut *transaction).await?;
        for (profile_id, json) in &rows {
            let access: Vec<String> = serde_json::from_str(json).map_err(corrupt_json)?;
            let mut seen = HashSet::new();
            let replaced: Vec<String> = access
                .into_iter()
                .map(|entry| if entry == pending { active.clone() } else { entry })
                .filter(|entry| seen.insert(entry.clone()))
                .collect();
            sqlx::query("UPDATE profiles SET access_json = ? WHERE org_id = ? AND id = ?")
                .bind(serde_json::to_string(&replaced).map_err(corrupt_json)?)
                .bind(org_id)
                .bind(profile_id)
                .execute(&mut *transaction)
                .await?;
        }
        transaction.commit().await?;
        Ok(rows.len())
    }

    pub(super) async fn account_access_grants(
        &self,
        org_id: &str,
        access: &AccessList,
        owner_id: &str,
    ) -> StoreResult<Vec<AccessGrant>> {
        let labels: HashMap<String, String> = sqlx::query_as::<_, (String, String)>("SELECT account_uuid, public_id FROM accounts_handle_labels WHERE org_id = ? AND public_id IS NOT NULL AND account_uuid IN (SELECT substr(value, 2) FROM json_each(?))")
            .bind(org_id).bind(serde_json::to_string(access).map_err(corrupt_json)?).fetch_all(&self.pool).await?.into_iter().collect();
        Ok(access
            .iter()
            .map(|selector| {
                let principal = selector.strip_prefix('@');
                let handle = principal.filter(|principal| actor_id(principal, "access").is_ok());
                AccessGrant {
                    selector: selector.to_owned(),
                    id: handle
                        .map(str::to_owned)
                        .or_else(|| principal.and_then(|principal| labels.get(principal).cloned())),
                    pending: handle.is_some_and(|handle| handle != owner_id),
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests;
