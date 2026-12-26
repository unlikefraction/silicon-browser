use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::validation::{bounded, collection_len, identifier, required};
use crate::{AccessList, ApiError, IdentityId, PageLanguage, ProfileId, SessionId, Validate, ValidationError};

/// A person (`carbon`) or an AI agent (`silicon`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum IdentityKind {
    Carbon,
    Silicon,
}

/// The account a request acts for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Identity {
    /// Permanent account UUID. Store this one.
    pub id: IdentityId,
    /// Current public ID, such as `c:alice` or `si:scout`. It can change.
    pub name: String,
    pub kind: IdentityKind,
    /// Unused by Silicon Accounts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Additional identifiers verified by the identity authority for this same
    /// principal. They are authorization context, never part of the public wire
    /// representation.
    #[doc(hidden)]
    #[serde(skip)]
    pub verified_aliases: Vec<IdentityId>,
}

impl Identity {
    pub fn matches_principal(&self, principal_id: &str) -> bool {
        same_principal(&self.id, principal_id)
            || self.verified_aliases.iter().any(|alias| same_principal(alias, principal_id))
    }

    pub fn principal_ids(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.id.as_str()).chain(self.verified_aliases.iter().map(String::as_str))
    }
}

impl Validate for Identity {
    fn validate(&self) -> Result<(), ValidationError> {
        crate::account_id(&self.id, "identity.id")
    }
}

/// The Silicon Accounts app this API belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountsInfo {
    /// Ask Accounts for a token for this app.
    pub app_id: String,
}

/// Exchanges a Silicon Accounts short-lived token (SLT) for browser OAuth-style tokens.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AuthExchangeRequest {
    #[serde(alias = "token")]
    pub short_lived_token: String,
}

impl fmt::Debug for AuthExchangeRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("AuthExchangeRequest").field("short_lived_token", &"[REDACTED]").finish()
    }
}

impl Validate for AuthExchangeRequest {
    fn validate(&self) -> Result<(), ValidationError> {
        opaque_auth_token(&self.short_lived_token, "slt_", "short_lived_token")?;
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AuthRefreshRequest {
    pub refresh_token: String,
}

impl fmt::Debug for AuthRefreshRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("AuthRefreshRequest").field("refresh_token", &"[REDACTED]").finish()
    }
}

impl Validate for AuthRefreshRequest {
    fn validate(&self) -> Result<(), ValidationError> {
        opaque_auth_token(&self.refresh_token, "sar_", "refresh_token")?;
        Ok(())
    }
}

/// Tokens returned by Silicon Accounts. Callers must persist these owner-only and atomically.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AuthSession {
    /// Send it as `Authorization: Bearer …`. Lives at most 30 minutes.
    pub access_token: String,
    /// Works once. Save the new one before using it.
    pub refresh_token: String,
    /// When the access token stops working.
    pub expires_at: DateTime<Utc>,
    pub identity: Identity,
    /// What this server offers right now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<String>,
}

pub type AuthRefreshResponse = AuthSession;

impl fmt::Debug for AuthSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AuthSession")
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .field("identity", &self.identity)
            .field("services", &self.services)
            .finish()
    }
}

impl Validate for AuthSession {
    fn validate(&self) -> Result<(), ValidationError> {
        if !crate::accounts_access_token(&self.access_token) {
            return Err(ValidationError::Invalid {
                field: "access_token",
                reason: "expected a bounded Silicon Accounts JWT".into(),
            });
        }
        opaque_auth_token(&self.refresh_token, "sar_", "refresh_token")?;
        self.identity.validate()?;
        for service in &self.services {
            identifier(service, "services")?;
        }
        Ok(())
    }
}

fn opaque_auth_token(value: &str, prefix: &'static str, field: &'static str) -> Result<(), ValidationError> {
    if !value.starts_with(prefix)
        || value.len() == prefix.len()
        || value.len() > 16 * 1024
        || value.chars().any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(ValidationError::Invalid {
            field,
            reason: format!("expected one bounded {prefix} token without whitespace or controls"),
        });
    }
    Ok(())
}

/// Where websites see the browser.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProxyLocation {
    /// Two letters. Use it when creating a profile.
    pub code: String,
    /// Name to show.
    pub name: String,
    /// ISO country code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
}

impl Validate for ProxyLocation {
    fn validate(&self) -> Result<(), ValidationError> {
        required(&self.code, "location.code")?;
        required(&self.name, "location.name")
    }
}

/// A retired profile cannot start sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ProfileStatus {
    Active,
    Retired,
}

/// Display metadata for one exact profile ACL selector; labels never grant access.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccessGrant {
    /// `@` followed by the account UUID, or by its public ID while the grant is pending.
    pub selector: String,
    /// Public ID to show, when known.
    pub id: Option<String>,
    /// No account with this ID has used Browser yet. A pending grant gives no access.
    pub pending: bool,
}

/// A browser that remembers: its sign-ins, cookies and location stay between sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Profile {
    /// Permanent ID.
    pub id: ProfileId,
    /// Name to show.
    pub name: String,
    /// Stable identifier of this browser identity.
    pub fingerprint: String,
    /// Fixed when the profile is created.
    pub location: ProxyLocation,
    /// Who may use it. Always includes the owner.
    pub access: AccessList,
    /// The same grants with a name to show for each.
    #[serde(default)]
    pub access_grants: Vec<AccessGrant>,
    /// Only the owner can change or retire it.
    pub owner_id: IdentityId,
    /// Sessions started with it so far.
    pub sessions_run: u64,
    pub status: ProfileStatus,
    pub created_at: DateTime<Utc>,
    /// When it was retired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<DateTime<Utc>>,
    /// Why it was retired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ProfileCreate {
    #[cfg_attr(feature = "schema", schemars(length(min = 1, max = 100)))]
    pub name: String,
    /// A code from the list of locations. It cannot be changed later.
    #[cfg_attr(feature = "schema", schemars(regex(pattern = "^[A-Za-z]{2}$")))]
    pub location: String,
    /// Who else may use the profile, as `c:` or `si:` IDs. You always may.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(length(max = 256)))]
    pub access: AccessList,
}

