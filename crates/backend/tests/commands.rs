//! The program itself: its commands, what it refuses, its health answers and how it stops.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use chrono::{TimeDelta, Utc};
use silicon_browser_backend::crypto::SecretBox;
use silicon_browser_backend::store::{ProviderSession, Store};
use silicon_browser_shared::{Identity, IdentityKind, SessionCreate, SessionEnd, SessionTtl};
use sqlx::{AssertSqlSafe, Connection as _, PgConnection};

struct Database {
    server: String,
    name: String,
    url: String,
    runtime: tokio::runtime::Runtime,
}

impl Database {
    fn new() -> Self {
        let server = std::env::var("SB_TEST_DATABASE_URL").expect("set SB_TEST_DATABASE_URL to a Postgres for tests");
        let name = format!("sb_test_{}", uuid::Uuid::new_v4().simple());
        let mut url = url::Url::parse(&server).unwrap();
        url.set_path(&name);
        let database = Self { server, name, url: url.into(), runtime: tokio::runtime::Runtime::new().unwrap() };
        database.on(&database.server, &format!("CREATE DATABASE {} TEMPLATE template0", database.name));
        database
    }

    fn on(&self, url: &str, statement: &str) {
        self.runtime.block_on(async {
            let mut connection = PgConnection::connect(url).await.unwrap();
            sqlx::query(AssertSqlSafe(statement.to_owned())).execute(&mut connection).await.unwrap();
            connection.close().await.unwrap();
        });
    }

    fn execute(&self, statement: &str) {
        self.on(&self.url, statement);
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        self.on(&self.server, &format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.name));
    }
}

