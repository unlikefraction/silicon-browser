//! The program itself: its commands, what it refuses, its health answers and how it stops.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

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
    let Output { status, stdout, stderr } = command(database, args).output().unwrap();
    (status.success(), String::from_utf8(stdout).unwrap() + &String::from_utf8(stderr).unwrap())
}

struct Server {
    child: Child,
    port: u16,
}

impl Server {
    fn start(database: &str, args: &[&str]) -> Self {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let child = command(database, args).env("PORT", port.to_string()).spawn().unwrap();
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
