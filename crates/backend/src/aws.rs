//! The few AWS requests that recordings need, signed with Signature Version 4.
//!
//! Credentials come from the first of these which is set, in the order of Amazon's own tools: keys in the
//! environment, the pod's identity (`AWS_WEB_IDENTITY_TOKEN_FILE` and `AWS_ROLE_ARN`), the helper for
//! containers (`AWS_CONTAINER_CREDENTIALS_FULL_URI` or `_RELATIVE_URI`), and the role of the machine.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use hmac::{Hmac, Mac as _};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use sha2_10::{Digest as _, Sha256};
use tokio::sync::Mutex;
use url::{Host, Url};

use crate::url_policy::is_https_or_loopback_http;

const METADATA: &str = "http://169.254.169.254";
const CONTAINER: &str = "http://169.254.170.2";
const CREDENTIALS_LIMIT: Duration = Duration::from_secs(5);
/// A link ends with the credentials which signed it, so they must last almost as long as the link.
const LINK_CREDENTIALS_LAST: TimeDelta = TimeDelta::minutes(50);
const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

#[derive(Debug, thiserror::Error)]
pub enum AwsError {
    #[error("AWS credentials are unavailable: {0}")]
    Credentials(String),
    #[error("AWS could not be reached: {0}")]
    Transport(String),
    /// The connection broke after it was made, so nobody knows what became of the request.
    #[error("the connection to AWS broke")]
    Interrupted,
    /// `code` is the service's own error code, which is safe to log.
    #[error("AWS answered {status} {code}")]
    Refused { status: u16, code: String },
}

impl AwsError {
    /// Whether the way to AWS is broken, or our rights there, and not what we asked for.
    pub fn is_ours(&self) -> bool {
        match self {
            Self::Credentials(_) | Self::Transport(_) => true,
            Self::Interrupted => false,
            Self::Refused { status, .. } => *status != 200,
        }
    }
}

#[derive(Clone)]
struct Credentials {
    key_id: String,
    secret: String,
    token: Option<String>,
    expires_at: Option<DateTime<Utc>>,
}

/// What S3 says about a stored object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    pub size_bytes: u64,
    pub stored_at: DateTime<Utc>,
    pub restore: Restore,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Restore {
    None,
    Ongoing,
    /// A temporary copy can be read until then.
    ReadyUntil(DateTime<Utc>),
}

enum Source {
    Fixed(Credentials),
    WebIdentity { role: String, session: String, token_file: PathBuf, address: String },
    Container { address: String, token: ContainerToken },
    Machine,
}

enum ContainerToken {
    None,
    Value(String),
    File(PathBuf),
}

/// A stand-in for one of the services, used in tests.
struct Endpoint {
    base: String,
    /// As the client sends it, which is what gets signed.
    host: String,
}

pub struct Aws {
    http: reqwest::Client,
    region: String,
    metadata: String,
    s3: Option<Endpoint>,
    lambda: Option<Endpoint>,
    source: Source,
    cached: Mutex<Option<Credentials>>,
}

/// Where credentials come from. A pod's setting which is not complete is an error: without it, the role of the
/// whole machine would be used, and that is not Browser's.
fn source(region: &str, var: &impl Fn(&str) -> Option<String>) -> Result<Source, String> {
    match (var("AWS_ACCESS_KEY_ID"), var("AWS_SECRET_ACCESS_KEY")) {
        (Some(key_id), Some(secret)) => {
            return Ok(Source::Fixed(Credentials {
                key_id,
                secret,
                token: var("AWS_SESSION_TOKEN"),
                expires_at: None,
            }));
        }
        (None, None) => {}
        _ => return Err("AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY belong together".into()),
    }
    match (var("AWS_WEB_IDENTITY_TOKEN_FILE"), var("AWS_ROLE_ARN")) {
        (Some(token_file), Some(role)) => {
            // The nearest one, which need not be where the recordings are.
            let region = var("AWS_REGION").or_else(|| var("AWS_DEFAULT_REGION")).unwrap_or_else(|| region.to_owned());
            return Ok(Source::WebIdentity {
                role,
                session: var("AWS_ROLE_SESSION_NAME").unwrap_or_else(|| "silicon-browser".into()),
                token_file: token_file.into(),
                address: format!("https://sts.{region}.amazonaws.com"),
            });
        }
        (None, None) => {}
        _ => return Err("AWS_WEB_IDENTITY_TOKEN_FILE and AWS_ROLE_ARN belong together".into()),
    }
    let address = match (var("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI"), var("AWS_CONTAINER_CREDENTIALS_FULL_URI")) {
        (Some(path), _) if path.starts_with('/') => format!("{CONTAINER}{path}"),
        (Some(_), _) => return Err("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI must start with a slash".into()),
        (None, Some(address)) if Url::parse(&address).is_ok_and(|url| may_give_credentials(&url)) => address,
        (None, Some(_)) => {
            return Err("AWS_CONTAINER_CREDENTIALS_FULL_URI must be HTTPS, or an address on this machine".into());
        }
        (None, None) => return Ok(Source::Machine),
    };
    let token = match (var("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE"), var("AWS_CONTAINER_AUTHORIZATION_TOKEN")) {
        (Some(path), _) => ContainerToken::File(path.into()),
        (None, Some(token)) => ContainerToken::Value(token),
        (None, None) => ContainerToken::None,
    };
    Ok(Source::Container { address, token })
}

