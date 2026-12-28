//! What the search of Confluence finds: also words in comments and files, which the copy doesn't
//! have.

use serde_json::Value;

use super::{V1, address, id_in, part, text_in, time_in};
use crate::{
    api::{ApiError, Client},
    editor::html::unescape,
    site::SiteUrl,
    wiki::{
        Asked, Kind, WikiAsk,
        calls::lists::type_of,
        find::{Marked, Of, Row, Search},
    },
};

/// Some results, and where the list goes on.
#[derive(Clone, Default)]
#[cfg_attr(test, derive(Debug))]
pub struct Rows {
    pub rows: Vec<Row>,
    pub next: Option<String>,
}

/// More than this takes too long to wait for.
const MOST_IDS: usize = 10_000;

/// Around each word that was found.
const START: &str = "@@@hl@@@";
const END: &str = "@@@endhl@@@";

/// Asks a query, or for more of an earlier answer. `with_archived` also looks in archived spaces.
pub fn search(
    client: &Client,
    site: &SiteUrl,
    cql: &str,
    with_archived: bool,
    next: Option<&str>,
) -> Result<Rows, ApiError> {
    let first = || {
        let mut query = vec![
            ("cql", cql),
            ("excerpt", "highlight"),
            ("expand", "content.container,content.version"),
            ("limit", "25"),
        ];
        if with_archived {
            query.push(("includeArchivedSpaces", "true"));
        }
        address(&format!("{V1}/search"), &query)
    };
    let part = part(client, &next.map_or_else(first, String::from))?;
    Ok(Rows {
        rows: part.items.iter().filter_map(|it| read(it, site)).collect(),
        next: part.next,
    })
}

/// The same for what someone looks for. A login that stopped working finds nothing and says no more
/// than that, so an empty answer is checked.
pub fn look(ask: &WikiAsk, site: &SiteUrl, of: &Search, next: Option<&str>) -> Result<Rows, Asked> {
    let rows = ask.ask(|client| search(client, site, &of.cql(), of.has_archived(), next))?;
    if rows.rows.is_empty() && rows.next.is_none() {
        ask.check_sign_in()?;
    }
    Ok(rows)
}

/// The ids of all content that a search finds, and whether those are all. For a list that shows
/// more than a page of results.
pub fn ids(ask: &WikiAsk, of: &Search) -> Result<(Vec<u64>, bool), Asked> {
    let cql = of.cql();
    let mut query = vec![("cql", &*cql), ("limit", "200")];
    if of.has_archived() {
        query.push(("includeArchivedSpaces", "true"));
    }
    let mut next = Some(address(&format!("{V1}/content/search"), &query));
    let mut all = Vec::new();
    while let Some(at) = next {
        if all.len() >= MOST_IDS {
            return Ok((all, false));
        }
        let some = ask.ask(|client| part(client, &at))?;
        // Files and comments aren't content that this is for, and a file has no number.
        let is_content = |it: &&Value| {
            let kind = it["type"].as_str().unwrap_or_default();
            Kind::ALL.into_iter().any(|it| type_of(it) == kind)
        };
        let some_ids = some.items.iter().filter(is_content);
        all.extend(some_ids.filter_map(|it| id_in(&it["id"])));
        next = some.next;
    }
    if all.is_empty() {
        ask.check_sign_in()?;
    }
    Ok((all, true))
}

/// `None` for something that Jirst doesn't know.
fn read(it: &Value, site: &SiteUrl) -> Option<Row> {
    let content = &it["content"];
    let of = match it["entityType"].as_str()? {
        "space" => Of::Space {
            key: text_in(&it["space"]["key"])?,
        },
        "content" => match content["type"].as_str()? {
            "attachment" => Of::File {
                id: text_in(&content["id"])?,
                page: on_page(content),
            },
            "comment" => Of::Comment {
                id: id_in(&content["id"])?,
                page: on_page(content),
            },
            kind => Of::Content {
                id: id_in(&content["id"])?,
                kind: Kind::ALL.into_iter().find(|it| type_of(*it) == kind)?,
                live: content["subtype"] == "live",
            },
        },
        _ => return None,
    };
    let url = it["url"].as_str().filter(|it| it.starts_with('/'));
    Some(Row {
        title: marked(it["title"].as_str()?),
        piece: Some(marked(it["excerpt"].as_str().unwrap_or_default()))
            .filter(|it| !it.text.is_empty()),
        above: Vec::new(),
        space: match of {
            Of::Space { .. } => None,
            _ => text_in(&it["resultGlobalContainer"]["title"]).map(|it| unescape(&it)),
        },
        changed: time_in(&it["lastModified"]),
        by: text_in(&content["version"]["by"]["displayName"]),
        emoji: None,
        address: url.map(|url| format!("{site}/wiki{url}")),
        of,
    })
}

/// A file or comment can also be on something that isn't content, such as a space of any kind.
fn on_page(content: &Value) -> Option<u64> {
    let on = &content["container"];
    let kind = on["type"].as_str()?;
    Kind::ALL.into_iter().find(|it| type_of(*it) == kind)?;
    id_in(&on["id"])
}

