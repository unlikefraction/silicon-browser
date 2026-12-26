//! The old SQLite file. It is opened read-only and read in one transaction.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use futures_util::TryStreamExt as _;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{AssertSqlSafe, Connection as _, Row as _};

use crate::Result;
use crate::table::{Column, Table};

/// Every migration the old server ever had.
pub static MIGRATIONS: Migrator = sqlx::migrate!("./sqlite-migrations");

/// The old server made this table itself, outside its migrations. Not every file has it.
pub const ACCOUNTS_ISSUER: &str =
    "CREATE TABLE IF NOT EXISTS accounts_issuer(id INTEGER PRIMARY KEY CHECK(id=1), issuer TEXT NOT NULL)";

/// Notes that SQLite keeps for itself about the file. They hold no records.
const NOT_RECORDS: [&str; 4] = ["_sqlx_migrations", "sqlite_stat1", "sqlite_stat3", "sqlite_stat4"];

pub struct Old {
    pub connection: SqliteConnection,
    pub tables: Vec<Table>,
    /// SQLite found a value that breaks one of its own rules. Copying the row names it more exactly.
    pub odd_value: Option<String>,
    version: i64,
    /// Set when SQLite does not watch for changes, because it reads only the main file.
    frozen: Option<(PathBuf, State)>,
}

/// Size and time of the main file, and of a second file with records that are not in the main file yet.
type State = (Option<(u64, SystemTime)>, Option<(u64, SystemTime)>);

fn state(path: &Path) -> State {
    let look = |ending: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(ending);
        let file = std::fs::metadata(name).ok()?;
        Some((file.len(), file.modified().ok()?)).filter(|(size, _)| *size > 0)
    };
    (look(""), look("-wal").or_else(|| look("-journal")))
}

async fn connect(path: &Path, frozen: bool) -> sqlx::Result<(SqliteConnection, i64)> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .immutable(frozen)
        .create_if_missing(false)
        .pragma("query_only", "ON")
        .busy_timeout(Duration::from_secs(30));
    let mut connection = SqliteConnection::connect_with(&options).await?;
    let version = data_version(&mut connection).await?;
    // The first real read shows whether the file can be used like this.
    sqlx::query("SELECT count(*) FROM sqlite_schema").execute(&mut connection).await?;
    Ok((connection, version))
}

pub fn failed(error: sqlx::Error) -> String {
    format!("the old database could not be read: {error}")
}

impl Old {
    /// Open the file and make sure that it is one this program knows completely.
    pub async fn open(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Err(format!("there is no file at {}", path.display()));
        }
        let before = state(path);
        let (mut connection, version, frozen) = match connect(path, false).await {
            Ok((connection, version)) => (connection, version, None),
            // SQLite wants to put a small file next to a database, and this folder may not allow it. Without
            // records in a second file, the main file is complete and can be read alone.
            Err(_) if before.1.is_none() => {
                let (connection, version) = connect(path, true).await.map_err(failed)?;
                (connection, version, Some((path.to_owned(), before)))
            }
            Err(error) => {
                return Err(format!(
                    "{}. There are records in its -wal or -journal file. Copy all its files to a folder that can be \
                     written",
                    failed(error)
                ));
            }
        };
        // From the first read on, this connection sees the file as it is now, whatever others write.
        sqlx::query("BEGIN").execute(&mut connection).await.map_err(failed)?;
        let encoding: String =
            sqlx::query_scalar("PRAGMA encoding").fetch_one(&mut connection).await.map_err(failed)?;
        if encoding != "UTF-8" {
            return Err(format!("the old database stores text as {encoding} and not as UTF-8"));
        }
        check_history(&mut connection).await?;
        let tables = check_tables(&mut connection).await?;
        let odd_value = check_health(&mut connection).await?;
        Ok(Self { connection, tables, odd_value, version, frozen })
    }

    /// End reading. Records written since the start are not in the copy, so say so.
    pub async fn close(mut self) -> Result<()> {
        sqlx::query("COMMIT").execute(&mut self.connection).await.map_err(failed)?;
        let version = data_version(&mut self.connection).await.map_err(failed)?;
        if version != self.version || self.frozen.is_some_and(|(path, before)| state(&path) != before) {
            return Err(
                "something wrote to the old database during the copy. Stop the old server and run this again".into()
            );
        }
        self.connection.close().await.map_err(failed)
    }
}

/// Changes when another connection writes to the file.
async fn data_version(connection: &mut SqliteConnection) -> sqlx::Result<i64> {
    sqlx::query_scalar("PRAGMA data_version").fetch_one(connection).await
}

async fn table_names(connection: &mut SqliteConnection) -> Result<Vec<String>> {
    sqlx::query_scalar("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name")
        .fetch_all(connection)
        .await
        .map_err(failed)
}

/// Exactly the known migrations, all successful, none changed.
async fn check_history(connection: &mut SqliteConnection) -> Result<()> {
    if !table_names(connection).await?.iter().any(|name| name == "_sqlx_migrations") {
        return Err("this is not a database of Silicon Browser: it has no migrations".into());
    }
    let done: Vec<(i64, bool, Vec<u8>)> =
        sqlx::query_as("SELECT version, success, checksum FROM _sqlx_migrations ORDER BY version")
            .fetch_all(connection)
            .await
            .map_err(failed)?;
    for (version, success, checksum) in &done {
        let known = MIGRATIONS.iter().find(|migration| migration.version == *version);
        let known =
            known.ok_or_else(|| format!("the old database has migration {version}, which is not known here"))?;
        if !success {
            return Err(format!("migration {version} of the old database did not finish"));
        }
        if known.checksum.as_ref() != checksum {
            return Err(format!("migration {version} of the old database is not the known one"));
        }
    }
    match MIGRATIONS.iter().find(|known| !done.iter().any(|(version, ..)| *version == known.version)) {
        Some(missing) => Err(format!(
            "the old database does not have migration {}. Start the last SQLite release on it once",
            missing.version
        )),
        None => Ok(()),
    }
}

