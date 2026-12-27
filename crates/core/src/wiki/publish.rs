//! Publishing: a row of stored states, each written before its request. So a restart, a lost answer
//! and a normal answer go the same way.
//!
//! It looks at what the site has, asks when someone has changes in the browser, sends, finds out
//! which version that made, and tidies up. What is written on what is a matter of
//! [`layers`](super::layers).

mod store;
#[cfg(test)]
mod tests;

use std::{
    collections::{HashSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    time::Duration,
};

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use ureq::http::Method;

pub use self::store::{BrowserAnswer, BrowserChanges};
pub(super) use self::store::{
    cancel, fetched_for, mark_conflict, publish, sent_as_first, start_first,
};
use super::{
    Asked, Content, PageStatus, Text, Version,
    calls::{
        V1, comments, pages,
        pages::{draft_body, save_body},
        states,
    },
    compare::has_changes,
    edits::{Arrived, Next, Step, Why, WikiEdit, WikiState, is_made_of, refuse},
    layers::Answer,
    merge::{
        Choice, Place, is_still,
        marks::{comments as marks_in, deadline, with_comments},
        merge, old_blocks,
    },
    sync::{Halt, WikiEvent, WikiSyncer},
};
use crate::adf::same;

/// How often someone else can be first before it waits for a while.
const AGAIN: usize = 5;
const WAIT: Duration = Duration::from_secs(30);
/// For what Confluence still shows as it was right after a change.
const SOON: Duration = Duration::from_secs(3);
/// How long an answer about the browser is also about what the same person types there.
const ANSWER_HOLDS: TimeDelta = TimeDelta::minutes(10);
/// A live doc merges, so the version can be a later one.
const LATER_VERSIONS: usize = 10;
/// How often tidying up can fail before the page is right enough. It holds up the next edit.
const MOST_TIDYING: u32 = 5;

/// What a publish remembers.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Progress {
    browser: Option<Browser>,
    sent: Option<Sent>,
    made: Option<Made>,
    /// For a live doc: what didn't arrive the last time.
    missing: Option<u64>,
    /// For an owner: it arrived, and tidying up has its own tries.
    #[serde(default)]
    is_tidying: bool,
}

/// What someone has in the browser and didn't publish.
#[derive(Clone, Serialize, Deserialize)]
struct Browser {
    text: Text,
    by: Option<String>,
    /// The blocks that an earlier version has too, by their place.
    old: Vec<usize>,
    is_title_old: bool,
    answered: Option<DateTime<Utc>>,
}

/// A request that went out or goes out now. Until its answer nothing moves below this publish.
#[derive(Clone, Serialize, Deserialize)]
struct Sent {
    fetched: Text,
    text: Text,
    /// Never published before.
    is_first: bool,
    is_live: bool,
    /// The version of the answer.
    answer: Option<Version>,
    /// Of a draft, which has it apart from the page.
    #[serde(default)]
    status: Option<PageStatus>,
}

/// Confluence has it. What is left is tidying up.
#[derive(Clone, Serialize, Deserialize)]
struct Made {
    text: Text,
    /// What it was based on, with the comments of that moment. `None` for a first publish.
    on: Option<Text>,
    /// What the draft had, to be sent again.
    #[serde(default)]
    status: Option<PageStatus>,
}

pub(super) struct Publish;

fn is_same(a: &Text, b: &Text) -> bool {
    a.title == b.title && same(&a.doc, &b.doc)
}

/// Whether nothing of it can have been done.
pub(super) fn is_refusal(halt: &Halt) -> bool {
    matches!(
        halt,
        Halt::Asked(Asked::Gone | Asked::NotAllowed | Asked::Refused { .. })
    )
}

fn gives_up(tidying: &WikiEdit) -> bool {
    tidying.tries >= MOST_TIDYING
}

fn is_conflict(halt: &Halt) -> bool {
    matches!(halt, Halt::Asked(Asked::Refused { status: 409, .. }))
}