impl Validate for ProfileCreate {
    fn validate(&self) -> Result<(), ValidationError> {
        bounded(&self.name, "name", 100)?;
        if self.location.len() != 2 || !self.location.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            return Err(ValidationError::Invalid {
                field: "location",
                reason: "expected a two-letter provider location code".into(),
            });
        }
        self.access.validate()
    }
}

/// Send at least one of the two.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ProfileUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(length(min = 1, max = 100)))]
    pub name: Option<String>,
    /// Replaces the whole list. The owner always stays on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(length(max = 256)))]
    pub access: Option<AccessList>,
}

impl Validate for ProfileUpdate {
    fn validate(&self) -> Result<(), ValidationError> {
        if self.name.is_none() && self.access.is_none() {
            return Err(ValidationError::Required { field: "name or access" });
        }
        if let Some(name) = &self.name {
            bounded(name, "name", 100)?;
        }
        if let Some(access) = &self.access {
            access.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ProfileEnd {
    /// Why it is no longer needed.
    #[cfg_attr(feature = "schema", schemars(length(min = 1, max = 4000)))]
    pub note: String,
}

impl Validate for ProfileEnd {
    fn validate(&self) -> Result<(), ValidationError> {
        bounded(&self.note, "note", 4_000)
    }
}

/// The only session TTLs accepted by Silicon Browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum SessionTtl {
    #[serde(rename = "15m")]
    Minutes15,
    #[serde(rename = "30m")]
    Minutes30,
    #[serde(rename = "45m")]
    Minutes45,
    #[serde(rename = "60m")]
    Minutes60,
    #[serde(rename = "120m")]
    Minutes120,
    #[serde(rename = "240m")]
    Minutes240,
}

impl SessionTtl {
    pub const ALL: [Self; 6] =
        [Self::Minutes15, Self::Minutes30, Self::Minutes45, Self::Minutes60, Self::Minutes120, Self::Minutes240];

    pub const fn minutes(self) -> u16 {
        match self {
            Self::Minutes15 => 15,
            Self::Minutes30 => 30,
            Self::Minutes45 => 45,
            Self::Minutes60 => 60,
            Self::Minutes120 => 120,
            Self::Minutes240 => 240,
        }
    }

    pub const fn seconds(self) -> i64 {
        self.minutes() as i64 * 60
    }
}

impl fmt::Display for SessionTtl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}m", self.minutes())
    }
}

impl FromStr for SessionTtl {
    type Err = ValidationError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "15m" => Ok(Self::Minutes15),
            "30m" => Ok(Self::Minutes30),
            "45m" => Ok(Self::Minutes45),
            "60m" => Ok(Self::Minutes60),
            "120m" => Ok(Self::Minutes120),
            "240m" => Ok(Self::Minutes240),
            _ => Err(ValidationError::Invalid {
                field: "ttl",
                reason: "expected 15m, 30m, 45m, 60m, 120m, or 240m".into(),
            }),
        }
    }
}

/// `expired` means that its time ran out before anyone ended it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Active,
    Ended,
    Expired,
}

/// One running or finished browser.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Session {
    /// Permanent ID.
    pub id: SessionId,
    /// Absent for an incognito session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<ProfileId>,
    /// Started empty, and forgets everything when it ends.
    pub incognito: bool,
    /// Absent for an incognito session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<ProxyLocation>,
    /// Language websites are asked for. Absent on sessions from before it was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<PageLanguage>,
    /// What it is for, in a few words.
    pub name: String,
    /// What it is for, in detail.
    pub description: String,
    pub status: SessionStatus,
    /// Who started it.
    pub initiator_id: IdentityId,
    /// Everyone who started, watched or used it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub participant_ids: Vec<IdentityId>,
    /// How long it could run.
    pub ttl: SessionTtl,
    pub started_at: DateTime<Utc>,
    /// When it ends by itself.
    pub expires_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<DateTime<Utc>>,
    /// What came out of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_note: Option<String>,
    /// Measured while it runs, final once it has ended.
    pub usage: UsageTotal,
}

impl Session {
    pub fn is_participant(&self, identity_id: &str) -> bool {
        same_principal(&self.initiator_id, identity_id)
            || self.participant_ids.iter().any(|participant| same_principal(participant, identity_id))
    }

    pub fn ttl_left_seconds_at(&self, now: DateTime<Utc>) -> u64 {
        if self.status == SessionStatus::Active {
            self.expires_at.signed_duration_since(now).num_seconds().max(0) as u64
        } else {
            0
        }
    }
}

/// Send either `profile_id` or `"incognito": true`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SessionCreate {
    /// Start with this profile. A profile runs one session at a time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<ProfileId>,
    /// Start empty and forget everything at the end.
    #[serde(default)]
    pub incognito: bool,
    /// What it is for, in a few words.
    #[cfg_attr(feature = "schema", schemars(length(min = 1, max = 120)))]
    pub name: String,
    /// What it is for, in detail.
    #[cfg_attr(feature = "schema", schemars(length(min = 1, max = 2000)))]
    pub description: String,
    /// The browser ends by itself after this long. It cannot be extended.
    pub ttl: SessionTtl,
    /// Language websites are asked for. English wherever the browser is, unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<PageLanguage>,
}

impl SessionCreate {
    pub fn with_profile(
        profile_id: impl Into<ProfileId>,
        name: impl Into<String>,
        description: impl Into<String>,
        ttl: SessionTtl,
    ) -> Self {
        Self {
            profile_id: Some(profile_id.into()),
            incognito: false,
            name: name.into(),
            description: description.into(),
            ttl,
            language: None,
        }
    }

