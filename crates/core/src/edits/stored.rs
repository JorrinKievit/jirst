//! The part of the local copy that keeps pending edits, transitions and drafts.

use std::{collections::HashSet, fmt::Write};

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::{
    Change, Edit, EditError, EditState, Person, Place, Step, Transition, apply, batch,
    create::{self, create_of},
    epics,
    fields::{self, ORIGINAL, REMAINING},
    files, is_new, lifecycle, links, new_key, time,
};
use crate::{
    api::Moves,
    board::{Backlog, BoardSettings},
    duration::WorkTime,
    for_you::{save_talk, save_worked},
    goals,
    model::WorkItem,
    search::save_words,
    service,
    store::{
        Draft, MY_ID, MY_NAME, OTHER_END, Store, StoreError, read_board, read_setting,
        read_work_time, save_facts, save_version, save_work_item, subtasks_of, work_item_in_jira,
        write_facts,
    },
};

/// Seconds until the next try of an edit that Jira gives an error on.
const RETRY_AFTER: [i64; 5] = [5, 10, 20, 60, 5 * 60];
/// How long Jira can still be working on something new after the connection was lost.
pub(super) const STILL_WORKING: TimeDelta = TimeDelta::minutes(2);

/// How long the transitions of a work item stay. Someone can change the workflow.
const TRANSITIONS_KEEP: TimeDelta = TimeDelta::hours(1);

const MOVE_FAILED: &str = "The move didn't go through";
pub(super) const CHANGE_FAILED: &str = "The change before this one didn't go through";

/// The one that the work item has now. SQLite goes through everything in the work item for it, so
/// this is only for what people see.
const NEWEST_SUMMARY: &str =
    "ifnull(iif(json_valid(fields), json_extract(fields, '$.summary'), NULL), summary)";
/// The key follows the work item for as long as it is here.
const SELECT: &str = "SELECT edit.id, item, ifnull(work_item.key, edit.key),
        {summary}, change, state, made, may_have_arrived, tries,
        first_try, last_try, next_try, marker,
        (SELECT json_group_array(waits_for) FROM edit_after WHERE edit_after.edit = edit.id), there
    FROM edit LEFT JOIN work_item ON work_item.id = item";

impl Store {
    /// Saves a change, to be sent to Jira. A second change of the same field takes the place of
    /// one that Jira certainly doesn't have, and going back to the first value takes it away.
    pub fn add_edit(
        &mut self,
        item: u64,
        change: Change,
        now: DateTime<Utc>,
    ) -> Result<(), EditError> {
        self.add_move(item, change, None, now)
    }

    /// A move and the comment written with it, both or neither. A move with a form takes the
    /// place of a refused one with its comment, so offer both again in that form.
    pub fn add_move(
        &mut self,
        item: u64,
        change: Change,
        comment: Option<Change>,
        now: DateTime<Utc>,
    ) -> Result<(), EditError> {
        let step = |change, after| Step {
            item,
            change,
            after,
        };
        let mut steps = vec![step(change, Vec::new())];
        steps.extend(comment.map(|comment| step(comment, vec![0])));
        self.add_chain(steps, now)
    }

    /// A change of the same work item that waits for an edit that is here already, such as the
    /// comment that someone writes when the move asks for more.
    pub fn add_after(
        &mut self,
        id: i64,
        change: Change,
        now: DateTime<Utc>,
    ) -> Result<(), EditError> {
        let saving = self.change()?;
        let first = read_edit(&saving, id)?.ok_or(EditError::Gone)?;
        // Jira has that one.
        let is_done = first.state == EditState::Sent;
        let after = if is_done { &[][..] } else { &[id] };
        let is_rich = change.is_rich();
        let step = Step {
            item: first.item,
            change: change.clone(),
            after: Vec::new(),
        };
        lifecycle::check(&saving, &[step])?;
        add(&saving, first.item, change, now, after)?;
        files::follow_pictures(&saving, first.item, is_rich)?;
        refresh_facts(&saving, first.item)?;
        if is_in_circle(&saving, first.item)? {
            return Err(EditError::Circle);
        }
        Ok(saving.commit()?)
    }

    /// Several changes, all or none, also of many work items. A step that waits for one with
    /// nothing left to do doesn't wait.
    pub fn add_chain(&mut self, steps: Vec<Step>, now: DateTime<Utc>) -> Result<(), EditError> {
        let saving = self.change()?;
        lifecycle::check(&saving, &steps)?;
        add_steps(&saving, steps, now)?;
        Ok(saving.commit()?)
    }

    /// The change that someone wrote in these places, which are empty after it. Both or neither.
    pub fn add_edit_of_draft(
        &mut self,
        item: u64,
        change: Change,
        places: &[&str],
        now: DateTime<Utc>,
    ) -> Result<(), EditError> {
        let after = Vec::new();
        let step = Step {
            item,
            change,
            after,
        };
        let saving = self.change()?;
        let steps = vec![step];
        lifecycle::check(&saving, &steps)?;
        add_steps(&saving, steps, now)?;
        for place in places {
            let sql = "DELETE FROM draft WHERE item = ?1 AND place = ?2";
            saving.execute(sql, params![item as i64, place])?;
        }
        Ok(saving.commit()?)
    }

    /// Everything that Jira doesn't have, or that isn't fetched yet, in the order it was made.
    pub fn edits(&self) -> Result<Vec<Edit>, StoreError> {
        all_edits(&self.db)
    }

    /// Takes a change back. Also "use theirs", and "it's done" for one that nobody can check.
    /// For a new work item, everything that [`Store::behind`] gives goes too.
    /// `false` when it is too late, because it is being sent or was sent.
    pub fn discard_edit(&mut self, id: i64) -> Result<bool, EditError> {
        let saving = self.change()?;
        let Some(edit) = read_edit(&saving, id)? else {
            return Ok(false);
        };
        let left = time_left(&saving, edit.item)?;
        match edit.state {
            EditState::Sending | EditState::Sent => return Ok(false),
            _ if edit.is_moving() => return Ok(false),
            _ if edit.is_create() => create::discard(&saving, edit.item)?,
            _ if edit.change.is_file() => files::take_back(&saving, &edit, false)?,
            // What waited for it can go.
            EditState::Unsure => {}
            _ => drop(undo(&saving, &edit)?),
        }
        delete(&saving, id)?;
        follow_time_left(&saving, left)?;
        files::follow_pictures(&saving, edit.item, edit.change.is_rich())?;
        refresh_facts(&saving, edit.item)?;
        if let Some((_, _, other)) = edit.change.link() {
            refresh_facts(&saving, other.id)?;
        }
        // Without this choice of a parent, two new ones would be below each other.
        if is_in_circle(&saving, edit.item)? {
            return Err(EditError::Circle);
        }
        saving.commit()?;
        Ok(true)
    }

    /// Sends it again, from the value that Jira has now. Also "keep mine", and with the answers
    /// for a move that asks for more information.
    pub fn retry_edit(&mut self, id: i64, form: Option<Value>) -> Result<(), EditError> {
        let saving = self.change()?;
        let Some(mut edit) = read_edit(&saving, id)? else {
            return Ok(());
        };
        if lifecycle::is_on_its_way(&saving, &edit)? {
            return Err(EditError::Moving);
        }
        let left = time_left(&saving, edit.item)?;
        let state = std::mem::replace(&mut edit.state, EditState::Waiting);
        match &state {
            EditState::Sending | EditState::Sent => return Ok(()),
            EditState::Conflict { theirs } => edit.change.set_from(theirs),
            EditState::Unsure => edit.may_have_arrived = false,
            EditState::Refused { .. } => {
                // On its own from now on, unless what it waited for goes again and takes it along.
                let failed = failed_among(&saving, &edit.after)?;
                // It can't go without the files of its pictures, so those go again too.
                for failed in failed {
                    match read_edit(&saving, failed)?.filter(|it| it.change.is_file()) {
                        Some(mut file) => {
                            (file.tries, file.next_try) = (0, None);
                            go_again(&saving, &mut file)?;
                            refresh_facts(&saving, file.item)?;
                        }
                        None => edit.after.retain(|id| *id != failed),
                    }
                }
                set_after(&saving, id, &edit.after)?;
                go_again(&saving, &mut edit)?;
            }
            EditState::Waiting | EditState::NeedsForm => {}
        }
        if let (Some(new), Change::Status { form, .. } | Change::Action { form, .. }) =
            (form, &mut edit.change)
        {
            *form = Some(new);
            files::fill_in_change(&saving, &mut edit.change)?;
        }
        (edit.tries, edit.next_try) = (0, None);
        write(&saving, &edit)?;
        follow_time_left(&saving, left)?;
        files::follow_pictures(&saving, edit.item, false)?;
        refresh_facts(&saving, edit.item)?;
        if is_in_circle(&saving, edit.item)? {
            return Err(EditError::Circle);
        }
        Ok(saving.commit()?)
    }

