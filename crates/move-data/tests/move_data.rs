//! Every value here is invented. SB_TEST_DATABASE_URL must be a throwaway Postgres: each test makes its own
//! database in it and leaves it there.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use silicon_browser_move_data::old::{self, Old};
use silicon_browser_move_data::table::{Table, quoted};
use silicon_browser_move_data::{BATCH_ROWS, Equal, new, run, transfer};
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection, SqliteJournalMode};
use sqlx::{AssertSqlSafe, Connection as _, PgConnection, Postgres, Row as _, Sqlite};
use tempfile::TempDir;

/// Tables from before Silicon Accounts. The old server refuses to start when one of them has a row.
const BEFORE_ACCOUNTS: [&str; 8] = [
    "identity_projection",
    "delivery_credentials",
    "iam_webhook_receipts",
    "login_attempts",
    "recording_obo_authorizations",
    "recording_obo_grants",
    "testing_environments",
    "public_identifier_schema",
];

const ODD: [&str; 14] = [
    "",
    "plain",
    "O'Brien \"said\" \\n \\\\ '' ;--",
    "👩🏽‍💻🇮🇳",
    "e\u{301} is not é",
    "שלום \u{202e}مرحبا",
    "line\r\nbreak\ttab",
    "NULL",
    "{\"a\":[1,\"b\"],\"c\":null}",
    "{a,NULL,\"b\"}",
    "\u{feff}mark",
    "\u{10ffff}\u{1}",
    "  spaces  ",
    "Zz",
];

struct Fixture {
    _folder: TempDir,
    path: PathBuf,
    new: String,
}

async fn writer(path: &Path) -> SqliteConnection {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(false)
        .journal_mode(SqliteJournalMode::Wal);
    SqliteConnection::connect_with(&options).await.unwrap()
}

async fn postgres() -> String {
    let server = std::env::var("SB_TEST_DATABASE_URL").expect("SB_TEST_DATABASE_URL: a throwaway Postgres");
    let name = format!("move_data_{}", uuid::Uuid::new_v4().simple());
    let mut connection = PgConnection::connect(&server).await.unwrap();
    sqlx::raw_sql(AssertSqlSafe(format!("CREATE DATABASE {name}"))).execute(&mut connection).await.unwrap();
    let address = format!("{}/{name}", server.rsplit_once('/').unwrap().0);
    let mut connection = PgConnection::connect(&address).await.unwrap();
    new::MIGRATIONS.run(&mut connection).await.unwrap();
    address
}