    pub fn incognito(name: impl Into<String>, description: impl Into<String>, ttl: SessionTtl) -> Self {
        Self {
            profile_id: None,
            incognito: true,
            name: name.into(),
            description: description.into(),
            ttl,
            language: None,
        }
    }
}

impl Validate for SessionCreate {
    fn validate(&self) -> Result<(), ValidationError> {
        match (&self.profile_id, self.incognito) {
            (Some(_), true) => {
                return Err(ValidationError::Conflict { left: "profile_id", right: "incognito" });
            }
            (None, false) => {
                return Err(ValidationError::Required { field: "profile_id or incognito" });
            }
            (Some(profile_id), false) => identifier(profile_id, "profile_id")?,
            (None, true) => {}
        }
        bounded(&self.name, "name", 120)?;
        bounded(&self.description, "description", 2_000)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SessionEnd {
    /// What came out of it.
    #[cfg_attr(feature = "schema", schemars(length(min = 1, max = 4000)))]
    pub note: String,
}

impl Validate for SessionEnd {
    fn validate(&self) -> Result<(), ValidationError> {
        bounded(&self.note, "note", 4_000)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LiveLink {
    pub session_id: SessionId,
    /// Where to watch. From `live`: a page of the Browser website, for people. From `live/redeem`: the view itself, for an iframe.
    pub url: String,
    /// When the session ends.
    pub expires_at: DateTime<Utc>,
}

impl Validate for LiveLink {
    fn validate(&self) -> Result<(), ValidationError> {
        identifier(&self.session_id, "session_id")?;
        validate_http_url(&self.url, "url")
    }
}

/// Redeem the opaque grant carried in a Silicon Browser live-link fragment.
///
/// The grant remains explicit so opening a link never places it in an HTTP URL,
/// browser history, or intermediary access log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LiveRedeemRequest {
    /// Everything after `#grant=` in the link.
    #[cfg_attr(feature = "schema", schemars(length(min = 1, max = 65536)))]
    pub grant: String,
}

impl Validate for LiveRedeemRequest {
    fn validate(&self) -> Result<(), ValidationError> {
        bounded(&self.grant, "grant", 64 * 1024)?;
        if self.grant.chars().any(|character| character.is_whitespace() || character.is_control()) {
            return Err(ValidationError::Invalid {
                field: "grant",
                reason: "expected one opaque value without whitespace or controls".into(),
            });
        }
        Ok(())
    }
}

/// `pending` until the video is ready, some time after the session has ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RecordingStatus {
    Pending,
    Available,
    Trashed,
    Failed,
}

/// Where a stored video is. After its first day it moves to an archive, where it has to be
/// requested before anyone can watch it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RecordingStorage {
    /// It can be watched now, until `ready_until`.
    Ready,
    /// It can be requested.
    Archived,
    /// It was requested. That takes up to 48 hours.
    Requested,
}

/// The video of one session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Recording {
    pub session_id: SessionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<ProfileId>,
    /// It was an incognito session.
    pub incognito: bool,
    /// Name of the session.
    pub session_name: String,
    /// Description of the session.
    pub session_description: String,
    /// Who started the session. Only they can trash it.
    pub owner_id: IdentityId,
    /// Identities that participated in the source session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub participant_ids: Vec<IdentityId>,
    /// Actual path returned by Briefcase; empty until a verified video receipt exists.
    pub briefcase_path: String,
    /// Link to the video while it can be watched. It works for an hour: read the recording again
    /// for a new one. Treat it as private.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub briefcase_link: Option<String>,
    /// Where the video is, once it is stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<RecordingStorage>,
    /// While `storage` is `ready`: when the video goes back to the archive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready_until: Option<DateTime<Utc>>,
    /// When the video was last requested from the archive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_at: Option<DateTime<Utc>>,
    /// Stable non-secret delivery diagnostic, when an artifact is waiting or failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_error: Option<String>,
    pub duration_seconds: u64,
    /// 0 when unknown.
    pub size_bytes: u64,
    pub status: RecordingStatus,
    pub created_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trashed_at: Option<DateTime<Utc>>,
    /// When the video is deleted for good.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purge_at: Option<DateTime<Utc>>,
}

impl Recording {
    /// Legacy logical path helper. It does not create or predict a Briefcase directory;
    /// actual storage paths come only from upload receipts.
    pub fn private_path(owner_id: &str, session_id: &str) -> Result<String, ValidationError> {
        identifier(owner_id, "owner_id")?;
        identifier(session_id, "session_id")?;
        Ok(format!("private/{owner_id}/sb/{session_id}"))
    }

    pub fn is_participant(&self, identity_id: &str) -> bool {
        same_principal(&self.owner_id, identity_id)
            || self.participant_ids.iter().any(|participant| same_principal(participant, identity_id))
    }
}

/// Exact money: 1.25 USD is `{"currency":"USD","micros":1250000}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Money {
    /// ISO currency code. Empty is permitted only for a zero, not-yet-priced value.
    pub currency: String,
    /// Millionths of one currency unit, avoiding floating-point billing errors.
    pub micros: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UsageCost {
    /// Browser time.
    pub browser: Money,
    pub proxy_in: Money,
    pub proxy_out: Money,
    /// Provider-reported proxy cost without a trustworthy directional split.
    #[serde(default)]
    pub proxy_unclassified: Money,
    pub total: Money,
}

/// Current shared browser-account capacity. This is not an organization's
/// allocation, remaining capacity, or a count of anyone's active sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UsageLimits {
    /// Browsers which can run at once, shared by everyone.
    pub concurrent_browser_limit: u64,
    /// Account-reported rate limit; no interval is implied by this value.
    #[serde(default)]
    pub rate_limit: Option<u64>,
    /// When the account was successfully checked, preserved on cache hits.
    pub checked_at: DateTime<Utc>,
}

