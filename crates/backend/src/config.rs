//! Environment is read once at boot. Secrets stay in this value and are never logged.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use silicon_browser_shared::app_id;
use silicon_browser_shared::endpoints::{
    ACCOUNTS_BACKEND_URL, ACCOUNTS_BACKEND_URL_VAR, BROWSER_BACKEND_URL, BROWSER_BACKEND_URL_VAR, BROWSER_URL,
    BROWSER_URL_VAR, refuse_renamed,
};
use url::Url;

use crate::providers::{BROWSER_USE_API_URL, TINYFISH_FETCH_URL, TINYFISH_SEARCH_URL};
use crate::store::LEAST_CONNECTIONS;
use crate::url_policy::is_https_or_loopback_http;

/// What every key of a practice copy says, so that nobody takes it for a real one.
const PRACTICE: &str = "practice";
const DEFAULT_CONNECTIONS: u32 = 5;
/// Enough to finish the start or the end of a browser. A copy with nothing to do leaves at once.
const DEFAULT_STOP_SECONDS: u64 = 170;
/// Less leaves no time to finish anything, and after more the pod is killed.
const STOP_SECONDS: std::ops::RangeInclusive<u64> = 10..=170;

#[derive(Clone)]
pub struct Config {
    pub bind: SocketAddr,
    /// Browser's website.
    pub origin: String,
    /// This backend, as programs reach it.
    pub backend_url: String,
    pub database_url: String,
    /// A trial run on a copy of the records: it calls no provider and changes nothing by itself.
    pub practice_copy: bool,
    /// The most database connections this copy opens, all purposes together.
    pub database_connections: u32,
    /// How long this copy may take to end once it is told to stop.
    pub stop_within: Duration,
    pub encryption_key: [u8; 32],
    pub accounts_backend_url: String,
    pub accounts_app_id: String,
    pub accounts_app_secret: String,
    pub accounts_webhook_secret: Option<String>,
    pub browser_use_api_key: String,
    pub browser_use_api_url: String,
    pub tinyfish_api_keys: Vec<String>,
    pub tinyfish_search_url: String,
    pub tinyfish_fetch_url: String,
    pub recordings: Option<RecordingSettings>,
}

/// Where recordings are stored. Without it, Browser hands out the provider's short-lived links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordingSettings {
    pub region: String,
    pub bucket: String,
    /// Name of the function which compresses them.
    pub compressor: String,
    /// Stand-ins for the two services, for tests.
    pub s3_url: Option<String>,
    pub lambda_url: Option<String>,
}

