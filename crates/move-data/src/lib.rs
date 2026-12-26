//! Copies the records of Silicon Browser from the old SQLite file to Postgres, and proves that both are equal.
//!
//! The old file is only read. In Postgres everything happens in one transaction, which adds rows and never
//! changes or deletes one. Encrypted columns are copied as they are; no key is needed.

use std::path::Path;

use futures_util::TryStreamExt as _;
use sqlx::sqlite::SqliteConnection;
use sqlx::{AssertSqlSafe, Connection as _, PgConnection, Postgres, Sqlite};

pub mod new;
pub mod old;
pub mod table;

use old::Old;
use table::{Checksum, Table};

/// The text of an error is for people. It never holds a value from a record, or the Postgres address.
pub type Result<T> = std::result::Result<T, String>;

/// A batch ends at whichever comes first. A single row can be larger.
pub const BATCH_ROWS: usize = 500;
const BATCH_BYTES: usize = 4 * 1024 * 1024;

/// A table that is equal on both sides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Equal {
    pub name: String,
    pub rows: u64,
    pub sha256: String,
}

/// Copy and compare, or only compare.
pub async fn run(from: &Path, address: &str, check: bool) -> Result<Vec<Equal>> {
    let mut old = Old::open(from).await?;
    old::check_owner(&mut old).await?;
    transfer(old, address, check).await
}

/// `run` after it is clear whose records these are.
pub async fn transfer(mut old: Old, address: &str, check: bool) -> Result<Vec<Equal>> {
    let mut tables = std::mem::take(&mut old.tables);
    let mut new = new::open(address, &mut tables, check).await?;
    if !check {
        for table in &tables {
            copy(&mut old.connection, &mut new, table).await?;
        }
    }
    let mut equal = Vec::with_capacity(tables.len());
    for table in &tables {
        equal.push(compare(&mut old.connection, &mut new, table).await?);
    }
    if let Some(finding) = old.odd_value.take() {
        return Err(format!("SQLite says about the old database: {finding}"));
    }
    old.close().await?;
    // Until here, leaving with an error closes the connection, and Postgres forgets everything.
    sqlx::raw_sql("COMMIT").execute(&mut new).await.map_err(|error| {
        let problem = new::failed(error);
        format!("{problem}. It came at the very end, so the copy may be there or not. Run this again to find out")
    })?;
    let _ = new.close().await;
    Ok(equal)
}

async fn copy(old: &mut SqliteConnection, new: &mut PgConnection, table: &Table) -> Result<()> {
    let mut rows = sqlx::query::<Sqlite>(AssertSqlSafe(table.select_sql())).fetch(old);
    let (mut batch, mut size, mut position) = (Vec::new(), 0, 0);
    while let Some(row) = rows.try_next().await.map_err(old::failed)? {
        position += 1;
        let row = table.read_old(position, &row)?;
        size += table::size(&row);
        batch.push(row);
        if batch.len() >= BATCH_ROWS || size >= BATCH_BYTES {
            new::insert(new, table, &batch, position).await?;
            batch.clear();
            size = 0;
        }
    }
    if !batch.is_empty() {
        new::insert(new, table, &batch, position).await?;
    }
    Ok(())
}

/// Read both sides in the order of the primary key, one row at a time, and stop at the first difference.
async fn compare(old: &mut SqliteConnection, new: &mut PgConnection, table: &Table) -> Result<Equal> {
    let mut old_rows = sqlx::query::<Sqlite>(AssertSqlSafe(table.select_sql())).fetch(old);
    let mut new_rows = sqlx::query::<Postgres>(AssertSqlSafe(table.select_sql())).fetch(new);
    let (mut old_sum, mut new_sum) = (Checksum::new(table), Checksum::new(table));
    loop {
        let position = old_sum.rows + 1;
        let old_row = old_rows.try_next().await.map_err(old::failed)?;
        let old_row = old_row.map(|row| table.read_old(position, &row)).transpose()?;
        let new_row = new_rows.try_next().await.map_err(new::failed)?;
        let new_row = new_row.map(|row| table.read_new(&row)).transpose()?;
        let (missing, extra) = match (&old_row, &new_row) {
            (None, None) => break,
            (Some(old_row), Some(new_row)) if old_row == new_row => {
                old_sum.add(old_row);
                new_sum.add(new_row);
                continue;
            }
            (Some(old_row), Some(new_row)) => {
                let (old_key, new_key) = (table.key_of(old_row), table.key_of(new_row));
                if old_key == new_key {
                    let different = (0..table.columns.len()).filter(|&at| old_row[at] != new_row[at]);
                    let names: Vec<_> = different.map(|at| table.columns[at].name.as_str()).collect();
                    return Err(format!("{}: different in column {}", table.place(position), names.join(", ")));
                }
                (old_key < new_key, new_key < old_key)
            }
            (old_row, new_row) => (old_row.is_some(), new_row.is_some()),
        };
        debug_assert!(missing != extra);
        return Err(if missing {
            format!("{}: it is not in the new database", table.place(position))
        } else {
            format!("{}: only the new database has this row", table.place(position))
        });
    }
    let ((rows, sha256), new_side) = (old_sum.finish(), new_sum.finish());
    if (rows, &sha256) != (new_side.0, &new_side.1) {
        return Err(format!("table {}: count or checksum differ", table.name));
    }
    Ok(Equal { name: table.name.clone(), rows, sha256 })
}
