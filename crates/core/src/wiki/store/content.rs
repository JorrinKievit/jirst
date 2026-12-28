//! Pages, blog posts and everything else in the content tree, with their texts and visits.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params, types::ValueRef};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Store,
    edits::{edits_of_steps, wake_below},
    from_json, from_time,
    layout::Feature,
    new::real_id,
    pack,
    people::person,
    time, to_json,
    tree_edits::{is_going, is_in_tree, with_edits},
    unpack,
};
use crate::{
    edits::{NOT_IN_JIRA, is_new},
    store::StoreError,
    wiki::{
        Content, Extras, Kind, Life, Limits, Text, Version,
        edits::{PUBLISH, RENAME, lay, lay_these, name_draft},
        notices::{on_content, on_text},
        words,
    },
};

/// The rows of pages that no list of Confluence has, and that only this copy knows the place of: new
/// ones, and drafts in Confluence that this person writes on. The first temporary id is 2^62.
const KEPT: &str = "id >= 4611686018427387904 OR status = 'draft'
    AND id IN (SELECT content FROM edit UNION SELECT content FROM layer)";

pub(super) const FEATURE: Feature = Feature {
    steps: &[
        (
            "content",
            "CREATE TABLE content (id INTEGER PRIMARY KEY, kind TEXT NOT NULL,
                space INTEGER NOT NULL, parent INTEGER, position INTEGER, title TEXT NOT NULL,
                status TEXT NOT NULL, version INTEGER, version_at INTEGER, live INTEGER NOT NULL,
                made INTEGER, emoji TEXT, lock TEXT NOT NULL, data TEXT NOT NULL);
            -- Everything that the tree reads, because the rows themselves are spread over ten times
            -- as many pages, and each has to be decrypted.
            CREATE INDEX content_tree ON content (space, kind, parent, title, status, version,
                version_at, live, made, emoji, lock, position);
            CREATE INDEX content_parent ON content (parent);",
        ),
        (
            "texts",
            "CREATE TABLE text (content INTEGER PRIMARY KEY, title TEXT NOT NULL,
                version INTEGER NOT NULL, version_at INTEGER NOT NULL, doc BLOB NOT NULL);",
        ),
        ("words", words::TABLE),
        (
            "visits",
            "CREATE TABLE visit (content INTEGER PRIMARY KEY, at INTEGER NOT NULL);",
        ),
    ],
    forget: &[
        "DELETE FROM content WHERE id IN (SELECT value FROM json_each(?1))",
        "DELETE FROM text WHERE content IN (SELECT value FROM json_each(?1))",
        "DELETE FROM words WHERE rowid IN (SELECT value FROM json_each(?1))",
        "DELETE FROM visit WHERE content IN (SELECT value FROM json_each(?1))",
    ],
    forget_spaces: &[],
    mine: &[
        ("content", KEPT),
        (
            "words",
            "rowid >= 4611686018427387904 OR rowid IN (SELECT id FROM content WHERE status = 'draft'
                AND id IN (SELECT content FROM edit UNION SELECT content FROM layer))",
        ),
    ],
};

/// The part of [`Content`] that no query looks at. `emoji` and `lock` have their own columns too,
/// because reading this for every row of a tree takes too long.
#[derive(Serialize, Deserialize)]
struct Rest {
    made_by: Option<String>,
    owner: Option<String>,
    changed_by: Option<String>,
    extras: Option<Extras>,
    limits: Option<Limits>,
    contributed: Option<DateTime<Utc>>,
    operations: Option<Vec<String>>,
}

/// The whole content tree of a space.
#[derive(Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub struct Tree {
    /// From top to bottom, each followed by what is below it.
    pub rows: Vec<Node>,
    /// "Other content": what is below something that this person can't see, in the same order.
    pub other: Vec<Node>,
    /// By title. Without levels, because it isn't in the tree any more.
    pub archived: Vec<Node>,
}

