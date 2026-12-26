//! The new Postgres database. Everything happens in one transaction, and rows are only ever added.

use std::io::ErrorKind;
use std::str::FromStr as _;

use sqlx::migrate::Migrator;
use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::{AssertSqlSafe, Connection as _, Postgres};

use crate::Result;
use crate::table::{Row, Table, Value, quoted};

/// Only the first one matters here: it is the old database. Tables of later ones are not looked at.
pub static MIGRATIONS: Migrator = sqlx::migrate!("../backend/migrations");

const ENCRYPTION: &str = "the encrypted connection to Postgres failed. Check the root certificate and the name of the \
                          server in SB_DATABASE_URL";

/// Never the message of Postgres itself: it can hold values, or parts of the address.
pub fn failed(error: sqlx::Error) -> String {
    match &error {
        sqlx::Error::Database(error) => match error.code().as_deref() {
            Some("55P03") => "somebody else is writing to the new database. Stop the new server first".into(),
            Some("28P01" | "28000") => "Postgres refused the user or password in SB_DATABASE_URL".into(),
            Some("3D000") => "the database in SB_DATABASE_URL does not exist".into(),
            code => format!("Postgres answered with error {}", code.unwrap_or("without a code")),
        },
        // This is how a certificate that does not fit arrives here.
        sqlx::Error::Io(error) if error.kind() == ErrorKind::InvalidData => ENCRYPTION.into(),
        sqlx::Error::Io(error) if error.kind() == ErrorKind::NotFound => {
            "a file named in SB_DATABASE_URL was not found".into()
        }
        sqlx::Error::Io(error) => format!("the connection to Postgres failed: {}", error.kind()),
        sqlx::Error::Tls(_) => ENCRYPTION.into(),
        _ => "Postgres gave an answer that could not be read".into(),
    }
}

async fn run(connection: &mut PgConnection, sql: &'static str) -> Result<()> {
    sqlx::raw_sql(sql).execute(connection).await.map(|_| ()).map_err(failed)
}

/// Connect, start the transaction, and make sure that the tables are there.
pub async fn open(address: &str, tables: &mut [Table], check: bool) -> Result<PgConnection> {
    let options = Some(address)
        .filter(|address| address.starts_with("postgres://") || address.starts_with("postgresql://"))
        .and_then(|address| PgConnectOptions::from_str(address).ok())
        .ok_or("SB_DATABASE_URL is not a Postgres address")?;
    let mut connection = PgConnection::connect_with(&options.application_name("move-data")).await.map_err(failed)?;
    run(
        &mut connection,
        if check { "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY" } else { "BEGIN ISOLATION LEVEL REPEATABLE READ" },
    )
    .await?;
    // If a rule could hide rows from this user, reading fails instead of missing them.
    run(
        &mut connection,
        "SET LOCAL row_security = off; SET LOCAL lock_timeout = '30s'; SET LOCAL statement_timeout = 0; \
         SET LOCAL idle_in_transaction_session_timeout = 0; SET LOCAL synchronous_commit = on",
    )
    .await?;
    check_tables(&mut connection, tables, check).await?;
    Ok(connection)
}

