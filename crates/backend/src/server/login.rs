//! Hosted Carbon login uses server-owned PKCE and one-shot redemption.
use super::*;
use crate::auth::CodeExchangeRequest;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use silicon_browser_shared::IdentityKind;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BeginRequest {
    identity_kind: IdentityKind,
}
#[derive(Serialize)]
struct Attempt {
    attempt_id: Uuid,
    state: String,
    authorize_url: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExchangeAttemptRequest {
    state: String,
    code: String,
    // Cached 1.1 callbacks require an org object; v2 callers explicitly select the clean contract.
    #[serde(default)]
    contract_version: Option<u8>,
}
fn storage_error(error: impl Into<StoreError>) -> ApiFailure {
    ApiFailure::new(StatusCode::INTERNAL_SERVER_ERROR, "login_unavailable", "login state is unavailable")
        .with_diagnostic(FailureDiagnostic { cause: Some(error.into().cause()), ..Default::default() })
}
fn secret_error(error: String) -> ApiFailure {
    storage_error(StoreError::Crypto(error))
}
fn no_store<T: Serialize>(value: T) -> Response {
    let mut response = success(value).into_response();
    response.headers_mut().insert("cache-control", HeaderValue::from_static("no-store"));
    response
}
/// How long a token which Accounts took keeps its place. A refresh token works for 900 days.
const TOKEN_KEPT: TimeDelta = TimeDelta::days(901);
/// The search for old tokens runs every hour.
const OLD_TOKENS_CLAIM: Duration = Duration::from_secs(2 * 60 * 60);

/// Send a token to Accounts. It takes each one only once, and a second time can end the person's sign-in.
/// So a token gets a place in the database before it is sent, and only one of all requests to all copies gets
/// it. The place stays when Accounts took the token, and when nobody knows because the answer got lost. When
/// Accounts did not take it, the place is free again.
pub(super) async fn submit_token<Sending>(
    state: &AppState,
    operation: &'static str,
    token: String,
    send: impl FnOnce(String) -> Sending + Send + 'static,
) -> Result<ExchangedAuth, ApiFailure>
where
    Sending: Future<Output = Result<ExchangedAuth, IdentityError>> + Send + 'static,
{
    let store = state.store.clone();
    // A task of its own, so that it comes to its end even if the caller hangs up.
    let submitted = tokio::spawn(async move {
        let digest = hex::encode(Sha256::digest(token.as_bytes()));
        if !take_place(&store, &digest, operation).await.map_err(storage_error)? {
            return Err(ApiFailure::conflict(
                "accounts_token_already_submitted",
                "This credential was already submitted. Sign in again after an interrupted exchange; replaying it can revoke your sign-in.",
            ));
        }
        let answer = send(token).await;
        if let Err(IdentityError::NotTaken(_)) = &answer
            && let Err(error) = free_place(&store, &digest).await
        {
            tracing::warn!(%error, "could not free the place of a token which Accounts did not take");
        }
        answer.map_err(ApiFailure::from)
    });
    submitted.await.unwrap_or_else(|_| {
        Err(ApiFailure::new(StatusCode::INTERNAL_SERVER_ERROR, "login_unavailable", "the sign-in was cut off"))
    })
}

// Each of these is one statement about rows which no other change looks at, so none stands in the writers' line.

/// False when the token has its place already. The key of the table decides, also between two copies.
async fn take_place(store: &Store, digest: &str, operation: &str) -> Result<bool, sqlx::Error> {
    let taken = sqlx::query(
        "INSERT INTO accounts_token_operations (token_digest, operation, submitted_at) VALUES ($1, $2, $3) \
         ON CONFLICT DO NOTHING",
    )
    .bind(digest)
    .bind(operation)
    .bind(Utc::now().timestamp())
    .execute(store.pool())
    .await?;
    Ok(taken.rows_affected() == 1)
}
async fn free_place(store: &Store, digest: &str) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM accounts_token_operations WHERE token_digest = $1")
        .bind(digest)
        .execute(store.pool())
        .await?;
    Ok(())
}
impl AppState {
    /// Forget tokens which are too old to work. It reads the whole table, so one copy does it for all.
    pub(super) async fn forget_old_tokens_once(&self, now: DateTime<Utc>) -> Result<u64, StoreError> {
        if !self.store.claim_work("old sign-in tokens", OLD_TOKENS_CLAIM).await? {
            return Ok(0);
        }
        let forgotten = sqlx::query("DELETE FROM accounts_token_operations WHERE submitted_at < $1")
            .bind((now - TOKEN_KEPT).timestamp())
            .execute(self.store.pool())
            .await?;
        Ok(forgotten.rows_affected())
    }
}
pub(super) async fn begin(
    State(state): State<AppState>,
    payload: Result<Json<BeginRequest>, JsonRejection>,
) -> Result<Response, ApiFailure> {
    let input = json_payload(payload)?;
    if input.identity_kind != IdentityKind::Carbon {
        return Err(ApiFailure::field(
            "identity_kind",
            "Silicons sign in with a short-lived token from silicon-accounts",
        ));
    }
    let now = Utc::now().timestamp();
    let id = Uuid::new_v4();
    let nonce = format!("{id}.{}", hex::encode(rand::random::<[u8; 32]>()));
    let verifier = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    // This exact fixed URI can be registered once with Accounts. State carries the attempt ID.
    let redirect = format!("{}/auth/callback", state.public_origin);
    let authorize_url = state.identity.authorization_url(&redirect, &nonce, &challenge).await?;
    let sealed = state.secrets.seal_for(&format!("accounts-login:{id}"), &verifier).map_err(secret_error)?;
    let mut transaction = state.store.begin_write().await.map_err(storage_error)?;
    sqlx::query("DELETE FROM accounts_login_attempts WHERE expires_at <= $1")
        .bind(now)
        .execute(&mut *transaction)
        .await
        .map_err(storage_error)?;
    let inserted = sqlx::query("INSERT INTO accounts_login_attempts(id,state_hash,code_verifier_enc,redirect_uri,expires_at) SELECT $1,$2,$3,$4,$5 WHERE (SELECT COUNT(*) FROM accounts_login_attempts) < 4096")
        .bind(id.to_string()).bind(hex::encode(Sha256::digest(nonce.as_bytes()))).bind(sealed).bind(redirect).bind(now+600).execute(&mut *transaction).await.map_err(storage_error)?;
    transaction.commit().await.map_err(storage_error)?;
    if inserted.rows_affected() == 0 {
        return Err(ApiFailure::new(
            StatusCode::TOO_MANY_REQUESTS,
            "login_busy",
            "too many pending login attempts; retry shortly",
        ));
    }
    Ok(no_store(Attempt { attempt_id: id, state: nonce, authorize_url }))
}
pub(super) async fn exchange(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    payload: Result<Json<ExchangeAttemptRequest>, JsonRejection>,
) -> Result<Response, ApiFailure> {
    let input = json_payload(payload)?;
    if input.contract_version.is_some_and(|version| version != 2)
        || input.state.len() != 101
        || !input.state.starts_with(&format!("{id}."))
        || !input.code.starts_with("sac_")
        || input.code.len() > 16384
        || !input.code.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(ApiFailure::unauthenticated());
    }
    // Claim before network I/O, even if the response is lost. Accounts revokes on code reuse.
    let row: Option<(String,String)> = sqlx::query_as("UPDATE accounts_login_attempts SET claimed_at=$1 WHERE id=$2 AND state_hash=$3 AND expires_at>$4 AND claimed_at IS NULL RETURNING code_verifier_enc,redirect_uri")
        .bind(Utc::now().timestamp()).bind(id.to_string()).bind(hex::encode(Sha256::digest(input.state.as_bytes()))).bind(Utc::now().timestamp()).fetch_optional(state.store.pool()).await.map_err(storage_error)?;
    let (sealed, redirect_uri) = row.ok_or_else(ApiFailure::unauthenticated)?;
    let code_verifier = state.secrets.open_for(&format!("accounts-login:{id}"), &sealed).map_err(secret_error)?;
    let identity = state.identity.clone();
    let exchanged = submit_token(&state, "authorization_code", input.code, move |code| async move {
        identity.exchange_authorization_code(CodeExchangeRequest { code, redirect_uri, code_verifier }).await
    })
    .await?;
    if exchanged.identity.kind != IdentityKind::Carbon {
        return Err(ApiFailure::forbidden("hosted sign-in returned a different account kind"));
    }
    let session = auth_session(&state, exchanged).await?;
    Ok(no_store(legacy_auth_response(session, input.contract_version.is_none())?))
}
