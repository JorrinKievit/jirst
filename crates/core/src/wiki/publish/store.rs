//! What publishing does to the copy, each in one transaction.

use chrono::{DateTime, Utc};
use rusqlite::{Connection, Transaction};
use serde_json::json;

use super::{Made, Progress, Sent, is_same};
use crate::{
    edits::is_new,
    store::StoreError,
    wiki::{
        Content, Layer, LayerKind, Life, Store, Text, Version,
        edits::{Audience, CREATE, NotNow, PUBLISH, Remark, WikiEdit, WikiState, send_pictures},
        layers::{
            Answer, Followed, Refused, arrived, change_layers, editor, follow, kept, nothing,
            question, take_out,
        },
        merge::{Merge, take_along},
        store::{
            edits::{
                self as rows, beside, clear_remarks, edits_of, never_arrived, progress, put_remark,
                set_progress, set_state, trying, wake_below,
            },
            layers, put_layers, put_text, read_content, read_text, real_id,
        },
    },
};

/// What storing texts did.
#[derive(Default)]
pub(in crate::wiki) struct Taken {
    pub stored: Vec<u64>,
    pub followed: Vec<(u64, Followed)>,
    /// An edit is in conflict now, or isn't any more.
    pub changes_edits: bool,
}

/// What someone has in the browser and didn't publish.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct BrowserChanges {
    /// For "Look at them" and "Copy their text".
    pub text: Text,
    /// With what this person publishes. Each of its questions needs an answer to take them along.
    pub merge: Merge,
}

/// What to do with those.
pub enum BrowserAnswer<'a> {
    /// "Publish mine": theirs go.
    Mine,
    /// "Take them along", with an answer for each question of [`BrowserChanges::merge`].
    Take(&'a Merge),
}

/// The places of the publishes that wait, in the order of their edits.
fn publishes(all: &[Layer]) -> impl Iterator<Item = usize> {
    let all = all.iter().enumerate();
    all.filter(|(_, it)| it.kind == LayerKind::Publish)
        .map(|(at, _)| at)
}

/// The layer of an edit. `None` when that has arrived.
fn place_of(change: &Connection, edit: &WikiEdit) -> Result<Option<usize>, StoreError> {
    let mut edits = edits_of(change, edit.content)?;
    edits.retain(|it| it.step == PUBLISH);
    let all = layers(change, edit.content)?;
    let has_fewer = publishes(&all).count() < edits.len();
    let mut edits = edits.into_iter();
    let mut has_arrived = 0;
    let mut n = 0;
    for it in edits.by_ref() {
        let is_made = match it.is_unreadable() {
            true => has_fewer,
            false => progress::<Progress>(change, it.id)?.is_some_and(|it| it.made.is_some()),
        };
        if it.id == edit.id {
            if is_made {
                return Ok(None);
            }
            break;
        }
        has_arrived += usize::from(is_made);
        n += 1;
    }
    Ok(publishes(&all).nth(n - has_arrived))
}

/// The text that the first publish of a page is based on while its request is under way. Then
/// nothing may move below it, so this counts as what the site has.
pub(in crate::wiki) fn fetched_for(
    db: &Connection,
    content: u64,
) -> Result<Option<Text>, StoreError> {
    let content = real_id(db, content)?;
    let sql = "SELECT id FROM edit WHERE content = ?1 AND step = 'publish'
               AND progress IS NOT NULL ORDER BY id LIMIT 1";
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query([content as i64])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let progress: Option<Progress> = progress(db, row.get(0)?)?;
    Ok(progress.and_then(|it| it.sent).map(|it| it.fetched))
}

/// Takes the layer of a publish away, before its edit goes.
pub(in crate::wiki) fn cancel(
    change: &Transaction,
    edit: &WikiEdit,
) -> Result<Result<(), NotNow>, StoreError> {
    let Some(at) = place_of(change, edit)? else {
        return Ok(match edit.is_unreadable() {
            true => Ok(()),
            false => Err(NotNow::OnItsWay),
        });
    };
    let done = change_layers(change, edit.content, |all, site| {
        take_out(all, at)?;
        follow(all, site);
        Ok(())
    })?;
    Ok(done.map_err(|why| match why {
        Refused::SolveFirst => NotNow::SolveFirst,
        Refused::NotWaiting => NotNow::OnItsWay,
    }))
}

