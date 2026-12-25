use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::RequestId;

/// Successful API response envelope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope<T> {
    pub data: T,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<RequestId>,
    /// Pass it as `cursor` to read the next page. Absent on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

impl<T> Envelope<T> {
    pub fn new(data: T) -> Self {
        Self { data, request_id: None, next_cursor: None }
    }

    pub fn with_request_id(data: T, request_id: impl Into<RequestId>) -> Self {
        Self { data, request_id: Some(request_id.into()), next_cursor: None }
    }

    pub fn map<U>(self, map: impl FnOnce(T) -> U) -> Envelope<U> {
        Envelope { data: map(self.data), request_id: self.request_id, next_cursor: self.next_cursor }
    }
}

/// Machine-readable field error embedded in an API error.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FieldError {
    /// Name of the field at fault.
    pub field: String,
    /// What is wrong with it.
    pub message: String,
}

/// Stable error payload. `code` intentionally remains open for future services.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ApiError {
    /// Decide by this one. It never changes meaning.
    pub code: String,
    /// For people and logs. The wording can change.
    pub message: String,
    /// The fields at fault, when that is known.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldError>,
    /// Facts about this error, such as the session which uses a busy profile.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub details: BTreeMap<String, String>,
    /// Name it when you report a problem. Also in the `x-request-id` header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<RequestId>,
    /// Wait at least this long before trying again. Also in the `retry-after` header, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
}

/// Failed API response envelope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ApiErrorEnvelope {
    pub error: ApiError,
}

impl ApiErrorEnvelope {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            error: ApiError {
                code: code.into(),
                message: message.into(),
                fields: Vec::new(),
                details: BTreeMap::new(),
                request_id: None,
                retry_after_ms: None,
            },
        }
    }
}

#[cfg(test)]
mod api_envelope_tests {
    use super::*;

    /// Test group: wire envelopes keep request correlation while mapping data.
    #[test]
    fn envelope_maps_without_losing_request_id() {
        let response = Envelope::with_request_id(4, "request-1").map(|value| value * 2);
        assert_eq!(response.data, 8);
        assert_eq!(response.request_id.as_deref(), Some("request-1"));
    }

    /// Test group: error wire format has one predictable top-level key.
    #[test]
    fn error_envelope_serializes_under_error_key() {
        let json = serde_json::to_value(ApiErrorEnvelope::new("not_found", "missing")).unwrap();
        assert_eq!(json["error"]["code"], "not_found");
        assert!(json.get("data").is_none());
    }
}
