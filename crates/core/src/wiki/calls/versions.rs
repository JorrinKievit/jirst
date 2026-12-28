//! What was published of a page before.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::{address, pages, part, people, text_in, version_in};
use crate::{
    api::{ApiError, Client},
    wiki::{Kind, Text, Version},
};

/// How many lists of 250 are read. A live doc makes a version with every save.
const MOST_PARTS: usize = 4;

/// One of them, without its text.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Published {
    pub version: Version,
    /// An account id.
    pub by: Option<String>,
    /// What this person said about it. Empty for most.
    pub comment: String,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Versions {
    /// The newest first.
    pub all: Vec<Published>,
    /// `false` when there are older ones.
    pub is_whole: bool,
    /// Who made them and how many each, the most first.
    pub contributors: Vec<(String, usize)>,
    /// The names of who made them, as Confluence says them.
    pub names: HashMap<String, String>,
    /// The same people, for names that only the copy knows.
    pub accounts: Vec<people::Account>,
}

/// The text of a version, whatever its number is by now. `None` when someone deleted it.
pub fn text(
    client: &Client,
    kind: Kind,
    id: u64,
    version: Version,
) -> Result<Option<Text>, ApiError> {
    pages::text_at(client, kind, id, version)
}

/// The versions since this moment with their texts, the newest first and at most 200.
pub fn since(
    client: &Client,
    kind: Kind,
    id: u64,
    from: DateTime<Utc>,
) -> Result<Vec<(Published, Text)>, ApiError> {
    let path = format!("{}/versions", pages::place(kind, id)?);
    let query = [("limit", "50"), ("body-format", "atlas_doc_format")];
    let mut next = Some(address(&path, &query));
    let mut all = Vec::new();
    for _ in 0..MOST_PARTS {
        let Some(at) = next.take() else { break };
        let part = part(client, &at)?;
        for it in &part.items {
            let found = read(it).zip(pages::text_in_version(it));
            // One that can't be read leaves a gap, and nobody may be named for what is in that.
            let Some((made, text)) = found.filter(|it| it.0.version.at >= from) else {
                return Ok(all);
            };
            all.push((made, text));
        }
        next = part.next;
    }
    Ok(all)
}

/// Who made versions and how many, the most first.
fn contributors(all: &[Published]) -> Vec<(String, usize)> {
    let mut found: Vec<(String, usize)> = Vec::new();
    for by in all.iter().filter_map(|it| it.by.as_deref()) {
        match found.iter_mut().find(|it| it.0 == by) {
            Some(it) => it.1 += 1,
            None => found.push((by.into(), 1)),
        }
    }
    // Those with as many stay in the order of their last change.
    found.sort_by_key(|it| std::cmp::Reverse(it.1));
    found
}

pub fn of(client: &Client, kind: Kind, id: u64) -> Result<Versions, ApiError> {
    let path = format!("{}/versions", pages::place(kind, id)?);
    let mut next = Some(address(&path, &[("limit", "250")]));
    let mut all = Vec::new();
    for _ in 0..MOST_PARTS {
        let Some(at) = next.take() else { break };
        let part = part(client, &at)?;
        for it in &part.items {
            let one = read(it);
            all.push(one.ok_or_else(|| ApiError::Unexpected("a version without a time".into()))?);
        }
        next = part.next;
    }
    let mut versions = Versions {
        contributors: contributors(&all),
        all,
        is_whole: next.is_none(),
        names: HashMap::new(),
        accounts: Vec::new(),
    };
    let who = versions.contributors.iter();
    let who: Vec<String> = who.map(|it| it.0.clone()).collect();
    for some in who.chunks(250) {
        versions.accounts.extend(people::accounts(client, some)?);
    }
    let names = versions.accounts.iter();
    versions.names = names.map(|it| (it.id.clone(), it.name.clone())).collect();
    Ok(versions)
}

fn read(it: &Value) -> Option<Published> {
    Some(Published {
        version: version_in(it)?,
        by: text_in(&it["authorId"]),
        comment: text_in(&it["message"]).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::fake_wiki::{FakeWiki, OTHER_ID, doc};

    #[test]
    fn who_made_them() {
        let wiki = FakeWiki::start();
        let space = wiki.space("HR", "People");
        let page = wiki.page(space, "Rounding", doc(&["one"]));
        let save = |wiki: &FakeWiki, number: u64, comment: &str| {
            let body = json!({"id": page.to_string(), "status": "current", "title": "Rounding",
                "version": {"number": number, "message": comment},
                "body": {"representation": "atlas_doc_format",
                    "value": doc(&[&number.to_string()]).to_string()}});
            let line = format!("PUT /wiki/api/v2/pages/{page}");
            assert_eq!(wiki.send(&line, body).0, 200);
        };
        let kim = wiki.other_person();
        (2..=300).for_each(|it| save(&kim, it, ""));
        save(&wiki, 301, "Half cents too");
        let found = of(&wiki.client(), Kind::Page, page).unwrap();
        assert!(found.is_whole);
        assert_eq!(found.all.len(), 301);
        assert_eq!(found.all[0].comment, "Half cents too");
        assert_eq!(found.all[0].version.number, 301);
        assert_eq!(found.contributors[0], (OTHER_ID.into(), 299));
        assert_eq!(found.contributors[1].1, 2);
        assert_eq!(found.names[OTHER_ID], "Kim Kindly");
    }
}