fn command(database: &str, args: &[&str]) -> Command {
    // Nothing listens there, so no test can reach a real service.
    const NOWHERE: &str = "http://127.0.0.1:9";
    let mut command = Command::new(env!("CARGO_BIN_EXE_silicon-browser-backend"));
    command
        .args(args)
        // Nothing from the developer's own settings or `.env` may reach the test.
        .env_clear()
        .current_dir(std::env::temp_dir())
        .env("SB_DATABASE_URL", database)
        .env("SB_ENCRYPTION_KEY", "11".repeat(32))
        .env("SILICON_ACCOUNTS_BACKEND_URL", NOWHERE)
        .env("ACCOUNTS_APP_SECRET", "sa_app_test")
        .env("BROWSER_USE_API_KEY", "bu_test")
        .env("BROWSER_USE_API_URL", NOWHERE)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn run(database: &str, args: &[&str]) -> (bool, String) {
    run_with(database, args, &[])
}

fn run_with(database: &str, args: &[&str], settings: &[(&str, &str)]) -> (bool, String) {
    let Output { status, stdout, stderr } = command(database, args).envs(settings.iter().copied()).output().unwrap();
    (status.success(), String::from_utf8(stdout).unwrap() + &String::from_utf8(stderr).unwrap())
}

struct Server {
    child: Child,
    port: u16,
}

impl Server {
    fn start(database: &str, args: &[&str]) -> Self {
        Self::start_with(database, args, &[])
    }

    fn start_with(database: &str, args: &[&str], settings: &[(&str, &str)]) -> Self {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let child =
            command(database, args).envs(settings.iter().copied()).env("PORT", port.to_string()).spawn().unwrap();
        let mut server = Self { child, port };
        let started = Instant::now();
        while server.get("/readyz").is_none_or(|(status, _)| status != 200) {
            if server.child.try_wait().unwrap().is_some() || started.elapsed() > Duration::from_secs(20) {
                let _ = server.child.kill();
                panic!("the server did not start: {}", server.output());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        server
    }

    fn get(&self, path: &str) -> Option<(u16, String)> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\n\r\n").ok()?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).ok()?;
        Some((answer.split(' ').nth(1)?.parse().ok()?, answer))
    }

    fn output(&mut self) -> String {
        let mut output = String::new();
        self.child.stdout.take().unwrap().read_to_string(&mut output).unwrap();
        self.child.stderr.take().unwrap().read_to_string(&mut output).unwrap();
        output
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_server_starts_only_after_migrate_and_accepts_newer_databases() {
    let database = Database::new();
    for args in [&[][..], &["serve"]] {
        let (started, output) = run(&database.url, args);
        assert!(!started && output.contains("silicon-browser-backend migrate"), "{output}");
    }
    for _ in 0..2 {
        let (migrated, output) = run(&database.url, &["migrate"]);
        assert!(migrated, "{output}");
    }
    database.execute(
        "INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(9999,'newer',TRUE,'\\x00',1)",
    );
    drop(Server::start(&database.url, &["serve"]));
    drop(Server::start(&database.url, &[]));
}

#[test]
fn wrong_databases_and_options_are_refused_clearly() {
    for args in [&["serve"][..], &["migrate"]] {
        let (started, output) = run("sqlite://silicon-browser-accounts.db?mode=rwc", args);
        assert!(!started && output.contains("Postgres now"), "{output}");
    }
    let (started, output) = run("postgres://127.0.0.1:9/none", &["migrate", "--now"]);
    assert!(!started && output.contains("migrate takes no options"), "{output}");
    let (started, output) = run("postgres://127.0.0.1:9/none", &["--unknown"]);
    assert!(!started && output.contains("usage: silicon-browser-backend"), "{output}");

    let database = Database::new();
    assert!(run(&database.url, &["migrate"]).0);
    database.execute("INSERT INTO testing_environments VALUES ('old-world','id','credentials')");
    let (started, output) = run(&database.url, &["serve"]);
    assert!(!started && output.contains("IAM-owned"), "{output}");
}

#[cfg(unix)]
#[test]
fn a_stopping_copy_says_so_still_answers_and_ends_in_time() {
    let database = Database::new();
    assert!(run(&database.url, &["migrate"]).0);
    let mut server = Server::start(&database.url, &["serve"]);
    assert_eq!(server.get("/healthz").unwrap().0, 200);

    let told = Instant::now();
    assert!(Command::new("kill").arg(server.child.id().to_string()).status().unwrap().success());
    while server.get("/readyz").unwrap().0 != 503 {
        assert!(told.elapsed() < Duration::from_secs(2), "/readyz must change at once");
    }
    let (status, answer) = server.get("/healthz").unwrap();
    assert_eq!(status, 200, "requests still on their way get their answer: {answer}");
    let status = loop {
        if let Some(status) = server.child.try_wait().unwrap() {
            break status;
        }
        assert!(told.elapsed() < Duration::from_secs(25), "the server must end by itself");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success() && told.elapsed() >= Duration::from_secs(3), "{status} after {:?}", told.elapsed());

    let output = server.output();
    assert!(output.lines().count() >= 3, "{output}");
    for line in output.lines() {
        let line: serde_json::Value = serde_json::from_str(line).unwrap_or_else(|_| panic!("not JSON: {line}"));
        assert!(line["timestamp"].is_string() && line["level"].is_string() && line["message"].is_string(), "{line}");
    }
    assert!(!output.contains("sa_app_test") && !output.contains("bu_test") && !output.contains(&"11".repeat(32)));
}

/// One session whose time is over, and one which waits for its recording.
async fn leave_work_for_the_timers(database: &str) {
    let store = Store::connect(database, 2).await.unwrap();
    let person = Identity {
        id: "00000000-0000-4000-8000-000000000001".into(),
        name: "si:owner-1".into(),
        kind: IdentityKind::Silicon,
        tags: Vec::new(),
        verified_aliases: Vec::new(),
    };
    // Not the key of the practice copy.
    let secrets = SecretBox::new(&[7; 32]);
    let started = Utc::now() - TimeDelta::hours(2);
    for name in ["expired", "recorded"] {
        let wanted = SessionCreate::incognito(name, "for a practice copy", SessionTtl::Minutes15);
        let session = store.reserve_session_once("browser", &person, &wanted, None, started).await.unwrap().id;
        let browser = ProviderSession {
            id: format!("provider-{name}"),
            cdp_url: "wss://browser.example/devtools".into(),
            live_url: "https://browser.example/live".into(),
            recording_url: None,
        };
        store.activate_session("browser", &session, &browser, &secrets, started).await.unwrap();
        if name == "recorded" {
            let end = SessionEnd { note: "done".into() };
            store.begin_end_session("browser", &person, &session, &end, &secrets).await.unwrap();
            store.queue_recording_source_resolution("browser", &session, 1_000, started).await.unwrap();
            store.finalize_end_session("browser", &session, started).await.unwrap();
        }
    }
}

#[test]
fn a_practice_copy_calls_nobody_and_changes_nothing_by_itself() {
    let database = Database::new();
    assert!(run(&database.url, &["migrate"]).0);
    database.runtime.block_on(leave_work_for_the_timers(&database.url));
    let records = || {
        database.runtime.block_on(async {
            let mut connection = PgConnection::connect(&database.url).await.unwrap();
            let mut records: Vec<String> = Vec::new();
            for table in ["sessions", "recordings", "outbox", "usage", "language_keepers", "work_leases"] {
                let rows = format!("SELECT to_jsonb(t)::text FROM {table} t ORDER BY 1");
                let rows: Vec<String> =
                    sqlx::query_scalar(AssertSqlSafe(rows)).fetch_all(&mut connection).await.unwrap();
                records.push(format!("{table}: {rows:?}"));
            }
            records
        })
    };
    let before = records();
    assert!(before[0].contains("provider-expired") && before[2].contains("recording.resolve"), "{before:?}");

    let outside = TcpListener::bind("127.0.0.1:0").unwrap();
    outside.set_nonblocking(true).unwrap();
    let address = format!("http://{}", outside.local_addr().unwrap());
    let practice = [
        ("SB_PRACTICE_COPY", "true"),
        ("BROWSER_USE_API_KEY", "practice"),
        ("TINYFISH_API_KEYS", "practice"),
        ("SB_RECORDINGS_BUCKET", "videos"),
        ("SB_RECORDINGS_COMPRESSOR", "practice"),
        ("BROWSER_USE_API_URL", address.as_str()),
        ("TINYFISH_SEARCH_URL", &address),
        ("TINYFISH_FETCH_URL", &address),
        ("AWS_ENDPOINT_URL_S3", &address),
        ("AWS_ENDPOINT_URL_LAMBDA", &address),
        ("AWS_CONTAINER_CREDENTIALS_FULL_URI", &address),
    ];
    let mut server = Server::start_with(&database.url, &["serve"], &practice);
    // Every timer works right after the start.
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(server.get("/readyz").unwrap().0, 200);
    let _ = server.child.kill();
    assert_eq!(records(), before);
    let called = outside.accept().map(drop).map_err(|error| error.kind());
    assert_eq!(called, Err(std::io::ErrorKind::WouldBlock), "nobody was called");
    let output = server.output();
    assert!(output.contains("this is a practice copy"), "{output}");
}

#[test]
fn a_practice_copy_refuses_real_keys_and_a_real_server_refuses_stand_ins() {
    let nowhere = "postgres://127.0.0.1:9/none";
    let (started, output) = run_with(nowhere, &["serve"], &[("SB_PRACTICE_COPY", "true")]);
    assert!(!started && output.contains("BROWSER_USE_API_KEY") && !output.contains("bu_test"), "{output}");
    let (started, output) = run_with(nowhere, &["serve"], &[("BROWSER_USE_API_KEY", "practice")]);
    assert!(!started && output.contains("SB_PRACTICE_COPY"), "{output}");
    let (started, output) = run_with(nowhere, &["serve"], &[("SB_PRACTICE_COPY", "yes")]);
    assert!(!started && output.contains("SB_PRACTICE_COPY must be true or false"), "{output}");
}