impl Config {
    /// Addresses given as command-line flags win over the environment, which wins over `.env`.
    pub fn from_env(flags: &HashMap<&'static str, String>) -> Result<Self, String> {
        let environment = dotenv(Path::new(".env"), |name| std::env::var(name).ok());
        Self::from_vars(|name| flags.get(name).cloned().or_else(|| environment(name)))
    }

    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let need = |name: &str| var(name).filter(|v| !v.trim().is_empty()).ok_or_else(|| format!("{name} is not set"));
        let practice_copy = practice_copy(&var)?;
        let port =
            var("PORT").unwrap_or_else(|| "8080".into()).parse::<u16>().map_err(|_| "PORT must be a port number")?;
        refuse_renamed(&["SB_ORIGIN", "SB_BACKEND_URL", "ACCOUNTS_URL"], &var)?;
        let setting = |name: &str| var(name).filter(|value| !value.trim().is_empty());
        let address = |name: &str, default: &str| http_url(setting(name).as_deref().unwrap_or(default), name);
        let origin = address(BROWSER_URL_VAR, BROWSER_URL)?;
        let backend_url = address(BROWSER_BACKEND_URL_VAR, BROWSER_BACKEND_URL)?;
        let accounts_backend_url = address(ACCOUNTS_BACKEND_URL_VAR, ACCOUNTS_BACKEND_URL)?;
        let accounts_app_id = var("ACCOUNTS_APP_ID").unwrap_or_else(|| "browser".into());
        app_id(&accounts_app_id, "ACCOUNTS_APP_ID").map_err(|_| "ACCOUNTS_APP_ID must be a bare application ID")?;
        let key = need("SB_ENCRYPTION_KEY")?;
        if key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("SB_ENCRYPTION_KEY must be 64 hexadecimal characters".into());
        }
        let mut encryption_key = [0_u8; 32];
        hex::decode_to_slice(&key, &mut encryption_key).map_err(|_| "SB_ENCRYPTION_KEY is not valid hexadecimal")?;
        let tinyfish_api_keys = var("TINYFISH_API_KEYS")
            .or_else(|| var("TINYFISH_API_KEY"))
            .filter(|_| !practice_copy)
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(str::to_owned)
            .collect();
        let recordings = match (setting("SB_RECORDINGS_BUCKET"), setting("SB_RECORDINGS_COMPRESSOR")) {
            _ if practice_copy => None,
            (Some(bucket), Some(compressor)) => Some(RecordingSettings {
                region: setting("SB_RECORDINGS_REGION").unwrap_or_else(|| "us-east-1".into()),
                bucket,
                compressor,
                s3_url: setting("AWS_ENDPOINT_URL_S3"),
                lambda_url: setting("AWS_ENDPOINT_URL_LAMBDA"),
            }),
            (None, None) => None,
            _ => return Err("SB_RECORDINGS_BUCKET and SB_RECORDINGS_COMPRESSOR belong together".into()),
        };
        Ok(Self {
            bind: SocketAddr::from(([0, 0, 0, 0], port)),
            origin,
            backend_url,
            database_url: need("SB_DATABASE_URL")?,
            practice_copy,
            database_connections: match setting("SB_DATABASE_CONNECTIONS") {
                Some(value) => {
                    value.trim().parse().ok().filter(|connections| *connections >= LEAST_CONNECTIONS).ok_or_else(
                        || format!("SB_DATABASE_CONNECTIONS must be a number from {LEAST_CONNECTIONS} up"),
                    )?
                }
                None => DEFAULT_CONNECTIONS,
            },
            stop_within: Duration::from_secs(match setting("SB_STOP_SECONDS") {
                Some(value) => {
                    value.trim().parse().ok().filter(|seconds| STOP_SECONDS.contains(seconds)).ok_or_else(|| {
                        format!(
                            "SB_STOP_SECONDS must be a number from {} to {}",
                            STOP_SECONDS.start(),
                            STOP_SECONDS.end()
                        )
                    })?
                }
                None => DEFAULT_STOP_SECONDS,
            }),
            encryption_key,
            accounts_backend_url,
            accounts_app_id,
            accounts_app_secret: need("ACCOUNTS_APP_SECRET")?,
            accounts_webhook_secret: var("ACCOUNTS_WEBHOOK_SECRET").filter(|value| !value.is_empty()),
            browser_use_api_key: if practice_copy { String::new() } else { need("BROWSER_USE_API_KEY")? },
            browser_use_api_url: address("BROWSER_USE_API_URL", BROWSER_USE_API_URL)?,
            tinyfish_api_keys,
            tinyfish_search_url: address("TINYFISH_SEARCH_URL", TINYFISH_SEARCH_URL)?,
            tinyfish_fetch_url: address("TINYFISH_FETCH_URL", TINYFISH_FETCH_URL)?,
            recordings,
        })
    }
}

/// A practice copy must not hold a key which could be real, and a real server none which is not.
fn practice_copy(var: impl Fn(&str) -> Option<String>) -> Result<bool, String> {
    let practice = match var("SB_PRACTICE_COPY").as_deref() {
        None | Some("false") => false,
        Some("true") => true,
        // Never a guess: a typing mistake must not give a practice copy real browsers.
        Some(_) => return Err("SB_PRACTICE_COPY must be true or false".into()),
    };
    for name in ["BROWSER_USE_API_KEY", "TINYFISH_API_KEYS", "TINYFISH_API_KEY", "SB_RECORDINGS_COMPRESSOR"] {
        let value = var(name).unwrap_or_default();
        if practice && !matches!(value.trim(), "" | PRACTICE) {
            return Err(format!("with SB_PRACTICE_COPY=true, {name} must be empty or the word {PRACTICE}"));
        }
        if !practice && value.split(',').any(|key| key.trim() == PRACTICE) {
            return Err(format!("{name} is the stand-in of a practice copy, but SB_PRACTICE_COPY is not true"));
        }
    }
    Ok(practice)
}

