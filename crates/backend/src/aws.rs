//! The few AWS requests that recordings need, signed with Signature Version 4.
//!
//! Credentials come from the environment, or from the role of the machine this runs on.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use hmac::{Hmac, Mac as _};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use sha2_10::{Digest as _, Sha256};
use tokio::sync::Mutex;

const METADATA: &str = "http://169.254.169.254";
const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

#[derive(Debug, thiserror::Error)]
pub enum AwsError {
    #[error("AWS credentials are unavailable: {0}")]
    Credentials(String),
    #[error("AWS could not be reached: {0}")]
    Transport(String),
    /// `code` is the service's own error code, which is safe to log.
    #[error("AWS answered {status} {code}")]
    Refused { status: u16, code: String },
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

pub struct Aws {
    http: reqwest::Client,
    region: String,
    metadata: String,
    /// Replaces the service hosts in tests.
    endpoint: Option<String>,
    fixed: Option<Credentials>,
    cached: Mutex<Option<Credentials>>,
}

impl Aws {
    pub fn new(region: &str, var: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let var = |name: &str| var(name).filter(|value| !value.is_empty());
        let fixed = match (var("AWS_ACCESS_KEY_ID"), var("AWS_SECRET_ACCESS_KEY")) {
            (Some(key_id), Some(secret)) => {
                Some(Credentials { key_id, secret, token: var("AWS_SESSION_TOKEN"), expires_at: None })
            }
            _ => None,
        };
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
            endpoint: None,
            fixed,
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
        aws.endpoint = Some(endpoint.trim_end_matches('/').to_owned());
        aws
    }

    /// Runs a function and waits for its answer. An error inside the function is `Refused` with its name.
    pub async fn invoke(&self, function: &str, payload: &[u8], timeout: Duration) -> Result<Vec<u8>, AwsError> {
        let host = format!("lambda.{}.amazonaws.com", self.region);
        let path = format!("/2015-03-31/functions/{}/invocations", encode(function, false));
        let response = self.send("lambda", Method::POST, &host, &path, "", payload, timeout).await?;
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
        let (host, path) = self.object(bucket, key);
        match self.send("s3", Method::HEAD, &host, &path, "", b"", Duration::from_secs(20)).await {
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
        let (host, path) = self.object(bucket, key);
        let body = format!(
            "<RestoreRequest xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Days>{days}</Days>\
             <GlacierJobParameters><Tier>Bulk</Tier></GlacierJobParameters></RestoreRequest>"
        );
        match self.send("s3", Method::POST, &host, &path, "restore=", body.as_bytes(), Duration::from_secs(20)).await {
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
        let credentials = self.credentials(now).await?;
        let (host, path) = self.object(bucket, key);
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
        Ok(format!("{}{path}?{query}&X-Amz-Signature={signature}", self.base(&host)))
    }

    fn object(&self, bucket: &str, key: &str) -> (String, String) {
        (format!("{bucket}.s3.{}.amazonaws.com", self.region), format!("/{}", encode(key, true)))
    }

    fn base(&self, host: &str) -> String {
        self.endpoint.clone().unwrap_or_else(|| format!("https://{host}"))
    }

    #[allow(clippy::too_many_arguments)]
    async fn send(
        &self,
        service: &str,
        method: Method,
        host: &str,
        path: &str,
        query: &str,
        body: &[u8],
        timeout: Duration,
    ) -> Result<reqwest::Response, AwsError> {
        let now = Utc::now();
        let credentials = self.credentials(now).await?;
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
            .request(method, format!("{}{path}{mark}{query}", self.base(host)))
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

    async fn credentials(&self, now: DateTime<Utc>) -> Result<Credentials, AwsError> {
        if let Some(fixed) = &self.fixed {
            return Ok(fixed.clone());
        }
        let mut cached = self.cached.lock().await;
        if let Some(found) = cached.as_ref()
            && found.expires_at.is_none_or(|expires| expires - now > TimeDelta::minutes(10))
        {
            return Ok(found.clone());
        }
        let fresh = self.machine_role().await?;
        *cached = Some(fresh.clone());
        Ok(fresh)
    }

    async fn machine_role(&self) -> Result<Credentials, AwsError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Role {
            access_key_id: String,
            secret_access_key: String,
            token: String,
            expiration: DateTime<Utc>,
        }
        let failed = |error: reqwest::Error| AwsError::Credentials(error.without_url().to_string());
        let ask = |request: reqwest::RequestBuilder| async move {
            request.timeout(Duration::from_secs(5)).send().await?.error_for_status()?.text().await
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
        let role: Role =
            serde_json::from_str(&role).map_err(|_| AwsError::Credentials("the role's answer is unreadable".into()))?;
        Ok(Credentials {
            key_id: role.access_key_id,
            secret: role.secret_access_key,
            token: Some(role.token),
            expires_at: Some(role.expiration),
        })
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
    AwsError::Transport(if error.is_timeout() { "timed out" } else { "the connection failed" }.into())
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
}