/// What a row of the tree shows.
#[derive(Clone)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub struct Node {
    pub id: u64,
    pub kind: Kind,
    /// As Confluence has it, so for a row at the top of "Other content" it isn't in the copy.
    pub parent: Option<u64>,
    /// 0 at the top.
    pub level: usize,
    pub title: String,
    pub status: Life,
    pub live: bool,
    pub emoji: Option<String>,
    pub lock: Lock,
    pub changed: Option<DateTime<Utc>>,
}

/// Whether only some people may see or change it. What a parent restricts isn't in here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lock {
    /// Jirst didn't ask yet.
    Unknown,
    Open,
    ForEditing,
    ForSeeing,
}

impl Lock {
    const ALL: [Lock; 4] = [Lock::Unknown, Lock::Open, Lock::ForEditing, Lock::ForSeeing];

    fn name(self) -> &'static str {
        match self {
            Lock::Unknown => "unknown",
            Lock::Open => "open",
            Lock::ForEditing => "editing",
            Lock::ForSeeing => "seeing",
        }
    }

    pub(super) fn read(name: ValueRef) -> Result<Lock, StoreError> {
        named(name, &Lock::ALL, Lock::name)
    }

    pub(super) fn of(limits: Option<&Limits>) -> Lock {
        match limits {
            None => Lock::Unknown,
            Some(it) if !it.view.is_everyone() => Lock::ForSeeing,
            Some(it) if !it.edit.is_everyone() => Lock::ForEditing,
            Some(_) => Lock::Open,
        }
    }
}

impl Store {
    /// With what this person changed around it and Confluence doesn't have yet, like everything
    /// here that has labels, stars and the like. The title and the text are in [`Store::shown`].
    pub fn content(&self, id: u64) -> Result<Option<Content>, StoreError> {
        let mut content = read_content(&self.db, id)?;
        if let Some(content) = &mut content {
            lay(&self.db, content)?;
            name_draft(&self.db, (content.id, content.status), &mut content.title)?;
        }
        Ok(content)
    }