async fn check_tables(connection: &mut PgConnection, tables: &mut [Table], check: bool) -> Result<()> {
    if !check {
        // Before the first read, so that nobody can add or change a row between it and the end.
        // Others can still read. Without the tables this fails, and the questions below say why.
        run(connection, "SAVEPOINT locks").await?;
        let names = tables.iter().map(|table| quoted(&table.name)).collect::<Vec<_>>().join(", ");
        let sql = format!("LOCK TABLE {names} IN SHARE ROW EXCLUSIVE MODE");
        match sqlx::raw_sql(AssertSqlSafe(sql)).execute(&mut *connection).await {
            Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("42P01") => {
                run(connection, "ROLLBACK TO SAVEPOINT locks").await?;
            }
            done => done.map(|_| ()).map_err(failed)?,
        }
    }
    let encoding: String =
        sqlx::query_scalar("SHOW server_encoding").fetch_one(&mut *connection).await.map_err(failed)?;
    if encoding != "UTF8" {
        return Err(format!("the new database stores text as {encoding} and not as UTF8"));
    }
    let first = MIGRATIONS.iter().find(|migration| migration.version == 1).ok_or("migration 1 is missing here")?;
    let history: bool = sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations') IS NOT NULL")
        .fetch_one(&mut *connection)
        .await
        .map_err(failed)?;
    let done: Option<(bool, Vec<u8>)> = if history {
        sqlx::query_as("SELECT success, checksum FROM _sqlx_migrations WHERE version = 1")
            .fetch_optional(&mut *connection)
            .await
            .map_err(failed)?
    } else {
        None
    };
    match done {
        Some((true, checksum)) if checksum == first.checksum.as_ref() => {}
        Some((true, _)) => return Err("migration 1 of the new database is not the known one".into()),
        _ => return Err("the new database has no tables yet. Run the server's migrate command first".into()),
    }
    for table in tables {
        let found: Vec<(String, String, bool)> = sqlx::query_as(
            "SELECT attname::text, format_type(atttypid, atttypmod), attnotnull FROM pg_attribute \
             WHERE attrelid = to_regclass($1) AND attnum > 0 AND NOT attisdropped",
        )
        .bind(quoted(&table.name))
        .fetch_all(&mut *connection)
        .await
        .map_err(failed)?;
        for column in &mut table.columns {
            let expected = if column.number { "bigint" } else { "text" };
            match found.iter().find(|(name, ..)| *name == column.name) {
                Some((_, kind, required)) if kind == expected => column.required = *required,
                _ => {
                    return Err(format!(
                        "the new database has no {expected} column {} in table {}",
                        column.name, table.name
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Add the rows that are not there yet. `last` is the position of the last one.
pub async fn insert(connection: &mut PgConnection, table: &Table, rows: &[Row], last: u64) -> Result<()> {
    run(connection, "SAVEPOINT batch").await?;
    if insert_rows(connection, table, rows).await.is_err() {
        // Something in this batch does not fit. One by one shows which row, and why.
        run(connection, "ROLLBACK TO SAVEPOINT batch").await?;
        let first = last + 1 - rows.len() as u64;
        for (position, row) in (first..).zip(rows) {
            if let Err(error) = insert_rows(connection, table, std::slice::from_ref(row)).await {
                let sqlx::Error::Database(error) = &error else { return Err(failed(error)) };
                let code = error.code().unwrap_or_default().into_owned();
                let rule = error.constraint().unwrap_or("without a name").to_owned();
                run(connection, "ROLLBACK TO SAVEPOINT batch").await?;
                let columns = columns_of(connection, table, &rule).await?;
                let why = match code.as_str() {
                    "23505" => "another row of the new database already has this value",
                    "23503" => "it points to a record that does not exist",
                    "23514" => "the value is not allowed",
                    code => &format!("Postgres does not take it, error {code}"),
                };
                return Err(format!("{}, column {columns}: {why} (rule {rule})", table.place(position)));
            }
        }
    }
    run(connection, "RELEASE SAVEPOINT batch").await
}

async fn insert_rows(connection: &mut PgConnection, table: &Table, rows: &[Row]) -> sqlx::Result<()> {
    let kinds = table.columns.iter().enumerate();
    let lists = kinds.map(|(at, column)| format!("${}::{}[]", at + 1, if column.number { "bigint" } else { "text" }));
    let sql = format!(
        "INSERT INTO {} ({}) SELECT * FROM UNNEST({}) ON CONFLICT ({}) DO NOTHING",
        quoted(&table.name),
        table.columns_sql(),
        lists.collect::<Vec<_>>().join(", "),
        table.key_sql()
    );
    let mut query = sqlx::query::<Postgres>(AssertSqlSafe(sql));
    for (at, column) in table.columns.iter().enumerate() {
        query = if column.number {
            query.bind(rows.iter().map(|row| number(&row[at])).collect::<Vec<_>>())
        } else {
            query.bind(rows.iter().map(|row| text(&row[at])).collect::<Vec<_>>())
        };
    }
    query.execute(connection).await.map(|_| ())
}

fn number(value: &Value) -> Option<i64> {
    if let Value::Number(number) = value { Some(*number) } else { None }
}

fn text(value: &Value) -> Option<&str> {
    if let Value::Text(text) = value { Some(text) } else { None }
}

/// The columns a constraint or unique index is about.
async fn columns_of(connection: &mut PgConnection, table: &Table, rule: &str) -> Result<String> {
    let columns: Option<String> = sqlx::query_scalar(
        "SELECT string_agg(DISTINCT attname::text, ', ') FROM pg_attribute, ( \
             SELECT conkey::int2[] AS places FROM pg_constraint WHERE conrelid = to_regclass($1) AND conname = $2 \
             UNION ALL SELECT i.indkey::int2[] FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid \
             WHERE i.indrelid = to_regclass($1) AND c.relname = $2 \
         ) AS rules WHERE attrelid = to_regclass($1) AND attnum = ANY(places)",
    )
    .bind(quoted(&table.name))
    .bind(rule)
    .fetch_one(connection)
    .await
    .map_err(failed)?;
    Ok(columns.unwrap_or_else(|| "unknown".into()))
}
