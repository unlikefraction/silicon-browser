//! What a table looks like, and one row of it.

use sha2::{Digest, Sha256};
use sqlx::postgres::PgRow;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row as _, TypeInfo as _, ValueRef as _};

use crate::{Result, new, old};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// A whole number. Everything else is text.
    pub number: bool,
    /// Postgres does not take NULL here.
    pub required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
    /// Places of the primary key's columns in `columns`, in the order of the key.
    pub key: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Value {
    Null,
    Number(i64),
    Text(String),
}

pub type Row = Vec<Value>;

impl Table {
    pub fn columns_sql(&self) -> String {
        self.columns.iter().map(|column| quoted(&column.name)).collect::<Vec<_>>().join(", ")
    }

    pub fn key_sql(&self) -> String {
        self.key.iter().map(|&at| quoted(&self.columns[at].name)).collect::<Vec<_>>().join(", ")
    }

    /// The same statement for both sides. Text is ordered byte by byte on both, so the rows line up.
    pub fn select_sql(&self) -> String {
        format!("SELECT {} FROM {} ORDER BY {}", self.columns_sql(), quoted(&self.name), self.key_sql())
    }

    /// Where a row is, without a value from it: the values are private.
    pub fn place(&self, row: u64) -> String {
        format!("table {}, row {row} in the order of {}", self.name, self.key_sql().replace('"', ""))
    }

    pub fn key_of<'r>(&self, row: &'r Row) -> Vec<&'r Value> {
        self.key.iter().map(|&at| &row[at]).collect()
    }

    /// SQLite takes any value in any column. Only what Postgres can store as it is gets through.
    pub fn read_old(&self, position: u64, row: &SqliteRow) -> Result<Row> {
        let mut values = Vec::with_capacity(self.columns.len());
        for (at, column) in self.columns.iter().enumerate() {
            let wrong = |what: &str| Err(format!("{}, column {}: {what}", self.place(position), column.name));
            let (is_null, kind) = {
                let raw = row.try_get_raw(at).map_err(old::failed)?;
                (raw.is_null(), raw.type_info().name().to_owned())
            };
            values.push(match (kind.as_str(), column.number) {
                _ if is_null && column.required => return wrong("it has no value, and it needs one"),
                _ if is_null => Value::Null,
                ("INTEGER", true) => Value::Number(row.try_get(at).map_err(old::failed)?),
                ("TEXT", false) => {
                    // The bytes, because SQLite does not check that a text is UTF-8.
                    let bytes: Vec<u8> = row.try_get_unchecked(at).map_err(old::failed)?;
                    match String::from_utf8(bytes) {
                        Err(_) => return wrong("the text is not valid UTF-8"),
                        Ok(text) if text.contains('\0') => {
                            return wrong("the text has a NUL character, which Postgres cannot store");
                        }
                        Ok(text) => Value::Text(text),
                    }
                }
                (kind, true) => return wrong(&format!("expected a whole number and found {kind}")),
                (kind, false) => return wrong(&format!("expected text and found {kind}")),
            });
        }
        Ok(values)
    }

    pub fn read_new(&self, row: &PgRow) -> Result<Row> {
        self.columns
            .iter()
            .enumerate()
            .map(|(at, column)| {
                Ok(if column.number {
                    row.try_get::<Option<i64>, _>(at).map_err(new::failed)?.map_or(Value::Null, Value::Number)
                } else {
                    row.try_get::<Option<String>, _>(at).map_err(new::failed)?.map_or(Value::Null, Value::Text)
                })
            })
            .collect()
    }
}

pub fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn size(row: &Row) -> usize {
    row.iter().map(|value| if let Value::Text(text) = value { text.len() } else { 8 }).sum()
}

/// Count and SHA-256 of rows. Each value starts with its kind and each text with its length, so NULL and the
/// empty text differ, and so do ("ab", "c") and ("a", "bc").
pub struct Checksum {
    pub rows: u64,
    hash: Sha256,
}

impl Checksum {
    pub fn new(table: &Table) -> Self {
        let mut sum = Self { rows: 0, hash: Sha256::new() };
        sum.text(&table.name);
        for column in &table.columns {
            sum.text(&column.name);
        }
        sum
    }

    fn text(&mut self, text: &str) {
        self.hash.update([2]);
        self.hash.update((text.len() as u64).to_be_bytes());
        self.hash.update(text);
    }

    pub fn add(&mut self, row: &Row) {
        self.rows += 1;
        for value in row {
            match value {
                Value::Null => self.hash.update([0]),
                Value::Number(number) => {
                    self.hash.update([1]);
                    self.hash.update(number.to_be_bytes());
                }
                Value::Text(text) => self.text(text),
            }
        }
    }

    pub fn finish(self) -> (u64, String) {
        (self.rows, hex::encode(self.hash.finalize()))
    }
}
