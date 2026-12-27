//! What a screen shows of the comments of a page: what Confluence has, with what waits to go there.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use serde_json::Value;

use super::{Place, mark_letters, place};
use crate::{
    store::StoreError,
    wiki::{
        About, Comment, Store, Version,
        edits::{
            WikiEdit, WikiState,
            comments::{
                COMMENT, COMMENT_FILE, DELETE_COMMENT, EDIT_COMMENT, LIKE_COMMENT, RESOLVE,
                came_in, marks_of, new_comment,
            },
        },
        store::{
            edits::{about_comment, beside},
            real_id,
        },
    },
};

/// A comment and everything that was said about it.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Thread {
    pub first: Shown,
    /// All of them in one list, oldest first, also answers to answers.
    pub replies: Vec<Shown>,
    pub stand: Stand,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stand {
    /// Below the page, about all of it.
    Footer,
    /// On words that the page has. See [`Place::Here`].
    Open(Range<usize>),
    /// With the place of its words, when those are still there.
    Resolved(Option<Range<usize>>),
    /// Its words are gone. [`About::words`] has them, and is empty when the comment that this
    /// answered was deleted.
    Lost,
    /// The text with its words isn't here yet: it still has to come in, or to be published.
    NotKnown,
}

/// A comment as this person left it.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Shown {
    /// The id is a temporary one until Confluence has it. See [`Store::real_id`].
    pub comment: Comment,
    /// What Confluence doesn't have of it yet, in order, with the files of its pictures. One that
    /// was refused or has a conflict is in here, and doesn't show in `comment`.
    pub edits: Vec<WikiEdit>,
}

fn is_going(edit: &WikiEdit) -> bool {
    matches!(edit.state, WikiState::Waiting | WikiState::Sending)
}

impl Store {
    /// The comments of a page, in the order in which they were made. `me` is the account of this
    /// person. The places are those in [`Store::shown`].
    pub fn threads(&self, page: u64, me: &str) -> Result<Vec<Thread>, StoreError> {
        let page = real_id(&self.db, page)?;
        let here = self.comments(page)?;
        let waiting = beside(&self.db, page)?;
        let (mut words, mut taken) = (HashMap::new(), HashSet::new());
        let mut all: Vec<Shown> = Vec::new();
        for edit in waiting.iter().filter(|it| it.step == COMMENT) {
            let Some(new) = new_comment(&self.db, edit)? else {
                continue;
            };
            let id = about_comment(&self.db, edit)?;
            if here.iter().any(|it| it.id == id) {
                continue;
            }
            if let Some(there) = came_in(&self.db, edit, &new, &here, me, &taken)? {
                taken.insert(there);
                continue;
            }
            let about = new.on.as_ref().map(|on| About {
                mark: id.to_string(),
                words: on.words.clone(),
                resolved: false,
                by: None,
                at: None,
            });
            words.extend(new.on.map(|on| (id, on)));
            let version = Version {
                number: 0,
                at: edit.made,
            };
            all.push(Shown {
                comment: Comment {
                    id,
                    page,
                    parent: new.parent,
                    by: Some(me.into()),
                    at: edit.made,
                    version,
                    doc: new.doc,
                    likes: Some(0),
                    liked: Some(false),
                    about,
                },
                edits: Vec::new(),
            });
        }
        all.extend(here.into_iter().map(|comment| Shown {
            comment,
            edits: Vec::new(),
        }));
        lay(&self.db, &mut all, waiting)?;
        all.sort_by_key(|it| (it.comment.at, it.comment.id));

        let text = self.shown(page)?;
        let is_fresh = self.has_newest_text(page)?;
        let stand = |it: &Comment| {
            let Some(about) = &it.about else {
                return Stand::Footer;
            };
            let words = words.get(&it.id);
            let place = text.as_ref().and_then(|text| match words {
                Some(words) => words.find(&text.doc).map(|it| it.letters),
                None => match place(&text.doc, &about.mark) {
                    Place::Here(letters) => Some(letters),
                    Place::Lost => None,
                },
            });
            match place {
                place if about.resolved => Stand::Resolved(place),
                Some(place) => Stand::Open(place),
                None if about.mark.is_empty() || is_fresh && words.is_none() => Stand::Lost,
                None => Stand::NotKnown,
            }
        };
        let firsts = firsts(&all);
        let mut threads: Vec<Thread> = Vec::new();
        let mut places = HashMap::new();
        let (first, replies): (Vec<_>, Vec<_>) = all
            .into_iter()
            .partition(|it| firsts[&it.comment.id] == it.comment.id);
        for it in first {
            places.insert(it.comment.id, threads.len());
            threads.push(Thread {
                stand: stand(&it.comment),
                first: it,
                replies: Vec::new(),
            });
        }
        for it in replies {
            if let Some(at) = places.get(&firsts[&it.comment.id]) {
                threads[*at].replies.push(it);
            }
        }
        Ok(threads)
    }