impl Step for Publish {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let mut edit = edit.clone();
        for _ in 0..AGAIN {
            if let Some(next) = to.publish_once(&edit)? {
                return Ok(next);
            }
            let Some(now) = to.store.edit(edit.id)? else {
                return Ok(Next::Dropped);
            };
            if let WikiState::Refused(_) = now.state {
                return Ok(Next::Stop(now.state));
            }
            // Whatever went out before is settled.
            edit = WikiEdit {
                may_have_arrived: false,
                ..now
            };
        }
        Ok(Next::Later(WAIT))
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let progress = to.store.publishing(edit.id)?;
        if progress.made.is_some() {
            return Ok(Arrived::Yes);
        }
        let Some(sent) = progress.sent else {
            return Ok(Arrived::No);
        };
        to.look_for(edit, sent)
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        match to.tidy_up(edit) {
            // The text is there, so this is no reason to bother anyone.
            Err(halt) if is_refusal(&halt) && !is_conflict(&halt) => to.leave_browser(edit),
            Err(Halt::Asked(Asked::Offline | Asked::Unexpected(_))) if gives_up(edit) => {
                to.check_sign_in()?;
                to.leave_browser(edit)
            }
            done => done,
        }
    }

    fn holds_comments(&self) -> bool {
        false
    }
}

impl WikiSyncer {
    /// `None` when someone else was first, so it has to look again.
    fn publish_once(&mut self, edit: &WikiEdit) -> Result<Option<Next>, Halt> {
        let id = edit.content;
        let (page, text) = match self.look_anywhere(id)? {
            None => return Ok(Some(refuse(Why::Gone))),
            Some((page, _)) if page.status == super::Life::Trashed => {
                if edit.data["restore"] != true {
                    self.store.forget_sent(edit.id)?;
                    return Ok(Some(refuse(Why::Trashed)));
                }
                return self.restore(edit, &page);
            }
            Some((page, text)) => (page, text),
        };
        if edit.data["restore"] == true {
            // It is back, and that was asked for once.
            self.store.is_restored(edit.id)?;
        }
        if page.status == super::Life::Draft
            && let Some(below) = edit.data["below"].as_u64()
            && page.parent != Some(below)
        {
            return self.move_draft(&page, below);
        }
        let unreadable = || Asked::Unexpected("a page without a text that Jirst can read".into());
        let text = text.ok_or_else(unreadable)?;

        // Without an answer to the last request, the same goes out again.
        let progress = self.store.publishing(edit.id)?;
        if let Some(sent) = progress.sent {
            return self.send_text(edit, &page, sent);
        }

        let stored = self.store.text(id)?.and_then(|it| it.version);
        if stored.map(|it| it.at) > text.version.map(|it| it.at) {
            return Ok(Some(Next::Later(SOON)));
        }
        self.put(std::slice::from_ref(&page))?;
        self.take_texts(&[(id, text)])?;
        let Some(ready) = self.store.ready(edit.id)? else {
            return Ok(Some(Next::Dropped));
        };
        let Some((fetched, mine)) = ready else {
            return Ok(Some(Next::Stop(WikiState::Conflict)));
        };
        let is_first = page.status == super::Life::Draft;
        if !page.live && !is_first && self.is_asked(edit, &page, &fetched)? {
            return Ok(Some(Next::Stop(WikiState::Asks)));
        }
        if !is_first && is_same(&fetched, &mine) {
            // Someone else made the same change.
            let sent = Sent {
                text: mine,
                is_first,
                is_live: page.live,
                answer: fetched.version,
                status: None,
                fetched: fetched.clone(),
            };
            if !self
                .store
                .start_sending(edit.id, &page, &sent, self.now())?
            {
                return Ok(None);
            }
            self.made(edit, &sent, &fetched, Answer::Came)?;
            return Ok(Some(Next::Done));
        }
        let status = match is_first {
            true => self.store.content(id)?.and_then(|it| it.extras?.status),
            false => None,
        };
        let sent = Sent {
            fetched,
            text: mine,
            is_first,
            is_live: page.live,
            answer: None,
            status,
        };
        if !self
            .store
            .start_sending(edit.id, &page, &sent, self.now())?
        {
            return Ok(None);
        }
        self.send_text(edit, &page, sent)
    }