/// Has the publishes of a page say whether they are in conflict. `true` when one says something
/// else now.
pub(in crate::wiki) fn mark_conflict(
    change: &Transaction,
    content: u64,
) -> Result<bool, StoreError> {
    let edits = edits_of(change, content)?;
    let edits: Vec<_> = edits.iter().filter(|it| it.step == PUBLISH).collect();
    if edits.is_empty() {
        return Ok(false);
    }
    let place = change_layers(change, content, |all, site| {
        question(all, site).map(|it| it.0)
    })?;
    let mut has_changed = false;
    for edit in edits {
        let is_in_conflict = place.is_some() && place_of(change, edit)? == place;
        let state = match (&edit.state, is_in_conflict) {
            (WikiState::Waiting, true) if !edit.may_have_arrived => WikiState::Conflict,
            (WikiState::Conflict, false) => WikiState::Waiting,
            _ => continue,
        };
        set_state(change, edit.id, &state)?;
        has_changed = true;
    }
    Ok(has_changed)
}

impl Store {
    /// Publishes the draft of a page, with a comment for its version that can be empty. The draft
    /// has to have the letters of an open editor, see [`store`](crate::wiki::layers::store). It
    /// takes the place of an earlier publish when that is the last edit and didn't go out.
    pub fn publish(
        &mut self,
        content: u64,
        message: &str,
        now: DateTime<Utc>,
    ) -> Result<Result<i64, NotNow>, StoreError> {
        let change = self.change()?;
        let done = publish(&change, content, message, now)?;
        if done.is_ok() {
            change.commit()?;
        }
        Ok(done)
    }

    /// "Restore and publish", for one that was refused because its page is in the trash.
    pub fn restore_and_publish(&mut self, id: i64) -> Result<(), StoreError> {
        let Some(mut edit) = self.edit(id)? else {
            return Ok(());
        };
        edit.data["restore"] = true.into();
        self.set_edit_data(id, &edit.data)?;
        self.retry(id)
    }

    /// The question about the first text of this page that someone else changed too, whether it
    /// waits, is the draft or is open.
    pub fn conflict(&self, content: u64) -> Result<Option<Merge>, StoreError> {
        let all = layers(&self.db, content)?;
        let site = match fetched_for(&self.db, content)? {
            Some(fetched) => Some(fetched),
            None => read_text(&self.db, content)?,
        };
        Ok(question(&all, site.as_ref()).map(|it| it.1))
    }

    /// Solves that with an answer for each place. `None` when it is another question by now.
    pub fn solve(
        &mut self,
        content: u64,
        answered: &Merge,
    ) -> Result<Option<Followed>, StoreError> {
        let change = self.change()?;
        let out = change_layers(&change, content, |all, site| {
            crate::wiki::layers::answer(all, site, answered)
        })?;
        if out.is_some() {
            mark_conflict(&change, content)?;
            change.commit()?;
        }
        Ok(out)
    }

    /// What someone has in the browser, for an edit that asks about it.
    pub fn browser_changes(&self, id: i64) -> Result<Option<BrowserChanges>, StoreError> {
        let Some(edit) = self.edit(id)?.filter(|it| it.state == WikiState::Asks) else {
            return Ok(None);
        };
        browser_changes(&self.db, &edit)
    }

