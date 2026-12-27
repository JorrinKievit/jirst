//! Comments. They stand beside the queue of their page: a publish that someone has to look at
//! doesn't hold them up, and they never hold up the page. What each of them does wait for is in
//! [`turn`].

#[cfg(test)]
mod tests;

use std::{collections::HashSet, ops::Range, time::Duration};

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{
    Arrived, FILE, Next, NotNow, PAGE_FILE, Place, Step, Why, WikiEdit, WikiState, files,
    is_made_of, page_files, refuse, send_pictures, stars, step,
};
use crate::{
    adf::same::same,
    edits::{change_pictures, is_new, mark_of, new_id},
    store::StoreError,
    wiki::{
        Asked, Comment, Content, Kind, Life, Store, Text,
        calls::{V2, comments as calls, id_in},
        comments::{Words, is_empty},
        publish::is_refusal,
        store::{
            drafts::forget_half,
            edits::{self as rows, about_comment, beside, progress},
            layers, new_file, read_content, read_space, read_text, real_id,
        },
        sync::{Halt, WikiSyncer},
    },
};

pub(in crate::wiki) const COMMENT: &str = "comment";
pub(in crate::wiki) const EDIT_COMMENT: &str = "edit comment";
pub(in crate::wiki) const RESOLVE: &str = "resolve";
pub(in crate::wiki) const LIKE_COMMENT: &str = "like comment";
pub(in crate::wiki) const DELETE_COMMENT: &str = "delete comment";
/// A picture in a comment. The same as a file of the page, but without a part in its order.
pub(in crate::wiki) const COMMENT_FILE: &str = "comment file";

/// How often someone else can be first before it waits for a while.
const AGAIN: usize = 5;
const WAIT: Duration = Duration::from_secs(30);
/// For what Confluence still shows as it was right after a change.
const SOON: Duration = Duration::from_secs(2);
/// How long a request without an answer can still arrive.
const CAN_ARRIVE: TimeDelta = TimeDelta::minutes(2);
/// After that long it stays that way.
const STILL_OLD: TimeDelta = TimeDelta::minutes(2);

/// The data of a new comment.
#[derive(Clone, Serialize, Deserialize)]
pub(in crate::wiki) struct New {
    /// The one that it answers. Can be a temporary id.
    pub parent: Option<u64>,
    /// For one on words.
    pub on: Option<Words>,
    pub doc: Value,
}

#[derive(Default, Serialize, Deserialize)]
struct Progress {
    /// The comments of this person that were in the same place before the first request.
    there: Vec<u64>,
    /// A request went out that can still have made it, whatever happened to the edit since then.
    /// Until that is settled nothing may send another text for it, or forget it.
    sent: bool,
    made: Option<u64>,
}

/// Whether a comment can go out now.
pub(in crate::wiki) enum Turn {
    Now,
    /// Something else has to go first, and is going to.
    Waits,
    /// Nothing says when its words are there, so look now and then.
    LookAgain,
}

/// A comment never goes before a change that can decide who reads it, such as a restriction, before
/// its own pictures, or before the comment that it is about. It never waits for one that someone
/// has to look at, unless there is no comment without that.
pub(in crate::wiki) fn turn(db: &Connection, edit: &WikiEdit) -> Result<Turn, StoreError> {
    if page_files::is_about_file(edit) {
        return page_files::turn(db, edit);
    }
    // Nobody reads more after these.
    if ![RESOLVE, LIKE_COMMENT, DELETE_COMMENT].contains(&&*edit.step) {
        let page = read_content(db, edit.content)?;
        if page.is_some_and(|it| it.status == Life::Draft) {
            return Ok(Turn::Waits);
        }
        let mut earlier = rows::edits_of(db, edit.content)?;
        earlier.retain(|it| it.id < edit.id);
        if earlier
            .iter()
            .any(|it| step(&it.step).is_none_or(|step| step.holds_comments()))
        {
            return Ok(Turn::Waits);
        }
    }
    if edit.step == COMMENT_FILE {
        return Ok(Turn::Now);
    }
    let own = about_comment(db, edit)?;
    let new = new_comment(db, edit)?;
    let parent = new.as_ref().and_then(|it| it.parent);
    for other in beside(db, edit.content)? {
        if other.id == edit.id || other.step == COMMENT_FILE {
            continue;
        }
        let about = about_comment(db, &other)?;
        let makes_it = other.step == COMMENT && (about == own || Some(about) == parent);
        let is_going = about == own && other.id < edit.id && !other.is_here();
        // Its own reply goes first, unless something holds that up.
        let answers =
            |it: &WikiEdit| Ok::<_, StoreError>(new_comment(db, it)?.and_then(|it| it.parent));
        let is_reply = edit.step == DELETE_COMMENT
            && other.id < edit.id
            && matches!(other.state, WikiState::Waiting | WikiState::Sending)
            && answers(&other)? == Some(own)
            && (!other.is_here() || !matches!(turn(db, &other)?, Turn::Waits));
        if makes_it || is_going || is_reply {
            return Ok(Turn::Waits);
        }
    }
    for mark in marks_of(&edit.data["doc"]) {
        if new_file(db, &mark)?.is_some_and(|it| it.media.is_none()) {
            return Ok(Turn::Waits);
        }
    }
    if let Some(on) = new.and_then(|it| it.on)
        && !layers(db, edit.content)?.is_empty()
        && let Some(text) = read_text(db, edit.content)?
        && on.find(&text.doc).is_none()
    {
        // They can be in what this person didn't publish yet.
        return Ok(Turn::LookAgain);
    }
    Ok(Turn::Now)
}

/// The marks of the pictures that aren't in Confluence, as far as this text knows.
pub(in crate::wiki) fn marks_of(doc: &Value) -> Vec<String> {
    let mut marks = Vec::new();
    change_pictures(&mut doc.clone(), &mut |attrs| {
        marks.extend(mark_of(attrs).map(String::from));
        None
    });
    marks
}