    /// Whether the text in the copy is that of the version it knows, with every mark.
    fn has_newest_text(&self, page: u64) -> Result<bool, StoreError> {
        let sql = "SELECT 1 FROM text JOIN content ON content.id = text.content
                   WHERE content.id = ?1 AND text.version_at = content.version_at
                       AND NOT EXISTS (SELECT 1 FROM text_again WHERE content = ?1)";
        Ok(self.db.prepare_cached(sql)?.exists([page as i64])?)
    }
}

/// Shows on the comments what waits, and leaves out those that go.
fn lay(
    db: &rusqlite::Connection,
    all: &mut Vec<Shown>,
    waiting: Vec<WikiEdit>,
) -> Result<(), StoreError> {
    let mut deleted = HashSet::new();
    let (files, waiting): (Vec<_>, Vec<_>) =
        waiting.into_iter().partition(|it| it.step == COMMENT_FILE);
    let mut stopped = HashSet::new();
    for edit in waiting {
        let marks = marks_of(&edit.data["doc"]);
        let id = about_comment(db, &edit)?;
        let Some(it) = all.iter_mut().find(|it| it.comment.id == id) else {
            continue;
        };
        if is_going(&edit) {
            match (&*edit.step, &mut it.comment.about) {
                (EDIT_COMMENT, _) => it.comment.doc = edit.data["doc"].clone(),
                (RESOLVE, Some(about)) => about.resolved = edit.data["to"] == true,
                (LIKE_COMMENT, _) => like(&mut it.comment, edit.is_on()),
                (DELETE_COMMENT, _) => drop(deleted.insert(id)),
                _ => {}
            }
        } else if edit.step == COMMENT {
            // Its deletion doesn't go either then.
            stopped.insert(id);
        }
        let files = files.iter().filter(|it| marks.contains(&it.about));
        it.edits.extend(files.cloned());
        it.edits.push(edit);
    }
    deleted.retain(|it| !stopped.contains(it));
    if deleted.is_empty() {
        return Ok(());
    }
    // Confluence leaves its replies behind as comments of their own. Those of one on words are
    // still on words then, but on none.
    let firsts = firsts(all);
    let on_words = all.iter().filter(|it| it.comment.about.is_some());
    let on_words: HashSet<u64> = on_words.map(|it| it.comment.id).collect();
    all.retain(|it| !deleted.contains(&it.comment.id));
    for Shown { comment, .. } in all {
        if comment.parent.is_some_and(|it| deleted.contains(&it)) {
            comment.parent = None;
            comment.about = on_words.contains(&firsts[&comment.id]).then(|| About {
                mark: String::new(),
                words: String::new(),
                resolved: false,
                by: None,
                at: None,
            });
        }
    }
    Ok(())
}

/// Only a like that changes something counts, and one of whom that isn't known may be counted already.
pub(in crate::wiki) fn like(on: &mut Comment, to: bool) {
    let was = on.liked.replace(to);
    on.likes = on.likes.map(|all| match (was, to) {
        (Some(false), true) => all + 1,
        (Some(true), false) => all.saturating_sub(1),
        _ => all,
    });
}

/// With which comment the thread of each one starts. One whose parent isn't here starts its own.
fn firsts(all: &[Shown]) -> HashMap<u64, u64> {
    let parents = all.iter().map(|it| (it.comment.id, it.comment.parent));
    let parents: HashMap<u64, Option<u64>> = parents.collect();
    let first = |id: u64| {
        let up = |id: &u64| parents[id].filter(|it| parents.contains_key(it));
        // Never further than there are comments, whatever the copy says.
        let line = std::iter::successors(Some(id), up).take(parents.len());
        line.last().unwrap_or(id)
    };
    parents.keys().map(|id| (*id, first(*id))).collect()
}

/// The text to show, with a mark for each comment that Confluence doesn't have yet: its temporary
/// id. `doc` is that of [`Store::shown`]. Only to look at: never edit or publish this one.
pub fn with_waiting(doc: &Value, threads: &[Thread]) -> Value {
    let mut out = doc.clone();
    for it in threads {
        if let (Stand::Open(letters), Some(about)) = (&it.stand, &it.first.comment.about)
            && place(&out, &about.mark) == Place::Lost
        {
            mark_letters(&mut out, letters, &about.mark);
        }
    }
    out
}