    /// Where a work item can go from the status it has in Jira. `None` when that isn't known.
    pub fn transitions(&self, item: u64) -> Result<Option<Vec<Transition>>, StoreError> {
        let sql = "SELECT list FROM transitions JOIN work_item ON work_item.id = item
                   WHERE item = ?1 AND status = json_extract(fields, '$.status.id')";
        let mut query = self.db.prepare_cached(sql)?;
        let list: Option<String> = query
            .query_row([item as i64], |row| row.get(0))
            .optional()?;
        list.map(|list| from_json(&list)).transpose()
    }

    /// `status` is the id of the status in Jira that these belong to.
    pub fn save_transitions(
        &mut self,
        item: u64,
        status: &str,
        all: &[Transition],
    ) -> Result<(), StoreError> {
        write_transitions(&self.db, item, status, all)
    }

    /// The same for many work items, in one go.
    pub(crate) fn save_all_transitions(&mut self, all: &[Moves]) -> Result<(), StoreError> {
        let saving = self.change()?;
        for moves in all {
            write_transitions(&saving, moves.item, &moves.status, &moves.all)?;
        }
        Ok(saving.commit()?)
    }

    /// Those of these work items whose transitions aren't here, are for another status than they
    /// have in Jira, or are old.
    pub(crate) fn without_transitions(
        &self,
        ids: &[u64],
        now: DateTime<Utc>,
    ) -> Result<Vec<u64>, StoreError> {
        let sql = "SELECT 1 FROM work_item LEFT JOIN transitions ON item = work_item.id
                   WHERE work_item.id = ?1 AND (status IS NULL
                       OR status != json_extract(fields, '$.status.id')
                       OR at NOT BETWEEN ?2 AND ?3)";
        let mut query = self.db.prepare_cached(sql)?;
        let (oldest, now) = (millis(now - TRANSITIONS_KEEP), millis(now));
        let mut due = Vec::new();
        for id in ids {
            if query.exists(params![*id as i64, oldest, now])? {
                due.push(*id);
            }
        }
        Ok(due)
    }