    /// Answers it, and lets the publish go. `false` when it is another question by now, or one of
    /// its places has no answer.
    pub fn answer_browser(
        &mut self,
        id: i64,
        answer: BrowserAnswer,
        now: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let change = self.change()?;
        let edit = rows::edit(&change, id)?.filter(|it| it.state == WikiState::Asks);
        let Some(edit) = edit else {
            return Ok(false);
        };
        if let BrowserAnswer::Take(answered) = answer {
            let Some(BrowserChanges { mut merge, .. }) = browser_changes(&change, &edit)? else {
                return Ok(false);
            };
            let is_same_question = merge.both.len() == answered.both.len()
                && merge
                    .both
                    .iter()
                    .zip(&answered.both)
                    .all(|(now, it)| now.asks_like(it));
            if !is_same_question || !answered.is_answered() {
                return Ok(false);
            }
            merge.answer_as(answered);
            let Some(at) = place_of(&change, &edit)? else {
                return Ok(false);
            };
            change_layers(&change, edit.content, |all, site| {
                all[at].text = merge.text();
                follow(all, site);
            })?;
        }
        if let Some(mut progress) = progress::<Progress>(&change, id)? {
            if let Some(browser) = &mut progress.browser {
                browser.answered = Some(now);
            }
            set_progress(&change, id, &progress)?;
        }
        set_state(&change, id, &WikiState::Waiting)?;
        change.commit()?;
        Ok(true)
    }

    /// Stores texts of the site, and has everything that lies on them follow, except below a
    /// publish that is under way.
    pub(in crate::wiki) fn take_texts(
        &mut self,
        texts: &[(u64, Text)],
    ) -> Result<Taken, StoreError> {
        let change = self.change()?;
        let mut taken = Taken::default();
        for (id, text) in texts {
            if !put_text(&change, *id, text)? {
                continue;
            }
            taken.stored.push(*id);
            let sql = "SELECT 1 FROM layer WHERE content = ?1";
            if change.prepare_cached(sql)?.exists([*id as i64])? {
                let followed = match change_layers(&change, *id, follow) {
                    // They know what they were written on, so they can wait below another text.
                    Err(StoreError::Damaged) => continue,
                    followed => followed?,
                };
                taken.changes_edits |= mark_conflict(&change, *id)?;
                taken.followed.push((*id, followed));
            }
        }
        change.commit()?;
        Ok(taken)
    }

    pub(super) fn publishing(&self, id: i64) -> Result<Progress, StoreError> {
        Ok(progress(&self.db, id)?.unwrap_or_default())
    }

    pub(super) fn set_publishing(&mut self, id: i64, new: &Progress) -> Result<(), StoreError> {
        set_progress(&self.db, id, new)
    }

    /// This edit saves a page with the text that it has, so that [`Publish`] can tidy up after it.
    ///
    /// [`Publish`]: super::Publish
    pub(in crate::wiki) fn saves_again(&mut self, id: i64, text: &Text) -> Result<(), StoreError> {
        let made = Made {
            text: text.clone(),
            on: Some(text.clone()),
            status: None,
        };
        let progress = Progress {
            made: Some(made),
            ..Progress::default()
        };
        self.set_publishing(id, &progress)
    }

    /// The owner of [`Store::saves_again`] arrived. Tidying up has its own tries.
    pub(in crate::wiki) fn starts_tidying(
        &mut self,
        edit: &mut WikiEdit,
    ) -> Result<(), StoreError> {
        let mut progress = self.publishing(edit.id)?;
        if !progress.is_tidying {
            progress.is_tidying = true;
            self.set_publishing(edit.id, &progress)?;
            let sql = "UPDATE edit SET tries = 0 WHERE id = ?1";
            self.db.execute(sql, [edit.id])?;
            edit.tries = 0;
        }
        Ok(())
    }

    /// The published text and the one that goes out on it. The inner one is `None` when it is in
    /// conflict, and the outer one when the person took it back.
    #[allow(clippy::type_complexity)]
    pub(super) fn ready(&self, id: i64) -> Result<Option<Option<(Text, Text)>>, StoreError> {
        let Some(edit) = self.edit(id)? else {
            return Ok(None);
        };
        let Some(at) = place_of(&self.db, &edit)? else {
            return Ok(None);
        };
        let all = layers(&self.db, edit.content)?;
        let site = read_text(&self.db, edit.content)?.ok_or(StoreError::Damaged)?;
        let is_clear = at == 0 && all[0].on.as_ref() == Some(&site);
        Ok(Some(is_clear.then(|| (site, all[0].text.clone()))))
    }

