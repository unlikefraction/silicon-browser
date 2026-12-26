//! A fresh Postgres database for one test, removed when the test is over.
//!
//! `SB_TEST_DATABASE_URL` names a server where the tests may create and drop databases.

use sqlx::{AssertSqlSafe, Connection as _, PgConnection};

pub struct TestDatabase {
    server: String,
    name: String,
    pub url: String,
}

impl TestDatabase {
    /// Empty: not even the migrations have run.
    pub async fn new() -> Self {
        let server = std::env::var("SB_TEST_DATABASE_URL").expect(
            "set SB_TEST_DATABASE_URL to a Postgres server for tests, such as postgres://postgres:test@127.0.0.1:5432/postgres",
        );
        let name = format!("sb_test_{}", uuid::Uuid::new_v4().simple());
        let mut url = url::Url::parse(&server).expect("SB_TEST_DATABASE_URL is a postgres:// address");
        url.set_path(&name);
        let mut connection = PgConnection::connect(&server).await.expect("the test server answers");
        sqlx::query(AssertSqlSafe(format!("CREATE DATABASE {name} TEMPLATE template0")))
            .execute(&mut connection)
            .await
            .expect("the tests may create databases");
        connection.close().await.unwrap();
        Self { server, name, url: url.into() }
    }
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        let (server, name) = (self.server.clone(), self.name.clone());
        // The test's own runtime may be ending already.
        let removed = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
                let mut connection = PgConnection::connect(&server).await?;
                sqlx::query(AssertSqlSafe(format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)")))
                    .execute(&mut connection)
                    .await?;
                connection.close().await
            })
        });
        if !matches!(removed.join(), Ok(Ok(()))) {
            eprintln!("could not remove the test database {}", self.name);
        }
    }
}
