//! What a link into the site goes to.

use url::Url;

use crate::{
    search::{self, Typed},
    site::SiteUrl,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteLink {
    /// The key of a work item.
    Item(String),
    /// A page in the Confluence of this site.
    Page { id: String },
    /// Another place on the site, or another site. Jirst asks nothing about it.
    Other,
}

/// `site` is the one we are signed in to.
pub fn read(url: &str, site: &SiteUrl) -> SiteLink {
    let Ok(link) = Url::parse(url) else {
        return SiteLink::Other;
    };
    let is_web = matches!(link.scheme(), "https" | "http");
    if !is_web || link.host_str() != Some(site.host()) || link.port().is_some() {
        return SiteLink::Other;
    }
    let path: Vec<&str> = link.path().split('/').filter(|it| !it.is_empty()).collect();
    if path.first() != Some(&"wiki") {
        return match search::read(url, site) {
            Typed::Key(key, _) => SiteLink::Item(key),
            _ => SiteLink::Other,
        };
    }
    let id = match path[..] {
        // Such as `/wiki/spaces/HR/pages/123/Title`, and `/wiki/spaces/HR/pages/edit-v2/123`.
        ["wiki", "spaces", _, "pages", id, ..] if is_number(id) => Some(id.to_string()),
        ["wiki", "spaces", _, "pages", _, id, ..] if is_number(id) => Some(id.to_string()),
        ["wiki", "pages", "viewpage.action"] => {
            let mut pairs = link.query_pairs().filter(|(name, _)| name == "pageId");
            pairs.next().map(|(_, id)| id.into_owned())
        }
        _ => None,
    };
    match id.filter(|id| is_number(id)) {
        Some(id) => SiteLink::Page { id },
        None => SiteLink::Other,
    }
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links() {
        let site = SiteUrl::parse("example").unwrap();
        let item = || SiteLink::Item("AB-12".into());
        let page = || SiteLink::Page { id: "123".into() };
        for (path, to) in [
            ("/browse/AB-12", item()),
            ("/browse/ab-12?focusedCommentId=5#x", item()),
            (
                "/jira/software/c/projects/AB/boards/7?selectedIssue=AB-12",
                item(),
            ),
            ("/jira/software/c/projects/AB/boards/7", SiteLink::Other),
            ("/wiki/spaces/HR/pages/123/AB-12+rules", page()),
            ("/wiki/spaces/~702/pages/123", page()),
            ("/wiki/spaces/HR/pages/edit-v2/123", page()),
            ("/wiki/pages/viewpage.action?pageId=123", page()),
            ("/wiki/pages/viewpage.action?pageId=1/../2", SiteLink::Other),
            ("/wiki/spaces/HR/overview", SiteLink::Other),
            ("/wiki/x/4AAB", SiteLink::Other),
            ("", SiteLink::Other),
        ] {
            assert_eq!(
                read(&format!("https://example.atlassian.net{path}"), &site),
                to,
                "{path}"
            );
        }
        for url in [
            "https://other.atlassian.net/browse/AB-12",
            "https://other.atlassian.net/wiki/spaces/HR/pages/123",
            "https://example.atlassian.net@evil.com/browse/AB-12",
            "https://example.atlassian.net.evil.com/browse/AB-12",
            "ftp://example.atlassian.net/browse/AB-12",
            "/browse/AB-12",
            "AB-12",
        ] {
            assert_eq!(read(url, &site), SiteLink::Other, "{url}");
        }
    }
}
