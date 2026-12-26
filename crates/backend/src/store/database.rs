//! Opening the database, its layout, and the one line which all writers stand in.

use std::str::FromStr as _;
use std::time::Duration;

use sqlx::migrate::Migrator;
use sqlx::postgres::{PgConnectOptions, PgConnection, PgPool, PgPoolOptions, PgQueryResult};
use sqlx::{Execute, Executor as _, Postgres, Transaction};

use super::{Store, StoreError, StoreResult};

static MIGRATIONS: Migrator = sqlx::migrate!("./migrations");

/// Any number works, as long as every release uses the same one. It spells "SBwrites".
const WRITE_LOCK: i64 = 0x5342_7772_6974_6573;

/// How long a request waits for a free connection, and a change for its turn.
const PATIENCE: Duration = Duration::from_secs(10);

/// The least a copy can work with: one connection listens for messages from other copies.
pub const LEAST_CONNECTIONS: u32 = 2;

fn options(database_url: &str, settings: [(&str, &str); 3]) -> StoreResult<PgConnectOptions> {
    let scheme = database_url.split_once(':').map_or("", |(scheme, _)| scheme);
    if scheme == "sqlite" {
        return Err(StoreError::Invalid(
            "SB_DATABASE_URL leads to a SQLite file. Browser keeps its records in Postgres now: set a postgres:// \
             address, and copy the file's records there with the move-data command"
                .into(),
        ));
    }
    // The address holds a password, so no error may repeat it.
    if !matches!(scheme, "postgres" | "postgresql") {
        return Err(StoreError::Invalid("SB_DATABASE_URL must be a postgres:// address".into()));
    }
    let options = PgConnectOptions::from_str(database_url)
        .map_err(|_| StoreError::Invalid("SB_DATABASE_URL is not a valid postgres:// address".into()))?;
    Ok(options.application_name("silicon-browser").options(settings))
}

/// Bring the database up to this release. This is its own command, run once before an update.
/// A database which a newer release has already changed is left as it is.
pub async fn migrate(database_url: &str) -> StoreResult<()> {
    // A change of a table waits for running statements, and everybody else then waits behind it. So it gives up soon.
    let options = options(
        database_url,
        [("lock_timeout", "15s"), ("statement_timeout", "0"), ("idle_in_transaction_session_timeout", "60s")],
    )?;
    let pool = PgPoolOptions::new().max_connections(1).acquire_timeout(PATIENCE).connect_with(options).await?;
    let mut migrator = Migrator { ..Migrator::DEFAULT };
    migrator.migrations = MIGRATIONS.migrations.clone();
    migrator.set_ignore_missing(true);
    let result = migrator.run(&pool).await;
    pool.close().await;
    Ok(result?)
}

/// Refuse a database which lacks something this release needs. Newer releases only add things, so
/// what they added does not matter here.
async fn check_migrations(connection: &mut PgConnection) -> StoreResult<()> {
    let prepared: bool =
        sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations') IS NOT NULL").fetch_one(&mut *connection).await?;
    let applied: Vec<(i64, Vec<u8>)> = if prepared {
        sqlx::query_as("SELECT version, checksum FROM _sqlx_migrations WHERE success").fetch_all(connection).await?
    } else {
        Vec::new()
    };
    for needed in MIGRATIONS.iter() {
        match applied.iter().find(|(version, _)| *version == needed.version) {
            None => {
                return Err(StoreError::Invalid(format!(
                    "the database lacks migration {} ({}). Run `silicon-browser-backend migrate` first",
                    needed.version, needed.description
                )));
            }
            Some((_, checksum)) if *checksum != *needed.checksum => {
                return Err(StoreError::Invalid(format!(
                    "migration {} ({}) in the database is not the one this release knows",
                    needed.version, needed.description
                )));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// Account IDs of the retired identity service mean nothing to Accounts, so such records are never adopted.
async fn check_accounts_ownership(connection: &mut PgConnection) -> StoreResult<()> {
    let mut legacy: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM identity_projection) OR EXISTS(SELECT 1 FROM delivery_credentials) \
         OR EXISTS(SELECT 1 FROM iam_webhook_receipts) OR EXISTS(SELECT 1 FROM login_attempts) \
         OR EXISTS(SELECT 1 FROM recording_obo_authorizations) OR EXISTS(SELECT 1 FROM recording_obo_grants) \
         OR EXISTS(SELECT 1 FROM testing_environments) OR EXISTS(SELECT 1 FROM public_identifier_schema)",
    )
    .fetch_one(&mut *connection)
    .await?;
    let actors: Vec<(String, String)> = sqlx::query_as(
        "SELECT org_id, owner_id FROM profiles UNION SELECT org_id, started_by FROM sessions \
         UNION SELECT org_id, actor_id FROM discovery_log",
    )
    .fetch_all(connection)
    .await?;
    legacy |= actors.iter().any(|(workspace, id)| {
        workspace != "browser" || silicon_browser_shared::account_id(id, "stored account").is_err()
    });
    if legacy {
        return Err(StoreError::Invalid(
            "this database contains IAM-owned state, or account IDs from before the change to UUIDs. Keep it and its \
             encryption key unchanged, and set SB_DATABASE_URL to a database which belongs to Accounts. Ownership \
             needs an explicit verified IAM-to-Accounts UUID migration before these records can be adopted."
                .into(),
        ));
    }
    Ok(())
}

impl Store {
    /// Open a migrated database. `connections` is the most this copy ever opens, the one which
    /// listens for messages from other copies included.
    pub async fn connect(database_url: &str, connections: u32) -> StoreResult<Self> {
        if connections < LEAST_CONNECTIONS {
            return Err(StoreError::Invalid(format!(
                "SB_DATABASE_CONNECTIONS must be at least {LEAST_CONNECTIONS}: one connection only listens"
            )));
        }
        // A copy which hangs, or loses its network, must not keep the write lock from the others.
        let options = options(
            database_url,
            [("lock_timeout", "10s"), ("statement_timeout", "30s"), ("idle_in_transaction_session_timeout", "15s")],
        )?;
        let pool = PgPoolOptions::new()
            .max_connections(connections)
            .acquire_timeout(PATIENCE)
            .idle_timeout(Duration::from_secs(5 * 60))
            .connect_with(options)
            .await?;
        check_migrations(&mut *pool.acquire().await?).await?;
        Ok(Self {
            pool,
            copy_id: uuid::Uuid::new_v4().to_string().into(),
            stored_recordings: false,
            practice: false,
            #[cfg(test)]
            usage_write_test_hook: None,
            #[cfg(test)]
            _test_database: None,
        })
    }

    pub async fn ensure_accounts_database(&self) -> StoreResult<()> {
        check_accounts_ownership(&mut *self.pool.acquire().await?).await
    }

    pub(crate) fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Whether the database answers.
    pub async fn ping(&self) -> StoreResult<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    /// Start a change. One runs at a time across all copies, until it is committed or dropped, so what it
    /// reads stays true while it writes. Keep it short, use only this transaction inside it, and never
    /// ask another service meanwhile.
    pub(crate) async fn begin_write(&self) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
        let mut transaction = self.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)").bind(WRITE_LOCK).execute(&mut *transaction).await?;
        Ok(transaction)
    }

    /// A change of one statement, in the same line as all others.
    pub(crate) async fn write<'q>(&self, query: impl Execute<'q, Postgres> + 'q) -> Result<PgQueryResult, sqlx::Error> {
        let mut transaction = self.begin_write().await?;
        let result = transaction.execute(query).await?;
        transaction.commit().await?;
        Ok(result)
    }
}