    /// What is directly below it, in the order of the tree. Without what is archived or in the
    /// trash, as in [`Tree::rows`].
    pub fn children(&self, parent: u64) -> Result<Vec<Content>, StoreError> {
        let sql = "SELECT * FROM content WHERE parent = ?1
                       AND status NOT IN ('archived', 'trashed')
                   ORDER BY position IS NULL OR id >= ?2, position, id";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([parent as i64, NOT_IN_JIRA as i64])?;
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            all.push(read(row)?);
        }
        self.lay_all(&mut all)?;
        Ok(all)
    }

    fn lay_all(&self, all: &mut [Content]) -> Result<(), StoreError> {
        let edits = super::edits::around(&self.db)?;
        let about: HashSet<u64> = edits.iter().map(|it| it.content).collect();
        let all = all.iter_mut().filter(|it| about.contains(&it.id));
        all.for_each(|it| lay_these(&edits, it));
        Ok(())
    }

    /// All content that isn't a draft, archived or in the trash, in no order. Without who may do
    /// what with it, because reading that for everything takes too long.
    pub fn current(&self) -> Result<Vec<Content>, StoreError> {
        #[derive(Deserialize)]
        struct Part {
            made_by: Option<String>,
            owner: Option<String>,
            changed_by: Option<String>,
            extras: Option<Extras>,
            contributed: Option<DateTime<Utc>>,
        }
        let sql =
            "SELECT id, kind, space, parent, position, title, version, version_at, live, made,
                       data FROM content WHERE status = 'current'";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query([])?;
        let (mut all, mut data) = (Vec::new(), Vec::new());
        while let Some(row) = rows.next()? {
            data.push(row.get::<_, String>(10)?);
            all.push(Content {
                id: row.get::<_, i64>(0)? as u64,
                kind: read_kind(row.get_ref(1)?)?,
                space: row.get::<_, i64>(2)? as u64,
                parent: row.get::<_, Option<i64>>(3)?.map(|id| id as u64),
                position: row.get(4)?,
                title: row.get(5)?,
                status: Life::Current,
                version: read_version(row.get(6)?, row.get(7)?)?,
                live: row.get(8)?,
                made: row.get::<_, Option<i64>>(9)?.map(from_time).transpose()?,
                made_by: None,
                owner: None,
                changed_by: None,
                extras: None,
                limits: None,
                contributed: None,
                operations: None,
            });
        }
        // This takes eight times as long as the reading.
        let fill = |(all, data): (&mut [Content], &[String])| {
            for (it, data) in all.iter_mut().zip(data) {
                let part: Part = from_json(data)?;
                it.made_by = part.made_by;
                it.owner = part.owner;
                it.changed_by = part.changed_by;
                it.extras = part.extras;
                it.contributed = part.contributed;
            }
            Ok(())
        };
        let size = all.len().div_ceil(4).max(1000);
        std::thread::scope(|scope| {
            let parts = all.chunks_mut(size).zip(data.chunks(size));
            let threads: Vec<_> = parts.map(|part| scope.spawn(move || fill(part))).collect();
            // A thread that stopped didn't read its rows.
            let mut done = threads.into_iter().map(|it| it.join());
            done.try_for_each(|it| it.unwrap_or(Err(StoreError::Damaged)))
        })?;
        self.lay_all(&mut all)?;
        Ok(all)
    }

    /// The ids of everything that has its text in the copy.
    pub(crate) fn with_texts(&self) -> Result<HashSet<u64>, StoreError> {
        let mut query = self.db.prepare_cached("SELECT content FROM text")?;
        let ids = query.query_map([], |row| Ok(row.get::<_, i64>(0)? as u64))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// Everything in a space except blog posts and the trash, in one read. With what waits to be
    /// sent: what was moved is there, and what went to the trash isn't.
    pub fn tree(&self, space: u64) -> Result<Tree, StoreError> {
        let nodes = read_nodes(&self.db, space)?;
        let mut nodes = with_edits(&self.db, space, nodes)?;
        for it in &mut nodes {
            name_draft(&self.db, (it.id, it.status), &mut it.title)?;
        }
        // As the page itself shows it.
        let titled = edits_of_steps(&self.db, &[PUBLISH, RENAME])?;
        for edit in titled.iter().filter(|it| is_going(it)) {
            if let Some(node) = nodes.iter_mut().find(|it| it.id == edit.content) {
                // A text that can't be read doesn't take the others along.
                if let Ok(Some(title)) = self.shown_title(node.id) {
                    node.title = title;
                }
            }
        }
        let is_archived = |it: &Node| it.status == Life::Archived;
        let (mut archived, mut nodes): (Vec<_>, Vec<_>) = nodes.into_iter().partition(is_archived);
        self.catch_drafts(space, &mut nodes)?;
        archived.sort_by_cached_key(|it| (crate::search::fold(&it.title), it.id));
        let (rows, other) = in_tree_order(nodes);
        Ok(Tree {
            rows,
            other,
            archived,
        })
    }

    /// Adds or changes content, and gives the ids of what differs from what was there. A version
    /// that is older than the stored one is skipped.
    pub fn put_content(&mut self, all: &[Content]) -> Result<Vec<u64>, StoreError> {
        let change = self.change()?;
        let mut changed = Vec::new();
        for it in all {
            if put_content(&change, it)? {
                changed.push(it.id);
            }
        }
        change.commit()?;
        Ok(changed)
    }

    /// The text that Confluence has, as far as the copy knows.
    pub fn text(&self, id: u64) -> Result<Option<Text>, StoreError> {
        read_text(&self.db, id)
    }

    /// Stores the text of a version, and has search find it. Tells whether it did: not when the
    /// copy has a newer one, and not when the page isn't in the copy, because this person may have
    /// lost it while Confluence answered.
    pub fn put_text(&mut self, id: u64, text: &Text) -> Result<bool, StoreError> {
        let change = self.change()?;
        let is_stored = put_text(&change, id, text)?;
        change.commit()?;
        Ok(is_stored)
    }

    /// The same for many at once, which is much faster. Gives the ids of those it stored.
    pub fn put_texts(&mut self, texts: &[(u64, Text)]) -> Result<Vec<u64>, StoreError> {
        let change = self.change()?;
        let mut stored = Vec::new();
        for (id, text) in texts {
            if put_text(&change, *id, text)? {
                stored.push(*id);
            }
        }
        change.commit()?;
        Ok(stored)
    }

    /// The page with this title in a space, or the blog post of that day. Titles are the same without
    /// their capitals and accents, as in Confluence, and one that is the same with them wins.
    // ponytail: reads every title of the space, some 10 ms for 20,000. An old address is rare.
    pub fn find_title(
        &self,
        space: u64,
        title: &str,
        posted: Option<NaiveDate>,
    ) -> Result<Option<u64>, StoreError> {
        let kind = match posted {
            Some(_) => Kind::Blog,
            None => Kind::Page,
        };
        let sql = "SELECT id, title, made FROM content WHERE space = ?1 AND kind = ?2
                       AND status IN ('current', 'archived') ORDER BY status DESC, id";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query(params![space as i64, kind.name()])?;
        let folded = crate::search::fold(title);
        let mut found = None;
        while let Some(row) = rows.next()? {
            let name: String = row.get(1)?;
            let is_same = name == title;
            if !is_same && crate::search::fold(&name) != folded {
                continue;
            }
            // The day in the address is that of the writer, in a time zone that we don't know.
            let made: Option<i64> = row.get(2)?;
            if let (Some(posted), Some(made)) = (posted, made)
                && (from_time(made)?.date_naive() - posted).num_days().abs() > 1
            {
                continue;
            }
            let id = row.get::<_, i64>(0)? as u64;
            if is_same {
                return Ok(Some(id));
            }
            found = found.or(Some(id));
        }
        Ok(found)
    }

    /// Remembers that this person opened it.
    pub fn visit(&mut self, id: u64, now: DateTime<Utc>) -> Result<(), StoreError> {
        let id = real_id(&self.db, id)?;
        let sql = "INSERT INTO visit (content, at) SELECT id, ?2 FROM content WHERE id = ?1
                   ON CONFLICT (content) DO UPDATE SET at = max(at, excluded.at)";
        self.db.execute(sql, params![id as i64, time(now)])?;
        super::notices::opened(&self.db, id)
    }

    /// When this person looked at it last. `None` when they never did.
    pub fn visited_at(&self, id: u64) -> Result<Option<DateTime<Utc>>, StoreError> {
        let id = real_id(&self.db, id)?;
        let mut query = self
            .db
            .prepare_cached("SELECT at FROM visit WHERE content = ?1")?;
        let at = query.query_row([id as i64], |row| row.get::<_, i64>(0));
        at.optional()?.map(from_time).transpose()
    }

    /// What this person opened, the last one first.
    pub fn visits(&self) -> Result<Vec<(u64, DateTime<Utc>)>, StoreError> {
        let sql = "SELECT content, at FROM visit ORDER BY at DESC, content";
        let mut query = self.db.prepare_cached(sql)?;
        let all = query.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get(1)?)))?;
        all.map(|it| {
            let (id, at) = it?;
            Ok((id as u64, from_time(at)?))
        })
        .collect()
    }
}