    /// What someone is still writing. `place` is `comment`, `comment:<id>` while changing one, or
    /// the id of a field.
    pub fn draft(&self, item: u64, place: &str) -> Result<Option<Draft>, StoreError> {
        let sql = "SELECT format, body FROM draft WHERE item = ?1 AND place = ?2";
        let mut query = self.db.prepare_cached(sql)?;
        let found: Option<(String, String)> = query
            .query_row(params![item as i64, place], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let read = |(format, body): (String, String)| match &*format {
            "markdown" => Ok(Draft::Markdown(body)),
            _ => Ok(Draft::Document(from_json(&body)?)),
        };
        found.map(read).transpose()
    }

    /// The places in which someone is still writing about this work item.
    pub fn draft_places(&self, item: u64) -> Result<Vec<String>, StoreError> {
        let sql = "SELECT place FROM draft WHERE item = ?1 ORDER BY place";
        let mut query = self.db.prepare_cached(sql)?;
        let places = query.query_map([item as i64], |row| row.get(0))?;
        Ok(places.collect::<Result<_, _>>()?)
    }

    /// `None` removes it.
    pub fn set_draft(
        &mut self,
        item: u64,
        place: &str,
        draft: Option<&Draft>,
    ) -> Result<(), StoreError> {
        let item = item as i64;
        let (format, body) = match draft {
            Some(Draft::Markdown(text)) => ("markdown", text.clone()),
            Some(Draft::Document(document)) => ("document", document.to_string()),
            None => {
                let sql = "DELETE FROM draft WHERE item = ?1 AND place = ?2";
                self.db.execute(sql, params![item, place])?;
                return Ok(());
            }
        };
        let body = files::fill_in_draft(&self.db, body)?;
        let sql = "INSERT OR REPLACE INTO draft (item, place, format, body)
                   VALUES (?1, ?2, ?3, ?4)";
        self.db.execute(sql, params![item, place, format, body])?;
        Ok(())
    }

    /// The first edit that can go out now and isn't in `tried`. Without one, the time at which
    /// the next one can. An edit waits for earlier ones about the same thing, and for those it
    /// was told to wait for.
    pub(crate) fn next_edit(
        &self,
        now: DateTime<Utc>,
        tried: &HashSet<i64>,
    ) -> Result<(Option<Edit>, Option<DateTime<Utc>>), StoreError> {
        let mut held_up = HashSet::new();
        let mut soonest: Option<DateTime<Utc>> = None;
        // Work items with a place that waits for something. The places of others don't,
        // unless they are next to one of these.
        let mut unplaced = HashSet::new();
        let edits = self.edits()?;
        // While Jira can have one, another file with that name would be taken for it.
        let unclear: HashSet<_> = edits
            .iter()
            .filter(|it| it.change.is_file() && it.may_have_arrived && !it.is_refused())
            .filter(|it| it.state != EditState::Sent)
            .map(Edit::subject)
            .collect();
        for edit in &edits {
            let is_rank = matches!(edit.change, Change::Rank { .. });
            match &edit.state {
                EditState::Refused { .. } | EditState::Unsure => continue,
                EditState::Waiting
                    if is_rank
                        && (unplaced.contains(&edit.item)
                            || edit.change.names().iter().any(|id| unplaced.contains(id))) =>
                {
                    unplaced.insert(edit.item);
                    continue;
                }
                EditState::Waiting if !edit.after.is_empty() => {
                    match is_rank {
                        true => unplaced.insert(edit.item),
                        // The unclear one goes first, or both would wait for each other.
                        false if unclear.contains(&edit.subject()) => false,
                        false => held_up.insert(edit.queue()),
                    };
                    continue;
                }
                EditState::Waiting if held_up.contains(&edit.queue()) => continue,
                EditState::Waiting if lifecycle::is_held_up(&self.db, edit, &edits)? => {
                    held_up.insert(edit.queue());
                    continue;
                }
                EditState::Waiting
                    if !edit.may_have_arrived && unclear.contains(&edit.subject()) =>
                {
                    continue;
                }
                // Jira has it, so the later ones can go. Only a goal shows a few seconds later, and
                // until then unlinking it again would seem done.
                EditState::Sent => {
                    if let Change::Items { field, .. } = &edit.change
                        && goals::is_goals(&self.db, field)?
                    {
                        held_up.insert(edit.queue());
                    }
                }
                EditState::Waiting => {}
                EditState::Sending | EditState::Conflict { .. } | EditState::NeedsForm => {
                    held_up.insert(edit.queue());
                    continue;
                }
            }
            // Much later than we ever wait: the clock went back.
            let later = |at: &DateTime<Utc>| *at > now && *at < now + TimeDelta::minutes(10);
            let next = edit.next_try.filter(later);
            if next.is_none() && !tried.contains(&edit.id) {
                return Ok((Some(edit.clone()), None));
            }
            if let Some(next) = next {
                soonest = Some(soonest.map_or(next, |soonest| soonest.min(next)));
            }
            if edit.state == EditState::Waiting {
                held_up.insert(edit.queue());
            }
        }
        Ok((None, soonest))
    }

    /// Whether Jira made this work item in the last minutes.
    pub(super) fn is_new_in_jira(&self, id: u64, now: DateTime<Utc>) -> Result<bool, StoreError> {
        let item = crate::store::work_item_in_jira(&self.db, id)?;
        let created = item.and_then(|item| crate::facts::time(item.fields["created"].as_str()?));
        Ok(created.is_some_and(|created| (now - created).abs() < STILL_WORKING))
    }

    /// Marks an edit as being sent, so nobody changes it any more. `None` when the person was
    /// faster and took it back.
    pub(super) fn claim_edit(&mut self, id: i64) -> Result<Option<Edit>, StoreError> {
        self.on_edit(id, |saving, edit| {
            // Someone can have given a new work item another parent just now.
            let waits = edit.state == EditState::Waiting && edit.after.is_empty();
            if waits {
                files::without_marks(saving, &mut edit.change)?;
                edit.state = EditState::Sending;
            }
            Ok(waits.then(|| edit.clone()))
        })
        .map(Option::flatten)
    }

    /// The edits that can go in one request with this one, which comes first. Marks all of them as
    /// being sent, like [`Store::claim_edit`], or leaves them as they are when they were sent. None
    /// when the person took it back. Those in `alone` don't go with others.
    pub(super) fn claim_batch(
        &mut self,
        id: i64,
        alone: &HashSet<i64>,
    ) -> Result<Vec<Edit>, StoreError> {
        let saving = self.change()?;
        let all = all_edits(&saving)?;
        let Some(first) = all.iter().position(|edit| edit.id == id) else {
            return Ok(Vec::new());
        };
        let is_sent = all[first].state == EditState::Sent;
        if !is_sent && !all[first].change.is_move() {
            drop(saving);
            return Ok(self.claim_edit(id)?.into_iter().collect());
        }
        let mut found = batch::batch(&all, first);
        if !is_sent {
            let is_alone = |at: &usize| alone.contains(&all[*at].id);
            let end = found.iter().position(is_alone);
            // The places after one that goes alone depend on it.
            found.truncate(end.unwrap_or(found.len()).max(1));
        }
        let mut claimed = Vec::with_capacity(found.len());
        for at in found {
            let mut edit = all[at].clone();
            if !is_sent {
                if edit.state != EditState::Waiting || !edit.after.is_empty() {
                    continue;
                }
                edit.state = EditState::Sending;
                write(&saving, &edit)?;
            }
            claimed.push(edit);
        }
        saving.commit()?;
        Ok(claimed)
    }

    /// The request that changes something goes out now, so from here on it may have arrived.
    pub(super) fn trying_edit(&mut self, id: i64, now: DateTime<Utc>) -> Result<(), StoreError> {
        self.trying_edits(&[id], now)
    }

    pub(super) fn trying_edits(
        &mut self,
        ids: &[i64],
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        self.on_edits(ids, |_, edit| {
            edit.may_have_arrived = true;
            edit.first_try.get_or_insert(now);
            edit.last_try = Some(now);
            Ok(())
        })
    }

    /// That request failed.
    pub(super) fn tried_edit(
        &mut self,
        id: i64,
        may_have_arrived: bool,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        self.tried_edits(&[id], may_have_arrived, now)
    }

    pub(super) fn tried_edits(
        &mut self,
        ids: &[i64],
        may_have_arrived: bool,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        self.on_edits(ids, |_, edit| {
            edit.may_have_arrived = may_have_arrived;
            edit.last_try = Some(now);
            Ok(())
        })
    }

    /// Lets an edit wait that is being sent or fetched. `failed` is the time at which it did, for
    /// an edit that Jira gives errors on.
    pub(super) fn put_back_edit(
        &mut self,
        id: i64,
        failed: Option<DateTime<Utc>>,
    ) -> Result<(), StoreError> {
        self.put_back_edits(&[id], failed)
    }

    pub(super) fn put_back_edits(
        &mut self,
        ids: &[i64],
        failed: Option<DateTime<Utc>>,
    ) -> Result<(), StoreError> {
        self.on_edits(ids, |_, edit| {
            let_wait(edit);
            if let Some(now) = failed {
                let wait = RETRY_AFTER[(edit.tries as usize).min(RETRY_AFTER.len() - 1)];
                edit.tries += 1;
                edit.next_try = Some(now + TimeDelta::seconds(wait));
            }
            Ok(())
        })
    }

    /// Lets an edit wait again if it's still claimed.
    pub(super) fn release_edit(&mut self, id: i64) -> Result<(), StoreError> {
        self.put_back_edit(id, None)
    }

    /// Something new that isn't in Jira yet, and that Jira may still be working on.
    pub(super) fn look_again(&mut self, id: i64, now: DateTime<Utc>) -> Result<(), StoreError> {
        self.put_back_edit(id, Some(now))?;
        self.on_edit(id, |_, edit| {
            let done = edit.last_try.map(|last| last + STILL_WORKING);
            // Later than that, only the usual wait keeps us from asking without a pause.
            let done = done.filter(|done| *done > now);
            edit.next_try = edit.next_try.min(done).or(edit.next_try);
            Ok(())
        })?;
        Ok(())
    }

    /// Jira has it. What waited for it can go.
    pub(super) fn edit_arrived(&mut self, id: i64) -> Result<(), StoreError> {
        self.edits_arrived(&[id])
    }

    pub(super) fn edits_arrived(&mut self, ids: &[i64]) -> Result<(), StoreError> {
        self.on_edits(ids, |saving, edit| {
            edit.state = EditState::Sent;
            (edit.tries, edit.next_try) = (0, None);
            let sql = "DELETE FROM edit_after WHERE waits_for = ?1";
            saving.prepare_cached(sql)?.execute([edit.id])?;
            keep_order(saving, edit)
        })
    }

    /// The person has to look at it. Jira doesn't have it. Gives the keys of the work items with
    /// edits that waited for it.
    pub(super) fn stop_edit(
        &mut self,
        stopped: &Edit,
        state: EditState,
    ) -> Result<Vec<String>, StoreError> {
        let keys = self.on_edit(stopped.id, |saving, edit| {
            let keys = match state {
                EditState::Refused { .. } => undo(saving, edit)?,
                _ => Vec::new(),
            };
            // The app can have made a copy of a file in the meantime.
            if !edit.change.is_file() {
                edit.change = stopped.change.clone();
            }
            (edit.state, edit.may_have_arrived) = (state, false);
            (edit.tries, edit.next_try) = (0, None);
            Ok(keys)
        })?;
        Ok(keys.unwrap_or_default())
    }

    /// What sync does to an edit, for tests of the app.
    #[doc(hidden)]
    pub fn set_edit_state(
        &mut self,
        id: i64,
        state: EditState,
        may_have_arrived: bool,
        next_try: Option<DateTime<Utc>>,
    ) -> Result<(), StoreError> {
        if let Some(edit) = read_edit(&self.db, id)? {
            self.stop_edit(&edit, state)?;
        }
        self.on_edit(id, |_, edit| {
            (edit.may_have_arrived, edit.next_try) = (may_have_arrived, next_try);
            Ok(())
        })?;
        Ok(())
    }

    /// Replaces edits that arrived with what Jira has now, all or none, or removes a work item
    /// that can't be seen any more. Tells whether that changed the lists of sprints, versions or
    /// components. `others` are the other end of a link, and sub-tasks that came along.
    pub(super) fn finish_edits(
        &mut self,
        edits: &[Edit],
        own: &[WorkItem],
        others: &[WorkItem],
    ) -> Result<bool, StoreError> {
        let saving = self.change()?;
        let mut lists_changed = false;
        if edits
            .iter()
            .any(|it| matches!(it.change, Change::Delete { .. }))
        {
            // First, so a sub-task that has another parent now isn't deleted along.
            for other in others {
                lists_changed |= save_work_item(&saving, other)?;
            }
        }
        for edit in edits {
            let item = own.iter().find(|item| item.id == edit.item);
            lists_changed |= finish_edit(&saving, edit, item)?;
        }
        for other in others {
            lists_changed |= save_work_item(&saving, other)?;
        }
        for edit in edits {
            match edit.change.is_move() {
                true => refresh_place(&saving, edit.item)?,
                false => refresh_facts(&saving, edit.item)?,
            }
        }
        saving.commit()?;
        Ok(lists_changed)
    }

    /// For the start of sync: nothing is being sent now, whatever happened before.
    pub(crate) fn release_edits(&mut self) -> Result<(), StoreError> {
        for edit in self.edits()? {
            if edit.state == EditState::Sending {
                if edit.change.is_file() && edit.may_have_arrived {
                    // The last bytes can have gone out just now, long after that try began.
                    self.tried_edit(edit.id, true, Utc::now())?;
                }
                self.put_back_edit(edit.id, None)?;
            }
        }
        Ok(())
    }

    /// Changes one edit, if it is there, and what follows from it.
    pub(super) fn on_edit<T>(
        &mut self,
        id: i64,
        act: impl FnOnce(&Transaction, &mut Edit) -> Result<T, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        let saving = self.change()?;
        let result = change_edit(&saving, id, act)?;
        saving.commit()?;
        Ok(result)
    }

    /// The same for several, all or none.
    fn on_edits(
        &mut self,
        ids: &[i64],
        mut act: impl FnMut(&Transaction, &mut Edit) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let saving = self.change()?;
        for id in ids {
            change_edit(&saving, *id, &mut act)?;
        }
        Ok(saving.commit()?)
    }
}

/// For a place in the order that Jira has now. One that was given earlier, next to the same work
/// item, can still wait for something. In between came this one, so that one goes next to this one.
fn keep_order(saving: &Transaction, arrived: &Edit) -> Result<(), StoreError> {
    let Change::Rank { field, place, .. } = &arrived.change else {
        return Ok(());
    };
    let filter = "WHERE edit.id < ?1 AND change LIKE '{\"Rank\"%'";
    for mut earlier in read_edits(saving, filter, [arrived.id])? {
        let is_waiting = earlier.state == EditState::Waiting && earlier.item != arrived.item;
        if let Change::Rank {
            field: its_field,
            place: its_place,
            ..
        } = &mut earlier.change
            && is_waiting
            && (&*its_field, &*its_place) == (field, place)
        {
            *its_place = match place {
                Place::Before(_) => Place::Before(arrived.item),
                Place::After(_) => Place::After(arrived.item),
            };
            write(saving, &earlier)?;
        }
    }
    Ok(())
}

/// Several changes, as part of something larger that is saved.
pub(crate) fn add_steps(
    saving: &Transaction,
    steps: Vec<Step>,
    now: DateTime<Utc>,
) -> Result<(), EditError> {
    let mut ids: Vec<Option<i64>> = Vec::with_capacity(steps.len());
    let mut items = Vec::new();
    let mut rich = HashSet::new();
    let mut only_moved = HashSet::new();
    // A link shows on its other end too.
    let mut linked = Vec::new();
    for step in steps {
        let mut after = Vec::new();
        for at in step.after {
            after.extend(*ids.get(at).ok_or(StoreError::Damaged)?);
        }
        if !items.contains(&step.item) {
            items.push(step.item);
            only_moved.insert(step.item);
        }
        if !step.change.keeps_words() {
            only_moved.remove(&step.item);
        }
        if step.change.is_rich() {
            rich.insert(step.item);
        }
        linked.extend(step.change.other_end().map(|other| other.id));
        ids.push(add(saving, step.item, step.change, now, &after)?);
    }
    for item in &items {
        files::follow_pictures(saving, *item, rich.contains(item))?;
        match only_moved.contains(item) {
            true => refresh_place(saving, *item)?,
            false => refresh_facts(saving, *item)?,
        }
    }
    for item in linked {
        refresh_facts(saving, item)?;
    }
    for item in items {
        if is_in_circle(saving, item)? {
            return Err(EditError::Circle);
        }
    }
    Ok(())
}

fn change_edit<T>(
    saving: &Transaction,
    id: i64,
    act: impl FnOnce(&Transaction, &mut Edit) -> Result<T, StoreError>,
) -> Result<Option<T>, StoreError> {
    let Some(mut edit) = read_edit(saving, id)? else {
        return Ok(None);
    };
    let was_refused = edit.is_refused();
    let left = time_left(saving, edit.item)?;
    let result = act(saving, &mut edit)?;
    write(saving, &edit)?;
    if edit.is_refused() != was_refused {
        follow_time_left(saving, left)?;
        refresh_facts(saving, edit.item)?;
    }
    Ok(Some(result))
}

fn finish_edit(
    saving: &Transaction,
    edit: &Edit,
    item: Option<&WorkItem>,
) -> Result<bool, StoreError> {
    delete(saving, edit.id)?;
    // What came in was fetched after these arrived too.
    let mut goals = HashSet::new();
    for other in edits_of(saving, edit.item)? {
        if let Change::Items { field, .. } = &other.change
            && goals::is_goals(saving, field)?
        {
            goals.insert(other.id);
        }
    }
    let (mut arrived, waiting): (Vec<_>, Vec<_>) =
        edits_of(saving, edit.item)?.into_iter().partition(|other| {
            // The work item doesn't have these, or others have them too.
            let is_apart = other.change.link().is_some()
                || other.change.is_web_link()
                // Jira can be behind with these.
                || goals.contains(&other.id)
                || matches!(other.change, Change::OnBoard { .. });
            other.state == EditState::Sent && !is_apart
        });
    arrived.iter().try_for_each(|it| delete(saving, it.id))?;
    arrived.push(edit.clone());
    if let Some(item) = item {
        start_from_copy(saving, &arrived, waiting, item)?;
    }
    let mut lists_changed = false;
    match item {
        None if matches!(edit.change, Change::Delete { .. }) => {
            let mut family = subtasks_of(saving, edit.item)?;
            family.push(edit.item);
            lifecycle::forget(saving, &family)?;
        }
        Some(item) => lists_changed = save_version(saving, item, &arrived)?,
        None => {
            let id = edit.item as i64;
            saving.execute("DELETE FROM work_item WHERE id = ?1", [id])?;
            saving.execute("DELETE FROM facts WHERE id = ?1", [id])?;
        }
    }
    if let Change::OnBoard { board, on } = &edit.change {
        // Jira's own list takes the place of this one.
        put_on_board(saving, board, edit.item, *on)?;
    }
    Ok(lists_changed)
}

/// Keeps in the local copy that a work item is on a board, or in its backlog.
fn put_on_board(saving: &Transaction, id: &str, item: u64, on: bool) -> Result<(), StoreError> {
    let Some(mut settings) = read_board(saving, id)? else {
        return Ok(());
    };
    move_on_board(&mut settings, item, on);
    let sql = "UPDATE board SET settings = ?2 WHERE id = ?1";
    let values = params![id, to_json(&settings)?];
    saving.prepare_cached(sql)?.execute(values)?;
    Ok(())
}

fn move_on_board(settings: &mut BoardSettings, item: u64, on: bool) {
    if let Backlog::Items(ids) = &mut settings.backlog {
        ids.retain(|id| *id != item);
        ids.extend((!on).then_some(item));
    }
}

/// The settings of a board, with the work items that wait to go to its backlog or out of it.
pub(crate) fn board_with_edits(
    db: &Connection,
    mut settings: BoardSettings,
) -> Result<BoardSettings, StoreError> {
    if matches!(settings.backlog, Backlog::Items(_)) {
        let filter = "WHERE json_extract(change, '$.OnBoard.board') = ?1";
        for edit in read_edits(db, filter, [&settings.id])? {
            if let Change::OnBoard { on, .. } = edit.change
                && !edit.is_refused()
            {
                move_on_board(&mut settings, edit.item, on);
            }
        }
    }
    Ok(settings)
}

/// A work item from Jira with its pending edits.
pub(crate) fn with_edits(db: &Connection, item: WorkItem) -> Result<WorkItem, StoreError> {
    let of_parent = match fields::parent_of_subtask(&item) {
        Some(parent) => edits_of(db, parent)?,
        None => Vec::new(),
    };
    with_edits_and(db, item, &of_parent)
}

/// The same, with the edits of the parent when this is a sub-task: Jira moves it along to the
/// sprint of its parent.
fn with_edits_and(
    db: &Connection,
    mut item: WorkItem,
    of_parent: &[Edit],
) -> Result<WorkItem, StoreError> {
    let edits = edits_about(db, item.id)?;
    if !edits.is_empty() {
        apply(db, &mut item, &edits, &me(db)?, &read_work_time(db)?)?;
    }
    for edit in of_parent {
        if let Change::Field {
            field, from, to, ..
        } = &edit.change
            && edit.change.is_sprint()
            && !edit.is_refused()
        {
            let time = WorkTime::default();
            fields::put(db, &mut item.fields, field, from, to, &time)?;
        }
        if !edit.is_refused() && edit.change.is_lifecycle() {
            lifecycle::apply(db, &mut item, edit)?;
        }
    }
    goals::fill_in(db, &mut item.fields)?;
    Ok(item)
}

pub(super) fn me(db: &Connection) -> Result<Person, StoreError> {
    Ok(Person {
        id: read_setting(db, MY_ID)?.unwrap_or_default(),
        name: read_setting(db, MY_NAME)?.unwrap_or_default(),
        email: None,
    })
}

/// Jira gives the first of the two estimates to the other one too, without anyone asking. An edit
/// of that other one starts from this copy, or our own value would be a conflict.
fn start_from_copy(
    saving: &Transaction,
    arrived: &[Edit],
    waiting: Vec<Edit>,
    item: &WorkItem,
) -> Result<(), StoreError> {
    for mut edit in waiting {
        let other = match edit.change.field() {
            Some(REMAINING) => ORIGINAL,
            Some(ORIGINAL) => REMAINING,
            _ => continue,
        };
        let Some((from, _)) = edit.change.values() else {
            continue;
        };
        let now = &item.fields[edit.change.field().unwrap_or_default()];
        let is_ours = |it: &Edit| {
            it.change.field() == Some(other)
                && (it.change.values()).is_some_and(|(_, to)| fields::same(other, &to, now))
        };
        if edit.state == EditState::Waiting
            && fields::same(other, &from, &Value::Null)
            && arrived.iter().any(is_ours)
        {
            edit.change.set_from(now);
            write(saving, &edit)?;
        }
    }
    Ok(())
}

/// Adds a change, and gives the id of the edit it ended up in. `None` when nothing is left to do.
/// It waits for these edits, and for the new work items that it is about.
pub(super) fn add(
    saving: &Transaction,
    item: u64,
    mut change: Change,
    now: DateTime<Utc>,
    after: &[i64],
) -> Result<Option<i64>, EditError> {
    files::fill_in_change(saving, &mut change)?;
    files::add_new(saving, item, &mut change, now)?;
    if let Some(done) = files::prepare(saving, item, &mut change)? {
        return Ok(done);
    }
    if let Some(done) = lifecycle::prepare(saving, item, &mut change)? {
        return Ok(done);
    }
    if let Change::Create(new) = &mut change {
        // Jira can take its texts only without the pictures. They follow as edits.
        let later = files::take_out(new);
        if !later.is_empty() {
            let new = new.clone();
            let id = add(saving, item, change, now, after)?;
            create::add_later(saving, item, &new, later, now)?;
            return Ok(id);
        }
    }
    if let Change::Epic {
        colour: Some(colour),
        done: Some(done),
    } = &change
    {
        // Each on its own, because only the colour can be in the way of someone else's.
        let done = Change::Epic {
            colour: None,
            done: Some(*done),
        };
        let colour = Change::Epic {
            colour: Some(colour.clone()),
            done: None,
        };
        add(saving, item, done, now, after)?;
        return add(saving, item, colour, now, after);
    }
    let mut news = change.names();
    news.extend((!matches!(change, Change::Create(_))).then_some(item));
    news.retain(|id| is_new(*id));
    let mut all = after.to_vec();
    for new in news {
        // Without it, Jira would get an id that doesn't exist.
        all.push(create_of(saving, new)?.ok_or(EditError::Gone)?.id);
    }
    let is_parent = change.field() == Some("parent");
    let left = time_left(saving, item)?;
    let id = add_or_merge(saving, item, change, now)?;
    follow_time_left(saving, left)?;
    let Some(id) = id else {
        return Ok(None);
    };
    let mut query = saving.prepare_cached("SELECT waits_for FROM edit_after WHERE edit = ?1")?;
    let waited = query.query_map([id], |row| row.get(0))?;
    let waited = waited.collect::<rusqlite::Result<Vec<i64>>>()?;
    // It can have been about another new parent before.
    let old = match is_parent {
        true => creates(saving, &waited)?,
        false => Vec::new(),
    };
    all.extend(waited.iter().filter(|id| !old.contains(id)));
    all.retain(|it| *it != id);
    all.sort_unstable();
    all.dedup();
    if all != waited {
        set_after(saving, id, &all)?;
    }
    Ok(Some(id))
}

fn add_or_merge(
    saving: &Transaction,
    item: u64,
    mut change: Change,
    now: DateTime<Utc>,
) -> Result<Option<i64>, EditError> {
    if let Change::Create(new) = &change {
        let mut create = blank(
            item,
            new_key(item),
            new.summary().into(),
            change.clone(),
            now,
        );
        // Twice the same one, or not a new one at all.
        if !is_new(item) || crate::store::work_item_in_jira(saving, item)?.is_some() {
            return Err(StoreError::Damaged.into());
        }
        create.id = insert(saving, &create)?;
        create::save_row(saving, &create)?;
        if let Some(space) = new.space["id"].as_str() {
            crate::forms::keep_creates_in(saving, space, true)?;
        }
        return Ok(Some(create.id));
    }
    check_readers(saving, item, &change)?;
    if let Change::LogTime(entry) | Change::EditTime { to: entry, .. } = &mut change {
        entry.round();
        if entry.seconds <= 0 {
            return Err(EditError::NoTime);
        }
    }
    let is_change = links::prepare(saving, item, &mut change)?;
    if let Some(id) = change.made_by() {
        return change_unsent(saving, id, change);
    }
    let sql = "SELECT key, ifnull(json_extract(fields, '$.summary'), ''),
                   ifnull(json_extract(fields, '$.issuetype.subtask'), 0) FROM work_item
               WHERE id = ?1";
    let known: Option<(String, String, bool)> = saving
        .prepare_cached(sql)?
        .query_row([item as i64], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    let (key, summary, is_subtask) = known.ok_or(EditError::Gone)?;
    if is_subtask && change.is_sprint() {
        // Jira would say that it's fine, and do nothing.
        return Err(EditError::SprintOfSubtask);
    }
    if let Change::Field {
        field, from, to, ..
    } = &mut change
    {
        // So there is one edit for it, wherever it was changed.
        if field == "assignee" {
            change = Change::Assignee {
                from: Person::of(from),
                to: Person::of(to),
            };
        } else {
            *from = fields::only_open(saving, from)?;
            // A sprint that someone chose is open, also when our list doesn't know that yet.
            if to.is_array() {
                *to = fields::only_open(saving, to)?;
            }
        }
    }
    let mut new = blank(item, key, summary, change.clone(), now);
    let mut earlier = edits_of(saving, item)?;
    if change.link().is_some() {
        // It can have been made or removed on the other one.
        earlier = edits_about(saving, item)?;
    }
    let queue = new.queue();
    let before = earlier
        .iter()
        .rfind(|it| !it.is_refused() && it.queue() == queue);
    let is_next = before.is_none_or(|before| {
        before.subject() == new.subject() && time::goes_into(&change, &before.change)
    });
    earlier.retain(|edit| edit.subject() == new.subject());
    if change.is_wish() {
        return Ok(add_wish(saving, new, earlier, is_change)?);
    }
    if !is_next {
        // It goes after those, and starts from what people see.
        earlier.retain(Edit::is_refused);
    }
    if change.values().is_some() || matches!(change, Change::Action { .. }) {
        let refused = earlier.iter().filter(|edit| edit.is_refused());
        for refused in refused.filter(|edit| change.replaces(&edit.change)) {
            make_way(saving, refused, &change)?;
        }
    }
    if let Some((_, to)) = change.values() {
        let last = earlier.iter().rfind(|edit| !edit.is_refused());
        if let Some((last, (from, last_to))) = last.and_then(|it| Some((it, it.change.values()?))) {
            if last.is_untouched() {
                // Who goes on writing doesn't choose between the two texts. Who starts from
                // theirs does.
                if let EditState::Conflict { theirs } = &last.state
                    && (change.is_written() || fields::is_written(theirs))
                    && !change.is_same(theirs, &to)
                    && !change.is_same(theirs, &change.values().unwrap_or_default().0)
                {
                    change.set_from(&from);
                    if change.is_same(&from, &to) && !change.does_more() {
                        return Ok(replace(saving, last, change, now)?);
                    }
                    let mut edit = last.clone();
                    (edit.change, edit.made) = (change, now);
                    write(saving, &edit)?;
                    return Ok(Some(edit.id));
                }
                change.set_from(match &last.state {
                    EditState::Conflict { theirs } => theirs,
                    _ => &from,
                });
                return Ok(replace(saving, last, change, now)?);
            }
            change.set_from(&last_to);
        }
        let (from, _) = change.values().unwrap_or_default();
        if change.is_same(&from, &to) && !change.does_more() {
            return Ok(None);
        }
    }
    if let Change::Items { add, remove, .. } = &change {
        for old in edits_of(saving, item)? {
            if old.is_refused() && old.change == change {
                delete(saving, old.id)?;
            }
        }
        if let Some(old) = edits_of(saving, item)?
            .into_iter()
            // A refused one stays, because something in it can be fine.
            .rfind(|edit| edit.subject() == new.subject() && !edit.is_refused())
            && old.is_untouched()
        {
            let before = value_before(saving, &old)?.unwrap_or_default();
            if let Some(merged) = merge_items(&old, &change, &before) {
                return Ok(replace(saving, &old, merged, now)?);
            }
        }
        if add.is_empty() && remove.is_empty() {
            return Ok(None);
        }
    }
    new.change = change;
    Ok(Some(insert(saving, &new)?))
}

/// Adds a change that says how something has to be. `is_change` is `false` when it is like that
/// already, as people see it.
fn add_wish(
    saving: &Transaction,
    new: Edit,
    earlier: Vec<Edit>,
    is_change: bool,
) -> Result<Option<i64>, StoreError> {
    let (refused, mut earlier): (Vec<_>, Vec<_>) = earlier.into_iter().partition(Edit::is_refused);
    for refused in refused {
        delete(saving, refused.id)?;
    }
    if !is_change {
        return Ok(earlier.pop().map(|last| last.id));
    }
    let is_link = |edit: &Edit| matches!(edit.change, Change::Link { .. });
    // Whether someone else watches isn't in the work item, so two that undo each other go away.
    // As one edit they would count that person twice.
    if let Change::Watch { person, on } = &new.change
        && let Some(last) = earlier.last()
        && last.is_untouched()
        && matches!(&last.change, Change::Watch { on: before, .. } if before != on)
        && person.id != me(saving)?.id
    {
        delete(saving, last.id)?;
        refresh_facts(saving, last.item)?;
        return Ok(None);
    }
    if let Some(mut last) = earlier.pop() {
        if new.change.link().is_some() && is_link(&last) == is_link(&new) {
            return Ok(Some(last.id));
        }
        if last.is_untouched() {
            if new.change.link().is_some() {
                delete(saving, last.id)?;
                refresh_facts(saving, last.item)?;
                // A link that wasn't removed yet stays as it is in Jira.
                return match is_link(&new) {
                    true => Ok(None),
                    false => Ok(Some(insert(saving, &new)?)),
                };
            }
            (last.change, last.state, last.made) = (new.change, EditState::Waiting, new.made);
            (last.tries, last.next_try) = (0, None);
            write(saving, &last)?;
            return Ok(Some(last.id));
        }
    } else if links::is_in_jira(saving, new.item, &new.change)? {
        return Ok(None);
    }
    Ok(Some(insert(saving, &new)?))
}

pub(super) fn blank(
    item: u64,
    key: String,
    summary: String,
    change: Change,
    now: DateTime<Utc>,
) -> Edit {
    Edit {
        id: 0,
        item,
        key,
        summary,
        change,
        state: EditState::Waiting,
        made: now,
        may_have_arrived: false,
        next_try: None,
        after: Vec::new(),
        there: None,
        tries: 0,
        first_try: None,
        last_try: None,
        marker: String::new(),
    }
}

/// Gives the id of the edit, which gets a marker of its own.
fn insert(saving: &Transaction, new: &Edit) -> Result<i64, StoreError> {
    let mut marker = [0; 16];
    getrandom::fill(&mut marker).map_err(|_| StoreError::Damaged)?;
    let marker = marker.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    });
    let sql = "INSERT INTO edit (item, key, summary, change, state, made, marker)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
    saving.prepare_cached(sql)?.execute(params![
        new.item as i64,
        new.key,
        new.summary,
        to_json(&new.change)?,
        to_json(&new.state)?,
        millis(new.made),
        marker,
    ])?;
    let id = saving.last_insert_rowid();
    // Someone who only watches isn't working on it.
    if !matches!(
        new.change,
        Change::Watch { .. } | Change::Vote { .. } | Change::Share { .. }
    ) {
        save_worked(saving, new.item, new.made)?;
    }
    Ok(id)
}