/// `None` when it is about something else, or can't be read.
pub(in crate::wiki) fn new_comment(
    db: &Connection,
    edit: &WikiEdit,
) -> Result<Option<New>, StoreError> {
    if edit.step != COMMENT || edit.is_unreadable() {
        return Ok(None);
    }
    let Ok(mut new) = serde_json::from_value::<New>(edit.data.clone()) else {
        return Ok(None);
    };
    new.parent = new.parent.map(|it| real_id(db, it)).transpose()?;
    Ok(Some(new))
}

fn untitled(doc: &Value) -> Text {
    Text {
        title: String::new(),
        doc: doc.clone(),
        version: None,
    }
}

/// The comment that a request without an answer made: one of this person that wasn't there before,
/// in the same place, with the same text.
fn made_by<'a>(
    db: &Connection,
    before: &Progress,
    new: &New,
    all: &'a [Comment],
    me: &str,
    taken: &HashSet<u64>,
) -> Result<Option<&'a Comment>, StoreError> {
    let words = |it: &Comment| it.about.as_ref().map(|it| it.words.trim().to_string());
    let on = new.on.as_ref().map(|it| it.words.trim().to_string());
    for it in all {
        let is_it = it.by.as_deref() == Some(me)
            && !before.there.contains(&it.id)
            && !taken.contains(&it.id)
            && it.parent == new.parent
            && words(it) == on
            && is_made_of(&untitled(&new.doc), &untitled(&it.doc));
        if is_it && !rows::is_made(db, it.id)? {
            return Ok(Some(it));
        }
    }
    Ok(None)
}

/// The id of a new comment that came in with the changes, before the answer to its own request.
/// `taken` has those of others that are just like it.
pub(in crate::wiki) fn came_in(
    db: &Connection,
    edit: &WikiEdit,
    new: &New,
    here: &[Comment],
    me: &str,
    taken: &HashSet<u64>,
) -> Result<Option<u64>, StoreError> {
    let before: Option<Progress> = progress(db, edit.id)?;
    let Some(before) = before.filter(|it| it.sent) else {
        return Ok(None);
    };
    Ok(made_by(db, &before, new, here, me, taken)?.map(|it| it.id))
}

pub(super) struct NewComment;