/// Exactly the known tables and columns, so that nothing stays behind unnoticed.
async fn check_tables(connection: &mut SqliteConnection) -> Result<Vec<Table>> {
    let mut known = SqliteConnection::connect("sqlite::memory:").await.map_err(failed)?;
    MIGRATIONS.run(&mut known).await.map_err(|error| format!("the known migrations do not run: {error}"))?;
    sqlx::query(ACCOUNTS_ISSUER).execute(&mut known).await.map_err(failed)?;

    let present = table_names(connection).await?;
    let mut names = table_names(&mut known).await?;
    names.retain(|name| !NOT_RECORDS.contains(&name.as_str()));
    if let Some(name) = present.iter().find(|name| !names.contains(name) && !NOT_RECORDS.contains(&name.as_str())) {
        return Err(format!("the old database has a table that is not known here: {name}"));
    }
    // Sessions point to profiles, and most others point to sessions.
    names.sort_by_key(|name| match name.as_str() {
        "profiles" => 0,
        "sessions" => 1,
        _ => 2,
    });
    let mut tables = Vec::new();
    for name in names {
        if !present.contains(&name) {
            if name == "accounts_issuer" {
                continue;
            }
            return Err(format!("the old database has no table {name}"));
        }
        let expected = columns(&mut known, &name).await?;
        let found = columns(connection, &name).await?;
        if let Some(column) = found.iter().find(|column| !expected.contains(column)) {
            return Err(format!("table {name} of the old database has a column that is not known here: {}", column.0));
        }
        if let Some(column) = expected.iter().find(|column| !found.contains(column)) {
            return Err(format!("table {name} of the old database has no column {}", column.0));
        }
        let mut key: Vec<usize> = (0..found.len()).filter(|&at| found[at].3 > 0).collect();
        key.sort_by_key(|&at| found[at].3);
        let columns = found
            .into_iter()
            .map(|(name, kind, required, ..)| Column { name, number: kind == "INTEGER", required })
            .collect();
        tables.push(Table { name, columns, key });
    }
    Ok(tables)
}

/// Name, type, NOT NULL, place in the primary key, and whether it is a hidden or computed column.
async fn columns(connection: &mut SqliteConnection, table: &str) -> Result<Vec<(String, String, bool, i64, i64)>> {
    sqlx::query_as("SELECT name, type, \"notnull\", pk, hidden FROM pragma_table_xinfo(?) ORDER BY cid")
        .bind(table)
        .fetch_all(connection)
        .await
        .map_err(failed)
}

/// Rows are read through the index of the primary key, so a damaged index could hide some.
async fn check_health(connection: &mut SqliteConnection) -> Result<Option<String>> {
    let findings: Vec<String> =
        sqlx::query_scalar("PRAGMA integrity_check").fetch_all(connection).await.map_err(failed)?;
    let mut odd_value = None;
    for finding in findings.into_iter().filter(|finding| finding != "ok") {
        let about_a_value = ["NULL value in ", "NUMERIC value in ", "TEXT value in ", "CHECK constraint failed in "];
        if !about_a_value.iter().any(|start| finding.starts_with(start)) {
            return Err(format!("the old database is damaged: {finding}"));
        }
        odd_value.get_or_insert(finding);
    }
    Ok(odd_value)
}

/// The same questions the old server asked at each start: do these records belong to Silicon Accounts?
/// Records from the time before (IAM) need their owners translated first, and only the old server can do that.
pub async fn check_owner(old: &mut Old) -> Result<()> {
    for table in [
        "identity_projection",
        "delivery_credentials",
        "iam_webhook_receipts",
        "login_attempts",
        "recording_obo_authorizations",
        "recording_obo_grants",
        "testing_environments",
        "public_identifier_schema",
    ] {
        let used: bool = sqlx::query_scalar(AssertSqlSafe(format!("SELECT EXISTS(SELECT 1 FROM {table})")))
            .fetch_one(&mut old.connection)
            .await
            .map_err(failed)?;
        if used {
            return Err(format!("the old database does not belong to Silicon Accounts yet: {table} has records"));
        }
    }
    // Until the cutover to UUIDs was done, short Accounts ids are valid too.
    let cutover: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM account_uuid_cutover)")
        .fetch_one(&mut old.connection)
        .await
        .map_err(failed)?;
    for (table, owner) in [("profiles", "owner_id"), ("sessions", "started_by"), ("discovery_log", "actor_id")] {
        // As bytes: a value of the wrong kind is no owner either, and copying the row names it.
        let sql = format!("SELECT CAST(org_id AS BLOB), CAST({owner} AS BLOB) FROM {table}");
        let mut rows = sqlx::query(AssertSqlSafe(sql)).fetch(&mut old.connection);
        while let Some(row) = rows.try_next().await.map_err(failed)? {
            let org: Option<Vec<u8>> = row.try_get(0).map_err(failed)?;
            let id: Option<Vec<u8>> = row.try_get(1).map_err(failed)?;
            let id = id.unwrap_or_default();
            let short = !cutover && (3..=128).contains(&id.len()) && id.iter().all(u8::is_ascii_alphanumeric);
            let uuid = std::str::from_utf8(&id).is_ok_and(silicon_browser_shared::canonical_account_uuid);
            if org.as_deref() != Some(b"browser".as_slice()) || !(uuid || short) {
                return Err(format!(
                    "the old database does not belong to Silicon Accounts yet: {table} has a record of another owner"
                ));
            }
        }
    }
    Ok(())
}