/// `before` is the list without either of them. `None` when the older one isn't about a list.
fn merge_items(old: &Edit, new: &Change, before: &Value) -> Option<Change> {
    let Change::Items { add, remove, .. } = new else {
        return None;
    };
    let mut merged = old.change.clone();
    let Change::Items {
        add: all,
        remove: gone,
        ..
    } = &mut merged
    else {
        return None;
    };
    fields::merge((all, gone), (add, remove), before);
    Some(merged)
}

/// Refuses a comment that a customer would read without anyone choosing that, and a note where Jira
/// has none. What Jirst doesn't know is found out when it goes to Jira.
fn check_readers(saving: &Transaction, item: u64, change: &Change) -> Result<(), EditError> {
    let is_text = change.is_new_comment() || matches!(change, Change::EditComment { .. });
    let now = match is_text {
        true => work_item_in_jira(saving, item)?,
        false => None,
    };
    let Some(now) = now else { return Ok(()) };
    let is_request = service::is_request(saving, &now)?;
    match change {
        Change::AddComment {
            to_customer: false, ..
        } if is_request == Some(true) => Err(EditError::ServiceSpace),
        Change::EditComment {
            id,
            to_customer: false,
            ..
        } if is_request == Some(true) => {
            // One that isn't sent keeps the readers it has. One we don't know could be a reply.
            let mut comments = now.fields["comment"]["comments"]
                .as_array()
                .into_iter()
                .flatten();
            let is_internal = comments.any(|it| it["id"] == **id && it["jsdPublic"] == false);
            let is_fine = is_internal || id.starts_with("edit-");
            is_fine.then_some(()).ok_or(EditError::ServiceSpace)
        }
        Change::AddNote { .. } if is_request == Some(false) => Err(EditError::NoRequest),
        _ => Ok(()),
    }
}

