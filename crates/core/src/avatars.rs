//! Profile pictures, and those of spaces: which addresses may be asked for one, and what comes back.

use chrono::{DateTime, TimeDelta, Utc};
use imagesize::ImageType;
use serde_json::Value;

use crate::{api::ApiError, ask::Questions, files::Files, site::SiteUrl, store::StoreError};

/// Where Atlassian keeps the pictures that people upload.
const ATLASSIAN: &str = ".atl-paas.net";
/// The pictures that Jira itself has. They are SVG, unless someone asks for something else.
const FROM_JIRA: &str = "/rest/api/3/universal_avatar/view/";
/// A larger file stays initials.
pub(crate) const LARGEST: u64 = 1024 * 1024;
const WIDEST: usize = 1024;

/// Whether a picture may be asked for at this address. Many go through Gravatar, which would tell
/// another company who someone works with.
pub fn allowed(url: &str, site: &SiteUrl) -> bool {
    may_ask(url, &site.to_string())
}

pub(crate) fn may_ask(url: &str, site: &str) -> bool {
    if is_on_site(url, site) {
        return true;
    }
    let host = url.strip_prefix("https://");
    let host = host.and_then(|rest| rest.split(['/', '?', '#']).next());
    let Some(name) = host.and_then(|host| host.strip_suffix(ATLASSIAN)) else {
        return false;
    };
    // A user name or a port has other characters in it.
    let fits = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
    !name.is_empty() && name.chars().all(fits)
}

