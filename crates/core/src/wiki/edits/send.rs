//! The part of sync that sends the queue. Only this changes something in Confluence.

use std::{cell::Cell, time::Duration};

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::Value;
use ureq::http::Method;

use super::{Arrived, EMOJI, Next, RESTRICT, Why, WikiEdit, WikiState, step};
use crate::{
    api::{ApiError, Client, Failed},
    store::StoreError,
    wiki::{
        Asked, Content, Life, Text, WikiAsk,
        layers::Followed,
        sync::{AFTER_JIRA, Halt, Part, WikiEvent, WikiSyncer},
    },
};

/// How long a request without an answer can still arrive.
const CAN_ARRIVE: TimeDelta = TimeDelta::minutes(2);

/// A page or blog post as the site has it now.
pub(in crate::wiki) enum Place {
    Here(Box<Content>, Text),
    Not(Why),
}

/// `null` is a request without a body.
fn some(body: &Value) -> Option<&Value> {
    Some(body).filter(|it| !it.is_null())
}

/// Sends a request that changes something, and tells whether it may have arrived when it failed.
pub(super) fn write_once(
    site: &WikiAsk,
    send: impl FnOnce(&Client) -> Result<Value, Failed>,
) -> (Result<Value, Asked>, bool) {
    let may_have_arrived = Cell::new(false);
    let answer = site.ask(|client| {
        send(client).map_err(|failed| {
            may_have_arrived.set(failed.may_have_arrived);
            match failed.error {
                ApiError::Refused { status: 403, .. } => ApiError::NotAllowed,
                ApiError::Refused { status: 404, .. } => ApiError::NotFound,
                error => error,
            }
        })
    });
    (answer, may_have_arrived.get())
}

impl WikiSyncer {
    /// Sends every edit that can go. One that fails by itself waits, and the others go on.
    pub(in crate::wiki) fn send_edits(&mut self) -> Result<(), Halt> {
        self.finish_upload()?;
        let mut tried = self.files_in_line()?;
        while let (Some(edit), _) = self.store.next_edit(self.now(), &tried)? {
            if !self.is_mine {
                self.check_sign_in()?;
                self.is_mine = true;
            }
            tried.push(edit.id);
            let next = self.send_edit(&edit);
            let stopped = !matches!(next, Ok(Next::Done));
            let done = self.came_of(&edit, next);
            self.way.tell(WikiEvent::Edits);
            self.way.tell(WikiEvent::Changed(vec![edit.content]));
            // The tree showed its lock or its emoji before Confluence had it.
            if stopped
                && [RESTRICT, EMOJI].contains(&&*edit.step)
                && let Some(space) = self.store.space_of(edit.content)?
            {
                self.way.tell(WikiEvent::Tree(space));
            }
            done?;
            self.breathe()?;
            // One file at a time.
            if self.upload.is_some() {
                tried.extend(self.files_in_line()?);
            }
        }
        Ok(())
    }

    /// How long until an edit can go. `None` when none waits for a time.
    pub(in crate::wiki) fn edits_due(&self) -> Option<Duration> {
        let now = self.now();
        let (edit, soonest) = self
            .store
            .next_edit(now, &self.files_in_line().ok()?)
            .ok()?;
        match edit {
            Some(_) => Some(Duration::ZERO),
            None => Some((soonest? - now).to_std().unwrap_or_default()),
        }
    }