/// Puts a new choice in the place of one that Jira doesn't have.
fn replace(
    saving: &Transaction,
    old: &Edit,
    change: Change,
    now: DateTime<Utc>,
) -> Result<Option<i64>, StoreError> {
    let (_, old_to) = old.change.values().unwrap_or_default();
    let (from, to) = change.values().unwrap_or_default();
    let is_undone = match &change {
        Change::Items { add, remove, .. } => add.is_empty() && remove.is_empty(),
        _ => change.is_same(&from, &to) && !change.does_more(),
    };
    let is_move = matches!(old.change, Change::Status { .. });
    for mut next in waiting_for(saving, old.id)? {
        // It was written for another move.
        let is_for_other = is_move && next.change.is_new_comment() && !change.is_same(&old_to, &to);
        if is_undone || is_for_other {
            next.after.retain(|id| *id != old.id);
            set_after(saving, next.id, &next.after)?;
            fail(saving, next, &reason_behind(old))?;
        }
    }
    if is_undone {
        delete(saving, old.id)?;
        return Ok(None);
    }
    let mut edit = old.clone();
    (edit.change, edit.state, edit.made) = (change, EditState::Waiting, now);
    (edit.tries, edit.next_try) = (0, None);
    write(saving, &edit)?;
    Ok(Some(edit.id))
}