impl Fixture {
    /// All 19 migrations, and no rows.
    async fn empty() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("old.db");
        let mut connection = writer(&path).await;
        old::MIGRATIONS.run(&mut connection).await.unwrap();
        connection.close().await.unwrap();
        Self { _folder: folder, path, new: postgres().await }
    }

    /// Rows in every table that a database of Silicon Accounts can have.
    async fn filled() -> Self {
        let fixture = Self::empty().await;
        fill(&fixture.path, 30, true).await;
        fixture
    }

    async fn old_sql(&self, sql: &str) {
        let mut connection = writer(&self.path).await;
        sqlx::raw_sql(AssertSqlSafe(sql)).execute(&mut connection).await.unwrap();
        connection.close().await.unwrap();
    }

    async fn new_sql(&self, sql: &str) {
        let mut connection = PgConnection::connect(&self.new).await.unwrap();
        sqlx::raw_sql(AssertSqlSafe(sql)).execute(&mut connection).await.unwrap();
    }

    /// Run it, and prove each time that the old file is the same byte for byte.
    async fn run(&self, check: bool) -> Result<Vec<Equal>, String> {
        let before = bytes(&self.path);
        let result = run(&self.path, &self.new, check).await;
        assert!(before == bytes(&self.path), "the old file changed");
        result
    }

    async fn tables(&self) -> Vec<Table> {
        Old::open(&self.path).await.unwrap().tables
    }

    async fn new_rows(&self) -> i64 {
        let mut connection = PgConnection::connect(&self.new).await.unwrap();
        let mut rows = 0;
        for table in self.tables().await {
            let sql = format!("SELECT count(*) FROM {}", quoted(&table.name));
            rows += sqlx::query_scalar::<_, i64>(AssertSqlSafe(sql)).fetch_one(&mut connection).await.unwrap();
        }
        rows
    }

    /// Compare without the program's own reading and hashing: both databases write out the bytes of each value.
    async fn assert_same(&self) {
        let mut old = writer(&self.path).await;
        let mut new = PgConnection::connect(&self.new).await.unwrap();
        for table in self.tables().await {
            let sql = |bytes: &dyn Fn(String) -> String| {
                let columns: Vec<_> = table.columns.iter().map(|column| bytes(quoted(&column.name))).collect();
                format!("SELECT {} FROM {} ORDER BY {}", columns.join(","), quoted(&table.name), table.key_sql())
            };
            let old_sql = sql(&|c| format!("CASE WHEN {c} IS NULL THEN NULL ELSE hex(CAST({c} AS BLOB)) END"));
            let new_sql = sql(&|c| format!("upper(encode(convert_to({c}::text, 'UTF8'), 'hex'))"));
            let columns = 0..table.columns.len();
            let old_rows: Vec<Vec<Option<String>>> = sqlx::query::<Sqlite>(AssertSqlSafe(old_sql))
                .fetch_all(&mut old)
                .await
                .unwrap()
                .iter()
                .map(|row| columns.clone().map(|at| row.get(at)).collect())
                .collect();
            let new_rows: Vec<Vec<Option<String>>> = sqlx::query::<Postgres>(AssertSqlSafe(new_sql))
                .fetch_all(&mut new)
                .await
                .unwrap()
                .iter()
                .map(|row| columns.clone().map(|at| row.get(at)).collect())
                .collect();
            assert!(old_rows == new_rows, "{} differs", table.name);
        }
    }
}

fn bytes(path: &Path) -> (Vec<u8>, Vec<u8>) {
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    (std::fs::read(path).unwrap(), std::fs::read(wal).unwrap_or_default())
}

fn rows(equal: &[Equal], table: &str) -> u64 {
    equal.iter().find(|equal| equal.name == table).unwrap().rows
}

/// Values a column accepts, when it does not take any.
fn allowed(table: &str, column: &str) -> Option<&'static [&'static str]> {
    Some(match (table, column) {
        ("profiles", "location") => &["DE", "日本", "🇩🇪"],
        ("profiles", "status") => &["provisioning", "active", "ended", "failed"],
        ("sessions", "status") => &["starting", "active", "ending", "ended", "expired", "failed"],
        ("sessions", "description") => &["d", "👩🏽‍💻"],
        ("session_participants", "role") => &["initiator", "runner", "viewer"],
        ("recordings", "status") => &["recording", "pending", "available", "trashed", "failed"],
        ("discovery_log", "kind") => &["search", "fetch"],
        ("recording_artifacts", "kind") => &["video", "commands"],
        ("recording_artifacts", "state") => &["pending", "working", "uploading", "complete", "failed"],
        ("create_keys", "kind") => &["profile", "session"],
        (_, "started_by_kind" | "identity_kind" | "kind") => &["carbon", "silicon"],
        _ => return None,
    })
}

