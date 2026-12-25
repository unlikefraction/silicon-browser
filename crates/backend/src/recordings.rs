//! Where recordings live.
//!
//! The provider keeps a recording for a little over a week. Soon after a session ends, a separate function compresses
//! it and stores it twice: a copy to watch for a day, and one in the cheapest archive. Storage itself
//! deletes both (see the lifecycle rules in `deploy/recordings.json`). An archived video has to be
//! requested, which takes up to 48 hours.

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::json;
use silicon_browser_shared::{Recording, RecordingStorage};

use crate::aws::{Aws, AwsError, Stored};

/// How long a new recording can be watched without asking.
pub const READY_FOR: TimeDelta = TimeDelta::days(1);
/// Amazon charges for at least 180 days in this archive, so deleting earlier saves nothing.
pub const KEEP_FOR: TimeDelta = TimeDelta::days(180);
/// How long a requested video can be watched once it is back.
pub const RESTORED_DAYS: u32 = 7;
/// The provider keeps the original for 8 to 10 days, and says when it is gone. After this nobody asks any more.
pub const SOURCE_LASTS: TimeDelta = TimeDelta::days(14);
/// How long one link works.
const LINK_LASTS: Duration = Duration::from_secs(3600);
/// A little more than the function itself may take.
const COMPRESSION_LIMIT: Duration = Duration::from_secs(15 * 60 + 20);

pub struct RecordingStore {
    aws: Aws,
    bucket: String,
    compressor: String,
}

#[derive(Debug, Deserialize)]
pub struct Compressed {
    pub source_bytes: u64,
    /// False when the video was stored as it came, because it could not be made smaller.
    pub compressed: bool,
    pub seconds: f64,
}

impl RecordingStore {
    pub fn new(aws: Aws, bucket: String, compressor: String) -> Self {
        Self { aws, bucket, compressor }
    }

    /// Compress the video behind `source` and store it. Takes minutes for a long session.
    pub async fn compress(&self, session_id: &str, source: &str) -> Result<Compressed, AwsError> {
        let request = json!({
            "source": source,
            "bucket": self.bucket,
            "ready_key": ready_key(session_id),
            "archive_key": archive_key(session_id),
        });
        let answer = self.aws.invoke(&self.compressor, request.to_string().as_bytes(), COMPRESSION_LIMIT).await?;
        serde_json::from_slice(&answer).map_err(|_| AwsError::Refused { status: 200, code: "UnreadableAnswer".into() })
    }

    /// The archived copy, which is written last: once it exists, the recording is safe.
    pub async fn stored(&self, session_id: &str) -> Result<Option<Stored>, AwsError> {
        self.aws.stored(&self.bucket, &archive_key(session_id)).await
    }

    pub async fn request(&self, session_id: &str) -> Result<(), AwsError> {
        self.aws.restore(&self.bucket, &archive_key(session_id), RESTORED_DAYS).await
    }

    /// Add a link to a recording which can be watched. Signing asks nobody, so this is quick.
    pub async fn link(&self, recording: &mut Recording, now: DateTime<Utc>) {
        if recording.storage != Some(RecordingStorage::Ready) {
            return;
        }
        // Only an archived video can have been requested, so this tells the two copies apart.
        let key = if recording.requested_at.is_some() {
            archive_key(&recording.session_id)
        } else {
            ready_key(&recording.session_id)
        };
        let name = format!("{}.mp4", recording.session_id);
        match self.aws.link(&self.bucket, &key, &name, LINK_LASTS, now).await {
            Ok(link) => recording.briefcase_link = Some(link),
            Err(error) => {
                tracing::error!(session_id = %recording.session_id, %error, "could not sign a recording link");
            }
        }
    }
}

fn ready_key(session_id: &str) -> String {
    format!("recordings/ready/{session_id}.mp4")
}

fn archive_key(session_id: &str) -> String {
    format!("recordings/archive/{session_id}.mp4")
}

/// Where a stored video is now, and until when it can be watched.
pub fn storage(
    stored_at: DateTime<Utc>,
    requested_at: Option<DateTime<Utc>>,
    restored_until: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> (RecordingStorage, Option<DateTime<Utc>>) {
    let first_day = stored_at + READY_FOR;
    match (requested_at, restored_until) {
        _ if now < first_day => (RecordingStorage::Ready, Some(first_day)),
        (Some(_), Some(until)) if now < until => (RecordingStorage::Ready, Some(until)),
        (Some(_), None) => (RecordingStorage::Requested, None),
        _ => (RecordingStorage::Archived, None),
    }
}

/// Wait longer after each failure: 5 minutes, 10, 20, and so on up to 12 hours.
pub fn retry_after(attempt: u32) -> TimeDelta {
    TimeDelta::minutes(5 * 2_i64.pow(attempt.saturating_sub(1).min(8))).min(TimeDelta::hours(12))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_is_ready_for_a_day_then_archived_then_ready_again_on_request() {
        let stored = Utc::now();
        let at = |days: i64| stored + TimeDelta::days(days);
        let first_day = (RecordingStorage::Ready, Some(at(1)));
        assert_eq!(storage(stored, None, None, stored), first_day);
        assert_eq!(storage(stored, None, None, at(1) - TimeDelta::seconds(1)), first_day);
        assert_eq!(storage(stored, None, None, at(1)), (RecordingStorage::Archived, None));
        assert_eq!(storage(stored, Some(at(3)), None, at(4)), (RecordingStorage::Requested, None));
        assert_eq!(storage(stored, Some(at(3)), Some(at(12)), at(5)), (RecordingStorage::Ready, Some(at(12))));
        assert_eq!(storage(stored, Some(at(3)), Some(at(12)), at(12)), (RecordingStorage::Archived, None));
    }

    #[test]
    fn retries_slow_down_and_stay_within_the_providers_week() {
        assert_eq!(retry_after(1), TimeDelta::minutes(5));
        assert_eq!(retry_after(4), TimeDelta::minutes(40));
        assert_eq!(retry_after(60), TimeDelta::hours(12));
    }

    /// Storage deletes by its own rules, so what people are told here has to match them.
    #[test]
    fn the_deployed_rules_keep_videos_at_least_as_long_as_promised() {
        let template: serde_json::Value =
            serde_json::from_str(include_str!("../../../deploy/recordings.json")).unwrap();
        let bucket = &template["Resources"]["Recordings"]["Properties"];
        // With versions, deleting would only hide a video.
        assert!(bucket.get("VersioningConfiguration").is_none());
        let days = |prefix: &str| {
            let rules = bucket["LifecycleConfiguration"]["Rules"].as_array().unwrap();
            let rule = rules.iter().find(|rule| rule["Prefix"] == prefix).unwrap();
            assert_eq!(rule["Status"], "Enabled");
            rule["ExpirationInDays"].as_i64().unwrap()
        };
        // A link signed in the last minute still works for an hour.
        assert!(TimeDelta::days(days("recordings/ready/")) >= READY_FOR + TimeDelta::hours(1));
        assert_eq!(TimeDelta::days(days("recordings/archive/")), KEEP_FOR);
    }
}