    /// Its text may only be public at the place that this person chose.
    fn move_draft(&mut self, page: &Content, below: u64) -> Result<Option<Next>, Halt> {
        let path = format!("{V1}/content/{}/move/append/{below}", page.id);
        match self.write_as_often(|client| client.change(Method::PUT, &path, None)) {
            Ok(_) => Ok(None),
            Err((Halt::Asked(Asked::Gone), _)) => {
                self.check_sign_in()?;
                Ok(Some(refuse(Why::NoPlace)))
            }
            Err((Halt::Asked(Asked::NotAllowed), _)) => Ok(Some(refuse(Why::NotHere))),
            Err((halt, _)) => Err(halt),
        }
    }

    fn send_text(
        &mut self,
        edit: &WikiEdit,
        page: &Content,
        mut sent: Sent,
    ) -> Result<Option<Next>, Halt> {
        // It was stored for this request.
        let number = match (sent.is_first, sent.fetched.version) {
            (true, _) | (_, None) => 1,
            (false, Some(from)) => from.number + 1,
        };
        let message = edit.data["message"].as_str().unwrap_or_default();
        let body = save_body(page, &sent.text.title, &sent.text.doc, number, message);
        let path = place(page)?;
        let answer = match self.write(edit, Method::PUT, &path, &body) {
            Ok(Some(answer)) => answer,
            Ok(None) => return Ok(Some(Next::Dropped)),
            // The first request can have arrived late.
            Err(halt) if is_conflict(&halt) && edit.may_have_arrived => {
                return Ok(match self.look_for(edit, sent)? {
                    Arrived::Yes => Some(Next::Done),
                    Arrived::NotYet => Some(Next::Later(SOON)),
                    _ => None,
                });
            }
            Err(halt) => {
                if is_refusal(&halt) {
                    self.store.forget_sent(edit.id)?;
                }
                return match is_conflict(&halt) {
                    true => Ok(None),
                    false => self.maybe_title(page, &sent.text.title, halt).map(Some),
                };
            }
        };
        let unreadable = || Asked::Unexpected("a saved page without a version".into());
        let version = super::calls::version_in(&answer["version"]).ok_or_else(unreadable)?;
        sent.answer = Some(version);
        self.store.answered(edit.id, version)?;
        Ok(match self.look_for(edit, sent)? {
            Arrived::Yes => Some(Next::Done),
            Arrived::NotYet => Some(Next::Later(SOON)),
            _ => None,
        })
    }

    /// Looks for the version that a request made, and takes it when it's there.
    fn look_for(&mut self, edit: &WikiEdit, sent: Sent) -> Result<Arrived, Halt> {
        let Some((page, now)) = self.look_anywhere(edit.content)? else {
            self.store.forget_sent(edit.id)?;
            return Ok(Arrived::No);
        };
        let (id, kind) = (page.id, page.kind);
        if let Some(version) = sent.answer {
            let made = self.ask(|client| pages::text_at(client, kind, id, version))?;
            let Some(made) = made else {
                // Someone can have deleted that version already. Then the next one tells.
                let is_old = page.version.is_some_and(|it| it.at > version.at);
                return match (is_old, now) {
                    (true, Some(now)) => self.take_made(edit, &sent, &now, Answer::Lost),
                    _ => Ok(Arrived::NotYet),
                };
            };
            return self.take_made(edit, &sent, &made, Answer::Came);
        }
        if page.status == super::Life::Trashed {
            // Sending it again would bring the page back.
            self.store.forget_sent(edit.id)?;
            return Ok(Arrived::No);
        }
        if sent.is_first && page.status == super::Life::Draft {
            return Ok(Arrived::NotYet);
        }
        let from = sent.fetched.version.map(|it| it.at).unwrap_or_default();
        let newer = self.ask(|client| pages::versions_after(client, kind, id, from))?;
        if newer.is_empty() {
            return Ok(Arrived::NotYet);
        }
        let me = self.way.site.account_id().to_string();
        let most = if sent.is_live { LATER_VERSIONS } else { 1 };
        for made in newer.iter().take(most) {
            if made.by.as_deref() != Some(&me) {
                continue;
            }
            let version = made.version;
            let Some(made) = self.ask(|client| pages::text_at(client, kind, id, version))? else {
                return Ok(Arrived::NotYet);
            };
            let is_it = match sent.is_live {
                true => left_out(&sent, &made).is_none(),
                false => is_made_of(&sent.text, &made),
            };
            if is_it {
                return self.take_made(edit, &sent, &made, Answer::Lost);
            }
        }
        // Another version came after the fetched one, so this request can't arrive any more.
        self.store.forget_sent(edit.id)?;
        Ok(Arrived::No)
    }