/// Rows with odd values in every table, or only in those that a database of Silicon Accounts uses.
async fn fill(path: &Path, rows: usize, accounts: bool) {
    let mut connection = writer(path).await;
    sqlx::query(old::ACCOUNTS_ISSUER).execute(&mut connection).await.unwrap();
    let tables = Old::open(path).await.unwrap().tables;
    sqlx::query("BEGIN").execute(&mut connection).await.unwrap();
    for table in tables {
        if accounts && BEFORE_ACCOUNTS.contains(&table.name.as_str()) {
            continue;
        }
        let indexed: Vec<String> = sqlx::query_scalar(
            "SELECT c.name FROM pragma_index_list(?) AS i, pragma_index_info(i.name) AS c WHERE c.name IS NOT NULL",
        )
        .bind(&table.name)
        .fetch_all(&mut connection)
        .await
        .unwrap();
        let single = table.columns.iter().any(|column| column.name == "singleton") || table.name == "accounts_issuer";
        for row in 0..if single { 1 } else { rows } {
            let marks = vec!["?"; table.columns.len()].join(",");
            let sql = format!("INSERT INTO {} ({}) VALUES ({marks})", quoted(&table.name), table.columns_sql());
            let mut query = sqlx::query::<Sqlite>(AssertSqlSafe(sql));
            for (at, column) in table.columns.iter().enumerate() {
                let name = column.name.as_str();
                let empty = !column.required && !table.key.contains(&at) && (row + at).is_multiple_of(3);
                if column.number {
                    let any = [i64::MIN, -1, 0, 1, i64::MAX, 1 << 53];
                    let number = match name {
                        "singleton" | "id" => 1,
                        "enabled" => (row % 2) as i64,
                        _ if name.starts_with("proxy_") || ["browser_millis", "size_bytes"].contains(&name) => {
                            [0, 1, i64::MAX][row % 3]
                        }
                        _ => any[(row + at) % any.len()],
                    };
                    query = query.bind((!empty).then_some(number));
                } else {
                    let odd = ODD[(row + at) % ODD.len()];
                    let account = accounts && ["owner_id", "started_by", "actor_id"].contains(&name);
                    let is_profile = name == "profile_id" || (table.name == "profiles" && name == "id");
                    let is_session = name == "session_id" || (table.name == "sessions" && name == "id");
                    let text = match name {
                        _ if is_profile || is_session => format!("{}{row}", ODD[row % ODD.len()]),
                        "org_id" if accounts => "browser".into(),
                        _ if account => format!("{row:08x}-0000-4000-8000-000000000000"),
                        _ if let Some(allowed) = allowed(&table.name, name) => allowed[row % allowed.len()].into(),
                        "name" if row == 5 => "ü".repeat(100),
                        "payload_json" | "command_enc" | "access_json" if row == 7 => "long 👩🏽‍💻 ".repeat(60_000),
                        "name" => format!("{odd}{row}"),
                        _ if indexed.iter().any(|column| column == name) => format!("{odd}{row}"),
                        _ => odd.into(),
                    };
                    query = query.bind((!empty).then_some(text));
                }
            }
            query.execute(&mut connection).await.unwrap_or_else(|error| panic!("{} {row}: {error}", table.name));
        }
    }
    sqlx::query("COMMIT").execute(&mut connection).await.unwrap();
    connection.close().await.unwrap();
}

#[tokio::test]
async fn every_table_arrives_unchanged_and_a_second_run_adds_nothing() {
    let fixture = Fixture::empty().await;
    fill(&fixture.path, 40, false).await;
    let before = bytes(&fixture.path);
    let mut results = Vec::new();
    for check in [false, false, true] {
        let old = Old::open(&fixture.path).await.unwrap();
        results.push(transfer(old, &fixture.new, check).await.unwrap());
        fixture.assert_same().await;
    }
    assert!(before == bytes(&fixture.path));
    assert_eq!(results[0].len(), 26);
    assert!(results[0].iter().all(|table| table.rows > 0), "a table without test rows");
    assert_eq!(rows(&results[0], "sessions"), 40);
    assert!(results.iter().all(|result| *result == results[0]));
}

#[tokio::test]
async fn an_empty_database_is_copied_too() {
    let fixture = Fixture::empty().await;
    let equal = fixture.run(false).await.unwrap();
    // The table that the old server makes by itself is not there yet.
    assert_eq!(equal.len(), 25);
    assert!(equal.iter().all(|table| table.rows == 0));
    assert_eq!(fixture.new_rows().await, 0);
}