    /// From here on nothing moves below this publish. `false` when it isn't what goes out any
    /// more, because the person took it back or chose another place, or something came in. `page` is
    /// how the site has it.
    pub(super) fn start_sending(
        &mut self,
        id: i64,
        page: &Content,
        sent: &Sent,
        now: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let change = self.change()?;
        let Some(edit) = rows::edit(&change, id)? else {
            return Ok(false);
        };
        let below = edit.data["below"].as_u64();
        if page.status == Life::Draft && below.is_some() && page.parent != below {
            return Ok(false);
        }
        let all = layers(&change, edit.content)?;
        let is_it = |it: &Layer| {
            it.kind == LayerKind::Publish
                && it.on.as_ref() == Some(&sent.fetched)
                && it.text == sent.text
        };
        if !all.first().is_some_and(is_it) {
            return Ok(false);
        }
        let mut progress = progress::<Progress>(&change, id)?.unwrap_or_default();
        progress.sent = Some(sent.clone());
        set_progress(&change, id, &progress)?;
        trying(&change, id, now)?;
        change.commit()?;
        Ok(true)
    }

    pub(super) fn answered(&mut self, id: i64, version: Version) -> Result<(), StoreError> {
        let mut progress = self.publishing(id)?;
        if let Some(sent) = &mut progress.sent {
            sent.answer = Some(version);
        }
        self.set_publishing(id, &progress)
    }

    /// The request can't arrive any more, so what came in meanwhile goes under the layers.
    pub(in crate::wiki) fn forget_sent(&mut self, id: i64) -> Result<(), StoreError> {
        self.let_go(id, |_| {})
    }

    /// The same, when a live doc took only a part.
    pub(super) fn not_whole(&mut self, id: i64, missing: u64) -> Result<(), StoreError> {
        self.let_go(id, |it| it.missing = Some(missing))
    }

    fn let_go(&mut self, id: i64, act: impl FnOnce(&mut Progress)) -> Result<(), StoreError> {
        let change = self.change()?;
        let Some(edit) = rows::edit(&change, id)? else {
            return Ok(());
        };
        let mut progress = progress::<Progress>(&change, id)?.unwrap_or_default();
        progress.sent = None;
        act(&mut progress);
        set_progress(&change, id, &progress)?;
        never_arrived(&change, id)?;
        change_layers(&change, edit.content, follow)?;
        mark_conflict(&change, edit.content)?;
        Ok(change.commit()?)
    }

    /// `made` is the version that `sent` became.
    pub(super) fn arrived(
        &mut self,
        id: i64,
        sent: &Sent,
        made: &Text,
        answer: Answer,
    ) -> Result<Followed, StoreError> {
        let change = self.change()?;
        let content = rows::edit(&change, id)?.map(|it| it.content);
        let content = content.ok_or(StoreError::Damaged)?;
        let mut all = layers(&change, content)?;
        let has_arrived = kept(&sent.fetched, &sent.text, made, answer);
        let mut out = arrived(&mut all, made, answer).map_err(|_| StoreError::Damaged)?;
        put_layers(&change, content, &all)?;
        if !is_same(&has_arrived, &sent.text) {
            put_remark(&change, content, Remark::ChangedByConfluence)?;
        }
        let mut progress = progress::<Progress>(&change, id)?.unwrap_or_default();
        progress.sent = None;
        progress.made = Some(Made {
            text: made.clone(),
            on: (!sent.is_first).then(|| sent.fetched.clone()),
            status: sent.status.clone(),
        });
        set_progress(&change, id, &progress)?;
        // Tidying up has its own tries.
        change.execute("UPDATE edit SET tries = 0 WHERE id = ?1", [id])?;
        // The copy can have a newer one already.
        put_text(&change, content, made)?;
        let next = change_layers(&change, content, follow)?;
        out.conflict = next.conflict;
        out.is_editor_changed |= next.is_editor_changed;
        out.lost.extend(next.lost);
        mark_conflict(&change, content)?;
        change.commit()?;
        Ok(out)
    }