/// With what is archived, in the order of their siblings, and what waits around them laid over.
pub(super) fn read_nodes(db: &Connection, space: u64) -> Result<Vec<Node>, StoreError> {
    let sql = "SELECT id, kind, parent, title, status, version, version_at, live, made,
                   emoji, lock, position FROM content WHERE space = ?1 AND kind <> 'blog'
                   AND status <> 'trashed'";
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query([space as i64])?;
    let edits = super::edits::around(db)?;
    let about: HashSet<u64> = edits.iter().map(|it| it.content).collect();
    let mut nodes = Vec::new();
    while let Some(row) = rows.next()? {
        let mut node = read_node(row)?;
        if about.contains(&node.id)
            && let Some(mut content) = read_content(db, node.id)?
        {
            lay_these(&edits, &mut content);
            node.lock = Lock::of(content.limits.as_ref());
            node.emoji = content.extras.and_then(|it| it.emoji);
        }
        nodes.push((row.get::<_, Option<i64>>(11)?, node));
    }
    // What is only here comes after what Confluence has, as when it gets there. The places of those
    // say nothing about each other. SQLite would copy every row to sort them.
    nodes.sort_by_key(|(position, node)| {
        let is_last = position.is_none() || is_new(node.id);
        (is_last, *position, node.id)
    });
    Ok(nodes.into_iter().map(|it| it.1).collect())
}

