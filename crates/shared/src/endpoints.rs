//! Every teamofsilicons.com address the Rust programs use, and the names that change them.
//!
//! An address comes from the first of these that is set: a command-line flag, the environment, a
//! saved setting, the default below. Nothing outside this file spells one out, apart from
//! documentation, package metadata and tests.

/// Browser's website: the pages people open, and live links.
pub const BROWSER_URL: &str = "https://browser.teamofsilicons.com";
/// Browser's backend, which programs call.
pub const BROWSER_BACKEND_URL: &str = "https://backend.browser.teamofsilicons.com";
/// The Accounts backend, which Browser's backend calls. Its issuer and its sign-in page have no
/// default here: Accounts publishes them, and they are names of its own, not parts of this address.
pub const ACCOUNTS_BACKEND_URL: &str = "https://backend.accounts.teamofsilicons.com";

pub const BROWSER_URL_VAR: &str = "SILICON_BROWSER_URL";
pub const BROWSER_BACKEND_URL_VAR: &str = "SILICON_BROWSER_BACKEND_URL";
pub const ACCOUNTS_BACKEND_URL_VAR: &str = "SILICON_ACCOUNTS_BACKEND_URL";

/// Names which earlier releases used, and what replaced them. They set nothing any more.
const RENAMED: [(&str, &str); 3] = [
    ("SB_ORIGIN", BROWSER_URL_VAR),
    ("SB_BACKEND_URL", BROWSER_BACKEND_URL_VAR),
    ("ACCOUNTS_URL", ACCOUNTS_BACKEND_URL_VAR),
];

/// Stop when one of these earlier names is still set. Going on without it would quietly use the
/// defaults above, and so send a company's own sign-ins to Team of Silicons.
pub fn refuse_renamed(names: &[&str], read: impl Fn(&str) -> Option<String>) -> Result<(), String> {
    let set = |name: &str| names.contains(&name) && read(name).is_some_and(|value| !value.trim().is_empty());
    match RENAMED.iter().find(|(old, _)| set(old)) {
        Some((old, new)) => Err(format!("{old} is not used any more. Set {new} instead, and remove {old}.")),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_earlier_name_is_refused_only_where_it_was_used() {
        let read = |name: &str| match name {
            "ACCOUNTS_URL" => Some("https://old.example".to_owned()),
            "SB_ORIGIN" => Some(" ".to_owned()),
            _ => None,
        };
        let refused = refuse_renamed(&["SB_ORIGIN", "ACCOUNTS_URL"], read).unwrap_err();
        assert!(refused.contains("Set SILICON_ACCOUNTS_BACKEND_URL instead"), "{refused}");
        assert!(!refused.contains("old.example"), "a value can hold a secret");
        assert!(refuse_renamed(&["SB_BACKEND_URL", "SB_ORIGIN"], read).is_ok());
    }
}