    pub(super) fn old_changes(&mut self, content: u64) -> Result<(), StoreError> {
        put_remark(&self.db, content, Remark::OldChangesInBrowser)
    }
}

impl Store {
    /// What sync does with the first publish of this content and what someone has in the browser, for
    /// tests of the app.
    #[doc(hidden)]
    pub fn stand_in_answer(
        &mut self,
        content: u64,
        state: &WikiState,
        browser: Option<Text>,
    ) -> Result<(), StoreError> {
        let change = self.change()?;
        let mut all = edits_of(&change, content)?;
        all.extend(beside(&change, content)?);
        let Some(edit) = all.into_iter().next() else {
            return Ok(());
        };
        if let Some(text) = browser {
            let browser = Some(super::Browser {
                text,
                by: None,
                old: Vec::new(),
                is_title_old: false,
                answered: None,
            });
            let progress = Progress {
                browser,
                ..Progress::default()
            };
            set_progress(&change, edit.id, &progress)?;
        }
        set_state(&change, edit.id, state)?;
        Ok(change.commit()?)
    }

    /// What became of one edit, for tests of the app.
    #[doc(hidden)]
    pub fn stand_in_state(&mut self, edit: i64, state: &WikiState) -> Result<(), StoreError> {
        set_state(&self.db, edit, state)
    }

    /// What sync wrote with it, for tests of the app.
    #[doc(hidden)]
    pub fn stand_in_data(&mut self, edit: i64, data: &serde_json::Value) -> Result<(), StoreError> {
        rows::set_data(&self.db, edit, data)
    }

    /// The same for a change in the tree that more people would see.
    #[doc(hidden)]
    pub fn stand_in_asks(&mut self, id: i64, found: &[Audience]) -> Result<(), StoreError> {
        let change = self.change()?;
        if let Some(mut edit) = rows::edit(&change, id)? {
            edit.data["asks"] = json!(found);
            rows::set_data(&change, id, &edit.data)?;
            set_state(&change, id, &WikiState::Asks)?;
        }
        Ok(change.commit()?)
    }
}

fn browser_changes(db: &Connection, edit: &WikiEdit) -> Result<Option<BrowserChanges>, StoreError> {
    let browser = progress::<Progress>(db, edit.id)?.and_then(|it| it.browser);
    let site = read_text(db, edit.content)?;
    let place = place_of(db, edit)?;
    let (Some(browser), Some(site), Some(at)) = (browser, site, place) else {
        return Ok(None);
    };
    let all = layers(db, edit.content)?;
    let old = (&browser.old[..], browser.is_title_old);
    let merge = take_along(&site, &all[at].text, &browser.text, old);
    Ok(Some(BrowserChanges {
        text: browser.text,
        merge,
    }))
}