pub(super) fn read_space_of(db: &Connection, id: u64) -> Result<Option<u64>, StoreError> {
    let mut query = db.prepare_cached("SELECT space FROM content WHERE id = ?1")?;
    let space = query.query_row([id as i64], |row| row.get::<_, i64>(0));
    Ok(space.optional()?.map(|it| it as u64))
}

/// Whether the copy has this content.
pub(crate) fn is_here(db: &Connection, id: u64) -> Result<bool, StoreError> {
    let mut query = db.prepare_cached("SELECT 1 FROM content WHERE id = ?1")?;
    Ok(query.exists([id as i64])?)
}

/// What Confluence has in these spaces, without those of [`KEPT`].
pub(super) fn in_spaces(change: &Transaction, spaces: &[u64]) -> Result<Vec<u64>, StoreError> {
    let sql = format!(
        "SELECT id FROM content WHERE space IN (SELECT value FROM json_each(?1)) AND NOT ({KEPT})"
    );
    let mut query = change.prepare_cached(&sql)?;
    let ids = query.query_map([to_json(&spaces)?], |row| Ok(row.get::<_, i64>(0)? as u64))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn read_content(db: &Connection, id: u64) -> Result<Option<Content>, StoreError> {
    let id = real_id(db, id)?;
    let mut query = db.prepare_cached("SELECT * FROM content WHERE id = ?1")?;
    let mut rows = query.query([id as i64])?;
    rows.next()?.map(read).transpose()
}

/// Whether anything changed.
pub(crate) fn put_content(change: &Transaction, new: &Content) -> Result<bool, StoreError> {
    let old = match read_content(change, new.id) {
        // A row that can't be read is written again.
        Err(StoreError::Damaged) => None,
        old => old?,
    };
    let mut new = new.clone();
    if let Some(old) = &old {
        // `None` is the oldest: it was never published.
        if new.version.map(|it| time(it.at)) < old.version.map(|it| time(it.at)) {
            return Ok(false);
        }
        new.extras = new.extras.or_else(|| old.extras.clone());
        if let (Some(new), Some(old)) = (&mut new.extras, &old.extras) {
            new.liked = new.liked.or(old.liked);
        }
        new.limits = new.limits.or_else(|| old.limits.clone());
        new.contributed = new.contributed.or(old.contributed);
        new.operations = new.operations.or_else(|| old.operations.clone());
        if *old == new {
            return Ok(false);
        }
    }
    on_content(change, old.as_ref(), &new, Utc::now())?;
    let labels = |it: &Content| it.extras.as_ref().map(|it| it.labels.clone());
    let same_words = old
        .as_ref()
        .is_some_and(|old| old.title == new.title && labels(old) == labels(&new));
    let emoji = new.extras.as_ref().and_then(|it| it.emoji.clone());
    let lock = Lock::of(new.limits.as_ref()).name();
    let rest = Rest {
        made_by: new.made_by,
        owner: new.owner,
        changed_by: new.changed_by,
        extras: new.extras,
        limits: new.limits,
        contributed: new.contributed,
        operations: new.operations,
    };
    let sql = "INSERT OR REPLACE INTO content (id, kind, space, parent, position, title, status,
                   version, version_at, live, made, emoji, lock, data)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)";
    change.prepare_cached(sql)?.execute(params![
        new.id as i64,
        new.kind.name(),
        new.space as i64,
        new.parent.map(|id| id as i64),
        new.position,
        new.title,
        new.status.name(),
        new.version.map(|it| it.number as i64),
        new.version.map(|it| time(it.at)),
        new.live,
        new.made.map(time),
        emoji,
        lock,
        to_json(&rest)?,
    ])?;
    if !same_words {
        words::save(change, new.id, None)?;
    }
    if old.is_some_and(|it| it.status == Life::Draft) && new.status != Life::Draft {
        wake_below(change, new.id)?;
    }
    if new.status == Life::Current {
        is_in_tree(change, new.id)?;
    }
    Ok(true)
}