    /// Has the layers hear that `made` is what became of `sent`.
    fn take_made(
        &mut self,
        edit: &WikiEdit,
        sent: &Sent,
        made: &Text,
        answer: Answer,
    ) -> Result<Arrived, Halt> {
        if !sent.is_live {
            self.made(edit, sent, made, answer)?;
            return Ok(Arrived::Yes);
        }
        let Some(missing) = left_out(sent, made) else {
            self.made(edit, sent, made, Answer::Live)?;
            return Ok(Arrived::Yes);
        };
        // The words of others can be in it, so what isn't there only goes out again.
        let is_twice = self.store.publishing(edit.id)?.missing == Some(missing);
        self.store.not_whole(edit.id, missing)?;
        self.take_texts(&[(edit.content, made.clone())])?;
        if is_twice {
            let state = WikiState::Refused(Why::LeftOut);
            self.store.stop_edit(edit.id, &state)?;
        }
        Ok(Arrived::No)
    }

    fn made(
        &mut self,
        edit: &WikiEdit,
        sent: &Sent,
        made: &Text,
        answer: Answer,
    ) -> Result<(), Halt> {
        let followed = self.store.arrived(edit.id, sent, made, answer)?;
        self.tell_lost(edit.content, &followed);
        self.way.tell(WikiEvent::Changed(vec![edit.content]));
        Ok(())
    }

    /// Whether someone has changes in the browser that this person has to decide about.
    fn is_asked(&mut self, edit: &WikiEdit, page: &Content, fetched: &Text) -> Result<bool, Halt> {
        let (id, kind) = (page.id, page.kind);
        let found = self.ask(|client| pages::browser_draft(client, kind, id))?;
        let found = found.filter(|(text, _)| !is_same(text, fetched));
        let mut progress = self.store.publishing(edit.id)?;
        let Some((text, by)) = found else {
            if progress.browser.take().is_some() {
                self.store.set_publishing(edit.id, &progress)?;
            }
            return Ok(false);
        };
        if let Some(known) = &progress.browser
            && let Some(at) = known.answered
        {
            let is_theirs = known.by.is_some() && known.by == by;
            let holds = is_theirs && (self.now() - at).abs() < ANSWER_HOLDS;
            if holds || is_same(&known.text, &text) {
                return Ok(false);
            }
        }
        let now = fetched.version;
        let mut earlier = self.ask(|client| pages::old_texts(client, kind, id))?;
        earlier.retain(|it| it.version != now);
        if earlier.iter().any(|it| is_same(it, &text)) {
            // Someone opened the editor once, and changed nothing.
            return Ok(false);
        }
        let (old, is_title_old) = old_blocks(&text, &earlier);
        progress.browser = Some(Browser {
            text,
            by,
            old,
            is_title_old,
            answered: None,
        });
        self.store.set_publishing(edit.id, &progress)?;
        Ok(true)
    }