#[tokio::test]
async fn more_rows_than_one_batch() {
    let fixture = Fixture::empty().await;
    fill(&fixture.path, 2 * BATCH_ROWS + 1, true).await;
    let equal = fixture.run(false).await.unwrap();
    assert_eq!(rows(&equal, "outbox"), 2 * BATCH_ROWS as u64 + 1);
    fixture.assert_same().await;
}

#[tokio::test]
async fn rows_from_before_a_column_existed() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("old.db");
    let fixture = Fixture { _folder: folder, path, new: postgres().await };
    let mut connection = writer(&fixture.path).await;
    old::MIGRATIONS.run_to(1, &mut connection).await.unwrap();
    let owner = "00000001-0000-4000-8000-000000000000";
    sqlx::raw_sql(AssertSqlSafe(format!(
        "INSERT INTO profiles(id,org_id,name,provider_profile_id,fingerprint,location,access_json,owner_id,created_at) \
         VALUES('p','browser','P','pp','f','DE','[]','{owner}','2026-01-01T00:00:00Z');
         INSERT INTO sessions(id,org_id,profile_id,started_by,started_by_kind,name,description,started_at,expires_at) \
         VALUES('s','browser','p','{owner}','carbon','S','d','2026-01-01T00:00:00+00:00','2026-01-01T01:00:00.5Z');
         INSERT INTO commands(session_id,sequence,actor_id,command_enc,started_at) VALUES('s',1,'{owner}','x','t');
         INSERT INTO recordings(session_id,owner_id,artifact_path) VALUES('s','{owner}','');
         INSERT INTO usage(session_id,sampled_at) VALUES('s','t')"
    )))
    .execute(&mut connection)
    .await
    .unwrap();
    old::MIGRATIONS.run_to(9, &mut connection).await.unwrap();
    sqlx::query("INSERT INTO recording_artifacts(session_id,kind,next_attempt_at) VALUES('s','video','t')")
        .execute(&mut connection)
        .await
        .unwrap();
    old::MIGRATIONS.run(&mut connection).await.unwrap();
    connection.close().await.unwrap();

    fixture.run(false).await.unwrap();
    fixture.assert_same().await;
    let mut new = PgConnection::connect(&fixture.new).await.unwrap();
    let kept: (Option<String>, String, String) =
        sqlx::query_as("SELECT language, started_at, expires_at FROM sessions").fetch_one(&mut new).await.unwrap();
    assert_eq!(kept, (None, "2026-01-01T00:00:00+00:00".into(), "2026-01-01T01:00:00.5Z".into()));
}

#[tokio::test]
async fn rows_that_are_only_in_the_wal_file() {
    let fixture = Fixture::empty().await;
    // Still open, as with a running server, and nothing is written back to the main file.
    let mut server = writer(&fixture.path).await;
    sqlx::raw_sql(
        "PRAGMA wal_autocheckpoint=0; BEGIN; INSERT INTO outbox(id,event_type,payload_json,next_attempt_at,created_at) \
         VALUES('in wal','e','{}','t','t'); COMMIT",
    )
    .execute(&mut server)
    .await
    .unwrap();
    assert!(!bytes(&fixture.path).1.is_empty());
    assert_eq!(rows(&fixture.run(false).await.unwrap(), "outbox"), 1);

    // The same two files after a crash: without the -shm file, and with nobody else who has them open.
    let folder = tempfile::tempdir().unwrap();
    let crashed = folder.path().join("old.db");
    let (main, wal) = bytes(&fixture.path);
    std::fs::write(&crashed, main).unwrap();
    std::fs::write(folder.path().join("old.db-wal"), wal).unwrap();
    let crashed = Fixture { _folder: folder, path: crashed, new: fixture.new.clone() };
    assert_eq!(rows(&crashed.run(false).await.unwrap(), "outbox"), 1);
    assert_eq!(crashed.new_rows().await, 1);
}