    fn send_edit(&mut self, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some(step) = step(&edit.step) else {
            return Ok(Next::Dropped);
        };
        if edit.is_same() {
            return Ok(Next::Done);
        }
        let arrived = match edit.may_have_arrived {
            true => step.arrived(self, edit)?,
            false => Arrived::No,
        };
        let next = match arrived {
            Arrived::Yes => Next::Done,
            Arrived::Unknown => return Ok(Next::Stop(WikiState::Unsure)),
            Arrived::Stop(state) => return Ok(Next::Stop(state)),
            Arrived::LookAgain(wait) => return Ok(Next::Later(wait)),
            Arrived::NotYet => {
                let left = edit.last_try.map(|at| at + CAN_ARRIVE - self.now());
                let left = left.filter(|it| *it > TimeDelta::zero() && *it <= CAN_ARRIVE);
                match left.and_then(|it| it.to_std().ok()) {
                    Some(left) => return Ok(Next::Later(left)),
                    None => step.send(self, edit)?,
                }
            }
            Arrived::No => {
                let now = self.store.edit(edit.id)?.map(|it| it.state);
                if let Some(state @ WikiState::Refused(_)) = now {
                    return Ok(Next::Stop(state));
                }
                self.store.never_arrived(edit.id)?;
                let edit = WikiEdit {
                    may_have_arrived: false,
                    ..edit.clone()
                };
                step.send(self, &edit)?
            }
        };
        match (next, self.store.edit(edit.id)?) {
            (Next::Done, Some(edit)) => step.after(self, &edit),
            (next, _) => Ok(next),
        }
    }

    /// Saves what came of an edit. An error here is one that stops all of them.
    pub(super) fn came_of(
        &mut self,
        edit: &WikiEdit,
        next: Result<Next, Halt>,
    ) -> Result<(), Halt> {
        let id = edit.id;
        let why = match next {
            Ok(Next::Done) => return Ok(self.store.remove_edit(id)?),
            Ok(Next::Dropped | Next::OnItsWay) => return Ok(()),
            Ok(Next::Stop(state)) => {
                self.store.stop_edit(id, &state)?;
                return Ok(self.store.leave_to_later(edit)?);
            }
            Ok(Next::Later(wait)) => {
                let at = self.now() + TimeDelta::from_std(wait).unwrap_or(CAN_ARRIVE);
                return Ok(self.store.wait_until(id, at)?);
            }
            Err(Halt::Asked(why)) => why,
            // Something of this page can't be read, and that says nothing about the others.
            Err(Halt::Store(StoreError::Damaged)) => {
                return Ok(self.store.failed_edit(id, self.now())?);
            }
            Err(halt) => return Err(halt),
        };
        let refused = match why {
            Asked::SignIn | Asked::SlowDown { .. } => return Err(why.into()),
            Asked::Gone => Why::Gone,
            Asked::NotAllowed => Why::NotAllowed,
            // Someone else was first, or two requests met. These pass.
            Asked::Refused {
                status: 408 | 409 | 423 | 425,
                ..
            } => return Ok(self.store.failed_edit(id, self.now())?),
            Asked::Refused { messages, .. } => Why::Said(messages.join(" ")),
            Asked::Offline | Asked::Unexpected(_) => {
                // Without a connection this fails too, and then nothing can go. Otherwise it is
                // this one that Confluence has trouble with.
                self.check_sign_in()?;
                return Ok(self.store.failed_edit(id, self.now())?);
            }
        };
        self.store.stop_edit(id, &WikiState::Refused(refused))?;
        Ok(self.store.leave_to_later(edit)?)
    }

    /// Sends the request that changes something. `None` when the person took the edit back.
    pub(in crate::wiki) fn write(
        &mut self,
        edit: &WikiEdit,
        method: Method,
        path: &str,
        body: &Value,
    ) -> Result<Option<Value>, Halt> {
        self.write_with(edit, |client| {
            client.change(method.clone(), path, some(body))
        })
    }

    /// The same for a request that isn't JSON. `send` can go more than once.
    pub(in crate::wiki) fn write_with(
        &mut self,
        edit: &WikiEdit,
        send: impl Fn(&Client) -> Result<Value, Failed>,
    ) -> Result<Option<Value>, Halt> {
        self.way.check_stop()?;
        if !self.store.trying_edit(edit.id, self.now())? {
            return Ok(None);
        }
        self.store.pace(edit, self.now())?;
        let answer = self.write_as_often(send);
        match answer {
            Ok(answer) => Ok(Some(answer)),
            Err((halt, may_have_arrived)) => {
                // An earlier try can still arrive, whatever happened to this one.
                if !may_have_arrived && !edit.may_have_arrived {
                    self.store.never_arrived(edit.id)?;
                }
                Err(halt)
            }
        }
    }

