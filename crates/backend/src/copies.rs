//! Messages between the running copies of the server, through Postgres.
//!
//! A message only makes things faster. Whoever misses one still finds out: cached sign-ins last
//! fifteen seconds, and every copy looks at the live sessions on a timer.

use std::time::Duration;

use sqlx::Executor as _;
use sqlx::postgres::PgListener;
use tokio::time::timeout;

use crate::store::{Store, StoreResult};

pub(crate) const ACCOUNTS_CHANGED: &str = "sb_accounts_changed";
pub(crate) const LANGUAGE_FREE: &str = "sb_language_free";
pub(crate) const LANGUAGE_STOPPED: &str = "sb_language_stopped";

/// A connection can die without a word. After this much silence, ask whether it is still there.
const SILENCE: Duration = Duration::from_secs(60);
const ANSWER: Duration = Duration::from_secs(5);
const LAST_PAUSE: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// Messages may have been lost, so trust nothing which was learned before.
    Missed,
    /// Somebody's access may have changed.
    AccountsChanged,
    /// A session's page language needs a new keeper.
    LanguageFree,
    /// This session is over.
    LanguageStopped(String),
}

/// Pass on every message, for as long as the server runs. It keeps one connection.
pub async fn listen(store: Store, heard: impl Fn(Message)) {
    let mut pause = Duration::from_millis(500);
    loop {
        let started = tokio::time::Instant::now();
        let Err(error) = follow(&store, &heard).await;
        heard(Message::Missed);
        tracing::warn!(%error, "messages from the other copies are interrupted");
        if started.elapsed() > LAST_PAUSE {
            pause = Duration::from_millis(500);
        }
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(LAST_PAUSE);
    }
}

async fn follow(store: &Store, heard: &impl Fn(Message)) -> StoreResult<std::convert::Infallible> {
    let mut listener = PgListener::connect_with(store.pool()).await?;
    listener.listen_all([ACCOUNTS_CHANGED, LANGUAGE_FREE, LANGUAGE_STOPPED]).await?;
    heard(Message::Missed);
    loop {
        match timeout(SILENCE, listener.try_recv()).await {
            Ok(Ok(Some(message))) => match message.channel() {
                ACCOUNTS_CHANGED => heard(Message::AccountsChanged),
                LANGUAGE_FREE => heard(Message::LanguageFree),
                LANGUAGE_STOPPED => heard(Message::LanguageStopped(message.payload().to_owned())),
                _ => {}
            },
            // The connection was lost, and listens again by now.
            Ok(Ok(None)) => heard(Message::Missed),
            Ok(Err(error)) => return Err(error.into()),
            Err(_) => match timeout(ANSWER, (&mut listener).execute("SELECT 1")).await {
                Ok(answer) => {
                    answer?;
                }
                Err(_) => return Err(sqlx::Error::Io(std::io::ErrorKind::TimedOut.into()).into()),
            },
        }
    }
}