/// As in a container: a copy made by SQLite's `.backup`, in a folder where nothing can be written.
#[cfg(unix)]
#[tokio::test]
async fn a_backup_in_a_folder_that_cannot_be_written() {
    use std::os::unix::fs::PermissionsExt as _;
    let fixture = Fixture::filled().await;
    let folder = fixture.path.parent().unwrap().to_owned();
    let only = folder.join("only this");
    std::fs::create_dir(&only).unwrap();
    let path = only.join("back up?.db");
    fixture.old_sql(&format!("VACUUM INTO '{}'", path.display())).await;
    // A backup keeps the mark of a database with a -wal file, and a VACUUM does not, so set it again.
    writer(&path).await.close().await.unwrap();
    let lock = |mode| std::fs::set_permissions(&only, std::fs::Permissions::from_mode(mode)).unwrap();
    let backup = Fixture { path, ..fixture };

    lock(0o555);
    for check in [false, true] {
        assert_eq!(rows(&backup.run(check).await.unwrap(), "sessions"), 30);
    }
    assert_eq!(std::fs::read_dir(&only).unwrap().count(), 1);

    // A change is noticed here too, although SQLite does not watch the file.
    let old = Old::open(&backup.path).await.unwrap();
    std::fs::File::options().append(true).open(&backup.path).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
    assert!(transfer(old, &backup.new, true).await.unwrap_err().contains("Stop the old server"));

    // Records outside the main file cannot be read here. Leaving them out would lose them.
    for ending in ["-wal", "-journal"] {
        lock(0o755);
        let second = PathBuf::from(format!("{}{ending}", backup.path.display()));
        std::fs::write(&second, "records").unwrap();
        lock(0o555);
        let problem = run(&backup.path, &backup.new, true).await.unwrap_err();
        assert!(problem.contains("a folder that can be written"), "{problem}");
        lock(0o755);
        std::fs::remove_file(second).unwrap();
    }
}

#[tokio::test]
async fn a_write_to_the_old_file_during_the_copy_stops_it() {
    let fixture = Fixture::filled().await;
    let old = Old::open(&fixture.path).await.unwrap();
    fixture.old_sql("INSERT INTO accounts_webhook_receipts VALUES('late','e','t')").await;
    let problem = transfer(old, &fixture.new, false).await.unwrap_err();
    assert!(problem.contains("Stop the old server"), "{problem}");
    assert_eq!(fixture.new_rows().await, 0);
}

#[tokio::test]
async fn differences_are_found_and_nothing_is_overwritten() {
    let fixture = Fixture::filled().await;
    fixture.run(false).await.unwrap();
    let third = "(SELECT id FROM outbox ORDER BY id LIMIT 1 OFFSET 2)";
    let place = "table outbox, row 3 in the order of id";

    // Changed in Postgres: found, and left as it is.
    fixture.new_sql(&format!("UPDATE outbox SET attempts = 77, event_type = 'private' WHERE id = {third}")).await;
    for check in [true, false] {
        let problem = fixture.run(check).await.unwrap_err();
        assert_eq!(problem, format!("{place}: different in column event_type, attempts"));
    }
    let mut new = PgConnection::connect(&fixture.new).await.unwrap();
    let kept: i64 = sqlx::query_scalar(AssertSqlSafe(format!("SELECT attempts FROM outbox WHERE id = {third}")))
        .fetch_one(&mut new)
        .await
        .unwrap();
    assert_eq!(kept, 77);

    // Missing in Postgres: a check says so, and a copy adds it again.
    fixture.new_sql(&format!("DELETE FROM outbox WHERE id = {third}")).await;
    let count = fixture.new_rows().await;
    assert_eq!(fixture.run(true).await.unwrap_err(), format!("{place}: it is not in the new database"));
    assert_eq!(fixture.new_rows().await, count, "a check adds nothing");
    fixture.run(false).await.unwrap();
    assert_eq!(fixture.new_rows().await, count + 1);

    // NULL and the empty text are not the same.
    fixture.new_sql("UPDATE sessions SET language = NULL WHERE language = ''").await;
    let problem = fixture.run(false).await.unwrap_err();
    assert!(problem.ends_with("different in column language"), "{problem}");

    // Only in Postgres, first or last.
    let fixture = Fixture::filled().await;
    fixture.run(false).await.unwrap();
    for id in ["\u{1}", "\u{10ffff}\u{10ffff}"] {
        fixture.new_sql(&format!("INSERT INTO accounts_webhook_receipts VALUES('{id}','new','t')")).await;
        for check in [true, false] {
            let problem = fixture.run(check).await.unwrap_err();
            assert!(problem.contains("table accounts_webhook_receipts, row "), "{problem}");
            assert!(problem.ends_with("only the new database has this row"), "{problem}");
        }
        fixture.new_sql(&format!("DELETE FROM accounts_webhook_receipts WHERE event_id = '{id}'")).await;
    }
    fixture.run(true).await.unwrap();
}