fn http_url(value: &str, name: &str) -> Result<String, String> {
    let parsed = Url::parse(value).ok().filter(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    });
    let parsed = parsed.ok_or_else(|| format!("{name} must be an HTTP(S) URL"))?;
    if !is_https_or_loopback_http(&parsed) {
        return Err(format!("{name} must use HTTPS unless its host is loopback"));
    }
    Ok(parsed.as_str().trim_end_matches('/').to_owned())
}

/// Where the records are. The only setting which `migrate` needs.
pub fn database_url() -> Result<String, String> {
    dotenv(Path::new(".env"), |name| std::env::var(name).ok())("SB_DATABASE_URL")
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "SB_DATABASE_URL is not set".into())
}

/// Read the address flags: `--browser-url`, `--browser-backend-url` and `--accounts-backend-url`.
pub fn address_flags(args: &[String]) -> Result<HashMap<&'static str, String>, String> {
    let mut flags = HashMap::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (flag, value) = match arg.split_once('=') {
            Some((flag, value)) => (flag, Some(value.to_owned())),
            None => (arg.as_str(), None),
        };
        let name = match flag {
            "--browser-url" => BROWSER_URL_VAR,
            "--browser-backend-url" => BROWSER_BACKEND_URL_VAR,
            "--accounts-backend-url" => ACCOUNTS_BACKEND_URL_VAR,
            _ => return Err(format!("unknown option {flag}")),
        };
        let value = value.or_else(|| args.next().cloned()).ok_or_else(|| format!("{flag} needs an address"))?;
        flags.insert(name, http_url(&value, flag)?);
    }
    Ok(flags)
}