/// See [`Store::publish`]. With an error inside, nothing of it may be kept.
pub(in crate::wiki) fn publish(
    change: &Transaction,
    content: u64,
    message: &str,
    now: DateTime<Utc>,
) -> Result<Result<i64, NotNow>, StoreError> {
    let content = real_id(change, content)?;
    let is_made = !is_new(content);
    if !is_made
        && !edits_of(change, content)?
            .iter()
            .any(|it| it.step == CREATE)
    {
        return Ok(Err(NotNow::NoPlace));
    }
    if let Some((at, _)) = change_layers(change, content, |all, site| question(all, site))?
        && layers(change, content)?[at].kind != LayerKind::Publish
    {
        return Ok(Err(NotNow::SolveFirst));
    }
    let is_unpublished = {
        let sql = "SELECT 1 FROM content WHERE id = ?1 AND status = 'draft'";
        change.prepare_cached(sql)?.exists([content as i64])?
    };
    let place = change_layers(change, content, |all, site| {
        if is_unpublished && all.iter().all(|it| it.kind == LayerKind::Editor) {
            // Without a change of mine it still isn't published.
            let text = site?.clone();
            let mut own = editor(content, Some(text.clone()), text, now);
            own.kind = LayerKind::Draft;
            all.insert(0, own);
        }
        let at = all.iter().position(|it| it.kind == LayerKind::Draft)?;
        all[at].kind = LayerKind::Publish;
        // Confluence leaves out what is around it.
        all[at].text.title = all[at].text.title.trim().into();
        all[at].changed = now;
        Some(at)
    })?;
    let Some(at) = place else {
        return Ok(Err(NotNow::Nothing));
    };
    clear_remarks(change, content)?;
    let mut data = json!({"message": message});
    let mut old = None;
    let mut edits = edits_of(change, content)?;
    // Where it goes was chosen for the page, whatever comes in between.
    let before = edits.iter().rfind(|it| it.step == PUBLISH);
    if let Some(below) = before.and_then(|it| it.data["below"].as_u64()) {
        data["below"] = below.into();
    }
    let last = edits.pop();
    if let Some(last) = last.filter(|it| it.step == PUBLISH && it.is_here())
        && at > 0
    {
        let out = change_layers(change, content, |all, _| take_out(all, at - 1))?;
        if out.is_ok() {
            if message.is_empty() {
                data["message"] = last.data["message"].clone();
            }
            if last.data["restore"] == true {
                data["restore"] = true.into();
            }
            old = progress::<Progress>(change, last.id)?;
            rows::remove(change, last.id)?;
        }
    }
    send_pictures(change, content, now)?;
    let id = rows::insert(change, content, (PUBLISH, ""), &data, now)?;
    if let Some(old) = old {
        // What this person said about the changes in the browser still holds.
        let browser = old.browser.filter(|it| it.answered.is_some());
        let new = Progress {
            browser,
            ..Default::default()
        };
        set_progress(change, id, &new)?;
    }
    wake_below(change, content)?;
    Ok(Ok(id))
}

/// The text of a new page goes out with the request that makes it. `false` when the publish has
/// another text.
pub(in crate::wiki) fn start_first(
    change: &Transaction,
    id: i64,
    text: &Text,
    now: DateTime<Utc>,
) -> Result<bool, StoreError> {
    let Some(edit) = rows::edit(change, id)? else {
        return Ok(false);
    };
    let live = read_content(change, edit.content)?.is_some_and(|it| it.live);
    set_first(change, &edit, text, live, None, now)
}

/// A new page is there with this text as its version `version`. The publish of it goes on from
/// there. `false` when that has another text by now.
pub(in crate::wiki) fn sent_as_first(
    change: &Transaction,
    made: &Content,
    sent: &Text,
    version: Version,
) -> Result<bool, StoreError> {
    let edits = edits_of(change, made.id)?;
    match edits.iter().find(|it| it.step == PUBLISH) {
        Some(edit) => {
            let at = edit.last_try.unwrap_or(edit.made);
            set_first(change, edit, sent, made.live, Some(version), at)
        }
        None => Ok(false),
    }
}

fn set_first(
    change: &Transaction,
    edit: &WikiEdit,
    text: &Text,
    is_live: bool,
    answer: Option<Version>,
    now: DateTime<Utc>,
) -> Result<bool, StoreError> {
    let mut all = layers(change, edit.content)?;
    let first = all.first_mut();
    let Some(first) = first.filter(|it| it.kind == LayerKind::Publish && it.text == *text) else {
        return Ok(false);
    };
    first.on = Some(nothing());
    put_layers(change, edit.content, &all)?;
    let mut progress = progress::<Progress>(change, edit.id)?.unwrap_or_default();
    progress.sent = Some(Sent {
        fetched: nothing(),
        text: text.clone(),
        is_first: true,
        is_live,
        answer,
        // It never was a draft in Confluence.
        status: None,
    });
    set_progress(change, edit.id, &progress)?;
    trying(change, edit.id, now)
}