/// Takes the signs around the words out, and the line breaks.
fn marked(html: &str) -> Marked {
    let mut out = Marked::default();
    let mut add = |piece: &str, is_word: bool| {
        let from = out.text.len();
        for letter in unescape(piece).chars() {
            let is_space = letter.is_whitespace();
            if !is_space {
                out.text.push(letter);
            } else if !out.text.is_empty() && !out.text.ends_with(' ') {
                out.text.push(' ');
            }
        }
        if is_word && out.text.len() > from {
            out.marks.push(from..out.text.len());
        }
    };
    let mut parts = html.split(START);
    add(parts.next().unwrap_or_default(), false);
    for part in parts {
        let (word, rest) = part.split_once(END).unwrap_or((part, ""));
        add(word, true);
        add(rest, false);
    }
    out.text.truncate(out.text.trim_end().len());
    out.marks.retain(|it| it.end <= out.text.len());
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{
        fake_wiki::{ACCOUNT_ID, FakeWiki, doc},
        model::Account,
        wiki::find::Filters,
    };

    #[test]
    fn goes_on_and_notices_a_dead_login() {
        let wiki = FakeWiki::start();
        let space = wiki.space("AB", "Team");
        for at in 0..30 {
            wiki.page(space, &format!("Ladder {at}"), doc(&["Up"]));
        }
        let account = Account {
            account_id: ACCOUNT_ID.into(),
            display_name: "Kim".into(),
        };
        let ask = WikiAsk::new(wiki.client(), &account);
        let site = SiteUrl::parse("https://example.atlassian.net").unwrap();
        let of = |words: &str| {
            Search::Filters(Filters {
                words: words.into(),
                archived: true,
                ..Filters::default()
            })
        };
        let first = look(&ask, &site, &of("ladder"), None).unwrap();
        assert_eq!(first.rows.len(), 25);
        let rest = look(&ask, &site, &of("ladder"), first.next.as_deref()).unwrap();
        assert_eq!((rest.rows.len(), rest.next), (5, None));
        assert!(
            look(&ask, &site, &of("crane"), None)
                .unwrap()
                .rows
                .is_empty()
        );
        wiki.sign_out();
        // It answers 200 with nothing in it.
        let refused = look(&ask, &site, &of("ladder"), None).err();
        assert_eq!(refused, Some(Asked::SignIn));
    }

    /// More than fit in one answer.
    #[test]
    fn ids_of_everything() {
        let wiki = FakeWiki::start();
        let space = wiki.space("AB", "Team");
        let pages = (0..230).map(|at| wiki.page(space, &format!("Ladder {at}"), doc(&["Up"])));
        let mut pages: Vec<u64> = pages.collect();
        let account = Account {
            account_id: ACCOUNT_ID.into(),
            display_name: "Kim".into(),
        };
        let ask = WikiAsk::new(wiki.client(), &account);
        let of = Search::Filters(Filters {
            words: "ladder".into(),
            ..Filters::default()
        });
        let (mut found, is_whole) = ids(&ask, &of).unwrap();
        found.sort();
        pages.sort();
        assert!(is_whole);
        assert_eq!(found, pages);
        wiki.sign_out();
        assert_eq!(ids(&ask, &of).err(), Some(Asked::SignIn));
    }

    #[test]
    fn marks_what_confluence_marks() {
        let it = marked("Dev &amp; @@@hl@@@Prod@@@endhl@@@\n  and <b>\n");
        assert_eq!(it.text, "Dev & Prod and <b>");
        assert_eq!(it.marks.len(), 1);
        assert_eq!(&it.text[it.marks[0].clone()], "Prod");
        // Cut off halfway a word.
        assert_eq!(marked("a @@@hl@@@b").text, "a b");
        assert!(marked("").text.is_empty());
    }

    /// As the test site gave them.
    #[test]
    fn reads_every_kind() {
        let site: SiteUrl = SiteUrl::parse("https://example.atlassian.net").unwrap();
        let one = |it: Value| read(&it, &site);
        let comment = one(
            json!({"entityType": "content", "title": "Re: C01 s1 resolve",
            "excerpt": "about gamma", "lastModified": "2026-12-27T00:18:12.000Z",
            "url": "/spaces/C01/pages/263094/C01+s1+resolve?focusedCommentId=99311",
            "resultGlobalContainer": {"title": "C01 planning"},
            "content": {"id": "99311", "type": "comment",
                "container": {"id": "263094", "type": "page"}}}),
        )
        .unwrap();
        assert_eq!(
            comment.of,
            Of::Comment {
                id: 99311,
                page: Some(263094)
            }
        );
        assert!(
            comment
                .address
                .unwrap()
                .starts_with("https://example.atlassian.net/wiki/spaces/")
        );
        assert_eq!(comment.space.as_deref(), Some("C01 planning"));
        let file = one(
            json!({"entityType": "content", "title": "logo", "excerpt": "",
            "content": {"id": "att7", "type": "attachment",
                "container": {"id": 98318, "type": "global"}}}),
        );
        // The logo of a space is on no page.
        assert_eq!(
            file.unwrap().of,
            Of::File {
                id: "att7".into(),
                page: None
            }
        );
        let space = one(json!({"entityType": "space", "title": "Kim", "space": {"key": "~kim"}}));
        assert_eq!(space.unwrap().of, Of::Space { key: "~kim".into() });
        assert!(one(json!({"entityType": "user", "title": "Kim"})).is_none());
        // An address of another site isn't one of this.
        let odd = one(
            json!({"entityType": "space", "title": "Kim", "space": {"key": "K"},
            "url": "https://elsewhere.example"}),
        );
        assert!(odd.unwrap().address.is_none());
    }
}