impl Step for NewComment {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let next = to.send_comment(edit);
        let is_refused = match &next {
            Ok(Next::Stop(WikiState::Refused(_))) => true,
            // These pass by themselves.
            Err(Halt::Asked(Asked::Refused { status, .. })) => {
                ![408, 409, 423, 425].contains(status)
            }
            Err(Halt::Asked(Asked::Gone | Asked::NotAllowed)) => true,
            _ => false,
        };
        // Nobody has to look at one that this person deleted since then.
        if is_refused && to.store.drop_unwanted(edit)? {
            return Ok(Next::Dropped);
        }
        next
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let Some(before) = progress::<Progress>(&to.store.db, edit.id)? else {
            return Ok(Arrived::No);
        };
        if before.made.is_some() {
            return Ok(Arrived::Yes);
        }
        if !before.sent {
            return Ok(Arrived::No);
        }
        let Some(new) = new_comment(&to.store.db, edit)? else {
            return Ok(Arrived::No);
        };
        let Some((page, _)) = to.look_anywhere(edit.content)? else {
            // It says why.
            return Ok(Arrived::No);
        };
        let there = to.in_same_place(&page, &new)?;
        Ok(match to.take_comment(edit, &before, &new, &there)? {
            true => Arrived::Yes,
            false => Arrived::NotYet,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some(made) = progress::<Progress>(&to.store.db, edit.id)?.and_then(|it| it.made) else {
            return Ok(Next::Done);
        };
        // Someone can have deleted it already.
        let Some(mut comment) = to.comment_now(made)? else {
            return Ok(Next::Done);
        };
        // Nobody can like one that wasn't there. Later news about it stays.
        let known = to.store.comments(comment.page)?;
        if !known.iter().any(|it| it.id == made && it.likes.is_some()) {
            (comment.likes, comment.liked) = (Some(0), Some(false));
        }
        to.put_comments(std::slice::from_ref(&comment))?;
        if let Some(about) = &comment.about {
            // With its mark.
            to.refresh(edit.content)?;
            let text = to.store.text(edit.content)?;
            let has_mark = text.is_some_and(|it| {
                crate::wiki::comments::place(&it.doc, &about.mark)
                    != crate::wiki::comments::Place::Lost
            });
            if !has_mark && to.is_soon(edit) {
                return Ok(Next::Later(SOON));
            }
        }
        Ok(Next::Done)
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

/// These words are English whatever the language of the account is.
fn is_about_words(messages: &[String]) -> bool {
    messages.iter().any(|it| it.contains("inline comment"))
}

pub(super) struct EditComment;

impl Step for EditComment {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some(edit) = &to.store.supersede(edit)? else {
            return Ok(Next::Dropped);
        };
        let doc = &edit.data["doc"];
        for _ in 0..AGAIN {
            let Some(now) = to.comment_of(edit)? else {
                return Ok(refuse(Why::CommentGone));
            };
            if same(&now.doc, doc) {
                return Ok(Next::Done);
            }
            if !is_from(edit, &now.doc) {
                let mut data = edit.data.clone();
                data["theirs"] = now.doc;
                to.store.set_edit_data(edit.id, &data)?;
                return Ok(Next::Stop(WikiState::Conflict));
            }
            if let Some(next) = to.change_comment(edit, &now, json!({"body": calls::body(doc)}))? {
                return Ok(next);
            }
        }
        Ok(Next::Later(WAIT))
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        Ok(match to.comment_of(edit)? {
            Some(now) if same(&now.doc, &edit.data["doc"]) => Arrived::Yes,
            Some(now) if is_from(edit, &now.doc) => Arrived::NotYet,
            // It says why.
            _ => Arrived::No,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let is_old = |it: &Comment| is_from(edit, &it.doc) && !same(&it.doc, &edit.data["doc"]);
        to.take_changed(edit, is_old)
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

pub(super) struct Resolve;

impl Step for Resolve {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        for _ in 0..AGAIN {
            let Some(now) = to.comment_of(edit)? else {
                return Ok(refuse(Why::CommentGone));
            };
            if is_resolved(&now) == edit.data["to"] {
                return Ok(Next::Done);
            }
            if let Some(next) =
                to.change_comment(edit, &now, json!({"resolved": edit.data["to"]}))?
            {
                return Ok(next);
            }
        }
        Ok(Next::Later(WAIT))
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        Ok(match to.comment_of(edit)? {
            Some(now) if is_resolved(&now) == edit.data["to"] => Arrived::Yes,
            Some(_) => Arrived::NotYet,
            None => Arrived::No,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        to.take_changed(edit, |it| is_resolved(it) != edit.data["to"])
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

pub(super) struct LikeComment;

impl Step for LikeComment {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let id = about_comment(&to.store.db, edit)?;
        let next = stars::relate(to, edit, "like", &format!("content/{id}"))?;
        if let Next::Stop(WikiState::Refused(Why::NotAllowed)) = next
            && to.comment_now(id)?.is_none()
        {
            return Ok(refuse(Why::CommentGone));
        }
        Ok(next)
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let id = about_comment(&to.store.db, edit)?;
        to.store.comment_is_liked(id, edit.is_on())?;
        Ok(Next::Done)
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

fn is_resolved(it: &Comment) -> bool {
    it.about.as_ref().is_some_and(|it| it.resolved)
}

pub(super) struct DeleteComment;

impl Step for DeleteComment {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let id = about_comment(&to.store.db, edit)?;
        let Some((list, _)) = to.find_comment(id)? else {
            return Ok(Next::Done);
        };
        let replies = to.ask(|client| calls::children(client, list, id))?;
        let replies: Vec<u64> = replies.iter().map(|it| it.id).collect();
        let known: Vec<u64> =
            serde_json::from_value(edit.data["replies"].clone()).unwrap_or_default();
        let known = known.into_iter().map(|it| real_id(&to.store.db, it));
        let known: Vec<u64> = known.collect::<Result<_, _>>()?;
        if replies.iter().any(|it| !known.contains(it)) {
            if to.store.is_administrator(edit.content)? == Some(true) {
                // "Try again" is about these too.
                to.store
                    .set_edit_data(edit.id, &json!({"replies": replies}))?;
            }
            return Ok(refuse(Why::HasReplies));
        }
        let path = format!("{V2}/{list}/{id}");
        match to.write_with(edit, |client| client.change(Method::DELETE, &path, None)) {
            Ok(Some(_)) => Ok(Next::Done),
            Ok(None) => Ok(Next::Dropped),
            Err(Halt::Asked(Asked::Gone)) => Ok(match to.find_comment(id)? {
                Some(_) => refuse(Why::NotAllowed),
                None => Next::Done,
            }),
            Err(halt) => Err(halt),
        }
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        Ok(match to.comment_of(edit)? {
            Some(_) => Arrived::NotYet,
            None => Arrived::Yes,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let id = to.store.comment_is_gone(edit)?;
        // Its replies are comments of their own now.
        if let Some(kind) = to.store.known_kind(edit.content)? {
            match to.fetch_comments_of(edit.content, kind) {
                // The page went too, and that is no reason to look at this one.
                Err(halt) if is_refusal(&halt) => {}
                done => done?,
            }
        }
        // The list can still have it right after that.
        to.store.remove_comments(&[id])?;
        Ok(Next::Done)
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

impl WikiSyncer {
    fn is_soon(&self, edit: &WikiEdit) -> bool {
        let is_soon = |at: DateTime<Utc>| (self.now() - at).abs() < STILL_OLD;
        edit.may_have_arrived && edit.last_try.is_some_and(is_soon)
    }

    /// One of a page and in which list it is, wherever that is: the copy doesn't always know it.
    fn find_comment(&mut self, id: u64) -> Result<Option<(&'static str, Comment)>, Halt> {
        let guess = usize::from(self.store.is_on_words(id)?);
        for list in [calls::BOTH[guess], calls::BOTH[1 - guess]] {
            if let Some(found) = self.ask(|client| calls::one(client, list, id))? {
                return Ok(Some((list, found)));
            }
        }
        self.check_sign_in()?;
        Ok(None)
    }

    fn comment_now(&mut self, id: u64) -> Result<Option<Comment>, Halt> {
        Ok(self.find_comment(id)?.map(|it| it.1))
    }

    fn comment_of(&mut self, edit: &WikiEdit) -> Result<Option<Comment>, Halt> {
        let id = about_comment(&self.store.db, edit)?;
        self.comment_now(id)
    }

    fn send_comment(&mut self, edit: &WikiEdit) -> Result<Next, Halt> {
        let mut edit = edit.clone();
        let mut refused = None;
        for _ in 0..AGAIN {
            let old: Option<Progress> = progress(&self.store.db, edit.id)?;
            let old = old.filter(|it| it.sent);
            if old.is_none() {
                let Some(now) = self.store.settle_comment(&edit)? else {
                    return Ok(Next::Dropped);
                };
                edit = now;
                if let Turn::Waits = turn(&self.store.db, &edit)? {
                    // It got a picture.
                    return Ok(Next::Later(Duration::from_secs(1)));
                }
            }
            let Some(new) = new_comment(&self.store.db, &edit)? else {
                return Ok(refuse(Why::Unreadable));
            };
            if new.parent.is_some_and(is_new) {
                return Ok(refuse(Why::CommentGone));
            }
            let (page, text) = match self.look_at(edit.content)? {
                Place::Here(page, text) => (page, text),
                Place::Not(why) => return Ok(refuse(why)),
            };
            if page.status == Life::Draft {
                return Ok(Next::Later(WAIT));
            }
            let there = self.in_same_place(&page, &new)?;
            if let Some(old) = &old {
                if self.take_comment(&edit, old, &new, &there)? {
                    return Ok(Next::Done);
                }
                let is_soon = |at: DateTime<Utc>| (self.now() - at).abs() < CAN_ARRIVE;
                if edit.last_try.is_some_and(is_soon) {
                    return Ok(Next::Later(WAIT));
                }
                // It isn't there and can't come any more, so it starts again as it is now.
                self.store
                    .set_comment_progress(edit.id, &Progress::default())?;
                continue;
            }
            let mut before = Progress {
                there: there.iter().map(|it| it.id).collect(),
                ..Progress::default()
            };
            let mut body = json!({"body": calls::body(&new.doc)});
            match (new.parent, page.kind) {
                (Some(parent), _) => body["parentCommentId"] = parent.to_string().into(),
                (None, Kind::Blog) => body["blogPostId"] = page.id.to_string().into(),
                (None, _) => body["pageId"] = page.id.to_string().into(),
            }
            if let Some(on) = &new.on {
                let found = on.find(&text.doc);
                let Some(found) = found.filter(|it| refused.as_ref() != Some(it)) else {
                    return Ok(refuse(Why::WordsGone));
                };
                body["inlineCommentProperties"] = json!({
                    "textSelection": on.words,
                    "textSelectionMatchCount": found.count,
                    "textSelectionMatchIndex": found.index,
                });
                refused = Some(found);
            }
            let list = self.list_of(&new)?;
            before.sent = true;
            if !self.store.start_comment(&edit, &before, self.now())? {
                // It got another text just now, so this looks again.
                return Ok(Next::Later(Duration::from_secs(1)));
            }
            let halt = match self.write(&edit, Method::POST, &format!("{V2}/{list}"), &body) {
                Ok(Some(answer)) => {
                    let id = id_in(&answer["id"]);
                    let id =
                        id.ok_or_else(|| Asked::Unexpected("a new comment without an id".into()))?;
                    self.store.comment_is_made(&edit, id)?;
                    return Ok(Next::Done);
                }
                Ok(None) => return Ok(Next::Dropped),
                Err(halt) => halt,
            };
            let can_arrive = self
                .store
                .edit(edit.id)?
                .is_some_and(|it| it.may_have_arrived);
            if !can_arrive {
                before.sent = false;
                self.store.set_comment_progress(edit.id, &before)?;
            }
            match halt {
                // Someone can have changed the page just now, so the words are counted again.
                Halt::Asked(Asked::Refused {
                    status: 400,
                    messages,
                }) if new.on.is_some() && is_about_words(&messages) => {}
                Halt::Asked(Asked::Gone) => {
                    let parent = match new.parent {
                        Some(parent) => self.comment_now(parent)?.map(drop),
                        None => Some(()),
                    };
                    return Ok(refuse(match (parent, self.look_at(edit.content)?) {
                        (_, Place::Not(why)) => why,
                        (None, _) => Why::CommentGone,
                        (Some(()), _) => Why::NotAllowed,
                    }));
                }
                halt => return Err(halt),
            }
        }
        Ok(Next::Later(WAIT))
    }

    /// Where a new comment goes.
    fn list_of(&mut self, new: &New) -> Result<&'static str, Halt> {
        Ok(match new.parent {
            None => calls::BOTH[usize::from(new.on.is_some())],
            Some(parent) => {
                let found = self.find_comment(parent)?;
                found.map_or(calls::BOTH[0], |it| it.0)
            }
        })
    }

    /// What answers the same comment, or is on the same page without answering one.
    fn in_same_place(&mut self, page: &Content, new: &New) -> Result<Vec<Comment>, Halt> {
        let list = self.list_of(new)?;
        let (kind, page) = (page.kind, page.id);
        let found = self.ask(|client| match new.parent {
            Some(parent) => calls::children(client, list, parent),
            None => calls::first_ones(client, kind, page, list),
        });
        match found {
            // The request itself tells what is wrong.
            Err(Halt::Asked(Asked::Gone)) if new.parent.is_some() => Ok(Vec::new()),
            found => found,
        }
    }

    fn take_comment(
        &mut self,
        edit: &WikiEdit,
        before: &Progress,
        new: &New,
        there: &[Comment],
    ) -> Result<bool, Halt> {
        let me = self.way.site.account_id();
        let ours = made_by(&self.store.db, before, new, there, me, &HashSet::new())?;
        let ours = ours.map(|it| it.id);
        if let Some(id) = ours {
            self.store.comment_is_made(edit, id)?;
        }
        Ok(ours.is_some())
    }

    /// Sends a change of a comment as it is now. `None` when someone else was first.
    fn change_comment(
        &mut self,
        edit: &WikiEdit,
        now: &Comment,
        mut body: Value,
    ) -> Result<Option<Next>, Halt> {
        body["version"] = json!({"number": now.version.number + 1});
        let Some((list, _)) = self.find_comment(now.id)? else {
            return Ok(None);
        };
        match self.write(edit, Method::PUT, &format!("{V2}/{list}/{}", now.id), &body) {
            Ok(Some(_)) => Ok(Some(Next::Done)),
            Ok(None) => Ok(Some(Next::Dropped)),
            Err(Halt::Asked(Asked::Refused { status: 409, .. })) => Ok(None),
            Err(Halt::Asked(Asked::Gone)) => Ok(Some(refuse(match self.comment_now(now.id)? {
                Some(_) => Why::NotAllowed,
                None => Why::CommentGone,
            }))),
            Err(halt) => Err(halt),
        }
    }

    /// Has the copy get a comment that changed. Right after that, Confluence can still give the old
    /// one.
    fn take_changed(
        &mut self,
        edit: &WikiEdit,
        is_old: impl Fn(&Comment) -> bool,
    ) -> Result<Next, Halt> {
        let Some(now) = self.comment_of(edit)? else {
            return Ok(Next::Done);
        };
        if is_old(&now) && self.is_soon(edit) {
            return Ok(Next::Later(SOON));
        }
        self.put_comments(&[now])?;
        Ok(Next::Done)
    }
}

/// A comment that an edit can be about: one of Confluence, or one that waits.
struct Target {
    page: u64,
    parent: Option<u64>,
    by_me: bool,
    doc: Value,
    /// For one on words: whether it is resolved.
    resolved: Option<bool>,
    liked: Option<bool>,
    /// The edit that makes it.
    making: Option<WikiEdit>,
}

fn target(db: &Connection, id: u64, me: Option<&str>) -> Result<Option<(u64, Target)>, StoreError> {
    let id = real_id(db, id)?;
    if let Some(it) = crate::wiki::store::comment(db, id)? {
        let it = Target {
            page: it.page,
            parent: it.parent,
            by_me: it.by.is_some() && it.by.as_deref() == me,
            resolved: it.about.as_ref().map(|it| it.resolved),
            doc: it.doc,
            liked: it.liked,
            making: None,
        };
        return Ok(Some((id, it)));
    }
    let sql = "SELECT id FROM edit WHERE step = 'comment' AND about = ?1";
    let mut making = db.prepare_cached(sql)?;
    let making = making.query_row([id.to_string()], |row| row.get(0));
    let making = making.optional()?;
    let making = making.map(|it| rows::edit(db, it)).transpose()?.flatten();
    let Some(edit) = making else {
        return Ok(None);
    };
    let Some(new) = new_comment(db, &edit)? else {
        return Ok(None);
    };
    let it = Target {
        page: edit.content,
        parent: new.parent,
        by_me: true,
        resolved: new.on.is_some().then_some(false),
        doc: new.doc,
        liked: None,
        making: Some(edit),
    };
    Ok(Some((id, it)))
}

/// The edits about a comment that didn't go out yet, or are on their way.
fn edits_about(db: &Connection, page: u64, id: u64) -> Result<Vec<WikiEdit>, StoreError> {
    let mut all = Vec::new();
    for edit in beside(db, page)? {
        if edit.step != COMMENT_FILE && about_comment(db, &edit)? == id {
            all.push(edit);
        }
    }
    Ok(all)
}

fn replies_of(db: &Connection, page: u64, id: u64) -> Result<Vec<u64>, StoreError> {
    let mut all = crate::wiki::store::replies(db, page, id)?;
    for edit in beside(db, page)? {
        if new_comment(db, &edit)?.and_then(|it| it.parent) == Some(id) {
            all.push(about_comment(db, &edit)?);
        }
    }
    Ok(all)
}

/// Whether this person may comment there, as far as the copy knows.
fn may_comment(db: &Connection, page: u64) -> Result<bool, StoreError> {
    let Some(it) = read_content(db, page)? else {
        return Ok(false);
    };
    let may = |all: &Vec<String>| all.iter().any(|it| it == "create comment");
    // A new page is of this person.
    let may = is_new(it.id) || it.operations.as_ref().is_none_or(may);
    Ok(may && matches!(it.kind, Kind::Page | Kind::Blog))
}

impl Store {
    /// Whether this person may comment on a page or blog post, as far as the copy knows.
    pub fn may_comment(&self, page: u64) -> Result<bool, StoreError> {
        may_comment(&self.db, real_id(&self.db, page)?)
    }

    /// A new comment. `on` is for one on words: the text that this person sees, and what they
    /// selected in it, counted in [`letters`](crate::wiki::comments::letters). Gives its temporary
    /// id.
    pub fn add_comment(
        &mut self,
        page: u64,
        doc: &Value,
        on: Option<(&Value, Range<usize>)>,
        now: DateTime<Utc>,
    ) -> Result<Result<u64, NotNow>, StoreError> {
        let on = match on.map(|(text, range)| Words::select(text, range)) {
            Some(None) => return Ok(Err(NotNow::NoWords)),
            on => on.flatten(),
        };
        let new = New {
            parent: None,
            on,
            doc: doc.clone(),
        };
        self.make_comment(page, new, now)
    }

    /// Answers a comment, also one that waits itself.
    pub fn reply(
        &mut self,
        comment: u64,
        doc: &Value,
        now: DateTime<Utc>,
    ) -> Result<Result<u64, NotNow>, StoreError> {
        let Some((id, it)) = target(&self.db, comment, None)? else {
            return Ok(Err(NotNow::CommentGone));
        };
        let new = New {
            parent: Some(id),
            on: None,
            doc: doc.clone(),
        };
        self.make_comment(it.page, new, now)
    }

    fn make_comment(
        &mut self,
        page: u64,
        new: New,
        now: DateTime<Utc>,
    ) -> Result<Result<u64, NotNow>, StoreError> {
        let half = self.sends.take();
        if is_empty(&new.doc) {
            return Ok(Err(NotNow::NoText));
        }
        let change = self.change()?;
        let page = real_id(&change, page)?;
        if !may_comment(&change, page)? {
            return Ok(Err(NotNow::NoComments));
        }
        let id = new_id();
        let data = serde_json::to_value(&new).map_err(|_| StoreError::Damaged)?;
        rows::insert(&change, page, (COMMENT, &id.to_string()), &data, now)?;
        send_pictures(&change, page, now)?;
        if let Some(half) = half {
            forget_half(&change, page, &half)?;
        }
        change.commit()?;
        Ok(Ok(id))
    }

    /// Changes the text of a comment of this person. In a conflict this is the answer: it goes over
    /// theirs, which is `theirs` in the data of the edit.
    pub fn edit_comment(
        &mut self,
        comment: u64,
        doc: &Value,
        me: &str,
        now: DateTime<Utc>,
    ) -> Result<Result<(), NotNow>, StoreError> {
        let half = self.sends.take();
        if is_empty(doc) {
            return Ok(Err(NotNow::NoText));
        }
        let change = self.change()?;
        let Some((id, it)) = target(&change, comment, Some(me))? else {
            return Ok(Err(NotNow::CommentGone));
        };
        if !it.by_me {
            return Ok(Err(NotNow::NotYours));
        }
        let making = it.making.filter(WikiEdit::is_here);
        let can_be_there = match &making {
            Some(making) => is_sent(&change, making)?,
            None => false,
        };
        if let Some(making) = making.as_ref().filter(|_| can_be_there) {
            // First it has to be found, with the text that it had.
            rows::set_state(&change, making.id, &WikiState::Waiting)?;
        }
        if let Some(mut making) = making.filter(|_| !can_be_there) {
            // What was still to change of it is in there too.
            fold(&change, &making)?;
            making.data["doc"] = doc.clone();
            rows::set_data(&change, making.id, &making.data)?;
            // Another text doesn't bring the words back.
            if making.state != WikiState::Refused(Why::WordsGone) {
                rows::set_state(&change, making.id, &WikiState::Waiting)?;
            }
        } else {
            let (mut from, mut maybe) = (it.doc, Vec::new());
            let mut has_from = false;
            for old in edits_about(&change, it.page, id)? {
                if old.step != EDIT_COMMENT {
                    continue;
                }
                if !old.is_here() {
                    from = old.data["doc"].clone();
                    continue;
                }
                // The later ones were made on top of the first.
                if !std::mem::replace(&mut has_from, true) {
                    let theirs = old.data.get("theirs").or_else(|| old.data.get("from"));
                    from = theirs.cloned().unwrap_or(from);
                }
                maybe.extend(could_be(&old));
                rows::remove(&change, old.id)?;
            }
            if !same(&from, doc) {
                let data = json!({"from": from, "maybe": maybe, "doc": doc});
                rows::insert(
                    &change,
                    it.page,
                    (EDIT_COMMENT, &id.to_string()),
                    &data,
                    now,
                )?;
            }
        }
        send_pictures(&change, it.page, now)?;
        if let Some(half) = half {
            forget_half(&change, it.page, &half)?;
        }
        change.commit()?;
        Ok(Ok(()))
    }

    /// Resolves a comment on words, or reopens it.
    pub fn resolve(
        &mut self,
        comment: u64,
        to: bool,
        now: DateTime<Utc>,
    ) -> Result<Result<(), NotNow>, StoreError> {
        let change = self.change()?;
        let Some((id, it)) = target(&change, comment, None)? else {
            return Ok(Err(NotNow::CommentGone));
        };
        let Some(mut is) = it.resolved else {
            return Ok(Err(NotNow::NoWords));
        };
        if !may_comment(&change, it.page)? {
            return Ok(Err(NotNow::NoComments));
        }
        for old in edits_about(&change, it.page, id)? {
            match old.step == RESOLVE {
                true if old.is_here() => rows::remove(&change, old.id)?,
                true => is = old.data["to"] == true,
                false => {}
            }
        }
        if is != to {
            let data = json!({"to": to});
            rows::insert(&change, it.page, (RESOLVE, &id.to_string()), &data, now)?;
        }
        change.commit()?;
        Ok(Ok(()))
    }

    /// Likes a comment, or takes that back.
    pub fn like_comment(
        &mut self,
        comment: u64,
        to: bool,
        now: DateTime<Utc>,
    ) -> Result<Result<(), NotNow>, StoreError> {
        let change = self.change()?;
        let Some((id, it)) = target(&change, comment, None)? else {
            return Ok(Err(NotNow::CommentGone));
        };
        // Nobody else can have liked one that waits.
        let mut is = it.liked.or(it.making.is_some().then_some(false));
        for old in edits_about(&change, it.page, id)? {
            match old.step == LIKE_COMMENT {
                true if old.is_here() => rows::remove(&change, old.id)?,
                true => is = Some(old.is_on()),
                false => {}
            }
        }
        if is != Some(to) {
            let data = json!({"to": to});
            rows::insert(
                &change,
                it.page,
                (LIKE_COMMENT, &id.to_string()),
                &data,
                now,
            )?;
        }
        change.commit()?;
        Ok(Ok(()))
    }

    /// Whether this person may delete a comment, as far as the copy knows. To ask before the
    /// question whether they are sure.
    pub fn may_delete_comment(
        &self,
        comment: u64,
        me: &str,
    ) -> Result<Result<(), NotNow>, StoreError> {
        let Some((id, it)) = target(&self.db, comment, Some(me))? else {
            return Ok(Err(NotNow::CommentGone));
        };
        let has_replies = !replies_of(&self.db, it.page, id)?.is_empty();
        if it.by_me && !has_replies {
            return Ok(Ok(()));
        }
        Ok(match administers(&self.db, it.page)? {
            Some(true) => Ok(()),
            None => Err(NotNow::NotKnown),
            Some(false) if it.by_me => Err(NotNow::HasReplies),
            Some(false) => Err(NotNow::NotYours),
        })
    }

    /// Deletes a comment. Its replies stay, as comments of their own.
    pub fn delete_comment(
        &mut self,
        comment: u64,
        me: &str,
        now: DateTime<Utc>,
    ) -> Result<Result<(), NotNow>, StoreError> {
        if let Err(why) = self.may_delete_comment(comment, me)? {
            return Ok(Err(why));
        }
        let change = self.change()?;
        let Some((id, it)) = target(&change, comment, Some(me))? else {
            return Ok(Err(NotNow::CommentGone));
        };
        if let Some(making) = it.making.filter(WikiEdit::is_here) {
            if !is_sent(&change, &making)? {
                let done = take_back(&change, &making)?;
                if done.is_ok() {
                    change.commit()?;
                }
                return Ok(done);
            }
            // First it has to be found.
            rows::set_state(&change, making.id, &WikiState::Waiting)?;
        }
        let mut goes = false;
        for old in edits_about(&change, it.page, id)? {
            match &*old.step {
                COMMENT => {}
                _ if old.is_here() => rows::remove(&change, old.id)?,
                step => goes |= step == DELETE_COMMENT,
            }
        }
        if !goes {
            let data = json!({"replies": replies_of(&change, it.page, id)?});
            rows::insert(
                &change,
                it.page,
                (DELETE_COMMENT, &id.to_string()),
                &data,
                now,
            )?;
        }
        send_pictures(&change, it.page, now)?;
        change.commit()?;
        Ok(Ok(()))
    }

    /// Puts a comment whose words are gone below the page, with those words as a quote. Only after
    /// asking. See [`Why::WordsGone`].
    pub fn put_below(&mut self, edit: i64) -> Result<Result<(), NotNow>, StoreError> {
        let change = self.change()?;
        let Some(edit) = rows::edit(&change, edit)? else {
            return Ok(Err(NotNow::CommentGone));
        };
        if !edit.is_here() || is_sent(&change, &edit)? {
            return Ok(Err(NotNow::OnItsWay));
        }
        let edit = fold(&change, &edit)?;
        let Some(mut new) = new_comment(&change, &edit)? else {
            return Ok(Err(NotNow::CommentGone));
        };
        if let Some(on) = new.on.take() {
            let words =
                json!({"type": "paragraph", "content": [{"type": "text", "text": on.words}]});
            let quote = json!({"type": "blockquote", "content": [words]});
            if let Some(blocks) = new.doc["content"].as_array_mut() {
                blocks.insert(0, quote);
            }
            let data = serde_json::to_value(&new).map_err(|_| StoreError::Damaged)?;
            rows::set_data(&change, edit.id, &data)?;
        }
        rows::set_state(&change, edit.id, &WikiState::Waiting)?;
        change.commit()?;
        Ok(Ok(()))
    }

    /// `None` when the copy doesn't know yet.
    fn is_administrator(&self, page: u64) -> Result<Option<bool>, StoreError> {
        administers(&self.db, page)
    }

    /// Whether a comment, or the one that its thread starts with, is on words.
    fn is_on_words(&self, id: u64) -> Result<bool, StoreError> {
        let mut next = Some(id);
        for _ in 0..100 {
            let Some((_, it)) = next
                .map(|id| target(&self.db, id, None))
                .transpose()?
                .flatten()
            else {
                break;
            };
            if it.resolved.is_some() {
                return Ok(true);
            }
            next = it.parent;
        }
        Ok(false)
    }

    /// Stores that the request goes out now. `false` when the comment isn't what was read any more.
    fn start_comment(
        &mut self,
        edit: &WikiEdit,
        new: &Progress,
        now: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let change = self.change()?;
        let stored = rows::edit(&change, edit.id)?;
        let id = about_comment(&change, edit)?;
        let all = edits_about(&change, edit.content, id)?;
        let is_deleted = all.iter().any(|it| it.step == DELETE_COMMENT);
        if is_deleted || stored.is_none_or(|it| it.data != edit.data) {
            return Ok(false);
        }
        rows::set_progress(&change, edit.id, new)?;
        rows::trying(&change, edit.id, now)?;
        change.commit()?;
        Ok(true)
    }

    /// A comment surely isn't in Confluence, so what this person did with it since it went out is
    /// about what goes now. `None` when they deleted it.
    fn settle_comment(&mut self, edit: &WikiEdit) -> Result<Option<WikiEdit>, StoreError> {
        if self.drop_deleted(edit)? {
            return Ok(None);
        }
        let change = self.change()?;
        rows::never_arrived(&change, edit.id)?;
        let edit = fold(&change, edit)?;
        let edit = rows::edit(&change, edit.id)?;
        change.commit()?;
        Ok(edit)
    }

    /// Takes a comment that Confluence refused away, when this person deleted it since it went out.
    /// One that can be there stays, or nobody would delete that.
    fn drop_unwanted(&mut self, edit: &WikiEdit) -> Result<bool, StoreError> {
        match is_sent(&self.db, edit)? {
            true => Ok(false),
            false => self.drop_deleted(edit),
        }
    }

    /// Takes a comment that isn't in Confluence away, when this person deleted it.
    fn drop_deleted(&mut self, edit: &WikiEdit) -> Result<bool, StoreError> {
        let change = self.change()?;
        let id = about_comment(&change, edit)?;
        let all = edits_about(&change, edit.content, id)?;
        if !all.iter().any(|it| it.step == DELETE_COMMENT) {
            return Ok(false);
        }
        for it in all {
            rows::remove(&change, it.id)?;
        }
        send_pictures(&change, edit.content, edit.made)?;
        change.commit()?;
        Ok(true)
    }

    /// Lets a change of a text take the place of an earlier one that someone had to look at. `None`
    /// when it isn't there any more.
    fn supersede(&mut self, edit: &WikiEdit) -> Result<Option<WikiEdit>, StoreError> {
        let change = self.change()?;
        let id = about_comment(&change, edit)?;
        for old in edits_about(&change, edit.content, id)? {
            if old.step == EDIT_COMMENT && old.id < edit.id && old.is_here() {
                pass_on(&change, &old)?;
                rows::remove(&change, old.id)?;
            }
        }
        let edit = rows::edit(&change, edit.id)?;
        change.commit()?;
        Ok(edit)
    }

    /// Takes a comment that was deleted out of the copy, with what still was to change of it.
    fn comment_is_gone(&mut self, edit: &WikiEdit) -> Result<u64, StoreError> {
        let change = self.change()?;
        let id = about_comment(&change, edit)?;
        for it in edits_about(&change, edit.content, id)? {
            if it.id != edit.id {
                rows::remove(&change, it.id)?;
            }
        }
        send_pictures(&change, edit.content, edit.made)?;
        change.commit()?;
        self.remove_comments(&[id])?;
        Ok(id)
    }

    fn set_comment_progress(&mut self, id: i64, new: &Progress) -> Result<(), StoreError> {
        rows::set_progress(&self.db, id, new)
    }

    /// Confluence made it, so from here on everything here is about its real id.
    fn comment_is_made(&mut self, edit: &WikiEdit, id: u64) -> Result<(), StoreError> {
        let change = self.change()?;
        let mut now: Progress = progress(&change, edit.id)?.unwrap_or_default();
        now.made = Some(id);
        rows::set_progress(&change, edit.id, &now)?;
        rows::comment_is_made(&change, &edit.about, id)?;
        Ok(change.commit()?)
    }
}

fn administers(db: &Connection, page: u64) -> Result<Option<bool>, StoreError> {
    let space = read_content(db, page)?.map(|it| it.space);
    let space = space.map(|it| read_space(db, it)).transpose()?.flatten();
    let may = space.and_then(|it| it.operations);
    Ok(may.map(|all| all.iter().any(|it| it == "administer")))
}

/// Whether a request for this new comment can have arrived.
fn is_sent(db: &Connection, edit: &WikiEdit) -> Result<bool, StoreError> {
    let progress: Option<Progress> = progress(db, edit.id)?;
    Ok(progress.is_some_and(|it| it.sent))
}

/// Gives a new comment that isn't in Confluence the text of the changes that wait behind it.
fn fold(change: &Transaction, making: &WikiEdit) -> Result<WikiEdit, StoreError> {
    let mut making = making.clone();
    let id = about_comment(change, &making)?;
    for it in edits_about(change, making.content, id)? {
        if it.step != EDIT_COMMENT {
            continue;
        }
        if let Some(doc) = it.data.get("doc") {
            making.data["doc"] = doc.clone();
            rows::set_data(change, making.id, &making.data)?;
        }
        rows::remove(change, it.id)?;
    }
    Ok(making)
}

/// The texts that Confluence can have because of a change that someone had to look at: its answer
/// can have been lost.
fn could_be(edit: &WikiEdit) -> Vec<Value> {
    let earlier = edit.data["maybe"].as_array().cloned().unwrap_or_default();
    let own = edit.data.get("doc").cloned();
    earlier.into_iter().chain(own).collect()
}

/// Whether a comment still has the text that this change was made on.
fn is_from(edit: &WikiEdit, doc: &Value) -> bool {
    let maybe = edit.data["maybe"].as_array().into_iter().flatten();
    let mut all = maybe.chain([&edit.data["from"]]);
    all.any(|it| same(it, doc))
}

/// A change of a text goes away, so the next one of that comment starts from what this one did.
fn pass_on(change: &Transaction, edit: &WikiEdit) -> Result<(), StoreError> {
    let id = about_comment(change, edit)?;
    let all = edits_about(change, edit.content, id)?;
    let next = all
        .into_iter()
        .find(|it| it.step == EDIT_COMMENT && it.id > edit.id);
    if let (Some(mut next), Some(from)) = (next, edit.data.get("from")) {
        next.data["from"] = from.clone();
        let mut maybe = could_be(edit);
        maybe.extend(next.data["maybe"].as_array().cloned().unwrap_or_default());
        next.data["maybe"] = maybe.into();
        rows::set_data(change, next.id, &next.data)?;
    }
    Ok(())
}

/// Who lets a comment go after all lets its pictures go too, which stopped for the same reason.
pub(super) fn retry_pictures(change: &Transaction, edit: &WikiEdit) -> Result<(), StoreError> {
    let marks = marks_of(&edit.data["doc"]);
    for it in rows::all_of(change, edit.content)? {
        let is_picture = [FILE, COMMENT_FILE].contains(&&*it.step) && marks.contains(&it.about);
        if is_picture && it.state == edit.state {
            rows::set_state(change, it.id, &WikiState::Waiting)?;
        }
    }
    Ok(())
}

/// Takes back an edit that stands beside the queue of its page. A new comment that can have arrived
/// comes in with the changes when it did, so to be rid of it a screen offers
/// [`Store::delete_comment`].
pub(super) fn take_back(
    change: &Transaction,
    edit: &WikiEdit,
) -> Result<Result<(), NotNow>, StoreError> {
    if [COMMENT_FILE, PAGE_FILE].contains(&&*edit.step) {
        files::take_back(change, edit)?;
    }
    if edit.step == EDIT_COMMENT {
        pass_on(change, edit)?;
    }
    if edit.step == COMMENT {
        let id = about_comment(change, edit)?;
        if !replies_of(change, edit.content, id)?.is_empty() {
            return Ok(Err(NotNow::HasReplies));
        }
        for it in edits_about(change, edit.content, id)? {
            rows::remove(change, it.id)?;
        }
    }
    rows::remove(change, edit.id)?;
    send_pictures(change, edit.content, edit.made)?;
    Ok(Ok(()))
}