    /// Brings a page back from the trash, with the text that it had.
    fn restore(&mut self, edit: &WikiEdit, page: &Content) -> Result<Option<Next>, Halt> {
        self.store.forget_sent(edit.id)?;
        Ok(match self.bring_back(page.id)? {
            true => None,
            false => Some(refuse(Why::Trashed)),
        })
    }

    /// `false` when it has no text that Jirst can send along.
    pub(super) fn bring_back(&mut self, id: u64) -> Result<bool, Halt> {
        let Some((page, Some(text))) = self.look_anywhere(id)? else {
            return Ok(false);
        };
        let number = text.version.map_or(1, |it| it.number + 1);
        let body = save_body(&page, &text.title, &text.doc, number, "");
        self.write_again(Method::PUT, &place(&page)?, &body)
            .map_err(|(halt, _)| halt)?;
        Ok(true)
    }

    /// The first publish leaves the status of a draft behind.
    fn take_status_along(&mut self, edit: &WikiEdit, status: &PageStatus) -> Result<(), Halt> {
        let path = states::path(edit.content, false);
        let Err((halt, _)) = self.write_again(Method::PUT, &path, &states::body(status)) else {
            return Ok(());
        };
        let may_pass = is_conflict(&halt)
            || matches!(halt, Halt::Asked(Asked::Offline | Asked::Unexpected(_)));
        if may_pass && gives_up(edit) {
            self.check_sign_in()?;
        } else if may_pass || !is_refusal(&halt) {
            return Err(halt);
        }
        // The page is there, so the rest goes on without it.
        Ok(())
    }

    /// After the text arrived: comments that came in between get their place back, and old changes
    /// in the browser get the new text.
    fn tidy_up(&mut self, edit: &WikiEdit) -> Result<Next, Halt> {
        let progress = self.store.publishing(edit.id)?;
        let Some(made) = progress.made else {
            return Ok(Next::Done);
        };
        if let Some(status) = &made.status {
            self.take_status_along(edit, status)?;
        }
        if !self.put_comments_back(edit, &made)? {
            return Ok(Next::Later(WAIT));
        }
        self.refresh(edit.content)?;
        if let Some(browser) = progress.browser.filter(|it| it.answered.is_some()) {
            self.renew_browser(edit, &browser.text, &made)?;
        }
        Ok(Next::Done)
    }

    /// Tidying up stops halfway, so the old changes can still be there.
    fn leave_browser(&mut self, edit: &WikiEdit) -> Result<Next, Halt> {
        let browser = self.store.publishing(edit.id)?.browser;
        if browser.is_some_and(|it| it.answered.is_some()) {
            self.store.old_changes(edit.content)?;
        }
        Ok(Next::Done)
    }

