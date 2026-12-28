//! Which page has a link to which, from the texts in the copy.

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use rusqlite::{Transaction, params};
use serde_json::Value;
use url::Url;

use super::{Store, layout::Feature};
use crate::{
    permalink::{self, SiteLink},
    search::fold,
    site::SiteUrl,
    store::StoreError,
    wiki::{
        Content, Kind, Life,
        links::{self, InText},
    },
};

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "links",
        // `host` is empty for an address without one. A link has a `target`, or a `title` with the
        // key of its space. Without a key that is the space of the page that has the link.
        //
        // The texts that are here already come again, because only then their links are read.
        "CREATE TABLE link (source INTEGER NOT NULL, host TEXT NOT NULL, target INTEGER,
            key TEXT, title TEXT, kind TEXT);
         CREATE INDEX link_source ON link (source);
         CREATE INDEX link_target ON link (target);
         CREATE INDEX link_title ON link (title);
         INSERT OR IGNORE INTO text_again SELECT content FROM text;",
    )],
    forget: &["DELETE FROM link WHERE source IN (SELECT value FROM json_each(?1))"],
    forget_spaces: &[],
    mine: &[],
};

/// Where a link in a text goes.
#[derive(Clone)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub enum LeadsTo {
    Content(Box<Content>),
    /// Elsewhere, or something that isn't in the copy. `words` can be empty.
    Address {
        url: String,
        words: String,
    },
}

/// One row, without where it is.
#[derive(Default, PartialEq, Eq, Hash)]
struct Row {
    host: String,
    target: Option<u64>,
    key: Option<String>,
    title: Option<String>,
    kind: Option<&'static str>,
}

fn by_title(host: &str, key: Option<&str>, title: &str, is_blog: bool) -> Row {
    let kind = if is_blog { Kind::Blog } else { Kind::Page };
    Row {
        host: host.into(),
        target: None,
        // The case of a key says nothing.
        key: key.map(str::to_lowercase),
        title: Some(fold(title.trim())),
        kind: Some(kind.name()),
    }
}

fn rows(link: &InText) -> Vec<Row> {
    match link {
        InText::Address { url, .. } => {
            // A path of the site itself has no host.
            let base = Url::parse("https://here.invalid").ok();
            let Ok(url) = Url::options().base_url(base.as_ref()).parse(url) else {
                return Vec::new();
            };
            let host = url.host_str().filter(|it| *it != "here.invalid");
            let host = host.unwrap_or_default();
            if !matches!(url.scheme(), "https" | "http") {
                return Vec::new();
            }
            match links::read(&url) {
                SiteLink::Content { id, .. } => vec![Row {
                    host: host.into(),
                    target: Some(id),
                    ..Row::default()
                }],
                SiteLink::ByTitle {
                    space,
                    title,
                    posted,
                    ..
                } => vec![by_title(host, Some(&space), &title, posted.is_some())],
                _ => Vec::new(),
            }
        }
        InText::Shows(page) => {
            if let Some((_, title)) = links::posted(page) {
                return vec![by_title("", None, title, true)];
            }
            let elsewhere = links::with_key(page);
            let elsewhere = elsewhere.map(|(key, title)| by_title("", Some(key), title, false));
            let here = by_title("", None, page, false);
            [here].into_iter().chain(elsewhere).collect()
        }
    }
}

fn is_path(url: &str) -> bool {
    url.starts_with('/') && !url.starts_with("//")
}

/// Reads the links of a text again.
pub(super) fn save(change: &Transaction, id: u64, doc: &Value) -> Result<(), StoreError> {
    change
        .prepare_cached("DELETE FROM link WHERE source = ?1")?
        .execute([id as i64])?;
    let all: HashSet<Row> = links::in_text(doc).iter().flat_map(rows).collect();
    let sql = "INSERT INTO link (source, host, target, key, title, kind)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
    let mut add = change.prepare_cached(sql)?;
    for it in all {
        let target = it.target.map(|id| id as i64);
        add.execute(params![
            id as i64, it.host, target, it.key, it.title, it.kind
        ])?;
    }
    Ok(())
}

impl Store {
    /// The pages and blog posts with a link to this one, or that show a part of it, by title. Not
    /// itself, and nothing in the archive or the trash.
    pub fn links_to(&self, site: &SiteUrl, id: u64) -> Result<Vec<Content>, StoreError> {
        let Some(content) = self.content(id)? else {
            return Ok(Vec::new());
        };
        let key = self.space(content.space)?.map(|it| it.key.to_lowercase());
        let sql = "SELECT DISTINCT source FROM link
                   WHERE host IN ('', ?1) AND source <> ?2 AND target = ?2
                   UNION SELECT source FROM link JOIN content ON content.id = source
                   WHERE host IN ('', ?1) AND source <> ?2 AND link.title = ?3
                       AND link.kind = ?4 AND ifnull(key = ?5, content.space = ?6)";
        let mut query = self.db.prepare_cached(sql)?;
        let ids = query.query_map(
            params![
                site.host(),
                content.id as i64,
                fold(content.title.trim()),
                content.kind.name(),
                key,
                content.space as i64,
            ],
            |row| Ok(row.get::<_, i64>(0)? as u64),
        )?;
        let ids: Vec<u64> = ids.collect::<rusqlite::Result<_>>()?;
        let mut all = Vec::new();
        for id in ids {
            all.extend(self.content(id)?.filter(|it| it.status == Life::Current));
        }
        all.sort_by_cached_key(|it| (fold(&it.title), it.id));
        Ok(all)
    }