#[tokio::test]
async fn a_value_that_another_new_row_already_has() {
    let fixture = Fixture::filled().await;
    fixture
        .new_sql("INSERT INTO profiles SELECT 'other','browser','n','private-pp','ff','DE','[]','o','active','t'")
        .await;
    fixture.old_sql("UPDATE profiles SET provider_profile_id='private-pp' WHERE id='plain29'").await;
    let problem = fixture.run(false).await.unwrap_err();
    assert!(problem.contains("table profiles, row ") && problem.contains("column provider_profile_id"), "{problem}");
    assert!(!problem.contains("private"), "{problem}");
    assert_eq!(fixture.new_rows().await, 1);
}

/// Each case breaks something late in the copy. Postgres must be empty afterwards, and the value must stay private.
#[tokio::test]
async fn bad_values_stop_the_copy_and_leave_postgres_unchanged() {
    let new = postgres().await;
    let third =
        |table: &str, key: &str| format!("WHERE {key}=(SELECT {key} FROM {table} ORDER BY {key} LIMIT 1 OFFSET 2)");
    let usage = third("usage", "session_id");
    let outbox = third("outbox", "id");
    let cases = [
        (
            format!("UPDATE usage SET browser_millis='private' {usage}"),
            "table usage, row 3",
            "browser_millis: expected a whole number and found TEXT",
        ),
        (
            format!("UPDATE usage SET proxy_bytes_in=1.5 {usage}"),
            "table usage, row 3",
            "proxy_bytes_in: expected a whole number and found REAL",
        ),
        (
            format!("UPDATE usage SET currency=CAST('private' AS BLOB) {usage}"),
            "table usage, row 3",
            "currency: expected text and found BLOB",
        ),
        (
            format!("UPDATE usage SET currency=CAST(x'70726976617465ff' AS TEXT) {usage}"),
            "table usage, row 3",
            "currency: the text is not valid UTF-8",
        ),
        (
            format!("UPDATE outbox SET payload_json='private'||char(0)||'x' {outbox}"),
            "table outbox, row 3",
            "payload_json: the text has a NUL",
        ),
        (format!("UPDATE outbox SET id=NULL {outbox}"), "table outbox, row 1 ", "id: it has no value"),
        (
            format!("PRAGMA ignore_check_constraints=ON; UPDATE usage SET browser_millis=-1 {usage}"),
            "table usage, row 3",
            "browser_millis: the value is not allowed",
        ),
        (
            format!(
                "PRAGMA ignore_check_constraints=ON; UPDATE recordings SET status='private' {}",
                third("recordings", "session_id")
            ),
            "table recordings, row 3",
            "status: the value is not allowed",
        ),
        (
            format!("UPDATE usage SET session_id='private' {usage}"),
            "table usage, row ",
            "session_id: it points to a record that does not exist",
        ),
    ];
    for (sql, place, what) in cases {
        let fixture = Fixture { new: new.clone(), ..filled_file().await };
        fixture.old_sql(&sql).await;
        let problem = fixture.run(false).await.expect_err(&sql);
        assert!(problem.contains(place) && problem.contains(what), "{sql}\n{problem}");
        assert!(!problem.contains("private"), "{problem}");
        assert_eq!(fixture.new_rows().await, 0, "{sql}");
    }
}

