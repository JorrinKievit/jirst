//! The blog of a space.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use rusqlite::params;

use super::{Store, content::Lock, edits::edits_of_steps, from_time, tree_edits::is_going};
use crate::{
    store::StoreError,
    wiki::{
        edits::{ARCHIVE, PUBLISH, RENAME, RESTORE, TRASH},
        macros::start_of,
    },
};

/// What a row of the blog shows, without the start of its text.
#[derive(Clone)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub struct Post {
    pub id: u64,
    pub title: String,
    pub made: Option<DateTime<Utc>>,
    /// An account id.
    pub by: Option<String>,
    /// The name that goes with it, if Jirst knows that.
    pub name: Option<String>,
    pub emoji: Option<String>,
    pub lock: Lock,
}

impl Store {
    /// The blog posts of a space, the newest first. Without drafts and what is archived or in the
    /// trash. What waits to be sent counts, also a new title.
    pub fn posts(&self, space: u64) -> Result<Vec<Post>, StoreError> {
        let mut leaves = HashSet::new();
        let mut returns = HashSet::new();
        for edit in edits_of_steps(&self.db, &[TRASH, ARCHIVE, RESTORE])? {
            if !is_going(&edit) {
                continue;
            }
            match &*edit.step {
                ARCHIVE => {
                    let ids = edit.data["ids"].as_array().into_iter().flatten();
                    leaves.extend(ids.filter_map(|it| it.as_u64()));
                }
                TRASH => {
                    returns.remove(&edit.content);
                    leaves.insert(edit.content);
                }
                _ => {
                    leaves.remove(&edit.content);
                    returns.insert(edit.content);
                }
            }
        }
        let sql = "SELECT id, title, made, json_extract(data, '$.made_by'), emoji, lock, status
                   FROM content WHERE space = ?1 AND kind = 'blog'
                       AND status IN ('current', 'trashed')";
        let mut query = self.db.prepare_cached(sql)?;
        let mut rows = query.query(params![space as i64])?;
        let edits = super::edits::around(&self.db)?;
        let around: HashSet<u64> = edits.iter().map(|it| it.content).collect();
        let titled = edits_of_steps(&self.db, &[PUBLISH, RENAME])?;
        let titled = titled.iter().filter(|it| is_going(it));
        // With what a rename says, for a post without its text here.
        let titled: HashMap<u64, Option<&str>> = titled
            .map(|it| (it.content, it.data["to"].as_str()))
            .collect();
        let mut names: HashMap<String, Option<String>> = HashMap::new();
        let mut all = Vec::new();
        while let Some(row) = rows.next()? {
            let id = row.get::<_, i64>(0)? as u64;
            let is_current = row.get_ref(6)?.as_str().ok() == Some("current");
            if leaves.contains(&id) || !is_current && !returns.contains(&id) {
                continue;
            }
            let by: Option<String> = row.get(3)?;
            let name = match &by {
                Some(by) => match names.get(by) {
                    Some(name) => name.clone(),
                    None => {
                        let name = self.person(by)?;
                        names.insert(by.clone(), name.clone());
                        name
                    }
                },
                None => None,
            };
            let mut post = Post {
                id,
                title: row.get(1)?,
                made: row.get::<_, Option<i64>>(2)?.map(from_time).transpose()?,
                by,
                name,
                emoji: row.get(4)?,
                lock: Lock::read(row.get_ref(5)?)?,
            };
            if around.contains(&id)
                && let Some(content) = self.content(id)?
            {
                post.lock = Lock::of(content.limits.as_ref());
                post.emoji = content.extras.and_then(|it| it.emoji);
            }
            if let Some(to) = titled.get(&id) {
                // A text that can't be read doesn't take the other posts along.
                let shown = self.shown(id).ok().flatten().map(|it| it.title);
                if let Some(title) = shown.or(to.map(String::from)) {
                    post.title = title;
                }
            }
            all.push(post);
        }
        // `None` is the lowest, so what has no date is last.
        all.sort_by_key(|it| std::cmp::Reverse((it.made, it.id)));
        Ok(all)
    }

    /// The first words of a page or blog post, on one line and without its macros. `None` when the
    /// copy doesn't have the text.
    pub fn start_of(&self, id: u64) -> Result<Option<String>, StoreError> {
        Ok(self.shown(id)?.map(|it| start_of(&it.doc)))
    }
}