    /// Which of these have a link from another one, or show in it, as [`Store::links_to`] finds
    /// them. Give it everything that is current on the whole site, because links come from anywhere.
    pub(crate) fn linked(
        &self,
        site: &SiteUrl,
        all: &[Content],
    ) -> Result<HashSet<u64>, StoreError> {
        let spaces = self.spaces()?.into_iter();
        let spaces: HashMap<String, u64> =
            spaces.map(|it| (it.key.to_lowercase(), it.id)).collect();
        let space_of: HashMap<u64, u64> = all.iter().map(|it| (it.id, it.space)).collect();
        let titled = all.iter().map(|it| {
            let title = fold(it.title.trim());
            ((it.space, it.kind.name(), title), it.id)
        });
        let titled: HashMap<(u64, &str, String), u64> = titled.collect();
        let sql = "SELECT source, target, key, title, kind FROM link WHERE host IN ('', ?1)";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([site.host()])?;
        let mut linked = HashSet::new();
        while let Some(row) = rows.next()? {
            let source = row.get::<_, i64>(0)? as u64;
            // Something in the archive or the trash doesn't count.
            let Some(own) = space_of.get(&source) else {
                continue;
            };
            let target = match row.get::<_, Option<i64>>(1)? {
                Some(target) => Some(target as u64),
                None => {
                    let key: Option<String> = row.get(2)?;
                    let space = match &key {
                        Some(key) => spaces.get(key),
                        None => Some(own),
                    };
                    let (title, kind): (Option<String>, Option<String>) =
                        (row.get(3)?, row.get(4)?);
                    let kind = Kind::ALL
                        .into_iter()
                        .find(|it| Some(it.name()) == kind.as_deref());
                    match (space, kind, title) {
                        (Some(space), Some(kind), Some(title)) => {
                            titled.get(&(*space, kind.name(), title)).copied()
                        }
                        _ => None,
                    }
                }
            };
            linked.extend(target.filter(|it| *it != source));
        }
        Ok(linked)
    }

    /// Whether the links of every current page and blog post are known, and what else is read from
    /// their texts, such as which have a decision. The texts of old ones aren't
    /// in the copy, and others can still be on their way, or from before a change.
    pub fn knows_all_links(&self) -> Result<bool, StoreError> {
        let sql = "SELECT NOT EXISTS (SELECT 1 FROM content
                       WHERE kind IN ('page', 'blog') AND status = 'current'
                       AND version_at IS NOT NULL AND id < 1 << 62
                       AND (NOT EXISTS (SELECT 1 FROM text WHERE text.content = content.id
                               AND text.version_at = content.version_at
                               AND text.version = content.version)
                           OR id IN (SELECT content FROM text_again)))";
        let mut is_whole = self.db.prepare_cached(sql)?;
        Ok(self.is_copied()? && is_whole.query_row([], |row| row.get::<_, bool>(0))?)
    }

    /// What the text of a page links to or shows, from top to bottom and each once. Without itself.
    pub fn leads_to(&self, site: &SiteUrl, id: u64) -> Result<Vec<LeadsTo>, StoreError> {
        let (Some(content), Some(text)) = (self.content(id)?, self.text(id)?) else {
            return Ok(Vec::new());
        };
        let (mut all, mut seen) = (Vec::new(), HashSet::new());
        for link in links::in_text(&text.doc) {
            let to = match link {
                InText::Shows(page) => match self.shown_by(&page, content.space)? {
                    Some(id) => self.content(id)?.map(|it| LeadsTo::Content(it.into())),
                    None => None,
                },
                InText::Address { url, words } => {
                    // A place on the page itself.
                    if url.starts_with('#') || !crate::adf::is_safe_link(&url) && !is_path(&url) {
                        continue;
                    }
                    let url = match is_path(&url) {
                        true => format!("{site}{url}"),
                        false => url,
                    };
                    let id = match permalink::read(&url, site) {
                        SiteLink::Content { id, .. } => Some(id),
                        SiteLink::ByTitle {
                            space,
                            title,
                            posted,
                            ..
                        } => self.titled(&space, &title, posted)?,
                        _ => None,
                    };
                    let known = id.map(|id| self.content(id)).transpose()?.flatten();
                    Some(match known {
                        Some(content) => LeadsTo::Content(content.into()),
                        None => LeadsTo::Address { url, words },
                    })
                }
            };
            let Some(to) = to else { continue };
            let key = match &to {
                LeadsTo::Content(it) if it.id == content.id => continue,
                LeadsTo::Content(it) => it.id.to_string(),
                LeadsTo::Address { url, .. } => url.clone(),
            };
            if seen.insert(key) {
                all.push(to);
            }
        }
        Ok(all)
    }

    fn titled(
        &self,
        key: &str,
        title: &str,
        posted: Option<NaiveDate>,
    ) -> Result<Option<u64>, StoreError> {
        let spaces = self.spaces()?;
        let space = spaces.iter().find(|it| it.key.eq_ignore_ascii_case(key));
        let found = space.map(|it| self.find_title(it.id, title, posted));
        Ok(found.transpose()?.flatten())
    }

    /// What a macro calls `Title`, `KEY:Title` or `/2026/12/27/Title`, on a page in the space `here`.
    pub(crate) fn shown_by(&self, page: &str, here: u64) -> Result<Option<u64>, StoreError> {
        let page = &*links::named(page);
        if let Some((day, title)) = links::posted(page) {
            return self.find_title(here, title, Some(day));
        }
        if let Some(id) = self.find_title(here, page, None)? {
            return Ok(Some(id));
        }
        let Some((key, title)) = links::with_key(page) else {
            return Ok(None);
        };
        self.titled(key, title, None)
    }
}