pub(crate) fn read_text(db: &Connection, id: u64) -> Result<Option<Text>, StoreError> {
    let id = real_id(db, id)?;
    let sql = "SELECT title, version, version_at, doc FROM text WHERE content = ?1";
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query([id as i64])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let mut doc = unpack(row.get_ref(3)?.as_blob().map_err(|_| StoreError::Damaged)?)?;
    name_mentions(db, &mut doc)?;
    Ok(Some(Text {
        title: row.get(0)?,
        version: Some(Version {
            number: row.get::<_, i64>(1)? as u64,
            at: from_time(row.get(2)?)?,
        }),
        doc,
    }))
}

/// Confluence leaves out who a mention is when it gives many texts at once. Someone that Jirst
/// doesn't know yet stays without a name.
fn name_mentions(db: &Connection, node: &mut Value) -> Result<(), StoreError> {
    if node["type"] == "mention" && node["attrs"]["text"].as_str().is_none_or(str::is_empty) {
        if let Some(id) = node["attrs"]["id"].as_str()
            && let Some(name) = person(db, id)?
        {
            node["attrs"]["text"] = format!("@{name}").into();
        }
        return Ok(());
    }
    let inside = node.get_mut("content").and_then(Value::as_array_mut);
    for child in inside.into_iter().flatten() {
        name_mentions(db, child)?;
    }
    Ok(())
}

/// See [`Store::put_text`].
pub(crate) fn put_text(change: &Transaction, id: u64, text: &Text) -> Result<bool, StoreError> {
    // Only what Confluence has is a text of the copy. The rest is a layer.
    let Some(version) = text.version else {
        return Ok(false);
    };
    let mut stored = change.prepare_cached("SELECT version_at FROM text WHERE content = ?1")?;
    let stored = stored.query_row([id as i64], |row| row.get::<_, i64>(0));
    // The same version again counts: a comment puts its mark in the text without a new one.
    let is_older = stored.optional()?.is_some_and(|at| time(version.at) < at);
    if is_older || !is_here(change, id)? {
        return Ok(false);
    }
    on_text(change, id, text)?;
    let sql = "INSERT OR REPLACE INTO text (content, title, version, version_at, doc)
               VALUES (?1, ?2, ?3, ?4, ?5)";
    change.prepare_cached(sql)?.execute(params![
        id as i64,
        text.title,
        version.number as i64,
        time(version.at),
        pack(&text.doc)?,
    ])?;
    words::save(change, id, Some(&text.doc))?;
    super::links::save(change, id, &text.doc)?;
    super::parts::save(change, id, &text.doc)?;
    let sql = "DELETE FROM text_again WHERE content = ?1";
    change.prepare_cached(sql)?.execute([id as i64])?;
    Ok(true)
}

/// The text without its title, for the words.
pub(crate) fn read_doc(db: &Connection, id: u64) -> Result<Option<Value>, StoreError> {
    let mut query = db.prepare_cached("SELECT doc FROM text WHERE content = ?1")?;
    let doc = query.query_row([id as i64], |row| row.get::<_, Vec<u8>>(0));
    doc.optional()?.map(|doc| unpack(&doc)).transpose()
}