async fn filled_file() -> Fixture {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("old.db");
    let mut connection = writer(&path).await;
    old::MIGRATIONS.run(&mut connection).await.unwrap();
    connection.close().await.unwrap();
    fill(&path, 10, true).await;
    Fixture { _folder: folder, path, new: String::new() }
}

#[tokio::test]
async fn an_old_database_that_is_not_known_completely_is_refused() {
    let new = postgres().await;
    let owner = "'00000001-0000-4000-8000-000000000000'";
    let cases = [
        ("DROP TABLE _sqlx_migrations", "it has no migrations"),
        ("DELETE FROM _sqlx_migrations WHERE version=19", "does not have migration 19"),
        (
            "UPDATE _sqlx_migrations SET checksum=x'00' WHERE version=3",
            "migration 3 of the old database is not the known",
        ),
        ("UPDATE _sqlx_migrations SET success=0 WHERE version=19", "migration 19 of the old database did not finish"),
        (
            "INSERT INTO _sqlx_migrations SELECT 20,'x',installed_on,1,x'00',1 FROM _sqlx_migrations LIMIT 1",
            "migration 20",
        ),
        ("CREATE TABLE surprise(x)", "a table that is not known here: surprise"),
        ("CREATE VIRTUAL TABLE surprise USING fts5(x)", "a table that is not known here: surprise"),
        (
            "ALTER TABLE usage ADD COLUMN surprise TEXT",
            "table usage of the old database has a column that is not known here: surprise",
        ),
        ("ALTER TABLE usage ADD COLUMN surprise AS (1)", "a column that is not known here: surprise"),
        ("ALTER TABLE outbox DROP COLUMN attempts", "table outbox of the old database has no column attempts"),
        ("DROP TABLE create_keys", "the old database has no table create_keys"),
        (
            "PRAGMA writable_schema=ON; UPDATE sqlite_schema SET sql='CREATE INDEX outbox_pending ON outbox (next_attempt_at)' WHERE name='outbox_pending'",
            "the old database is damaged",
        ),
        (
            "INSERT INTO testing_environments VALUES('n','e','c')",
            "does not belong to Silicon Accounts yet: testing_environments",
        ),
        ("UPDATE profiles SET org_id='private'", "does not belong to Silicon Accounts yet: profiles"),
        ("UPDATE discovery_log SET actor_id='c:private'", "does not belong to Silicon Accounts yet: discovery_log"),
        // Short ids were valid only before the cutover to UUIDs, and that is done in this file.
        ("UPDATE sessions SET started_by='abc123'", "does not belong to Silicon Accounts yet: sessions"),
    ];
    for (sql, expected) in cases {
        let fixture = Fixture { new: new.clone(), ..filled_file().await };
        fixture.old_sql(sql).await;
        let problem = fixture.run(false).await.expect_err(sql);
        assert!(problem.contains(expected), "{sql}\n{problem}");
        assert!(!problem.contains("private"), "{problem}");
    }
    let fixture = Fixture { new, ..filled_file().await };
    // Fine: short ids before the cutover, and the statistics that SQLite keeps for itself.
    fixture
        .old_sql(&format!(
            "DELETE FROM account_uuid_cutover; UPDATE sessions SET started_by='abc123' WHERE started_by={owner}; ANALYZE"
        ))
        .await;
    fixture.run(false).await.unwrap();
    fixture.assert_same().await;
}

