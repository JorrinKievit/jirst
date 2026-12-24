//! Turns what people paste as their site into a safe address.

use std::fmt;

const SUFFIX: &str = ".atlassian.net";

/// The address of a site, such as `https://example.atlassian.net`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteUrl(String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("Use your Atlassian address, like example.atlassian.net")]
pub struct SiteError;

impl SiteUrl {
    /// Accepts a site name, an address or any link into the site. Always gives `https`.
    pub fn parse(input: &str) -> Result<SiteUrl, SiteError> {
        let input = input.trim().to_ascii_lowercase();
        let rest = input
            .strip_prefix("https://")
            .or_else(|| input.strip_prefix("http://"))
            .unwrap_or(&input);
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let name = match host.contains('.') {
            true => host.strip_suffix(SUFFIX).ok_or(SiteError)?,
            false => host,
        };
        let allowed = |c: char| c.is_ascii_alphanumeric() || c == '-';
        if name.is_empty() || !name.chars().all(allowed) {
            return Err(SiteError);
        }
        Ok(SiteUrl(format!("https://{name}{SUFFIX}")))
    }

    /// The address without `https://`, such as `example.atlassian.net`.
    pub fn host(&self) -> &str {
        self.0.split_once("://").map_or(&*self.0, |(_, host)| host)
    }

    /// Any address, for tests that talk to the fake Jira.
    #[cfg(test)]
    pub(crate) fn for_tests(address: &str) -> SiteUrl {
        SiteUrl(address.into())
    }
}

impl fmt::Display for SiteUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_what_people_paste() {
        for input in [
            "example",
            "example.atlassian.net",
            " https://example.atlassian.net/ ",
            "http://EXAMPLE.atlassian.net",
            "https://example.atlassian.net/jira/software/c/projects/AB/boards/7?x=1",
        ] {
            let site = SiteUrl::parse(input).unwrap();
            assert_eq!(site.host(), "example.atlassian.net", "{input}");
            assert_eq!(site.to_string(), "https://example.atlassian.net", "{input}");
        }
    }

    #[test]
    fn refuses_other_hosts() {
        for input in [
            "",
            "example.com",
            "https://example.atlassian.net.evil.com",
            "https://evil.com/example.atlassian.net",
            "https://me@evil.com",
            "https://example.atlassian.net@evil.com",
            "https://evil.com#.atlassian.net",
            "https://a.b.atlassian.net",
            ".atlassian.net",
            "a b",
        ] {
            assert!(SiteUrl::parse(input).is_err(), "{input}");
        }
    }
}