fn read(row: &Row) -> Result<Content, StoreError> {
    let rest: Rest = from_json(
        row.get_ref("data")?
            .as_str()
            .map_err(|_| StoreError::Damaged)?,
    )?;
    Ok(Content {
        id: row.get::<_, i64>("id")? as u64,
        kind: read_kind(row.get_ref("kind")?)?,
        space: row.get::<_, i64>("space")? as u64,
        parent: row.get::<_, Option<i64>>("parent")?.map(|id| id as u64),
        position: row.get("position")?,
        title: row.get("title")?,
        status: read_life(row.get_ref("status")?)?,
        version: read_version(row.get("version")?, row.get("version_at")?)?,
        live: row.get("live")?,
        made: row
            .get::<_, Option<i64>>("made")?
            .map(from_time)
            .transpose()?,
        made_by: rest.made_by,
        owner: rest.owner,
        changed_by: rest.changed_by,
        extras: rest.extras,
        limits: rest.limits,
        contributed: rest.contributed,
        operations: rest.operations,
    })
}

/// By number, because looking up a column by its name takes longer than reading it.
fn read_node(row: &Row) -> Result<Node, StoreError> {
    let version = read_version(row.get(5)?, row.get(6)?)?;
    let made = row.get::<_, Option<i64>>(8)?.map(from_time).transpose()?;
    Ok(Node {
        id: row.get::<_, i64>(0)? as u64,
        kind: read_kind(row.get_ref(1)?)?,
        parent: row.get::<_, Option<i64>>(2)?.map(|id| id as u64),
        level: 0,
        title: row.get(3)?,
        status: read_life(row.get_ref(4)?)?,
        live: row.get(7)?,
        emoji: row.get(9)?,
        lock: Lock::read(row.get_ref(10)?)?,
        changed: version.map(|it| it.at).or(made),
    })
}

fn read_kind(name: ValueRef) -> Result<Kind, StoreError> {
    named(name, &Kind::ALL, Kind::name)
}

fn read_life(name: ValueRef) -> Result<Life, StoreError> {
    named(name, &Life::ALL, Life::name)
}

fn named<T: Copy>(name: ValueRef, all: &[T], of: fn(T) -> &'static str) -> Result<T, StoreError> {
    let name = name.as_str().map_err(|_| StoreError::Damaged)?;
    let found = all.iter().copied().find(|it| of(*it) == name);
    found.ok_or(StoreError::Damaged)
}

fn read_version(number: Option<i64>, at: Option<i64>) -> Result<Option<Version>, StoreError> {
    let (Some(number), Some(at)) = (number, at) else {
        return Ok(None);
    };
    Ok(Some(Version {
        number: number as u64,
        at: from_time(at)?,
    }))
}

/// Puts everything behind its parent: first what hangs together from the top, then what doesn't.
/// Nodes that share a parent keep their order.
fn in_tree_order(nodes: Vec<Node>) -> (Vec<Node>, Vec<Node>) {
    let here: HashSet<u64> = nodes.iter().map(|it| it.id).collect();
    let mut below: HashMap<u64, Vec<usize>> = HashMap::new();
    let (mut top, mut lost) = (Vec::new(), Vec::new());
    for (at, node) in nodes.iter().enumerate() {
        match node.parent {
            None => top.push(at),
            Some(parent) if here.contains(&parent) => below.entry(parent).or_default().push(at),
            Some(_) => lost.push(at),
        }
    }
    // Halfway through a move, two pages can be each other's parent. Nothing leads there, so the
    // first of them that is still left starts it.
    let in_a_loop = 0..nodes.len();
    let mut left: Vec<Option<Node>> = nodes.into_iter().map(Some).collect();
    let mut walk = |start: usize, out: &mut Vec<Node>| {
        // A list instead of a function that calls itself, because a tree can be very deep.
        let mut next = vec![(start, 0)];
        while let Some((at, level)) = next.pop() {
            let Some(mut node) = left[at].take() else {
                continue;
            };
            let children = below.get(&node.id).into_iter().flatten().rev();
            next.extend(children.map(|child| (*child, level + 1)));
            node.level = level;
            out.push(node);
        }
    };
    let (mut rows, mut other) = (Vec::new(), Vec::new());
    top.into_iter().for_each(|at| walk(at, &mut rows));
    lost.into_iter().for_each(|at| walk(at, &mut other));
    in_a_loop.for_each(|at| walk(at, &mut other));
    (rows, other)
}