/// Only such an address gets the token.
pub(crate) fn is_on_site(url: &str, site: &str) -> bool {
    url.strip_prefix(site)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// The address of the picture of a person or a space, as Jira gives them.
pub fn address_of(json: &Value) -> Option<String> {
    let address = json["avatarUrls"]["48x48"].as_str()?;
    let is_drawing = address.contains(FROM_JIRA) && !address.contains("format=");
    Some(match (is_drawing, address.contains('?')) {
        (false, _) => address.into(),
        (true, false) => format!("{address}?format=png"),
        (true, true) => format!("{address}&format=png"),
    })
}

/// The people in a work item with the address of their picture, also those in its comments.
pub(crate) fn people_in(value: &Value, found: &mut Vec<(String, String)>) {
    match value {
        Value::Object(fields) => {
            if let (Some(id), Some(address)) = (value["accountId"].as_str(), address_of(value)) {
                found.push((id.into(), address));
            }
            fields.values().for_each(|it| people_in(it, found));
        }
        Value::Array(list) => list.iter().for_each(|it| people_in(it, found)),
        _ => {}
    }
}

/// What is known about the picture at an address.
#[derive(Clone, PartialEq, Eq)]
pub struct Kept {
    /// `None` when there is none that can be shown.
    pub bytes: Option<Vec<u8>>,
    /// From when to ask for it again.
    pub again: DateTime<Utc>,
}

/// Asks for a picture. `Err` when nothing is known, for a reason that can pass soon.
pub fn fetch(
    address: &str,
    questions: &dyn Questions,
    now: DateTime<Utc>,
) -> Result<Kept, ApiError> {
    let bytes = match questions.avatar(address) {
        Err(error @ (ApiError::Offline | ApiError::SignIn | ApiError::SlowDown { .. })) => {
            return Err(error);
        }
        answer => answer.ok(),
    };
    Ok(kept_until(bytes, now))
}

fn kept_until(bytes: Option<Vec<u8>>, now: DateTime<Utc>) -> Kept {
    let bytes = bytes.filter(|bytes| can_show(bytes));
    let days = if bytes.is_some() { 30 } else { 1 };
    Kept {
        bytes,
        again: now + TimeDelta::days(days),
    }
}

fn can_show(bytes: &[u8]) -> bool {
    let kind = imagesize::image_type(bytes);
    let is_picture = matches!(
        kind,
        Ok(ImageType::Png | ImageType::Jpeg | ImageType::Gif | ImageType::Webp)
    );
    let size = imagesize::blob_size(bytes);
    let fits = size.is_ok_and(|it| it.width.max(it.height) <= WIDEST);
    is_picture && fits && bytes.len() as u64 <= LARGEST
}

impl Files {
    /// Keeps what came of asking, and gives what there is to show now. After a failure that is
    /// the picture from before it.
    pub fn keep_avatar(&mut self, address: &str, new: &Kept) -> Result<Kept, StoreError> {
        self.put_avatar(address, new)?;
        Ok(self.avatar(address)?.unwrap_or(new.clone()))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{ask::Ask, fake_jira::FakeJira, model::Account};

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes.extend([0; 16]);
        bytes
    }

    fn ask(fake: &FakeJira) -> Ask {
        let account = Account {
            account_id: "sam".into(),
            display_name: "Sam".into(),
        };
        Ask::new(fake.client(), &account)
    }

    #[test]
    fn only_atlassian() {
        let site = SiteUrl::parse("example").unwrap();
        for url in [
            "https://example.atlassian.net/rest/api/3/universal_avatar/view/type/project/avatar/1",
            "https://x.atl-paas.net/70121:kim/48",
            "https://avatar-management--avatars.us-west-2.prod.public.atl-paas.net/a?b=c#d",
        ] {
            assert!(allowed(url, &site), "{url}");
        }
        for url in [
            "https://secure.gravatar.com/avatar/1?d=https%3A%2F%2Fx.atl-paas.net%2F1.png",
            "https://atl-paas.net.example.com/1",
            "https://x.atl-paas.net.example.com/1",
            "https://notatl-paas.net/1",
            "https://.atl-paas.net/1",
            "http://x.atl-paas.net/1",
            "http://example.atlassian.net/1",
            "https://other.atlassian.net/1",
            "https://example.atlassian.net.example.com/1",
            "https://example.atlassian.net@example.com/1",
            "https://kim@x.atl-paas.net/1",
            "https://x.atl-paas.net:pass@example.com/1",
            "https://example.com/x.atl-paas.net",
            "https://example.com\\.atl-paas.net/1",
            "https://x.atl-paas.net:8443/1",
            "",
        ] {
            assert!(!allowed(url, &site), "{url}");
        }
    }

    #[test]
    fn follows_no_redirect() {
        let (fake, elsewhere) = (FakeJira::start(), FakeJira::start());
        let address = format!("{}/avatar", fake.address());
        fake.fail_next(302, &[("Location", &format!("{}/x", elsewhere.address()))]);
        let now = Utc::now();
        let kept = fetch(&address, &ask(&fake), now).unwrap();
        assert!(kept.bytes.is_none() && kept.again == now + TimeDelta::days(1));
        // Another host isn't asked at all.
        let other = format!("{}/avatar", elsewhere.address());
        assert!(fetch(&other, &ask(&fake), now).unwrap().bytes.is_none());
        assert_eq!(elsewhere.requests(), Vec::<String>::new());
        assert_eq!(fake.requests(), ["GET /avatar"]);
    }

    #[test]
    fn odd_pictures() {
        assert!(can_show(&png(48, 48)) && can_show(&png(1024, 1024)));
        assert!(!can_show(&png(1025, 48)) && !can_show(&png(48, 1025)));
        assert!(!can_show(b"<svg></svg>") && !can_show(b"") && !can_show(b"\x89PNG\r\n\x1a\n"));
        let mut large = png(48, 48);
        large.resize(LARGEST as usize + 1, 0);
        assert!(!can_show(&large));

        let fake = FakeJira::start();
        let address = format!("{}/avatar", fake.address());
        let length = (LARGEST + 1).to_string();
        // Only the start of it ever comes, so waiting for the rest would fail in another way.
        fake.fail_next_with(200, &[("Content-Length", &length)], "start");
        assert!(
            fetch(&address, &ask(&fake), Utc::now())
                .unwrap()
                .bytes
                .is_none()
        );
        fake.fail_next(503, &[]);
        assert!(fetch(&address, &ask(&fake), Utc::now()).is_err());
    }

    #[test]
    fn asked_again_after_30_days() {
        let now = Utc::now();
        assert_eq!(
            kept_until(Some(png(48, 48)), now).again,
            now + TimeDelta::days(30)
        );
        assert_eq!(
            kept_until(Some(b"text".to_vec()), now).again,
            now + TimeDelta::days(1)
        );
    }

    #[test]
    fn finds_people() {
        let who = |id: &str, url: &str| json!({"accountId": id, "avatarUrls": {"48x48": url}});
        let fields = json!({"assignee": who("a", "https://x/1"), "summary": "x",
            "comment": {"comments": [{"author": who("b", "https://x/2")}]},
            "reporter": {"accountId": "c"}});
        let mut found = Vec::new();
        people_in(&fields, &mut found);
        found.sort();
        let pair = |id: &str, url: &str| (id.to_string(), url.to_string());
        assert_eq!(found, [pair("a", "https://x/1"), pair("b", "https://x/2")]);
        let space = "https://s/rest/api/3/universal_avatar/view/type/project/avatar/1";
        let png = Some(format!("{space}?format=png"));
        assert_eq!(address_of(&who("s", space)), png);
    }
}