/// Removes a refused edit when someone makes a new choice. What was typed for it stays, unless
/// it comes back in the form of the new one.
fn make_way(saving: &Transaction, refused: &Edit, new: &Change) -> Result<(), StoreError> {
    if refused.change.is_text() || (refused.change.is_filled_in() && !new.has_form()) {
        return Ok(());
    }
    for next in waiting_for(saving, refused.id)? {
        if new.has_form() && next.change.is_new_comment() {
            delete(saving, next.id)?;
        }
    }
    delete(saving, refused.id)
}

/// Changes or takes back a comment, a link or logged time that Jira doesn't have yet.
fn change_unsent(saving: &Transaction, id: i64, change: Change) -> Result<Option<i64>, EditError> {
    let edit = read_edit(saving, id)?.filter(Edit::is_untouched);
    let mut edit = edit.ok_or(EditError::BeingSent)?;
    let new = match change {
        // A note stays one. A comment can become a reply to the customer, when someone saw that.
        Change::EditComment {
            to,
            to_customer: is_reply,
            ..
        } => match edit.change {
            Change::AddNote { .. } => Change::AddNote {
                text: service::as_text(&to),
            },
            Change::AddComment {
                to_customer,
                ref reply_to,
                ..
            } => Change::AddComment {
                body: to,
                to_customer: to_customer || is_reply,
                reply_to: reply_to.clone(),
            },
            _ => return Err(StoreError::Damaged.into()),
        },
        Change::EditTime { mut to, .. } => {
            if let (Change::LogTime(old), super::Left::Auto) = (&edit.change, to.left) {
                // What someone chose for the time that is left stays, and moves along with the rest.
                to.left = match old.left {
                    super::Left::Set(left) => {
                        super::Left::Set((left + old.seconds - to.seconds).max(0))
                    }
                    other => other,
                };
            }
            Change::LogTime(to)
        }
        Change::WebLink { url, title, .. } => Change::WebLink {
            id: None,
            url,
            title,
        },
        _ => {
            delete(saving, id)?;
            // It can be of the other work item of a link.
            refresh_facts(saving, edit.item)?;
            return Ok(None);
        }
    };
    if edit.is_refused() {
        let failed = failed_among(saving, &edit.after)?;
        edit.after.retain(|id| !failed.contains(id));
        set_after(saving, id, &edit.after)?;
    }
    edit.change = new;
    edit.state = EditState::Waiting;
    (edit.tries, edit.next_try) = (0, None);
    write(saving, &edit)?;
    Ok(Some(id))
}