/// What one session used.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UsageTotal {
    /// How many sessions this counts.
    pub sessions: u64,
    pub browser_seconds: u64,
    pub proxy_bytes_in: u64,
    pub proxy_bytes_out: u64,
    /// Provider-reported proxy traffic without a trustworthy directional split.
    #[serde(default)]
    pub proxy_bytes_unclassified: u64,
    pub cost: UsageCost,
}

impl UsageTotal {
    pub fn browser_minutes(&self) -> f64 {
        self.browser_seconds as f64 / 60.0
    }

    pub fn proxy_gb_in(&self) -> f64 {
        self.proxy_bytes_in as f64 / 1_000_000_000.0
    }

    pub fn proxy_gb_out(&self) -> f64 {
        self.proxy_bytes_out as f64 / 1_000_000_000.0
    }

    pub fn proxy_gb_unclassified(&self) -> f64 {
        self.proxy_bytes_unclassified as f64 / 1_000_000_000.0
    }

    pub fn proxy_gb_total(&self) -> f64 {
        (self.proxy_bytes_in as f64 + self.proxy_bytes_out as f64 + self.proxy_bytes_unclassified as f64)
            / 1_000_000_000.0
    }
}

/// What one session used and cost.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Usage {
    pub session_id: SessionId,
    pub started_at: DateTime<Utc>,
    /// Everyone who took part.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub principal_ids: Vec<IdentityId>,
    pub browser_seconds: u64,
    pub proxy_bytes_in: u64,
    pub proxy_bytes_out: u64,
    /// Provider-reported proxy traffic without a trustworthy directional split.
    #[serde(default)]
    pub proxy_bytes_unclassified: u64,
    pub cost: UsageCost,
}

