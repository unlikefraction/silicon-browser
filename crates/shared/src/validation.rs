use thiserror::Error;

pub(crate) const MAX_IDENTIFIER_CHARS: usize = 512;

/// Input validation failure suitable for conversion into an API field error.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ValidationError {
    #[error("{field} is required")]
    Required { field: &'static str },
    #[error("{field} must be at most {max} characters")]
    TooLong { field: &'static str, max: usize },
    #[error("{field} must contain at most {max} items")]
    TooMany { field: &'static str, max: usize },
    #[error("{field} must be between {min} and {max}")]
    OutOfRange { field: &'static str, min: u64, max: u64 },
    #[error("invalid {field}: {reason}")]
    Invalid { field: &'static str, reason: String },
    #[error("{left} conflicts with {right}")]
    Conflict { left: &'static str, right: &'static str },
}

pub trait Validate {
    fn validate(&self) -> Result<(), ValidationError>;
}

/// Mutable Silicon Accounts display handle; never a durable ownership key. The account which somebody has in an
/// organization is named `c:alice.acme`: both parts follow the same rule.
pub fn actor_id(value: &str, field: &'static str) -> Result<crate::IdentityKind, ValidationError> {
    let parsed = value
        .strip_prefix("c:")
        .map(|handle| (handle, crate::IdentityKind::Carbon))
        .or_else(|| value.strip_prefix("si:").map(|handle| (handle, crate::IdentityKind::Silicon)));
    let part = |text: &str| (3..=30).contains(&text.len()) && text.bytes().all(handle_byte);
    if let Some((handle, kind)) = parsed
        && handle.split_once('.').map_or_else(|| part(handle), |(name, organization)| part(name) && part(organization))
    {
        return Ok(kind);
    }
    Err(ValidationError::Invalid { field, reason: "expected c:<carbon-handle> or si:<silicon-handle>, or c:<carbon-handle>.<organization> for an account in an organization; each part has 3–30 lowercase letters, digits, _ or -; migrate old selectors or sign in again".into() })
}

/// Permanent Silicon Accounts UUIDv4 in canonical lowercase hyphenated form.
pub fn account_id(value: &str, field: &'static str) -> Result<(), ValidationError> {
    if canonical_account_uuid(value) {
        return Ok(());
    }
    Err(ValidationError::Invalid { field, reason: "expected a canonical lowercase Silicon Accounts UUIDv4".into() })
}

pub fn canonical_account_uuid(value: &str) -> bool {
    value.len() == 36
        && uuid::Uuid::parse_str(value).is_ok_and(|id| {
            id.get_version_num() == 4
                && id.get_variant() == uuid::Variant::RFC4122
                && id.hyphenated().to_string() == value
        })
}

/// Access-token shape only. The backend verifies live authority with Accounts.
pub fn accounts_access_token(value: &str) -> bool {
    value.len() <= 16 * 1024
        && value.split('.').count() == 3
        && value.split('.').all(|part| {
            !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
}

/// Bare Silicon Apps application handle; bundle and release selectors are separate grammars.
pub fn app_id(value: &str, field: &'static str) -> Result<(), ValidationError> {
    if (1..=80).contains(&value.len()) && value.as_bytes()[0].is_ascii_lowercase() && value.bytes().all(handle_byte) {
        return Ok(());
    }
    Err(ValidationError::Invalid {
        field,
        reason: "expected a bare application ID of 1–80 lowercase letters, digits, _ or -, beginning with a letter"
            .into(),
    })
}

fn handle_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
}

#[cfg(test)]
#[test]
fn public_identifiers_preserve_kinds_and_handle_limits() {
    use crate::IdentityKind::{Carbon, Silicon};
    assert_eq!(actor_id("c:alice0", "id"), Ok(Carbon));
    assert_eq!(actor_id("si:chef", "id"), Ok(Silicon));
    for (prefix, max) in [("c:", 30), ("si:", 30)] {
        assert!(actor_id(&format!("{prefix}{}", "a".repeat(max)), "id").is_ok());
        assert!(actor_id(&format!("{prefix}{}", "a".repeat(max + 1)), "id").is_err());
    }
    assert_eq!(actor_id("c:dora.acme-c56d03", "id"), Ok(Carbon));
    assert_eq!(actor_id("si:scout_2.acme", "id"), Ok(Silicon));
    assert!(actor_id(&format!("c:{0}.{0}", "a".repeat(30)), "id").is_ok());
    for value in ["alice", "chef:tos", "c:ab", "si:ab", "si:Chef", "c:alice:tos", "@c:alice"] {
        assert!(actor_id(value, "id").is_err(), "{value}");
    }
    let long = format!("c:dora.{}", "a".repeat(31));
    for value in ["dora.acme", "c:.acme", "c:dora.", "c:do.acme", "c:dora.ac", "c:dora.acme.more", "c:dora.Acme", &long]
    {
        assert!(actor_id(value, "id").is_err(), "{value}");
    }
    for value in ["browser", "briefcase", "a", &"a".repeat(80)] {
        assert!(app_id(value, "app").is_ok(), "{value}");
    }
    for value in ["", "tos>browser", "browser>test@1.0.0", "1browser", "Browser", &"a".repeat(81)] {
        assert!(app_id(value, "app").is_err(), "{value}");
    }
}

pub(crate) fn required(value: &str, field: &'static str) -> Result<(), ValidationError> {
    if value.trim().is_empty() { Err(ValidationError::Required { field }) } else { Ok(()) }
}

pub(crate) fn bounded(value: &str, field: &'static str, max: usize) -> Result<(), ValidationError> {
    required(value, field)?;
    if value.chars().count() > max {
        return Err(ValidationError::TooLong { field, max });
    }
    Ok(())
}

pub(crate) fn collection_len(len: usize, field: &'static str, max: usize) -> Result<(), ValidationError> {
    if len > max {
        return Err(ValidationError::TooMany { field, max });
    }
    Ok(())
}

pub(crate) fn identifier(value: &str, field: &'static str) -> Result<(), ValidationError> {
    bounded(value, field, MAX_IDENTIFIER_CHARS)?;
    if value.chars().any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '/' | '\\')) {
        return Err(ValidationError::Invalid {
            field,
            reason: "must not contain whitespace, control characters, or path separators".into(),
        });
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn accounts_identifiers_are_canonical_uuidv4_and_tokens_are_separate_families() {
    for id in ["0080c488-a9e9-4c22-aa91-1c7a639f1d7b", "4143123f-b494-481c-adbf-c14b14cfccc0"] {
        assert!(account_id(id, "id").is_ok());
    }
    for id in [
        "OtQ",
        "AbC",
        "000",
        "c:alice",
        "0080C488-A9E9-4C22-AA91-1C7A639F1D7B",
        "0080c488a9e94c22aa911c7a639f1d7b",
        "0080c488-a9e9-1c22-aa91-1c7a639f1d7b",
        "0080c488-a9e9-4c22-0a91-1c7a639f1d7b",
    ] {
        assert!(account_id(id, "id").is_err());
    }
    assert!(accounts_access_token("header.payload.signature"));
    for token in ["oat_legacy", "slt_secret", "sar_secret", "a.b", "a..b", "a.b.c\n"] {
        assert!(!accounts_access_token(token));
    }
}

#[cfg(test)]
#[test]
fn account_uuid_accepts_canonical_hyphens_without_normalizing_authority() {
    let id = "bc0f6684-df51-4d9f-b945-bbdf88e599ad";
    assert!(account_id(id, "id").is_ok());
    assert!(crate::AccessList::new([format!("@{id}")]).unwrap().validate().is_ok());
    for bad in [id.to_uppercase(), "00000000-0000-0000-0000-000000000000".into(), id.replace("-b945-", "-7945-")] {
        assert!(account_id(&bad, "id").is_err());
    }
}