/// What follows when a change doesn't happen: the next one about the same thing starts from the
/// value before it, and what waited for it waits for the person. Gives the keys of the work items
/// with those.
pub(super) fn undo(saving: &Transaction, edit: &Edit) -> Result<Vec<String>, StoreError> {
    // A refused one already had this. What waits for a new work item goes on waiting, because
    // that one stays where it is.
    if edit.is_refused() || edit.is_create() {
        return Ok(Vec::new());
    }
    if let Some((from, _)) = edit.change.values() {
        let before = match &edit.state {
            EditState::Conflict { theirs } => theirs,
            _ => &from,
        };
        rebase_next(saving, edit, before)?;
    }
    let mut keys = Vec::new();
    for next in waiting_for(saving, edit.id)? {
        keys.extend(fail(saving, next, &reason_behind(edit))?);
    }
    Ok(keys)
}

/// An edit can't go, because one that it waited for doesn't happen. The same for what waits for it.
pub(super) fn fail(
    saving: &Transaction,
    edit: Edit,
    reason: &str,
) -> Result<Vec<String>, StoreError> {
    if edit.is_refused() {
        return Ok(Vec::new());
    }
    let mut stopped = edit.clone();
    stopped.state = refused(reason);
    write(saving, &stopped)?;
    let mut keys = undo(saving, &edit)?;
    refresh_facts(saving, edit.item)?;
    // Without this choice of a parent, two new ones can be below each other. Then the other choice
    // can't happen either.
    if is_in_circle(saving, edit.item)?
        && let Some(choice) = create::choice_above(saving, edit.item)?
    {
        keys.extend(fail(saving, choice, CHANGE_FAILED)?);
    }
    keys.push(edit.key);
    Ok(keys)
}

pub(super) fn reason_behind(edit: &Edit) -> String {
    match &edit.change {
        Change::Status { .. } | Change::Action { .. } => MOVE_FAILED.into(),
        Change::AddFile { name, .. } => format!("Jira doesn't have {name}"),
        _ => CHANGE_FAILED.into(),
    }
}

/// Lets a refused edit wait again, from the value of now, with what was refused because of it.
pub(super) fn go_again(saving: &Transaction, edit: &mut Edit) -> Result<(), EditError> {
    edit.state = EditState::Waiting;
    if let Some(now) = value_before(saving, edit)? {
        edit.change.set_from(&now);
    }
    if let Some((_, to)) = edit.change.values() {
        rebase_next(saving, edit, &to)?;
    }
    write(saving, edit)?;
    if edit.is_create() {
        // Nothing is refused because of it, so what is refused has a reason of its own.
        return Ok(());
    }
    for mut next in waiting_for(saving, edit.id)? {
        if next.is_refused() && failed_among(saving, &next.after)?.is_empty() {
            go_again(saving, &mut next)?;
            refresh_facts(saving, next.item)?;
            if is_in_circle(saving, next.item)? {
                return Err(EditError::Circle);
            }
        }
    }
    Ok(())
}

/// Makes the next change of the same thing start from this value.
fn rebase_next(saving: &Transaction, edit: &Edit, value: &Value) -> Result<(), StoreError> {
    let later = edits_of(saving, edit.item)?.into_iter().find(|later| {
        later.id > edit.id
            && later.subject() == edit.subject()
            && !later.is_refused()
            && later.change.values().is_some()
    });
    if let Some(mut later) = later {
        later.change.set_from(value);
        write(saving, &later)?;
    }
    Ok(())
}

/// The waiting changes of the time that is left which start from what we show, with that value.
fn time_left(saving: &Transaction, item: u64) -> Result<Vec<(i64, Value)>, StoreError> {
    let mut all = Vec::new();
    for edit in edits_of(saving, item)? {
        if edit.state == EditState::Waiting
            && edit.change.field() == Some(REMAINING)
            && let Some((from, _)) = edit.change.values()
            && let Some(before) = value_before(saving, &edit)?
            && fields::same(REMAINING, &from, &before)
        {
            all.push((edit.id, before));
        }
    }
    Ok(all)
}

/// Lets those start from what we show now, because logged time before them changed. Otherwise our
/// own change would look like one of someone else.
fn follow_time_left(saving: &Transaction, all: Vec<(i64, Value)>) -> Result<(), StoreError> {
    for (id, old) in all {
        if let Some(mut edit) = read_edit(saving, id)?
            && edit.state == EditState::Waiting
            // Otherwise it starts from what someone else chose.
            && let Some((from, _)) = edit.change.values()
            && fields::same(REMAINING, &from, &old)
            && let Some(now) = value_before(saving, &edit)?
            && !fields::same(REMAINING, &now, &old)
        {
            edit.change.set_from(&now);
            write(saving, &edit)?;
        }
    }
    Ok(())
}

/// The value that a change starts from: the one in Jira, with the earlier edits.
pub(super) fn value_before(saving: &Transaction, edit: &Edit) -> Result<Option<Value>, StoreError> {
    let Some(mut item) = crate::store::work_item_in_jira(saving, edit.item)? else {
        return Ok(None);
    };
    let mut earlier = edits_of(saving, edit.item)?;
    earlier.retain(|earlier| earlier.id < edit.id);
    let nobody = Person {
        id: String::new(),
        name: String::new(),
        email: None,
    };
    apply(saving, &mut item, &earlier, &nobody, &WorkTime::default())?;
    value_in(saving, &item, &edit.change)
}

/// The value that a change is about, as a work item has it.
pub(super) fn value_in(
    db: &Connection,
    item: &WorkItem,
    change: &Change,
) -> Result<Option<Value>, StoreError> {
    Ok(match change {
        Change::Status { .. } => Some(item.fields["status"].clone()),
        Change::Assignee { .. } => Some(item.fields["assignee"].clone()),
        Change::EditComment { id, .. } | Change::DeleteComment { id, .. } => {
            let comments = item.fields["comment"]["comments"].as_array();
            let comment = comments.and_then(|all| all.iter().find(|it| it["id"] == **id));
            comment.map(|comment| comment["body"].clone())
        }
        Change::EditTime { id, .. } | Change::RemoveTime { id, .. } => {
            let entries = item.fields["worklog"]["worklogs"].as_array();
            entries.and_then(|all| all.iter().find(|it| it["id"] == **id).cloned())
        }
        Change::Items { field, .. } => Some(item.fields[field.as_str()].clone()),
        Change::Field { field, .. } | Change::Estimate { field, .. } => {
            Some(fields::only_open(db, &item.fields[field.as_str()])?)
        }
        Change::Epic {
            colour: Some(_), ..
        } => epics::colour_field(db)?.map(|field| item.fields[field].clone()),
        Change::Action { .. }
        | Change::Rank { .. }
        | Change::OnBoard { .. }
        | Change::Epic { .. }
        | Change::AddComment { .. }
        | Change::AddNote { .. }
        | Change::Create(_)
        | Change::Link { .. }
        | Change::Unlink { .. }
        | Change::WebLink { .. }
        | Change::RemoveWebLink { .. }
        | Change::LogTime(_)
        | Change::Watch { .. }
        | Change::Vote { .. }
        | Change::Share { .. }
        | Change::AddFile { .. }
        | Change::RemoveFile { .. }
        | Change::Move(_)
        | Change::Archive
        | Change::Restore
        | Change::Delete { .. } => None,
    })
}

fn refused(reason: &str) -> EditState {
    EditState::Refused {
        reason: reason.into(),
    }
}

/// Back to waiting, after a try that is over.
fn let_wait(edit: &mut Edit) {
    if edit.state == EditState::Sending {
        let unclear = edit.change.leaves_no_trace() && edit.may_have_arrived;
        edit.state = match unclear {
            true => EditState::Unsure,
            false => EditState::Waiting,
        };
    }
}

/// The edits that wait for this one.
pub(super) fn waiting_for(db: &Connection, id: i64) -> Result<Vec<Edit>, StoreError> {
    let filter = "WHERE edit.id IN (SELECT edit FROM edit_after WHERE waits_for = ?1)";
    read_edits(db, filter, [id])
}