    /// `false` when others keep being first.
    fn put_comments_back(&mut self, edit: &WikiEdit, made: &Made) -> Result<bool, Halt> {
        let id = edit.content;
        let Some((on, from)) = made.on.as_ref().and_then(|it| Some((it, it.version?))) else {
            return Ok(true);
        };
        let known = marks_in(&on.doc);
        for _ in 0..AGAIN {
            let Some((page, now)) = self.look_anywhere(id)? else {
                return Ok(true);
            };
            let kind = page.kind;
            let base = self.ask(|client| pages::text_at(client, kind, id, from))?;
            let (Some(base), Some(now), super::Life::Current) = (base, now, page.status) else {
                return Ok(true);
            };
            if now.version.map(|it| it.at) < made.text.version.map(|it| it.at) {
                // What comes back is still the version before.
                return Ok(false);
            }
            let there: HashSet<&str> = marks_in(&now.doc).into_iter().collect();
            let mut lost: HashSet<String> = marks_in(&base.doc)
                .into_iter()
                .filter(|it| !there.contains(it) && !known.contains(it))
                .map(String::from)
                .collect();
            if !lost.is_empty() {
                // The old version still has the place of one that someone deleted since.
                let all = self.ask(|client| comments::of_page(client, kind, id))?;
                let all = all.into_iter().filter_map(|it| it.about);
                let alive: HashSet<String> = all.map(|it| it.mark).collect();
                lost.retain(|it| alive.contains(it));
            }
            if lost.is_empty() {
                return Ok(true);
            }
            let comes = |id: &str| lost.contains(id);
            let doc = with_comments(&now.doc, &|_| true, Some(&base.doc), &comes, deadline());
            let placed: HashSet<&str> = marks_in(&doc).into_iter().collect();
            let mut gone: Vec<String> = lost
                .iter()
                .filter(|it| !placed.contains(&***it))
                .cloned()
                .collect();
            if gone.len() < lost.len() {
                let number = now.version.map_or(1, |it| it.number + 1);
                let body = save_body(&page, &now.title, &doc, number, "");
                match self.write_again(Method::PUT, &place(&page)?, &body) {
                    Ok(_) => {}
                    Err((halt, _)) if is_conflict(&halt) => continue,
                    Err((halt, _)) => {
                        let is_trouble =
                            matches!(halt, Halt::Asked(Asked::Offline | Asked::Unexpected(_)));
                        if !is_refusal(&halt) && !(is_trouble && gives_up(edit)) {
                            return Err(halt);
                        }
                        self.check_sign_in()?;
                        gone = lost.into_iter().collect();
                    }
                }
            }
            if !gone.is_empty() {
                self.way.tell(WikiEvent::CommentsLost(id, gone));
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// Otherwise "Update" in the browser would put the old text back.
    fn renew_browser(&mut self, edit: &WikiEdit, shown: &Text, made: &Made) -> Result<(), Halt> {
        let id = edit.content;
        let Some(page) = self.store.content(id)? else {
            return Ok(());
        };
        let kind = page.kind;
        let Some((now, _)) = self.ask(|client| pages::browser_draft(client, kind, id))? else {
            return Ok(());
        };
        let newest = self.store.text(id)?.unwrap_or_else(|| made.text.clone());
        if is_same(&now, &newest) {
            return Ok(());
        }
        let on = made.on.as_ref().unwrap_or(&made.text);
        if !is_still(&now, shown, &made.text, on) {
            return Ok(self.store.old_changes(id)?);
        }
        self.write_again(Method::PUT, &place(&page)?, &draft_body(&page, &newest))
            .map_err(|(halt, _)| halt)?;
        Ok(())
    }
}

fn place(page: &Content) -> Result<String, Asked> {
    pages::place(page.kind, page.id).map_err(|_| Asked::Unexpected("no text here".into()))
}

/// Something of what I changed that isn't in the answer of a live doc. `None` when all of it is
/// there, whatever others typed next to it.
fn left_out(sent: &Sent, made: &Text) -> Option<u64> {
    let mut merged = merge(&sent.fetched, &sent.text, made);
    // We both typed in the same line, and that can still have all of mine.
    for n in 0..merged.both.len() {
        let one = &merged.both[n];
        let lines = one
            .base
            .as_ref()
            .zip(one.mine.as_ref())
            .zip(one.theirs.as_ref());
        if one.place != Place::Title
            && lines.is_some_and(|((base, mine), made)| has_changes(base, mine, made))
        {
            merged.choose(n, Choice::Theirs);
        }
    }
    merged.both.retain(|it| it.choice.is_none());
    if merged.both.is_empty() && is_same(&merged.text(), made) {
        return None;
    }
    // A part of a text differs in the same way as long as the same thing is missing.
    let mut out = DefaultHasher::new();
    (merged.title != made.title)
        .then_some(&merged.title)
        .hash(&mut out);
    for change in super::compare::compare(&made.doc, &merged.doc) {
        use super::compare::Change;
        match change {
            Change::Same(_) => {}
            Change::Added(it) => (1, it.to_string()).hash(&mut out),
            Change::Removed(it) => (2, it.to_string()).hash(&mut out),
            Change::Changed { from, to, .. } => {
                (3, from.to_string(), to.to_string()).hash(&mut out);
            }
        }
    }
    Some(out.finish())
}