/// Amazon's helper for pods answers without TLS, on two addresses which only this machine can reach.
fn may_give_credentials(url: &Url) -> bool {
    is_https_or_loopback_http(url)
        || (url.scheme() == "http"
            && match url.host() {
                Some(Host::Ipv4(address)) => address.octets() == [169, 254, 170, 23],
                Some(Host::Ipv6(address)) => address.segments() == [0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x23],
                _ => false,
            })
}

fn endpoint(address: &str, setting: &str) -> Result<Endpoint, String> {
    let url = Url::parse(address).ok().filter(|url| {
        is_https_or_loopback_http(url)
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
    });
    let url =
        url.ok_or_else(|| format!("{setting} must be an HTTPS address without a path, or one on this computer"))?;
    let host = url.host_str().unwrap_or_default();
    let host = url.port().map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"));
    Ok(Endpoint { base: url.as_str().trim_end_matches('/').to_owned(), host })
}

fn real(host: String) -> (String, String) {
    (format!("https://{host}"), host)
}

impl Aws {
    pub fn new(region: &str, var: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let var = |name: &str| var(name).filter(|value| !value.is_empty());
        let source = source(region, &var)?;
        Ok(Self {
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(5))
                // Compressing a long video answers after minutes of silence.
                .tcp_keepalive(Duration::from_secs(60))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|error| error.to_string())?,
            region: region.to_owned(),
            metadata: METADATA.into(),
            s3: None,
            lambda: None,
            source,
            cached: Mutex::new(None),
        })
    }

    #[cfg(test)]
    pub fn for_tests(endpoint: &str) -> Self {
        let mut aws = Self::new("us-east-1", |name| match name {
            "AWS_ACCESS_KEY_ID" => Some("AKIDEXAMPLE".into()),
            "AWS_SECRET_ACCESS_KEY" => Some("secret".into()),
            _ => None,
        })
        .unwrap();
        aws = aws.with_endpoints(Some(endpoint), Some(endpoint)).unwrap();
        aws
    }

    /// Use other addresses for S3 and Lambda, as `AWS_ENDPOINT_URL_S3` and `AWS_ENDPOINT_URL_LAMBDA` ask for.
    pub fn with_endpoints(mut self, s3: Option<&str>, lambda: Option<&str>) -> Result<Self, String> {
        self.s3 = s3.map(|address| endpoint(address, "AWS_ENDPOINT_URL_S3")).transpose()?;
        self.lambda = lambda.map(|address| endpoint(address, "AWS_ENDPOINT_URL_LAMBDA")).transpose()?;
        Ok(self)
    }

    /// Runs a function and waits for its answer. An error inside the function is `Refused` with its name.
    pub async fn invoke(&self, function: &str, payload: &[u8], timeout: Duration) -> Result<Vec<u8>, AwsError> {
        let (base, host) = match &self.lambda {
            Some(endpoint) => (endpoint.base.clone(), endpoint.host.clone()),
            None => real(format!("lambda.{}.amazonaws.com", self.region)),
        };
        let path = format!("/2015-03-31/functions/{}/invocations", encode(function, false));
        let response = self.send("lambda", Method::POST, (&base, &host), &path, "", payload, timeout).await?;
        let failed = response.headers().contains_key("x-amz-function-error");
        let body = response.bytes().await.map_err(|error| transport(&error))?.to_vec();
        if failed {
            let code = serde_json::from_slice::<serde_json::Value>(&body)
                .ok()
                .and_then(|value| value.get("errorType")?.as_str().map(plain))
                .unwrap_or_else(|| "FunctionError".into());
            return Err(AwsError::Refused { status: 200, code });
        }
        Ok(body)
    }

    /// `None` when there is no such object.
    pub async fn stored(&self, bucket: &str, key: &str) -> Result<Option<Stored>, AwsError> {
        let (base, host, path) = self.object(bucket, key);
        match self.send("s3", Method::HEAD, (&base, &host), &path, "", b"", Duration::from_secs(20)).await {
            Ok(response) => {
                let header = |name: &str| response.headers().get(name).and_then(|value| value.to_str().ok());
                let unreadable = || AwsError::Refused { status: 200, code: "UnreadableAnswer".into() };
                Ok(Some(Stored {
                    size_bytes: header("content-length").and_then(|size| size.parse().ok()).ok_or_else(unreadable)?,
                    stored_at: header("last-modified").and_then(date).ok_or_else(unreadable)?,
                    restore: header("x-amz-restore").map_or(Restore::None, restore),
                }))
            }
            Err(AwsError::Refused { status: 404, .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Asks for a temporary copy of an archived object, at the lowest price: it takes up to 48 hours.
    pub async fn restore(&self, bucket: &str, key: &str, days: u32) -> Result<(), AwsError> {
        let (base, host, path) = self.object(bucket, key);
        let body = format!(
            "<RestoreRequest xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Days>{days}</Days>\
             <GlacierJobParameters><Tier>Bulk</Tier></GlacierJobParameters></RestoreRequest>"
        );
        match self
            .send("s3", Method::POST, (&base, &host), &path, "restore=", body.as_bytes(), Duration::from_secs(20))
            .await
        {
            Ok(_) => Ok(()),
            Err(AwsError::Refused { code, .. }) if code == "RestoreAlreadyInProgress" => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// A private link to one object. It stops working after `lifetime`, or with the credentials that signed it.
    pub async fn link(
        &self,
        bucket: &str,
        key: &str,
        file_name: &str,
        lifetime: Duration,
        now: DateTime<Utc>,
    ) -> Result<String, AwsError> {
        let credentials = self.credentials(now, LINK_CREDENTIALS_LAST).await?;
        let (base, host, path) = self.object(bucket, key);
        let mut query = BTreeMap::from([
            ("response-content-disposition", format!("inline; filename=\"{file_name}\"")),
            ("response-content-type", "video/mp4".to_owned()),
            ("X-Amz-Algorithm", "AWS4-HMAC-SHA256".to_owned()),
            ("X-Amz-Credential", format!("{}/{}", credentials.key_id, self.scope("s3", now))),
            ("X-Amz-Date", stamp(now)),
            ("X-Amz-Expires", lifetime.as_secs().to_string()),
            ("X-Amz-SignedHeaders", "host".to_owned()),
        ]);
        if let Some(token) = &credentials.token {
            query.insert("X-Amz-Security-Token", token.clone());
        }
        let query = canonical_query(&query);
        let canonical = format!("GET\n{path}\n{query}\nhost:{host}\n\nhost\nUNSIGNED-PAYLOAD");
        let signature = self.sign("s3", &credentials, now, &canonical);
        Ok(format!("{base}{path}?{query}&X-Amz-Signature={signature}"))
    }

    /// Where an object is: the address, its host as it gets signed, and the path.
    fn object(&self, bucket: &str, key: &str) -> (String, String, String) {
        let key = encode(key, true);
        match &self.s3 {
            Some(endpoint) => {
                (endpoint.base.clone(), endpoint.host.clone(), format!("/{}/{key}", encode(bucket, false)))
            }
            None => {
                let (base, host) = real(format!("{bucket}.s3.{}.amazonaws.com", self.region));
                (base, host, format!("/{key}"))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn send(
        &self,
        service: &str,
        method: Method,
        (base, host): (&str, &str),
        path: &str,
        query: &str,
        body: &[u8],
        timeout: Duration,
    ) -> Result<reqwest::Response, AwsError> {
        let now = Utc::now();
        let credentials = self.credentials(now, TimeDelta::minutes(10)).await?;
        let payload = if body.is_empty() { EMPTY_SHA256.to_owned() } else { hex::encode(Sha256::digest(body)) };
        let mut headers = BTreeMap::from([
            ("host", host.to_owned()),
            ("x-amz-content-sha256", payload.clone()),
            ("x-amz-date", stamp(now)),
        ]);
        if let Some(token) = &credentials.token {
            headers.insert("x-amz-security-token", token.clone());
        }
        let names = headers.keys().copied().collect::<Vec<_>>().join(";");
        let mut lines = String::new();
        for (name, value) in &headers {
            let _ = writeln!(lines, "{name}:{value}");
        }
        // Outside S3 the path is encoded once more for signing.
        let signed_path = if service == "s3" { path.to_owned() } else { encode(path, true) };
        let canonical = format!("{method}\n{signed_path}\n{query}\n{lines}\n{names}\n{payload}");
        let signature = self.sign(service, &credentials, now, &canonical);
        let authorization = format!(
            "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={names}, Signature={signature}",
            credentials.key_id,
            self.scope(service, now)
        );
        let mark = if query.is_empty() { "" } else { "?" };
        let mut request = self
            .http
            .request(method, format!("{base}{path}{mark}{query}"))
            .timeout(timeout)
            .header("authorization", authorization)
            .body(body.to_vec());
        for (name, value) in headers.into_iter().filter(|(name, _)| *name != "host") {
            request = request.header(name, value);
        }
        let response = request.send().await.map_err(|error| transport(&error))?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let named = response.headers().get("x-amzn-errortype").and_then(|value| value.to_str().ok()).map(plain);
        let body = response.text().await.unwrap_or_default();
        let code = named
            .or_else(|| body.split_once("<Code>")?.1.split_once("</Code>").map(|(code, _)| plain(code)))
            .unwrap_or_else(|| fallback(status));
        Err(AwsError::Refused { status: status.as_u16(), code })
    }

    fn scope(&self, service: &str, now: DateTime<Utc>) -> String {
        format!("{}/{}/{service}/aws4_request", now.format("%Y%m%d"), self.region)
    }

    fn sign(&self, service: &str, credentials: &Credentials, now: DateTime<Utc>, canonical: &str) -> String {
        let text = format!(
            "AWS4-HMAC-SHA256\n{}\n{}\n{}",
            stamp(now),
            self.scope(service, now),
            hex::encode(Sha256::digest(canonical.as_bytes()))
        );
        let date = now.format("%Y%m%d").to_string();
        let first = format!("AWS4{}", credentials.secret).into_bytes();
        let key = [date.as_str(), &self.region, service, "aws4_request"]
            .iter()
            .fold(first, |key, part| mac(&key, part.as_bytes()));
        hex::encode(mac(&key, text.as_bytes()))
    }

    /// Credentials which still work for `lasting`, when they come from a source which can give longer ones.
    async fn credentials(&self, now: DateTime<Utc>, lasting: TimeDelta) -> Result<Credentials, AwsError> {
        let lasting = match &self.source {
            Source::Fixed(credentials) => return Ok(credentials.clone()),
            Source::Machine => TimeDelta::minutes(10),
            Source::WebIdentity { .. } | Source::Container { .. } => lasting,
        };
        let mut cached = self.cached.lock().await;
        let left = |found: &Credentials| found.expires_at.map_or(TimeDelta::MAX, |expires| expires - now);
        if let Some(found) = cached.as_ref().filter(|found| left(found) > lasting) {
            return Ok(found.clone());
        }
        let fresh = match &self.source {
            Source::Fixed(credentials) => Ok(credentials.clone()),
            Source::WebIdentity { role, session, token_file, address } => {
                self.web_identity(role, session, token_file, address).await
            }
            Source::Container { address, token } => self.container(address, token).await,
            Source::Machine => self.machine_role().await,
        };
        match fresh {
            Ok(fresh) => {
                *cached = Some(fresh.clone());
                Ok(fresh)
            }
            // The next request asks again, long before these end.
            Err(error) => match cached.as_ref().filter(|found| left(found) > TimeDelta::minutes(1)) {
                Some(found) => {
                    tracing::warn!(%error, "could not renew the AWS credentials yet");
                    Ok(found.clone())
                }
                None => Err(error),
            },
        }
    }

    /// Get credentials once and say in the log whether that works. Recordings wait when it does not, and
    /// nothing ever falls back from a pod's own role to the role of the machine: that one is not Browser's.
    pub async fn check(&self) -> bool {
        let source = match &self.source {
            Source::Fixed(_) => "keys in the environment",
            Source::WebIdentity { .. } => "the pod's web identity",
            Source::Container { .. } => "the pod's credentials address",
            Source::Machine => "the role of the machine",
        };
        match self.credentials(Utc::now(), TimeDelta::minutes(10)).await {
            Ok(_) => tracing::info!(source, "AWS credentials work"),
            Err(error) => {
                tracing::error!(source, %error, "there are no AWS credentials, so recordings wait");
                return false;
            }
        }
        true
    }

    /// Exchange the pod's own identity for the credentials of its role.
    async fn web_identity(
        &self,
        role: &str,
        session: &str,
        token_file: &Path,
        address: &str,
    ) -> Result<Credentials, AwsError> {
        let token = read_token(token_file, "AWS_WEB_IDENTITY_TOKEN_FILE").await?;
        let form = [
            ("Action", "AssumeRoleWithWebIdentity"),
            ("Version", "2011-06-15"),
            ("RoleArn", role),
            ("RoleSessionName", session),
            ("WebIdentityToken", &token),
        ]
        .map(|(name, value)| format!("{name}={}", encode(value, false)))
        .join("&");
        let request = self
            .http
            .post(format!("{address}/"))
            .header("content-type", "application/x-www-form-urlencoded")
            .body(form);
        let answer = self.ask(request, "the role in AWS_ROLE_ARN").await?;
        let value = |name: &str| {
            let (_, rest) = answer.split_once(&format!("<{name}>"))?;
            rest.split_once(&format!("</{name}>")).map(|(value, _)| value.trim().to_owned())
        };
        let credentials = || {
            Some(Credentials {
                key_id: value("AccessKeyId")?,
                secret: value("SecretAccessKey")?,
                token: Some(value("SessionToken")?),
                expires_at: Some(value("Expiration")?.parse().ok()?),
            })
        };
        credentials().ok_or_else(|| AwsError::Credentials("the answer for AWS_ROLE_ARN is unreadable".into()))
    }

    /// Ask the helper which runs next to the pods and knows their roles.
    async fn container(&self, address: &str, token: &ContainerToken) -> Result<Credentials, AwsError> {
        let mut request = self.http.get(address);
        let token = match token {
            ContainerToken::File(path) => Some(read_token(path, "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE").await?),
            ContainerToken::Value(token) => Some(token.clone()),
            ContainerToken::None => None,
        };
        if let Some(token) = token {
            request = request.header("authorization", token);
        }
        let answer = self.ask(request, "the container credentials address").await?;
        Ok(serde_json::from_str::<Role>(&answer)
            .map_err(|_| AwsError::Credentials("the container credentials are unreadable".into()))?
            .into())
    }

    async fn ask(&self, request: reqwest::RequestBuilder, what: &str) -> Result<String, AwsError> {
        let response = request.timeout(CREDENTIALS_LIMIT).send().await.map_err(|error| transport(&error))?;
        let status = response.status();
        let body = response.text().await.map_err(|error| transport(&error))?;
        if status.is_success() {
            return Ok(body);
        }
        let code = body.split_once("<Code>").and_then(|(_, rest)| rest.split_once("</Code>"));
        let code = code.map_or_else(|| fallback(status), |(code, _)| plain(code));
        let reason = format!("{what} was refused: {} {code}", status.as_u16());
        let passing = status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS;
        Err(if passing { AwsError::Transport(reason) } else { AwsError::Credentials(reason) })
    }

    async fn machine_role(&self) -> Result<Credentials, AwsError> {
        let failed = |error: reqwest::Error| AwsError::Credentials(error.without_url().to_string());
        let ask = |request: reqwest::RequestBuilder| async move {
            request.timeout(CREDENTIALS_LIMIT).send().await?.error_for_status()?.text().await
        };
        let base = format!("{}/latest/meta-data/iam/security-credentials/", self.metadata);
        let token = ask(self
            .http
            .put(format!("{}/latest/api/token", self.metadata))
            .header("x-aws-ec2-metadata-token-ttl-seconds", "300"))
        .await
        .map_err(failed)?;
        let get = |url: String| ask(self.http.get(url).header("x-aws-ec2-metadata-token", &token));
        let name = get(base.clone()).await.map_err(failed)?;
        let role = get(format!("{base}{}", name.trim())).await.map_err(failed)?;
        Ok(serde_json::from_str::<Role>(&role)
            .map_err(|_| AwsError::Credentials("the role's answer is unreadable".into()))?
            .into())
    }
}

/// How the helper for containers and the machine itself hand out credentials.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Role {
    access_key_id: String,
    secret_access_key: String,
    token: String,
    expiration: DateTime<Utc>,
}

impl From<Role> for Credentials {
    fn from(role: Role) -> Self {
        Self {
            key_id: role.access_key_id,
            secret: role.secret_access_key,
            token: Some(role.token),
            expires_at: Some(role.expiration),
        }
    }
}

/// These files are replaced while the program runs, so nobody may remember what was in them.
async fn read_token(path: &Path, setting: &str) -> Result<String, AwsError> {
    match tokio::fs::read_to_string(path).await {
        Ok(token) if !token.trim().is_empty() => Ok(token.trim().to_owned()),
        Ok(_) => Err(AwsError::Credentials(format!("the file in {setting} is empty"))),
        Err(error) => Err(AwsError::Credentials(format!("the file in {setting} cannot be read: {}", error.kind()))),
    }
}

fn mac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn stamp(now: DateTime<Utc>) -> String {
    now.format("%Y%m%dT%H%M%SZ").to_string()
}

fn encode(value: &str, keep_slash: bool) -> String {
    value.bytes().fold(String::with_capacity(value.len()), |mut out, byte| {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) || (keep_slash && byte == b'/') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
        out
    })
}

/// Signature Version 4 sorts by the encoded name, in byte order: capitals come first.
fn canonical_query(query: &BTreeMap<&str, String>) -> String {
    query
        .iter()
        .map(|(name, value)| format!("{}={}", encode(name, false), encode(value, false)))
        .collect::<Vec<_>>()
        .join("&")
}

fn restore(header: &str) -> Restore {
    if header.contains("ongoing-request=\"true\"") {
        return Restore::Ongoing;
    }
    header
        .split_once("expiry-date=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .and_then(|(text, _)| date(text))
        .map_or(Restore::None, Restore::ReadyUntil)
}

fn date(header: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc2822(header).ok().map(|date| date.with_timezone(&Utc))
}

/// Error codes are short names. Anything else could carry a detail that must not reach a log.
fn plain(code: &str) -> String {
    code.split(':').next().unwrap_or_default().chars().filter(char::is_ascii_alphanumeric).take(60).collect()
}

fn fallback(status: StatusCode) -> String {
    plain(status.canonical_reason().unwrap_or("Unknown"))
}

fn transport(error: &reqwest::Error) -> AwsError {
    if error.is_connect() {
        AwsError::Transport("no connection".into())
    } else if error.is_timeout() {
        AwsError::Transport("timed out".into())
    } else {
        AwsError::Interrupted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    fn example(region: &str) -> (Aws, Credentials, DateTime<Utc>) {
        let aws = Aws::new(region, |_| None).unwrap();
        let credentials = Credentials {
            key_id: "AKIAIOSFODNN7EXAMPLE".into(),
            secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
            token: None,
            expires_at: None,
        };
        (aws, credentials, Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap())
    }

    /// The two examples in the Amazon S3 API reference: a signed request, and a link signed in its query.
    #[test]
    fn signatures_match_the_examples_amazon_publishes() {
        let (aws, credentials, now) = example("us-east-1");
        let request = format!(
            "GET\n/test.txt\n\nhost:examplebucket.s3.amazonaws.com\nrange:bytes=0-9\n\
             x-amz-content-sha256:{EMPTY_SHA256}\nx-amz-date:20130524T000000Z\n\n\
             host;range;x-amz-content-sha256;x-amz-date\n{EMPTY_SHA256}"
        );
        assert_eq!(
            aws.sign("s3", &credentials, now, &request),
            "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
        let query = canonical_query(&BTreeMap::from([
            ("X-Amz-Algorithm", "AWS4-HMAC-SHA256".to_owned()),
            ("X-Amz-Credential", format!("{}/{}", credentials.key_id, aws.scope("s3", now))),
            ("X-Amz-Date", stamp(now)),
            ("X-Amz-Expires", "86400".to_owned()),
            ("X-Amz-SignedHeaders", "host".to_owned()),
        ]));
        let link = format!("GET\n/test.txt\n{query}\nhost:examplebucket.s3.amazonaws.com\n\nhost\nUNSIGNED-PAYLOAD");
        assert_eq!(
            aws.sign("s3", &credentials, now, &link),
            "aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
        );
    }

    #[tokio::test]
    async fn a_link_names_the_file_and_never_shows_the_secret() {
        let aws = Aws::new("us-east-1", |name| match name {
            "AWS_ACCESS_KEY_ID" => Some("AKIDEXAMPLE".into()),
            "AWS_SECRET_ACCESS_KEY" => Some("top-secret".into()),
            "AWS_SESSION_TOKEN" => Some("session/token+".into()),
            _ => None,
        })
        .unwrap();
        let link =
            aws.link("videos", "recordings/s 1.mp4", "s1.mp4", Duration::from_secs(3600), Utc::now()).await.unwrap();
        assert!(link.starts_with("https://videos.s3.us-east-1.amazonaws.com/recordings/s%201.mp4?X-Amz-Algorithm="));
        assert!(link.contains("X-Amz-Security-Token=session%2Ftoken%2B"));
        assert!(link.contains("response-content-type=video%2Fmp4"));
        assert!(!link.contains("top-secret"));
    }

    #[test]
    fn restore_headers_are_understood() {
        assert_eq!(restore("ongoing-request=\"true\""), Restore::Ongoing);
        assert_eq!(
            restore("ongoing-request=\"false\", expiry-date=\"Fri, 21 Dec 2012 00:00:00 GMT\""),
            Restore::ReadyUntil(Utc.with_ymd_and_hms(2012, 12, 21, 0, 0, 0).unwrap())
        );
        assert_eq!(restore("nonsense"), Restore::None);
    }

    #[test]
    fn error_codes_are_names_only() {
        assert_eq!(plain("InvalidObjectState"), "InvalidObjectState");
        assert_eq!(plain("ResourceNotFoundException:http://internal/x"), "ResourceNotFoundException");
    }

    /// Answers every request with the next of `answers`, and keeps what was asked.
    async fn stand_in(answers: Vec<(u16, String)>) -> (String, tokio::sync::mpsc::UnboundedReceiver<Asked>) {
        let (sender, asked) = tokio::sync::mpsc::unbounded_channel();
        let answers = std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from(answers)));
        let app = axum::Router::new().fallback(
            move |method: Method, uri: axum::http::Uri, headers: axum::http::HeaderMap, body: String| {
                let (status, answer) = answers.lock().unwrap().pop_front().unwrap_or((500, "no more answers".into()));
                sender.send(Asked { line: format!("{method} {uri}"), headers, body }).unwrap();
                async move { (axum::http::StatusCode::from_u16(status).unwrap(), answer) }
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (address, asked)
    }

    struct Asked {
        line: String,
        headers: axum::http::HeaderMap,
        body: String,
    }

    fn settings<'a>(set: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        |name| set.iter().find(|(key, _)| *key == name).map(|(_, value)| (*value).to_owned())
    }

    fn role_answer(key: &str, lasts: TimeDelta) -> String {
        let expiration = (Utc::now() + lasts).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        format!(
            "<AssumeRoleWithWebIdentityResponse><AssumeRoleWithWebIdentityResult><Credentials>\
             <AccessKeyId>{key}</AccessKeyId><SecretAccessKey>a/b+c=</SecretAccessKey>\
             <SessionToken>session</SessionToken><Expiration>{expiration}</Expiration>\
             </Credentials></AssumeRoleWithWebIdentityResult></AssumeRoleWithWebIdentityResponse>"
        )
    }

    #[tokio::test]
    async fn a_pod_signs_in_with_its_own_identity_and_reads_its_token_again() {
        let files = tempfile::tempdir().unwrap();
        let token = files.path().join("token");
        std::fs::write(&token, "first.token\n").unwrap();
        let set = [
            ("AWS_WEB_IDENTITY_TOKEN_FILE", token.to_str().unwrap()),
            ("AWS_ROLE_ARN", "arn:aws:iam::000000000000:role/test"),
            ("AWS_REGION", "ap-south-1"),
            // Also there on some pods, and not used.
            ("AWS_CONTAINER_CREDENTIALS_FULL_URI", "http://169.254.170.23/v1/credentials"),
        ];
        let mut aws = Aws::new("us-east-1", settings(&set)).unwrap();
        let (stand_in, mut asked) = stand_in(vec![
            (200, role_answer("ASIAFIRST", TimeDelta::minutes(55))),
            (200, role_answer("ASIASECOND", TimeDelta::minutes(5))),
            (503, "away".into()),
            (403, "<Error><Code>AccessDenied</Code><Message>private</Message></Error>".into()),
        ])
        .await;
        let Source::WebIdentity { address, .. } = &mut aws.source else { panic!("the pod's identity comes first") };
        assert_eq!(*address, "https://sts.ap-south-1.amazonaws.com");
        *address = stand_in;
        assert!(aws.check().await);
        let first = asked.recv().await.unwrap();
        assert_eq!(first.line, "POST /");
        assert_eq!(
            first.body,
            "Action=AssumeRoleWithWebIdentity&Version=2011-06-15\
             &RoleArn=arn%3Aaws%3Aiam%3A%3A000000000000%3Arole%2Ftest\
             &RoleSessionName=silicon-browser&WebIdentityToken=first.token"
        );
        let now = Utc::now();
        let kept = aws.credentials(now, LINK_CREDENTIALS_LAST).await.unwrap();
        assert_eq!((kept.key_id.as_str(), kept.secret.as_str()), ("ASIAFIRST", "a/b+c="));
        assert!(asked.try_recv().is_err(), "credentials are used until they are almost over");

        // A link needs credentials which last as long as itself.
        std::fs::write(&token, "second.token").unwrap();
        let later = now + TimeDelta::minutes(6);
        assert_eq!(aws.credentials(later, TimeDelta::minutes(10)).await.unwrap().key_id, "ASIAFIRST");
        assert_eq!(aws.credentials(later, LINK_CREDENTIALS_LAST).await.unwrap().key_id, "ASIASECOND");
        assert!(asked.recv().await.unwrap().body.ends_with("WebIdentityToken=second.token"));
        // While AWS is away, what still works is used. Afterwards there is an error, and no other way in.
        assert_eq!(aws.credentials(now, TimeDelta::minutes(10)).await.unwrap().key_id, "ASIASECOND");
        let over = now + TimeDelta::hours(2);
        let refused = aws.credentials(over, TimeDelta::minutes(10)).await.err().unwrap().to_string();
        assert!(refused.contains("AWS_ROLE_ARN was refused: 403 AccessDenied"), "{refused}");
        assert!(!refused.contains("private") && !refused.contains("token"), "{refused}");
    }

    #[tokio::test]
    async fn a_pod_signs_in_through_the_helper_for_containers() {
        let files = tempfile::tempdir().unwrap();
        let token = files.path().join("token");
        std::fs::write(&token, "pod token").unwrap();
        let role = serde_json::json!({ "AccessKeyId": "ASIAPOD", "SecretAccessKey": "secret", "Token": "session",
            "AccountId": "000000000000", "Expiration": Utc::now() + TimeDelta::hours(6) });
        let (address, mut asked) =
            stand_in(vec![(200, role.to_string()), (200, role.to_string()), (403, "no".into()), (403, "no".into())])
                .await;
        let address = format!("{address}/v1/credentials");
        let set = [
            ("AWS_CONTAINER_CREDENTIALS_FULL_URI", address.as_str()),
            ("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE", token.to_str().unwrap()),
        ];
        let mut aws = Aws::new("us-east-1", settings(&set)).unwrap();
        // Nothing may ever ask the machine for its role instead.
        aws.metadata = "http://127.0.0.1:9".into();
        assert!(aws.check().await);
        let first = asked.recv().await.unwrap();
        assert_eq!(
            (first.line.as_str(), &first.headers["authorization"]),
            ("GET /v1/credentials", &"pod token".parse().unwrap())
        );
        std::fs::write(&token, "renewed").unwrap();
        let later = Utc::now() + TimeDelta::hours(6);
        aws.credentials(later, TimeDelta::minutes(10)).await.unwrap();
        assert_eq!(asked.recv().await.unwrap().headers["authorization"], "renewed");
        *aws.cached.lock().await = None;
        let trouble = async |aws: &Aws| {
            assert!(!aws.check().await);
            aws.credentials(Utc::now(), TimeDelta::zero()).await.err().expect("there is no other way in")
        };
        let refused = trouble(&aws).await;
        assert!(refused.is_ours() && refused.to_string().contains("refused: 403"), "{refused}");
        std::fs::remove_file(&token).unwrap();
        let missing = trouble(&aws).await.to_string();
        assert!(missing.contains("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE cannot be read"), "{missing}");
        // An address which takes the request and never answers.
        std::fs::write(&token, "pod token").unwrap();
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let silent_address = format!("http://{}/v1/credentials", silent.local_addr().unwrap());
        aws.source = Source::Container { address: silent_address, token: ContainerToken::File(token) };
        let started = std::time::Instant::now();
        assert!(!aws.check().await && started.elapsed() < Duration::from_secs(8));
    }

    #[test]
    fn half_a_setting_is_an_error_and_never_the_role_of_the_machine() {
        let source = |set: &[(&str, &str)]| Aws::new("us-east-1", settings(set)).map(|aws| aws.source);
        assert!(matches!(source(&[]), Ok(Source::Machine)));
        assert!(matches!(source(&[("AWS_ROLE_ARN", ""), ("AWS_REGION", "us-east-1")]), Ok(Source::Machine)));
        for set in [
            &[("AWS_ACCESS_KEY_ID", "key")][..],
            &[("AWS_ROLE_ARN", "arn:aws:iam::000000000000:role/test")],
            &[("AWS_WEB_IDENTITY_TOKEN_FILE", "/token")],
            &[("AWS_CONTAINER_CREDENTIALS_FULL_URI", "http://credentials.example/")],
            &[("AWS_CONTAINER_CREDENTIALS_FULL_URI", "http://169.254.169.254/")],
            &[("AWS_CONTAINER_CREDENTIALS_FULL_URI", "http://169.254.170.2/")],
            &[("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI", "@credentials.example/")],
        ] {
            assert!(source(set).is_err(), "{set:?}");
        }
        for address in ["http://169.254.170.23/v1/credentials", "http://[fd00:ec2::23]/v1/credentials"] {
            let set = [("AWS_CONTAINER_CREDENTIALS_FULL_URI", address)];
            assert!(matches!(source(&set), Ok(Source::Container { .. })), "{address}");
        }
        let set = [("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI", "/v2/credentials/id")];
        let Ok(Source::Container { address, .. }) = source(&set) else { panic!("a relative address is one too") };
        assert_eq!(address, "http://169.254.170.2/v2/credentials/id");
    }

    #[tokio::test]
    async fn stand_ins_get_the_bucket_in_the_path_and_real_services_stay_as_they_are() {
        let keys = [("AWS_ACCESS_KEY_ID", "AKIDEXAMPLE"), ("AWS_SECRET_ACCESS_KEY", "secret")];
        let aws = Aws::new("eu-west-1", settings(&keys)).unwrap();
        assert_eq!(
            aws.object("videos", "ready/1.mp4"),
            (
                "https://videos.s3.eu-west-1.amazonaws.com".into(),
                "videos.s3.eu-west-1.amazonaws.com".into(),
                "/ready/1.mp4".into()
            )
        );
        let now = Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
        let sign =
            async |aws: &Aws| aws.link("videos", "ready/1.mp4", "1.mp4", Duration::from_secs(3600), now).await.unwrap();
        assert!(sign(&aws).await.starts_with("https://videos.s3.eu-west-1.amazonaws.com/ready/1.mp4?X-Amz-Algorithm="));

        let (address, mut asked) = stand_in(vec![(404, String::new()), (200, "{}".into())]).await;
        let aws = aws.with_endpoints(Some(&address), Some(&address)).unwrap();
        let link = sign(&aws).await;
        assert!(link.starts_with(&format!("{address}/videos/ready/1.mp4?X-Amz-Algorithm=")), "{link}");
        // The signature is over the host with its port.
        let (unsigned, signature) = link.split_once("&X-Amz-Signature=").unwrap();
        let (_, query) = unsigned.split_once('?').unwrap();
        let host = address.strip_prefix("http://").unwrap();
        let canonical = format!("GET\n/videos/ready/1.mp4\n{query}\nhost:{host}\n\nhost\nUNSIGNED-PAYLOAD");
        let credentials = aws.credentials(now, TimeDelta::zero()).await.unwrap();
        assert_eq!(aws.sign("s3", &credentials, now, &canonical), signature);

        assert_eq!(aws.stored("videos", "ready/1.mp4").await.unwrap(), None);
        let head = asked.recv().await.unwrap();
        assert_eq!((head.line.as_str(), &head.headers["host"]), ("HEAD /videos/ready/1.mp4", &host.parse().unwrap()));
        aws.invoke("compress", b"{}", Duration::from_secs(5)).await.unwrap();
        assert_eq!(asked.recv().await.unwrap().line, "POST /2015-03-31/functions/compress/invocations");

        for wrong in ["http://storage.example", "https://storage.example/path", "https://user:key@storage.example"] {
            let aws = Aws::new("eu-west-1", settings(&keys)).unwrap();
            assert!(aws.with_endpoints(Some(wrong), None).is_err(), "{wrong}");
        }
    }
}