/// Real environment variables take precedence over a local dotenv file.
pub fn dotenv<E: Fn(&str) -> Option<String>>(path: &Path, env: E) -> impl Fn(&str) -> Option<String> + use<E> {
    let file: HashMap<String, String> = std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| {
            let value = value.trim();
            let unquoted =
                ['"', '\''].iter().find_map(|quote| value.strip_prefix(*quote)?.strip_suffix(*quote)).unwrap_or(value);
            (name.trim().to_owned(), unquoted.to_owned())
        })
        .collect();
    move |name| env(name).or_else(|| file.get(name).cloned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accounts_configuration_needs_only_current_auth_and_provider_secrets() {
        let values = HashMap::from([
            ("SILICON_BROWSER_URL", "https://browser.example"),
            ("SB_ENCRYPTION_KEY", "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"),
            ("ACCOUNTS_APP_SECRET", "sa_app_private"),
            ("BROWSER_USE_API_KEY", "bu_private"),
            ("SB_DATABASE_URL", "postgres://db.example/browser"),
        ]);
        let config = Config::from_vars(|name| values.get(name).map(ToString::to_string)).unwrap();
        assert_eq!(config.origin, "https://browser.example");
        assert_eq!(config.backend_url, "https://backend.browser.teamofsilicons.com");
        assert_eq!(config.accounts_backend_url, "https://backend.accounts.teamofsilicons.com");
        assert_eq!(config.accounts_app_id, "browser");
        assert_eq!(config.database_url, "postgres://db.example/browser");
        assert_eq!(config.database_connections, 5);
        assert_eq!(config.stop_within, Duration::from_secs(170));
        assert_eq!(config.browser_use_api_url, "https://api.browser-use.com");
        assert_eq!(config.tinyfish_search_url, "https://api.search.tinyfish.ai");
        assert_eq!(config.tinyfish_fetch_url, "https://api.fetch.tinyfish.ai");
        let without = |missing: &str| {
            Config::from_vars(|name| values.get(name).filter(|_| name != missing).map(ToString::to_string)).err()
        };
        assert_eq!(without("SB_DATABASE_URL").unwrap(), "SB_DATABASE_URL is not set", "there is no default database");
    }
    #[test]
    fn provider_addresses_and_the_number_of_connections_can_be_set() {
        let config = |extra: &'static [(&'static str, &'static str)]| {
            Config::from_vars(|name| {
                let base = [
                    ("SB_ENCRYPTION_KEY", "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"),
                    ("ACCOUNTS_APP_SECRET", "sa_app_private"),
                    ("BROWSER_USE_API_KEY", "bu_private"),
                    ("SB_DATABASE_URL", "postgres://db.example/browser"),
                ];
                base.iter().chain(extra).find(|(key, _)| *key == name).map(|(_, value)| (*value).to_owned())
            })
        };
        let set = config(&[
            ("BROWSER_USE_API_URL", "http://127.0.0.1:9001"),
            ("TINYFISH_SEARCH_URL", "https://search.example/"),
            ("TINYFISH_FETCH_URL", "http://localhost:9002/fetch"),
            ("SB_DATABASE_CONNECTIONS", "3"),
            ("SB_STOP_SECONDS", "160"),
        ])
        .unwrap();
        assert_eq!(set.browser_use_api_url, "http://127.0.0.1:9001");
        assert_eq!(set.tinyfish_search_url, "https://search.example");
        assert_eq!(set.tinyfish_fetch_url, "http://localhost:9002/fetch");
        assert_eq!(set.database_connections, 3);
        assert_eq!(set.stop_within, Duration::from_secs(160));
        assert!(config(&[("SB_STOP_SECONDS", "2")]).is_err() && config(&[("SB_STOP_SECONDS", "soon")]).is_err());
        assert!(
            config(&[("BROWSER_USE_API_URL", "http://provider.example")]).is_err(),
            "keys never travel in the open"
        );
        for connections in ["1", "0", "-5", "many"] {
            let refused = [("SB_DATABASE_CONNECTIONS", connections)];
            assert!(config(Box::leak(Box::new(refused))).is_err(), "{connections}");
        }
    }
    #[test]
    fn addresses_come_from_flags_then_the_environment_and_earlier_names_are_refused() {
        let config = |flags: &[&str], extra: &[(&str, &str)]| {
            let flags = address_flags(&flags.iter().map(ToString::to_string).collect::<Vec<_>>()).unwrap();
            let base = [
                ("SB_ENCRYPTION_KEY", "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"),
                ("ACCOUNTS_APP_SECRET", "sa_app_private"),
                ("BROWSER_USE_API_KEY", "bu_private"),
                ("SB_DATABASE_URL", "postgres://db.example/browser"),
            ];
            let values: HashMap<_, _> = base.iter().chain(extra).copied().collect();
            Config::from_vars(|name| flags.get(name).cloned().or_else(|| values.get(name).map(ToString::to_string)))
                .map(|config| [config.origin, config.backend_url, config.accounts_backend_url])
        };
        assert_eq!(config(&[], &[]).unwrap(), [BROWSER_URL, BROWSER_BACKEND_URL, ACCOUNTS_BACKEND_URL]);
        let set = [
            ("SILICON_BROWSER_URL", "https://a.set"),
            ("SILICON_BROWSER_BACKEND_URL", "https://b.set"),
            ("SILICON_ACCOUNTS_BACKEND_URL", " "),
        ];
        let expected = ["https://a.set", "https://b.set", ACCOUNTS_BACKEND_URL];
        assert_eq!(config(&[], &set).unwrap(), expected, "a blank setting is not set");
        for (old, new) in [
            ("SB_ORIGIN", "SILICON_BROWSER_URL"),
            ("SB_BACKEND_URL", "SILICON_BROWSER_BACKEND_URL"),
            ("ACCOUNTS_URL", "SILICON_ACCOUNTS_BACKEND_URL"),
        ] {
            let refused = config(&[], &[(old, "https://old.example")]).unwrap_err();
            assert!(refused.contains(&format!("Set {new} instead")), "{refused}");
        }
        let flags =
            ["--browser-url", "https://a.flag", "--accounts-backend-url=https://c.flag", "--browser-backend-url"];
        assert!(address_flags(&flags.map(str::to_owned)).is_err(), "a flag needs its address");
        assert_eq!(config(&flags[..3], &set).unwrap(), ["https://a.flag", "https://b.set", "https://c.flag"]);
        for wrong in ["--accounts-backend-url=http://accounts.example", "--unknown=https://a.example", "serve"] {
            assert!(address_flags(&[wrong.to_owned()]).is_err(), "{wrong}");
        }
    }
    #[test]
    fn recordings_need_both_a_bucket_and_a_compressor() {
        let config = |extra: &'static [(&'static str, &'static str)]| {
            Config::from_vars(|name| {
                let base = [
                    ("SILICON_BROWSER_URL", "https://browser.example"),
                    ("SB_ENCRYPTION_KEY", "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"),
                    ("ACCOUNTS_APP_SECRET", "sa_app_private"),
                    ("BROWSER_USE_API_KEY", "bu_private"),
                    ("SB_DATABASE_URL", "postgres://db.example/browser"),
                ];
                base.iter().chain(extra).find(|(key, _)| *key == name).map(|(_, value)| (*value).to_owned())
            })
        };
        assert_eq!(config(&[]).unwrap().recordings, None);
        assert!(config(&[("SB_RECORDINGS_BUCKET", "videos")]).is_err());
        let both = config(&[("SB_RECORDINGS_BUCKET", "videos"), ("SB_RECORDINGS_COMPRESSOR", "compress")]);
        let expected = RecordingSettings {
            region: "us-east-1".into(),
            bucket: "videos".into(),
            compressor: "compress".into(),
            s3_url: None,
            lambda_url: None,
        };
        assert_eq!(both.unwrap().recordings, Some(expected));
    }
    #[test]
    fn a_practice_copy_holds_no_real_key_and_a_real_server_no_stand_in() {
        let config = |extra: &[(&str, &str)]| {
            let base = [
                ("SB_ENCRYPTION_KEY", "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"),
                ("ACCOUNTS_APP_SECRET", "sa_app_private"),
                ("SB_DATABASE_URL", "postgres://db.example/browser"),
            ];
            Config::from_vars(|name| {
                extra.iter().chain(&base).find(|(key, _)| *key == name).map(|(_, value)| (*value).to_owned())
            })
        };
        let (on, off) = (("SB_PRACTICE_COPY", "true"), ("SB_PRACTICE_COPY", "false"));
        let stand_ins = [
            ("BROWSER_USE_API_KEY", "practice"),
            ("TINYFISH_API_KEYS", "practice"),
            ("SB_RECORDINGS_COMPRESSOR", "practice"),
            ("SB_RECORDINGS_BUCKET", "any-name"),
        ];
        for settings in [&[on][..], &[&[on][..], &stand_ins].concat(), &[on, ("BROWSER_USE_API_KEY", "")]] {
            let config = config(settings).unwrap();
            assert!(config.practice_copy && config.recordings.is_none() && config.tinyfish_api_keys.is_empty());
        }
        let real = [
            ("BROWSER_USE_API_KEY", "bu_private"),
            ("TINYFISH_API_KEYS", "practice,tf_private"),
            ("TINYFISH_API_KEY", "tf_private"),
            ("SB_RECORDINGS_COMPRESSOR", "compress"),
        ];
        for (name, value) in real {
            let refused = config(&[on, (name, value)]).err().unwrap();
            assert!(refused.contains(name) && !refused.contains("private"), "{refused}");
        }
        let key = ("BROWSER_USE_API_KEY", "bu_private");
        assert!(!config(&[key]).unwrap().practice_copy && !config(&[off, key]).unwrap().practice_copy);
        assert!(config(&[off]).is_err(), "a real server needs its key");
        for (name, value) in &stand_ins[..3] {
            let refused = config(&[(name, value), key]).err().unwrap();
            assert!(refused.contains(name), "{refused}");
        }
        for wrong in ["", " ", "True", "TRUE", "yes", "1", "ture", "true "] {
            assert!(config(&[("SB_PRACTICE_COPY", wrong), key]).is_err(), "{wrong:?}");
        }
    }
    #[test]
    fn dotenv_never_overrides_process_environment() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".env");
        std::fs::write(&path, "PORT=9000\nSILICON_BROWSER_URL='https://file.example/'\n").unwrap();
        let read = dotenv(&path, |name| (name == "PORT").then(|| "8000".into()));
        assert_eq!(read("PORT").as_deref(), Some("8000"));
        assert_eq!(read(BROWSER_URL_VAR).as_deref(), Some("https://file.example/"));
    }
    #[test]
    fn service_urls_refuse_plaintext_and_embedded_secrets() {
        for value in
            ["http://accounts.example", "https://user:secret@accounts.example", "https://accounts.example?secret=x"]
        {
            assert!(http_url(value, ACCOUNTS_BACKEND_URL_VAR).is_err());
        }
        assert!(http_url("http://127.0.0.1:8081", ACCOUNTS_BACKEND_URL_VAR).is_ok());
    }
}
