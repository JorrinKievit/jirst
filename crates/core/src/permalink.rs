//! What a link into the site goes to.

use chrono::NaiveDate;
use url::Url;

use crate::{
    search::{self, Typed},
    site::SiteUrl,
    wiki::{self, Kind},
};

/// No `Debug` outside tests, because an address can have the title of a page in it.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum SiteLink {
    /// The key of a work item.
    Item(String),
    /// Anything in the Confluence of this site that has an id.
    Content {
        id: u64,
        /// `None` when the address doesn't say it. It is a page or a blog post then, and a short
        /// link can also go to something else.
        kind: Option<Kind>,
        /// What stands behind the `#`, see [`anchors`](crate::adf::anchors).
        anchor: Option<String>,
        comment: Option<u64>,
        version: Option<u64>,
    },
    /// An old address, with the title that the page had then.
    ByTitle {
        space: String,
        title: String,
        /// The day of a blog post. `None` for a page.
        posted: Option<NaiveDate>,
        anchor: Option<String>,
        comment: Option<u64>,
    },
    /// The overview of a space, so the anchor and the comment are those of its page.
    WikiSpace {
        key: String,
        anchor: Option<String>,
        comment: Option<u64>,
    },
    /// The blog of a space.
    WikiBlog { key: String },
    /// The profile of someone in Confluence, by account id.
    Person(String),
    /// Another place on the site, or another site. Jirst asks nothing about it.
    Other,
}

impl SiteLink {
    /// The id, when it can be a page.
    pub fn page(&self) -> Option<u64> {
        match self {
            SiteLink::Content {
                id,
                kind: None | Some(Kind::Page),
                ..
            } => Some(*id),
            _ => None,
        }
    }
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
    let mut path = link.path().split('/').filter(|it| !it.is_empty());
    if path.next() == Some("wiki") {
        return wiki::links::read(&link);
    }
    match search::read(url, site) {
        Typed::Key(key, _) => SiteLink::Item(key),
        _ => SiteLink::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links() {
        let site = SiteUrl::parse("example").unwrap();
        let item = || SiteLink::Item("AB-12".into());
        for (path, to) in [
            ("/browse/AB-12", item()),
            ("/browse/ab-12?focusedCommentId=5#x", item()),
            (
                "/jira/software/c/projects/AB/boards/7?selectedIssue=AB-12",
                item(),
            ),
            ("/jira/software/c/projects/AB/boards/7", SiteLink::Other),
            ("", SiteLink::Other),
        ] {
            assert_eq!(
                read(&format!("https://example.atlassian.net{path}"), &site),
                to,
                "{path}"
            );
        }
        let page = read(
            "https://example.atlassian.net/wiki/spaces/HR/pages/123/AB-12+rules",
            &site,
        );
        assert_eq!(page.page(), Some(123));
        let folder = read(
            "https://example.atlassian.net/wiki/spaces/HR/folder/123",
            &site,
        );
        assert_eq!(folder.page(), None);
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