pub(super) fn set_after(saving: &Transaction, id: i64, after: &[i64]) -> Result<(), StoreError> {
    let sql = "DELETE FROM edit_after WHERE edit = ?1";
    saving.prepare_cached(sql)?.execute([id])?;
    let sql = "INSERT OR IGNORE INTO edit_after (edit, waits_for) VALUES (?1, ?2)";
    for waits_for in after {
        saving.prepare_cached(sql)?.execute([id, *waits_for])?;
    }
    Ok(())
}

/// Whether an edit of this work item waits for itself, through others.
pub(super) fn is_in_circle(db: &Connection, item: u64) -> Result<bool, StoreError> {
    let sql = "WITH RECURSIVE reach (start, at) AS (
                   SELECT edit, waits_for FROM edit_after
                       WHERE edit IN (SELECT id FROM edit WHERE item = ?1)
                   UNION SELECT start, waits_for FROM reach JOIN edit_after ON edit = at)
               SELECT 1 FROM reach WHERE start = at";
    Ok(db.prepare_cached(sql)?.exists([item as i64])?)
}

/// Which of these edits make a work item.
pub(super) fn creates(db: &Connection, ids: &[i64]) -> Result<Vec<i64>, StoreError> {
    those(db, ids, Edit::is_create)
}

/// Which of these edits are refused. A new work item isn't one, because what waits for it goes on
/// waiting.
pub(super) fn failed_among(db: &Connection, ids: &[i64]) -> Result<Vec<i64>, StoreError> {
    those(db, ids, |edit| edit.is_refused() && !edit.is_create())
}

fn those(
    db: &Connection,
    ids: &[i64],
    wanted: impl Fn(&Edit) -> bool,
) -> Result<Vec<i64>, StoreError> {
    let mut found = Vec::new();
    for id in ids {
        found.extend(read_edit(db, *id)?.filter(&wanted).map(|edit| edit.id));
    }
    Ok(found)
}

/// Brings what follows from the edits of a work item up to date.
pub(super) fn refresh_facts(saving: &Transaction, item: u64) -> Result<(), StoreError> {
    refresh(saving, item, true)
}

/// The same after a change that [keeps the words](Change::keeps_words) that search finds. Those take
/// most of the time.
fn refresh_place(saving: &Transaction, item: u64) -> Result<(), StoreError> {
    refresh(saving, item, false)
}

fn refresh(saving: &Transaction, item_id: u64, words: bool) -> Result<(), StoreError> {
    if is_new(item_id) {
        create::wait_for_parent(saving, item_id)?;
    }
    let Some(item) = crate::store::work_item_in_jira(saving, item_id)? else {
        return Ok(());
    };
    // They are in the sprint that this one is in.
    let subtasks = subtasks_of(saving, item_id)?;
    let edits = match subtasks.is_empty() {
        true => Vec::new(),
        false => edits_of(saving, item_id)?,
    };
    match words {
        true => save_facts(saving, &item)?,
        false => {
            let item = with_edits(saving, item)?;
            // Who has it decides which comments wait for an answer.
            if write_facts(saving, &item)? {
                save_talk(saving, &item)?;
            }
        }
    }
    for subtask in subtasks {
        if let Some(subtask) = crate::store::work_item_in_jira(saving, subtask)? {
            let sql = "SELECT 1 FROM facts WHERE id = ?1";
            let was_seen = saving.prepare_cached(sql)?.exists([subtask.id as i64])?;
            let subtask = with_edits_and(saving, subtask, &edits)?;
            // It comes back when its parent isn't deleted or archived after all.
            if write_facts(saving, &subtask)? && !was_seen {
                save_words(saving, &subtask)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn all_edits(db: &Connection) -> Result<Vec<Edit>, StoreError> {
    read_edits(db, "", [])
}

/// Their summary is the one from when they were made.
pub(crate) fn edits_of(db: &Connection, item: u64) -> Result<Vec<Edit>, StoreError> {
    read_with(db, "summary", "WHERE item = ?1", [item as i64])
}

/// The edits of a work item, and the links to it that someone made or removed on another one.
fn edits_about(db: &Connection, item: u64) -> Result<Vec<Edit>, StoreError> {
    let filter = format!("WHERE item = ?1 OR {OTHER_END} = ?1");
    // Nearly always there are none, and this says so many times faster than reading them.
    let mut any = db.prepare_cached(&format!("SELECT 1 FROM edit {filter}"))?;
    match any.exists([item as i64])? {
        true => read_with(db, "summary", &filter, [item as i64]),
        false => Ok(Vec::new()),
    }
}

pub(super) fn read_edit(db: &Connection, id: i64) -> Result<Option<Edit>, StoreError> {
    Ok(read_edits(db, "WHERE edit.id = ?1", [id])?.pop())
}

pub(super) fn read_edits(
    db: &Connection,
    filter: &str,
    values: impl rusqlite::Params,
) -> Result<Vec<Edit>, StoreError> {
    read_with(db, NEWEST_SUMMARY, filter, values)
}

fn read_with(
    db: &Connection,
    summary: &str,
    filter: &str,
    values: impl rusqlite::Params,
) -> Result<Vec<Edit>, StoreError> {
    let select = SELECT.replace("{summary}", summary);
    let mut query = db.prepare_cached(&format!("{select} {filter} ORDER BY edit.id"))?;
    let rows = query.query_map(values, |row| Ok(read(row)))?;
    rows.map(|row| row?).collect()
}

fn read(row: &Row) -> Result<Edit, StoreError> {
    let time = |at: usize| -> Result<Option<DateTime<Utc>>, StoreError> {
        let millis: Option<i64> = row.get(at)?;
        let time = millis.map(DateTime::from_timestamp_millis);
        time.map(|time| time.ok_or(StoreError::Damaged)).transpose()
    };
    Ok(Edit {
        id: row.get(0)?,
        item: row.get::<_, i64>(1)? as u64,
        key: row.get(2)?,
        summary: row.get(3)?,
        change: from_json(&row.get::<_, String>(4)?)?,
        state: from_json(&row.get::<_, String>(5)?)?,
        made: time(6)?.ok_or(StoreError::Damaged)?,
        may_have_arrived: row.get(7)?,
        tries: row.get(8)?,
        first_try: time(9)?,
        last_try: time(10)?,
        next_try: time(11)?,
        marker: row.get(12)?,
        after: from_json(&row.get::<_, String>(13)?)?,
        there: row
            .get::<_, Option<String>>(14)?
            .map(|there| from_json(&there))
            .transpose()?,
    })
}

pub(super) fn write(saving: &Transaction, edit: &Edit) -> Result<(), StoreError> {
    let sql = "UPDATE edit SET change = ?2, state = ?3, may_have_arrived = ?4, tries = ?5,
                   first_try = ?6, last_try = ?7, next_try = ?8, made = ?9 WHERE id = ?1";
    saving.prepare_cached(sql)?.execute(params![
        edit.id,
        to_json(&edit.change)?,
        to_json(&edit.state)?,
        edit.may_have_arrived,
        edit.tries,
        edit.first_try.map(millis),
        edit.last_try.map(millis),
        edit.next_try.map(millis),
        millis(edit.made),
    ])?;
    Ok(())
}

pub(super) fn delete(saving: &Transaction, id: i64) -> Result<(), StoreError> {
    for sql in [
        "DELETE FROM edit WHERE id = ?1",
        // What waited for it goes on without it.
        "DELETE FROM edit_after WHERE edit = ?1 OR waits_for = ?1",
    ] {
        saving.prepare_cached(sql)?.execute([id])?;
    }
    Ok(())
}

fn write_transitions(
    db: &Connection,
    item: u64,
    status: &str,
    all: &[Transition],
) -> Result<(), StoreError> {
    let sql = "INSERT OR REPLACE INTO transitions (item, status, list, at)
               VALUES (?1, ?2, ?3, ?4)";
    let values = params![item as i64, status, to_json(&all)?, millis(Utc::now())];
    db.prepare_cached(sql)?.execute(values)?;
    Ok(())
}

fn millis(time: DateTime<Utc>) -> i64 {
    time.timestamp_millis()
}

fn to_json(value: &impl Serialize) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|_| StoreError::Damaged)
}

fn from_json<T: DeserializeOwned>(json: &str) -> Result<T, StoreError> {
    serde_json::from_str(json).map_err(|_| StoreError::Damaged)
}