    /// The same for one that can't do harm twice. Tells with an error whether it may have arrived.
    pub(in crate::wiki) fn write_again(
        &mut self,
        method: Method,
        path: &str,
        body: &Value,
    ) -> Result<Value, (Halt, bool)> {
        self.write_as_often(|client| client.change(method.clone(), path, some(body)))
    }

    pub(in crate::wiki) fn write_as_often(
        &mut self,
        send: impl Fn(&Client) -> Result<Value, Failed>,
    ) -> Result<Value, (Halt, bool)> {
        loop {
            let (answer, may_have_arrived) = write_once(&self.way.site, &send);
            match answer {
                Ok(answer) => return Ok(answer),
                Err(Asked::SlowDown { wait }) if !may_have_arrived => {
                    let paused = self.pause(wait + AFTER_JIRA);
                    paused.map_err(|halt| (halt, false))?;
                }
                Err(why) => return Err((why.into(), may_have_arrived)),
            }
        }
    }

    /// A page or blog post as the site has it now, also when it is in the trash.
    pub(in crate::wiki) fn look_anywhere(
        &mut self,
        id: u64,
    ) -> Result<Option<(Content, Option<Text>)>, Halt> {
        let known = self.store.known_kind(id)?;
        let found = match self.ask_one(known, id) {
            Err(Halt::Asked(Asked::Gone)) => None,
            found => found?,
        };
        if found.is_none() {
            self.check_sign_in()?;
        }
        Ok(found)
    }

    pub(in crate::wiki) fn look_at(&mut self, id: u64) -> Result<Place, Halt> {
        Ok(match self.look_anywhere(id)? {
            None => Place::Not(Why::Gone),
            Some((page, _)) if page.status == Life::Trashed => Place::Not(Why::Trashed),
            Some((page, Some(text))) => Place::Here(Box::new(page), text),
            Some((_, None)) => {
                let why = "a page without a text that Jirst can read";
                return Err(Asked::Unexpected(why.into()).into());
            }
        })
    }

    /// Has the copy get what the site has now, after a change of our own.
    pub(in crate::wiki) fn refresh(&mut self, id: u64) -> Result<(), Halt> {
        if let Some((page, text)) = self.look_anywhere(id)? {
            self.put(&[page])?;
            // Search still has what was there before.
            self.knows_extras(id);
            self.take_texts(&text.map(|it| (id, it)).into_iter().collect::<Vec<_>>())?;
            self.ask_extras(id);
            self.wake(Part::Extras);
        }
        Ok(())
    }

    /// Stores texts of the site, and has everything that this person wrote on them follow. Gives
    /// the ids of what it stored.
    pub(in crate::wiki) fn take_texts(&mut self, texts: &[(u64, Text)]) -> Result<Vec<u64>, Halt> {
        let taken = self.store.take_texts(texts)?;
        for (id, followed) in &taken.followed {
            self.tell_lost(*id, followed);
        }
        if taken.changes_edits {
            self.wake(Part::Edits);
            self.way.tell(WikiEvent::Edits);
        }
        Ok(taken.stored)
    }

    pub(in crate::wiki) fn tell_lost(&self, page: u64, followed: &Followed) {
        if !followed.lost.is_empty() {
            let lost = followed.lost.clone();
            self.way.tell(WikiEvent::CommentsLost(page, lost));
        }
    }

    pub(in crate::wiki) fn now(&self) -> DateTime<Utc> {
        Utc::now() + self.ahead
    }
}
