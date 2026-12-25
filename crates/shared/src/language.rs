use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::ValidationError;

const DEFAULT: &str = "en-US";
const FROM_LOCATION: &str = "location";

/// The language a browser asks websites for.
///
/// Browser providers normally derive it from the exit location, so a browser in
/// Germany asks for German pages. Silicon Browser asks for English everywhere
/// unless a session chooses another language, or `location` to follow the exit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(description = "A language tag such as `en-US` or `de`, or `location` for the language of the place.")
)]
#[serde(try_from = "String", into = "String")]
pub struct PageLanguage(String);

impl PageLanguage {
    pub fn from_location() -> Self {
        Self(FROM_LOCATION.into())
    }

    /// The BCP 47 tag to request, or `None` when the browser keeps its location's language.
    pub fn tag(&self) -> Option<&str> {
        (self.0 != FROM_LOCATION).then_some(self.0.as_str())
    }

    /// Ordered languages for `Accept-Language` and `navigator.languages`.
    /// English stays as the fallback so an untranslated page is still readable.
    pub fn preferences(&self) -> Option<Vec<String>> {
        let tag = self.tag()?;
        let mut languages = vec![tag.to_owned()];
        let base = tag.split('-').next().unwrap_or(tag);
        for language in [base, DEFAULT, "en"] {
            if !languages.iter().any(|known| known == language) {
                languages.push(language.to_owned());
            }
        }
        if base == "en" {
            languages.retain(|language| language == tag || language == "en");
        }
        Some(languages)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for PageLanguage {
    fn default() -> Self {
        Self(DEFAULT.into())
    }
}

impl FromStr for PageLanguage {
    type Err = ValidationError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = value.trim();
        if value.eq_ignore_ascii_case(FROM_LOCATION) {
            return Ok(Self::from_location());
        }
        let invalid = || ValidationError::Invalid {
            field: "language",
            reason: "use a language tag such as en-US, de-DE or ja, or `location` to follow the exit location".into(),
        };
        let mut parts = value.split('-');
        let base = parts.next().unwrap_or_default();
        if !(2..=3).contains(&base.len()) || !base.bytes().all(|byte| byte.is_ascii_alphabetic()) || value.len() > 35 {
            return Err(invalid());
        }
        let mut tag = base.to_ascii_lowercase();
        for part in parts {
            if !(2..=8).contains(&part.len()) || !part.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                return Err(invalid());
            }
            tag.push('-');
            // Regions are written DE, scripts Hant: the form websites compare against.
            match part.len() {
                2 => tag.push_str(&part.to_ascii_uppercase()),
                4 => {
                    tag.push_str(&part[..1].to_ascii_uppercase());
                    tag.push_str(&part[1..].to_ascii_lowercase());
                }
                _ => tag.push_str(&part.to_ascii_lowercase()),
            }
        }
        Ok(Self(tag))
    }
}

impl TryFrom<String> for PageLanguage {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl From<PageLanguage> for String {
    fn from(value: PageLanguage) -> Self {
        value.0
    }
}

impl fmt::Display for PageLanguage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preferences(value: &str) -> Vec<String> {
        value.parse::<PageLanguage>().unwrap().preferences().unwrap()
    }

    #[test]
    fn english_is_the_default_everywhere() {
        assert_eq!(PageLanguage::default().tag(), Some("en-US"));
        assert_eq!(PageLanguage::default().preferences().unwrap(), ["en-US", "en"]);
    }

    #[test]
    fn a_chosen_language_keeps_english_as_the_fallback() {
        assert_eq!(preferences("de-de"), ["de-DE", "de", "en-US", "en"]);
        assert_eq!(preferences("ja"), ["ja", "en-US", "en"]);
        assert_eq!(preferences("zh-hant-tw"), ["zh-Hant-TW", "zh", "en-US", "en"]);
        assert_eq!(preferences("en-GB"), ["en-GB", "en"]);
    }

    #[test]
    fn location_leaves_the_browser_alone() {
        let language: PageLanguage = "Location".parse().unwrap();
        assert_eq!((language.tag(), language.preferences(), language.as_str()), (None, None, "location"));
    }

    #[test]
    fn tags_that_could_alter_a_header_are_refused() {
        for value in ["", "e", "english", "en_US", "en-US,de", "en\r\nX: y", "en-", "12-US", "en-US;q=1"] {
            assert!(value.parse::<PageLanguage>().is_err(), "{value:?}");
        }
        assert!(serde_json::from_str::<PageLanguage>("\"en-US,de\"").is_err());
        assert_eq!(serde_json::to_string(&PageLanguage::default()).unwrap(), "\"en-US\"");
    }
}