#[tokio::test]
async fn the_new_database_needs_its_first_migration_and_may_have_later_ones() {
    let fixture = Fixture::filled().await;
    fixture
        .new_sql(
            "CREATE TABLE later(x int); INSERT INTO later VALUES(1); ALTER TABLE outbox ADD later TEXT DEFAULT 'x'",
        )
        .await;
    fixture.run(false).await.unwrap();
    fixture.assert_same().await;

    fixture.new_sql("UPDATE _sqlx_migrations SET checksum='\\x00' WHERE version=1").await;
    let problem = fixture.run(true).await.unwrap_err();
    assert!(problem.contains("not the known one"), "{problem}");
    fixture.new_sql("ALTER TABLE outbox DROP COLUMN attempts").await;
    fixture.new_sql("DROP TABLE _sqlx_migrations").await;
    for check in [true, false] {
        let problem = fixture.run(check).await.unwrap_err();
        assert!(problem.contains("migrate command first"), "{problem}");
    }
    fixture.new_sql("DROP TABLE usage").await;
    let problem = fixture.run(false).await.unwrap_err();
    assert!(problem.contains("migrate command first"), "{problem}");
}

fn program(arguments: &[&str], address: Option<&str>) -> (Option<i32>, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_move-data"));
    command.args(arguments).env_remove("SB_DATABASE_URL");
    if let Some(address) = address {
        command.env("SB_DATABASE_URL", address);
    }
    let Output { status, stdout, stderr } = command.output().unwrap();
    (status.code(), String::from_utf8(stdout).unwrap(), String::from_utf8(stderr).unwrap())
}

#[tokio::test]
async fn the_program_prints_each_table_and_fails_with_an_exit_code() {
    let fixture = Fixture::filled().await;
    let from = fixture.path.to_str().unwrap();
    let (code, copied, _) = program(&["--from", from], Some(&fixture.new));
    assert_eq!(code, Some(0));
    assert_eq!(copied.lines().filter(|line| line.contains(" rows  sha256 ")).count(), 26, "{copied}");
    let (code, checked, _) = program(&["--check", "--from", from], Some(&fixture.new));
    let without_time = |printed: &str| printed.split("The old file has ").next().unwrap().to_owned();
    assert_eq!((code, without_time(&checked)), (Some(0), without_time(&copied)));
    assert!(copied.trim_end().ends_with(" seconds."), "{copied}");

    fixture.new_sql("DELETE FROM usage").await;
    let (code, printed, problem) = program(&["--from", from, "--check"], Some(&fixture.new));
    assert_eq!((code, printed.as_str()), (Some(1), ""));
    assert!(problem.contains("table usage, row 1"), "{problem}");

    // Nothing from the address is ever printed.
    let (start, host) = fixture.new.rsplit_once('@').unwrap();
    let user = start.rsplit_once(':').unwrap().0;
    let wrong = [
        format!("{user}:very-private@{host}"),
        "postgres://very-private:very-private@127.0.0.1:1/very-private".into(),
        "mysql://very-private@127.0.0.1/very-private".into(),
        format!("{}-very-private", fixture.new),
    ];
    for address in &wrong {
        let (code, printed, problem) = program(&["--from", from], Some(address));
        assert_eq!((code, printed.as_str()), (Some(1), ""));
        assert!(problem.starts_with("Stopped: ") && !problem.contains("very-private"), "{problem}");
    }
    for arguments in [&["--from"][..], &[], &["--from", from, "postgres://u:very-private@h/d"]] {
        let (code, _, problem) = program(arguments, Some(&fixture.new));
        assert_eq!(code, Some(2));
        assert!(problem.contains("usage: ") && !problem.contains("very-private"), "{problem}");
    }
    assert_eq!(program(&["--from", from], None).0, Some(2));
    assert_eq!(program(&["--from", "/no/such/file"], Some(&fixture.new)).0, Some(1));
    assert_eq!(program(&["--help"], None).0, Some(0));
}