impl Usage {
    pub fn is_for(&self, identity_id: &str) -> bool {
        self.principal_ids.iter().any(|principal| same_principal(principal, identity_id))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SearchType {
    #[default]
    Web,
    News,
    Research,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SearchRequest {
    /// What to look for.
    #[cfg_attr(feature = "schema", schemars(length(min = 1, max = 16384)))]
    pub query: String,
    /// Only `web` is supported yet. The others answer `provider_unsupported`.
    #[serde(default, rename = "type")]
    pub search_type: SearchType,
    /// Only these hostnames.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(length(max = 100)))]
    pub include_domains: Vec<String>,
    /// Never these hostnames.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(length(max = 100)))]
    pub exclude_domains: Vec<String>,
    /// Country to search from, such as `US`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(length(min = 1, max = 256)))]
    pub location: Option<String>,
    /// Language of the results, such as `en`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(length(min = 1, max = 256)))]
    pub language: Option<String>,
    /// Only results this recent. Not together with `after` or `before`. Not supported yet: answers `provider_unsupported`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub recency_minutes: Option<u64>,
    /// Only results from this day on, as `YYYY-MM-DD`. Not supported yet: answers `provider_unsupported`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<NaiveDate>,
    /// Only results up to this day, as `YYYY-MM-DD`. Not supported yet: answers `provider_unsupported`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<NaiveDate>,
    /// Only with `"type": "research"`. Not supported yet: answers `provider_unsupported`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pub_year_min: Option<i32>,
    /// Only with `"type": "research"`. Not supported yet: answers `provider_unsupported`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pub_year_max: Option<i32>,
    /// Page of results, from 0 to 10.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(range(max = 10)))]
    pub page: u8,
}

impl Validate for SearchRequest {
    fn validate(&self) -> Result<(), ValidationError> {
        bounded(&self.query, "query", 16_384)?;
        collection_len(self.include_domains.len(), "include_domains", 100)?;
        collection_len(self.exclude_domains.len(), "exclude_domains", 100)?;
        if self.page > 10 {
            return Err(ValidationError::OutOfRange { field: "page", min: 0, max: 10 });
        }
        if self.recency_minutes == Some(0) {
            return Err(ValidationError::OutOfRange { field: "recency_minutes", min: 1, max: u64::MAX });
        }
        if self.recency_minutes.is_some() && (self.after.is_some() || self.before.is_some()) {
            return Err(ValidationError::Conflict { left: "recency_minutes", right: "after/before" });
        }
        if self.after.zip(self.before).is_some_and(|(after, before)| after > before) {
            return Err(ValidationError::Invalid { field: "after", reason: "must not be later than before".into() });
        }
        if (self.pub_year_min.is_some() || self.pub_year_max.is_some()) && self.search_type != SearchType::Research {
            return Err(ValidationError::Invalid {
                field: "pub_year_min/pub_year_max",
                reason: "publication years are available only for research search".into(),
            });
        }
        if self.pub_year_min.zip(self.pub_year_max).is_some_and(|(min, max)| min > max) {
            return Err(ValidationError::Invalid {
                field: "pub_year_min",
                reason: "must not exceed pub_year_max".into(),
            });
        }
        for domain in &self.include_domains {
            validate_domain(domain, "include_domains")?;
        }
        for domain in &self.exclude_domains {
            validate_domain(domain, "exclude_domains")?;
        }
        for (field, value) in [("location", self.location.as_deref()), ("language", self.language.as_deref())] {
            if let Some(value) = value {
                bounded(value, field, 256)?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SearchResult {
    pub rank: u32,
    pub title: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SearchResponse {
    pub results: Vec<SearchResult>,
    pub page: u8,
    /// Time spent waiting for a turn.
    #[serde(default)]
    pub queued_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FetchFormat {
    #[default]
    Markdown,
    Html,
    Json,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FetchRequest {
    /// 1 to 1000 absolute `http` or `https` URLs.
    #[cfg_attr(feature = "schema", schemars(length(min = 1, max = 1000)))]
    pub urls: Vec<String>,
    #[serde(default)]
    pub format: FetchFormat,
    /// Also list the links on each page.
    #[serde(default)]
    pub links: bool,
    /// Also list the images on each page.
    #[serde(default)]
    pub image_links: bool,
    /// Accept a copy at most this old. Not supported yet: answers `provider_unsupported`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_seconds: Option<u64>,
    /// Give up on a page after this long. Not supported yet: answers `provider_unsupported`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 110000)))]
    pub timeout_ms: Option<u64>,
    /// Only the parts matching these CSS selectors. Not supported yet: answers `provider_unsupported`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(length(max = 20)))]
    pub include_selectors: Vec<String>,
    /// Never the parts matching these CSS selectors. Not supported yet: answers `provider_unsupported`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(length(max = 20)))]
    pub exclude_selectors: Vec<String>,
}

impl FetchRequest {
    pub const UPSTREAM_BATCH_SIZE: usize = 10;

    /// Stable, allocation-free batches; callers can queue these in input order.
    pub fn batches(&self) -> impl Iterator<Item = &[String]> {
        self.urls.chunks(Self::UPSTREAM_BATCH_SIZE)
    }
}

impl Validate for FetchRequest {
    fn validate(&self) -> Result<(), ValidationError> {
        if self.urls.is_empty() {
            return Err(ValidationError::Required { field: "urls" });
        }
        collection_len(self.urls.len(), "urls", 1_000)?;
        for url in &self.urls {
            validate_http_url(url, "urls")?;
        }
        if let Some(timeout) = self.timeout_ms
            && !(1..=110_000).contains(&timeout)
        {
            return Err(ValidationError::OutOfRange { field: "timeout_ms", min: 1, max: 110_000 });
        }
        collection_len(
            self.include_selectors.len().saturating_add(self.exclude_selectors.len()),
            "include_selectors/exclude_selectors",
            20,
        )?;
        validate_selectors(&self.include_selectors, "include_selectors")?;
        validate_selectors(&self.exclude_selectors, "exclude_selectors")?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FetchStatus {
    Ok,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FetchItem {
    pub url: String,
    /// One page can fail while the others succeed.
    pub status: FetchStatus,
    /// The page in the format you asked for. Present when `status` is `ok`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// Present when asked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    /// Present when asked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_links: Vec<String>,
    /// Present when `status` is `error`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
    /// It came from a stored copy.
    #[serde(default)]
    pub cached: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FetchResponse {
    /// One item per requested URL, in caller order.
    pub items: Vec<FetchItem>,
    /// Time spent waiting for a turn.
    #[serde(default)]
    pub queued_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRequest {
    pub session_id: SessionId,
    /// Shell-decoded agent-browser command; implementations must not rewrite it.
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<String>,
}

impl Validate for RunRequest {
    fn validate(&self) -> Result<(), ValidationError> {
        identifier(&self.session_id, "session_id")?;
        bounded(&self.command, "command", 1_048_576)?;
        if self.command.contains('\0') {
            return Err(ValidationError::Invalid { field: "command", reason: "must not contain NUL".into() });
        }
        collection_len(self.flags.len(), "flags", 256)?;
        for flag in &self.flags {
            if flag.chars().count() > 16_384 {
                return Err(ValidationError::TooLong { field: "flags", max: 16_384 });
            }
            if flag.contains('\0') {
                return Err(ValidationError::Invalid { field: "flags", reason: "must not contain NUL".into() });
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RunEvent {
    Queued {
        position: u64,
    },
    Started {
        at: DateTime<Utc>,
    },
    Stdout {
        chunk: String,
    },
    Stderr {
        chunk: String,
    },
    Warning {
        message: String,
    },
    /// Terminal client-side failure. A non-zero `Finished` remains reserved
    /// for an agent-browser process that actually ran and exited non-zero.
    Failed {
        error: ApiError,
    },
    Finished {
        result: RunResult,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunResult {
    pub session_id: SessionId,
    pub exit_code: i32,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stdout: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stderr: String,
}

impl RunResult {
    pub fn succeeded(&self) -> bool {
        self.exit_code == 0
    }
}

pub(crate) fn same_principal(left: &str, right: &str) -> bool {
    left.trim().trim_start_matches('@') == right.trim().trim_start_matches('@')
}

fn validate_http_url(value: &str, field: &'static str) -> Result<(), ValidationError> {
    if value.chars().count() > 16_384 {
        return Err(ValidationError::TooLong { field, max: 16_384 });
    }
    let parsed = Url::parse(value).map_err(|error| ValidationError::Invalid { field, reason: error.to_string() })?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(ValidationError::Invalid { field, reason: "expected an absolute http(s) URL".into() });
    }
    Ok(())
}

fn validate_domain(value: &str, field: &'static str) -> Result<(), ValidationError> {
    bounded(value, field, 253)?;
    if value.chars().any(char::is_whitespace) || value.contains('/') || value.contains("://") {
        return Err(ValidationError::Invalid { field, reason: "expected a hostname, not a URL".into() });
    }
    let candidate = format!("https://{}", value.trim_start_matches("*."));
    let parsed =
        Url::parse(&candidate).map_err(|error| ValidationError::Invalid { field, reason: error.to_string() })?;
    if parsed.host_str().is_none() {
        return Err(ValidationError::Invalid { field, reason: "expected a hostname".into() });
    }
    Ok(())
}

fn validate_selectors(selectors: &[String], field: &'static str) -> Result<(), ValidationError> {
    collection_len(selectors.len(), field, 20)?;
    for selector in selectors {
        bounded(selector, field, 4_096)?;
    }
    Ok(())
}

/// A sensitive, direct provider connection. The client controls the browser;
/// this is not a backend proxy and grants are bounded by the browser's lifetime.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionConnection {
    pub session_id: SessionId,
    /// Immutable requesting caller identity for local controller isolation.
    pub principal_id: String,
    /// Chrome DevTools Protocol address. Whoever has it controls the browser: treat it as a password.
    pub cdp_url: String,
    /// When the browser ends.
    pub expires_at: DateTime<Utc>,
}
impl std::fmt::Debug for SessionConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionConnection")
            .field("session_id", &self.session_id)
            .field("cdp_url", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

#[cfg(test)]
mod model_tests {
    use chrono::TimeZone;
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    use super::*;

    fn search() -> SearchRequest {
        SearchRequest {
            query: "browser research".into(),
            search_type: SearchType::Web,
            include_domains: Vec::new(),
            exclude_domains: Vec::new(),
            location: None,
            language: None,
            recency_minutes: None,
            after: None,
            before: None,
            pub_year_min: None,
            pub_year_max: None,
            page: 0,
        }
    }

    fn fetch(urls: usize) -> FetchRequest {
        FetchRequest {
            urls: (0..urls).map(|index| format!("https://example.com/{index}")).collect(),
            format: FetchFormat::Markdown,
            links: false,
            image_links: false,
            ttl_seconds: None,
            timeout_ms: None,
            include_selectors: Vec::new(),
            exclude_selectors: Vec::new(),
        }
    }

    fn rejects_unknown_field<T: DeserializeOwned>(mut value: Value) {
        value.as_object_mut().unwrap().insert("unexpected".into(), Value::Bool(true));
        assert!(serde_json::from_value::<T>(value).is_err());
    }

    /// Test group: every client-supplied JSON object rejects misspelled or future fields explicitly.
    #[test]
    fn request_payloads_reject_unknown_fields() {
        rejects_unknown_field::<AuthExchangeRequest>(json!({"short_lived_token": "slt_value"}));
        rejects_unknown_field::<AuthRefreshRequest>(json!({"refresh_token": "sar_value"}));
        rejects_unknown_field::<ProfileCreate>(json!({"name": "primary", "location": "in", "access": []}));
        rejects_unknown_field::<ProfileUpdate>(json!({"name": "renamed"}));
        rejects_unknown_field::<ProfileEnd>(json!({"note": "done"}));
        rejects_unknown_field::<SessionCreate>(json!({
            "profile_id": "profile-1",
            "name": "research",
            "description": "primary sources",
            "ttl": "30m"
        }));
        rejects_unknown_field::<SessionEnd>(json!({"note": "done"}));
        rejects_unknown_field::<LiveRedeemRequest>(json!({"grant": "opaque-grant"}));
        rejects_unknown_field::<SearchRequest>(json!({"query": "browsers"}));
        rejects_unknown_field::<FetchRequest>(json!({"urls": ["https://example.com"]}));
        rejects_unknown_field::<RunRequest>(json!({"session_id": "session-1", "command": "snapshot"}));
    }

    /// Test group: a live-link grant is opaque, bounded, and safe to place only in a request body.
    #[test]
    fn live_redeem_grant_is_bounded_and_control_free() {
        assert!(LiveRedeemRequest { grant: "opaque-grant".into() }.validate().is_ok());
        assert!(LiveRedeemRequest { grant: String::new() }.validate().is_err());
        assert!(LiveRedeemRequest { grant: "grant\nheader".into() }.validate().is_err());
        assert!(LiveRedeemRequest { grant: "x".repeat(64 * 1024 + 1) }.validate().is_err());
    }

    /// Test group: TTL accepts and serializes only the six documented values.
    #[test]
    fn ttl_contract_is_exact() {
        let expected = ["15m", "30m", "45m", "60m", "120m", "240m"];
        for (ttl, expected) in SessionTtl::ALL.into_iter().zip(expected) {
            assert_eq!(ttl.to_string(), expected);
            assert_eq!(expected.parse::<SessionTtl>().unwrap(), ttl);
            assert_eq!(serde_json::to_string(&ttl).unwrap(), format!(r#""{expected}""#));
        }
        assert!("90m".parse::<SessionTtl>().is_err());
    }

    /// Test group: a new session is exactly one of profile-backed or incognito.
    #[test]
    fn session_mode_is_exclusive() {
        assert!(
            SessionCreate::with_profile("profile-1", "name", "description", SessionTtl::Minutes30).validate().is_ok()
        );
        assert!(SessionCreate::incognito("name", "description", SessionTtl::Minutes15).validate().is_ok());

        let neither = SessionCreate {
            profile_id: None,
            incognito: false,
            name: "name".into(),
            description: "description".into(),
            ttl: SessionTtl::Minutes15,
            language: None,
        };
        assert!(neither.validate().is_err());

        let both = SessionCreate { profile_id: Some("profile-1".into()), incognito: true, ..neither };
        assert!(both.validate().is_err());
    }

    /// Test group: countdown never becomes negative or advertises time after a session ends.
    #[test]
    fn ttl_left_is_clamped_at_zero() {
        let expires = Utc.with_ymd_and_hms(2026, 8, 1, 12, 0, 0).unwrap();
        let mut session = Session {
            id: "session-1".into(),
            profile_id: None,
            incognito: true,
            location: None,
            language: None,
            name: "research".into(),
            description: "test".into(),
            status: SessionStatus::Expired,
            initiator_id: "si:silicon-1".into(),
            participant_ids: Vec::new(),
            ttl: SessionTtl::Minutes15,
            started_at: expires - chrono::Duration::minutes(15),
            expires_at: expires,
            ended_at: Some(expires),
            end_note: Some("ttl reached".into()),
            usage: UsageTotal::default(),
        };
        assert_eq!(session.ttl_left_seconds_at(expires + chrono::Duration::seconds(3)), 0);
        let before_expiry = expires - chrono::Duration::minutes(5);
        session.status = SessionStatus::Active;
        assert_eq!(session.ttl_left_seconds_at(before_expiry), 300);
        assert_eq!(session.ttl_left_seconds_at(expires + chrono::Duration::seconds(3)), 0);
        session.status = SessionStatus::Ended;
        session.ended_at = Some(before_expiry);
        assert_eq!(session.ttl_left_seconds_at(before_expiry), 0);
    }

    /// Test group: profile updates cannot be empty and immutable fields are absent.
    #[test]
    fn profile_grant_metadata_is_additive_and_preserves_exact_selectors() {
        let mut profile: Profile = serde_json::from_value(json!({
            "id":"profile", "name":"Shared", "fingerprint":"fingerprint",
            "location":{"code":"in","name":"India"}, "access":["@0080c488-a9e9-4c22-aa91-1c7a639f1d7b","@si:future"],
            "owner_id":"0080c488-a9e9-4c22-aa91-1c7a639f1d7b", "sessions_run":0, "status":"active",
            "created_at":"2026-10-15T00:00:00Z"
        }))
        .unwrap();
        assert!(profile.access_grants.is_empty());
        profile.access_grants = vec![
            AccessGrant { selector: "@0080c488-a9e9-4c22-aa91-1c7a639f1d7b".into(), id: None, pending: false },
            AccessGrant { selector: "@si:future".into(), id: Some("si:future".into()), pending: true },
        ];
        let wire = serde_json::to_value(&profile).unwrap();
        assert_eq!(wire["access_grants"][0]["id"], serde_json::Value::Null);
        assert_eq!(wire["access_grants"][1], json!({"selector":"@si:future","id":"si:future","pending":true}));
        assert_eq!(serde_json::from_value::<Profile>(wire).unwrap(), profile);
    }

    #[test]
    fn profile_update_requires_a_mutable_field() {
        assert!(ProfileUpdate::default().validate().is_err());
        assert!(ProfileUpdate { name: Some("new name".into()), access: None }.validate().is_ok());
    }

    /// Test group: Accounts secrets never appear in Debug output and token families validate.
    #[test]
    fn auth_tokens_are_redacted_and_typed() {
        let exchange = AuthExchangeRequest { short_lived_token: "slt_single_use".into() };
        assert!(exchange.validate().is_ok());
        assert_eq!(serde_json::to_value(&exchange).unwrap(), json!({"short_lived_token": "slt_single_use"}));
        assert!(!format!("{exchange:?}").contains("slt_single_use"));
        assert!(AuthExchangeRequest { short_lived_token: "jwt.wrong_family.signature".into() }.validate().is_err());
        assert!(
            serde_json::from_value::<AuthExchangeRequest>(json!({
                "short_lived_token": "slt_single_use"
            }))
            .is_ok()
        );

        let request = AuthRefreshRequest { refresh_token: "sar_secret".into() };
        assert!(request.validate().is_ok());
        assert!(!format!("{request:?}").contains("sar_secret"));

        let bad = AuthRefreshRequest { refresh_token: "jwt.wrong-family.signature".into() };
        assert!(bad.validate().is_err());

        let mut session = AuthSession {
            access_token: "jwt.access.signature".into(),
            refresh_token: "sar_refresh".into(),
            expires_at: Utc.timestamp_opt(1_800_000_000, 0).unwrap(),
            identity: Identity {
                id: "0080c488-a9e9-4c22-aa91-1c7a639f1d7b".into(),
                name: "Silicon".into(),
                kind: IdentityKind::Silicon,
                tags: vec![],
                verified_aliases: Vec::new(),
            },
            services: vec!["session".into()],
        };
        assert!(session.validate().is_ok());
        assert!(serde_json::to_value(&session).unwrap().get("org").is_none());
        assert!(
            serde_json::from_value::<AuthExchangeRequest>(
                json!({"short_lived_token":"slt_private","org_id":"browser"})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<AuthRefreshRequest>(json!({"refresh_token":"sar_private","org_id":"browser"}))
                .is_err()
        );
        session.identity.kind = IdentityKind::Carbon;
        assert!(session.validate().is_ok());
        session.identity.id = "c:alice0".into();
        assert!(session.validate().is_err());
        session.identity.id = "0080c488-a9e9-4c22-aa91-1c7a639f1d7b".into();
        session.access_token = "jwt.bad.signature\nheader".into();
        assert!(session.validate().is_err());
    }

    /// Test group: search validates page, date mode, research-only years.
    #[test]
    fn search_constraints_match_the_cli_contract() {
        let mut request = search();
        request.page = 11;
        assert!(request.validate().is_err());

        let mut request = search();
        request.recency_minutes = Some(60);
        request.after = NaiveDate::from_ymd_opt(2026, 8, 1);
        assert!(request.validate().is_err());

        let mut request = search();
        request.pub_year_min = Some(2020);
        assert!(request.validate().is_err());
        request.search_type = SearchType::Research;
        assert!(request.validate().is_ok());
    }

    /// Test group: search text and domain collections have generous denial-of-service bounds.
    #[test]
    fn search_text_and_domain_bounds_are_enforced() {
        let mut request = search();
        request.query = "q".repeat(16_385);
        assert_eq!(request.validate(), Err(ValidationError::TooLong { field: "query", max: 16_384 }));

        let mut request = search();
        request.include_domains = vec!["example.com".into(); 101];
        assert_eq!(request.validate(), Err(ValidationError::TooMany { field: "include_domains", max: 100 }));

        let mut request = search();
        request.exclude_domains = vec!["x".repeat(254)];
        assert_eq!(request.validate(), Err(ValidationError::TooLong { field: "exclude_domains", max: 253 }));
    }

    /// Test group: fetch uses at most ten upstream URLs while preserving order.
    #[test]
    fn fetch_batches_boundaries_without_reordering() {
        let request = fetch(21);
        assert!(request.validate().is_ok());
        let sizes: Vec<_> = request.batches().map(<[String]>::len).collect();
        assert_eq!(sizes, [10, 10, 1]);
        assert_eq!(request.batches().nth(1).unwrap()[0], "https://example.com/10");
    }

    /// Test group: fetch validates URL schemes, timeouts, selectors, and ttl=0.
    #[test]
    fn fetch_validation_accepts_live_cache_bypass_but_rejects_unsafe_inputs() {
        let mut request = fetch(1);
        request.ttl_seconds = Some(0);
        request.timeout_ms = Some(110_000);
        assert!(request.validate().is_ok());

        request.timeout_ms = Some(110_001);
        assert!(request.validate().is_err());

        let mut request = fetch(1);
        request.urls[0] = "file:///etc/passwd".into();
        assert!(request.validate().is_err());

        let mut request = fetch(1);
        request.include_selectors = vec!["main".into(); 21];
        assert!(request.validate().is_err());

        let mut request = fetch(1);
        request.include_selectors = vec!["main".into(); 10];
        request.exclude_selectors = vec!["nav".into(); 11];
        assert_eq!(
            request.validate(),
            Err(ValidationError::TooMany { field: "include_selectors/exclude_selectors", max: 20 })
        );
    }

    /// Test group: fetch batches remain finite and individual URLs/selectors cannot dominate a request.
    #[test]
    fn fetch_collection_and_string_bounds_are_enforced() {
        let request = fetch(1_001);
        assert_eq!(request.validate(), Err(ValidationError::TooMany { field: "urls", max: 1_000 }));

        let mut request = fetch(1);
        request.urls[0] = format!("https://example.com/{}", "x".repeat(16_365));
        assert_eq!(request.validate(), Err(ValidationError::TooLong { field: "urls", max: 16_384 }));

        let mut request = fetch(1);
        request.exclude_selectors = vec!["x".repeat(4_097)];
        assert_eq!(request.validate(), Err(ValidationError::TooLong { field: "exclude_selectors", max: 4_096 }));
    }

    /// Test group: user-authored labels and terminal notes are bounded without trimming their content.
    #[test]
    fn profile_and_session_text_bounds_are_enforced() {
        let profile = ProfileCreate { name: "x".repeat(101), location: "in".into(), access: AccessList::default() };
        assert_eq!(profile.validate(), Err(ValidationError::TooLong { field: "name", max: 100 }));

        let profile = ProfileCreate { name: "name".into(), location: "1n".into(), access: AccessList::default() };
        assert!(profile.validate().is_err());

        let session = SessionCreate::incognito("research", "x".repeat(2_001), SessionTtl::Minutes15);
        assert_eq!(session.validate(), Err(ValidationError::TooLong { field: "description", max: 2_000 }));

        let end = SessionEnd { note: "x".repeat(4_001) };
        assert_eq!(end.validate(), Err(ValidationError::TooLong { field: "note", max: 4_000 }));
    }

    /// Test group: Briefcase paths cannot escape the initiating principal's private root.
    #[test]
    fn recording_path_is_safe_and_deterministic() {
        assert_eq!(Recording::private_path("si:silicon-1", "session-1").unwrap(), "private/si:silicon-1/sb/session-1");
        assert!(Recording::private_path("../other", "session-1").is_err());
    }

    /// Test group: recording discovery metadata is explicit on the wire.
    #[test]
    fn recording_wire_exposes_source_session_metadata() {
        let recording: Recording = serde_json::from_value(json!({
            "session_id": "session-1",
            "profile_id": "profile-1",
            "incognito": false,
            "session_name": "Market scan",
            "session_description": "Research browser vendors",
            "owner_id": "si:silicon-1",
            "participant_ids": ["si:silicon-1", "c:carbon-1"],
            "briefcase_path": "private/si:silicon-1/sb/session-1/recording.mp4",
            "briefcase_link": null,
            "duration_seconds": 60,
            "size_bytes": 100,
            "status": "pending",
            "created_at": "2026-08-10T12:00:00Z"
        }))
        .unwrap();
        assert_eq!(recording.profile_id.as_deref(), Some("profile-1"));
        assert!(!recording.incognito);
        assert_eq!(recording.participant_ids, ["si:silicon-1", "c:carbon-1"]);

        let value = serde_json::to_value(recording).unwrap();
        assert_eq!(value["profile_id"], "profile-1");
        assert_eq!(value["incognito"], false);
        assert_eq!(value["participant_ids"], json!(["si:silicon-1", "c:carbon-1"]));
    }

    /// Test group: usage conversions expose minutes and decimal GB without changing stored integers.
    #[test]
    fn usage_units_are_derived_from_exact_counters() {
        let usage = UsageTotal {
            browser_seconds: 90,
            proxy_bytes_in: 1_500_000_000,
            proxy_bytes_out: 2_000_000_000,
            ..UsageTotal::default()
        };
        assert_eq!(usage.browser_minutes(), 1.5);
        assert_eq!(usage.proxy_gb_in(), 1.5);
        assert_eq!(usage.proxy_gb_out(), 2.0);
    }

    /// Test group: run commands retain significant whitespace and pass-through flags.
    #[test]
    fn run_request_validation_does_not_rewrite_commands() {
        let request = RunRequest {
            session_id: "session-1".into(),
            command: "evaluate 'a  b'  ".into(),
            flags: vec!["--json".into()],
        };
        let before = request.clone();
        request.validate().unwrap();
        assert_eq!(request, before);
    }

    /// Test group: pass-through command arguments are preserved but bounded and NUL-free.
    #[test]
    fn run_request_bounds_command_and_flags() {
        let mut request = RunRequest {
            session_id: "session-1".into(),
            command: "snapshot".into(),
            flags: vec!["--json".into(); 257],
        };
        assert_eq!(request.validate(), Err(ValidationError::TooMany { field: "flags", max: 256 }));

        request.flags = vec!["x".repeat(16_385)];
        assert_eq!(request.validate(), Err(ValidationError::TooLong { field: "flags", max: 16_384 }));

        request.flags = vec!["--header\0secret".into()];
        assert!(matches!(request.validate(), Err(ValidationError::Invalid { field: "flags", .. })));

        request.flags.clear();
        request.command = "x".repeat(1_048_577);
        assert_eq!(request.validate(), Err(ValidationError::TooLong { field: "command", max: 1_048_576 }));
    }
}
