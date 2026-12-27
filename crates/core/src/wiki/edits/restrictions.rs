//! Who may see and edit something. Only what this person changed goes out, never the whole list,
//! so that someone whom a colleague just took off stays off.
//!
//! To close a page its list goes first and then the state, and to open it too: until the state
//! changes, nobody sees more than before. What takes this person's own right away goes last.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{Arrived, Next, NotNow, RESTRICT, Step, Undo, Why, WikiEdit, around::Set, refuse};
use crate::{
    store::StoreError,
    wiki::{
        Access, Allowed, Asked, Content, Limits, Principal, Restrictions, Store,
        calls::restrictions::{Request, Requests, of},
        store::read_content,
        sync::{Halt, WikiSyncer},
    },
};

/// One side of a change: only what differs, by [`Principal::key`], and all of it to show.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Side {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    state: Option<Access>,
    /// Whether they may edit. `None` for someone who isn't on the list.
    who: BTreeMap<String, Option<bool>>,
    all: Restrictions,
}

impl Side {
    fn read(data: &Value) -> Result<Side, StoreError> {
        serde_json::from_value(data.clone()).map_err(|_| StoreError::Damaged)
    }

    fn lay(&self, on: &mut Restrictions) {
        on.access = self.state.unwrap_or(on.access);
        for (key, may_edit) in &self.who {
            on.all.retain(|it| it.who.key() != *key);
            let who = Principal::read(key);
            let new = who.zip(*may_edit);
            on.all
                .extend(new.map(|(who, may_edit)| Allowed { who, may_edit }));
        }
    }
}

/// Both sides of a change from one to the other.
fn sides(from: &Restrictions, to: &Restrictions) -> [Side; 2] {
    let mut sides = [from, to].map(|it| Side {
        all: it.clone(),
        ..Side::default()
    });
    if from.access != to.access {
        sides[0].state = Some(from.access);
        sides[1].state = Some(to.access);
    }
    for who in from.all.iter().chain(&to.all).map(|it| &it.who) {
        let rights = [from, to].map(|it| it.right_of(who));
        if rights[0] != rights[1] {
            for (side, right) in sides.iter_mut().zip(rights) {
                side.who.insert(who.key(), right);
            }
        }
    }
    sides
}

impl Restrictions {
    fn right_of(&self, who: &Principal) -> Option<bool> {
        let mut all = self.all.iter();
        all.find(|it| it.who == *who).map(|it| it.may_edit)
    }

    /// What someone may do by it, on its list or not: `None` for nothing, and else whether they may
    /// edit.
    fn lets(&self, who: Option<&Principal>) -> Option<bool> {
        let own = who.and_then(|it| self.right_of(it));
        match self.access {
            Access::Everyone => Some(true),
            Access::OnlySee => Some(own == Some(true)),
            Access::Nothing => own,
        }
    }

    /// Whether this person can edit by it. A group can have them in it, so that is a yes.
    fn may_let_edit(&self, me: &Principal) -> bool {
        self.access == Access::Everyone
            || self.right_of(me) == Some(true)
            || self
                .all
                .iter()
                .any(|it| it.may_edit && matches!(it.who, Principal::Group(_)))
    }
}

/// Whether `new` lets anyone see or edit more than `old`. Yes when one of them can't be read.
pub(super) fn shows_more(old: &Value, new: &Value) -> bool {
    let (Ok(old), Ok(new)) = (Side::read(old), Side::read(new)) else {
        return true;
    };
    let (old, new) = (old.all, new.all);
    let named = old.all.iter().chain(&new.all).map(|it| Some(&it.who));
    let mut all = named.chain([None]);
    all.any(|who| new.lets(who) > old.lets(who))
}

impl Store {
    /// Changes who may see and edit it. `from` is what the site gave when the person started, laid
    /// over with [`Store::restrictions_now`], and `me` is this person.
    ///
    /// Who closes a page is on its list, also when `to` forgot them. It gives
    /// [`NotNow::LocksYouOut`] when they take themselves off. After a question that names what
    /// they lose, `locks_out` does it anyway.
    pub fn restrict(
        &mut self,
        content: u64,
        (from, to): (&Restrictions, &Restrictions),
        me: &str,
        locks_out: bool,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        let me = Principal::Person(me.into());
        let mut to = to.clone();
        let is_closing = from.access == Access::Everyone && to.access != Access::Everyone;
        let is_named = [from, &to].iter().any(|it| it.right_of(&me).is_some());
        if is_closing && !is_named && !locks_out {
            to.all.push(Allowed {
                who: me.clone(),
                may_edit: true,
            });
        }
        if from.may_let_edit(&me) && !to.may_let_edit(&me) && !locks_out {
            return Ok(Err(NotNow::LocksYouOut));
        }
        if *from == to {
            return self.set(&[], now);
        }
        let [from, to] = sides(from, &to).map(|it| json!(it));
        let mut set = Set::new(content, RESTRICT, from, to);
        set.data["me"] = me.key().into();
        set.data["locks_out"] = locks_out.into();
        self.set(&[set], now)
    }

    /// "Go on", for one that was refused with [`Why::LocksYouOut`].
    pub fn restrict_anyway(&mut self, id: i64) -> Result<(), StoreError> {
        let Some(mut edit) = self.edit(id)? else {
            return Ok(());
        };
        edit.data["locks_out"] = true.into();
        self.set_edit_data(id, &edit.data)?;
        self.retry(id)
    }

    /// What [`restrictions::of`](crate::wiki::calls::restrictions::of) gave, with what waits.
    pub fn restrictions_now(
        &self,
        content: u64,
        mut asked: Restrictions,
    ) -> Result<Restrictions, StoreError> {
        for edit in super::rows::edits_of(&self.db, content)? {
            if edit.step == RESTRICT && edit.is_going() {
                Side::read(edit.to())?.lay(&mut asked);
            }
        }
        Ok(asked)
    }

    /// Who may see and edit something and everything above it, as the copy knows it, from itself
    /// up. `None` when that isn't known, also for a parent that this person can't see.
    pub fn restrictions(&self, content: u64) -> Result<Vec<(u64, Option<Limits>)>, StoreError> {
        let mut all: Vec<(u64, Option<Limits>)> = Vec::new();
        let mut next = Some(content);
        while let Some(id) = next {
            // Halfway through a move, two pages can be each other's parent.
            if all.iter().any(|it| it.0 == id) {
                break;
            }
            let content = self.content(id)?;
            next = content.as_ref().and_then(|it| it.parent);
            all.push((id, content.and_then(|it| it.limits)));
        }
        Ok(all)
    }

    fn put_limits(&mut self, content: u64, limits: Limits) -> Result<bool, StoreError> {
        let change = self.change()?;
        let Some(mut content) = read_content(&change, content)? else {
            return Ok(false);
        };
        content.limits = Some(limits);
        let is_changed = super::put_content(&change, &content)?;
        change.commit()?;
        Ok(is_changed)
    }
}

/// The requests that are left, in their order.
fn left(edit: &WikiEdit, site: &Restrictions, requests: &Requests) -> Result<Vec<Request>, Halt> {
    let to = Side::read(edit.to())?;
    let changes = to
        .who
        .iter()
        .filter_map(|(key, right)| Some((Principal::read(key)?, *right)));
    let changes = changes.filter(|(who, right)| site.right_of(who) != *right);
    // Without it, the rest can't be done any more.
    let is_last =
        |who: &Principal, right: Option<bool>| edit.data["me"] == who.key() && right != Some(true);
    let (last, first): (Vec<_>, Vec<_>) = changes.partition(|(who, right)| is_last(who, *right));
    let of = |some: Vec<(Principal, Option<bool>)>| {
        let (allow, remove): (Vec<_>, Vec<_>) = some.into_iter().partition(|it| it.1.is_some());
        let allow = allow.into_iter().map(|(who, right)| Allowed {
            who,
            may_edit: right == Some(true),
        });
        let allow: Vec<_> = allow.collect();
        let mut all = Vec::new();
        if !allow.is_empty() {
            all.push(requests.allow(&allow));
        }
        all.extend(remove.iter().map(|(who, _)| requests.remove(who)));
        all
    };
    let state = to.state.filter(|it| *it != site.access);
    let state = state.map(|it| requests.open_to(it));
    Ok(of(first).into_iter().chain(state).chain(of(last)).collect())
}

pub(super) struct Restrict;

impl Restrict {
    fn locks_out(edit: &WikiEdit) -> bool {
        edit.data["locks_out"] == true
    }

    /// What the site has and what is left to do. `None` when this person can't see it.
    fn look(
        to: &mut WikiSyncer,
        edit: &WikiEdit,
    ) -> Result<Option<(Restrictions, Vec<Request>)>, Halt> {
        let id = edit.content;
        let kind = match to.store.known_kind(id)? {
            Some(kind) => kind,
            None => match to.look_anywhere(id)? {
                Some((it, _)) => it.kind,
                None => return Ok(None),
            },
        };
        let site = match to.ask(|client| of(client, kind, id)) {
            Err(Halt::Asked(Asked::Gone)) => return Ok(None),
            site => site?,
        };
        let requests =
            Requests::new(kind, id, Restrict::locks_out(edit)).map_err(|_| Asked::Gone)?;
        let left = left(edit, &site, &requests)?;
        Ok(Some((site, left)))
    }
}

impl Step for Restrict {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some((site, left)) = Restrict::look(to, edit)? else {
            return Ok(refuse(to.why_not(edit.content)?));
        };
        let is_open = [site.access, Side::read(edit.to())?.all.access] == [Access::Everyone; 2];
        for (n, (method, path, body)) in left.into_iter().enumerate() {
            let is_removal = method == Method::DELETE;
            let halt = match to.write(edit, method, &path, &body) {
                Ok(Some(_)) => continue,
                Ok(None) => return Ok(Next::Dropped),
                Err(halt) => halt,
            };
            let why = match halt {
                Halt::Asked(Asked::Gone) => match to.why_not(edit.content)? {
                    // Its list says nothing while it is open, so the publish behind this can go.
                    Why::NotAllowed if is_open && is_removal => continue,
                    // It is there, so this is the plan of the site, or this person's rights.
                    Why::NotAllowed => Why::CantRestrict,
                    why => why,
                },
                // The name of the question, which isn't translated.
                Halt::Asked(Asked::Refused {
                    status: 400,
                    messages,
                }) if messages.iter().any(|it| it.contains("allow-self-lockout")) => {
                    Why::LocksYouOut
                }
                Halt::Asked(Asked::Refused {
                    status: 400,
                    messages,
                }) => Why::Said(messages.join(" ")),
                halt => return Err(halt),
            };
            if n > 0 {
                // A part of it is done.
                self.after(to, edit)?;
            }
            return Ok(refuse(why));
        }
        Ok(Next::Done)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        Ok(match Restrict::look(to, edit)? {
            Some((_, left)) => Arrived::when(left.is_empty()),
            // Who shuts themselves out doesn't see it any more.
            None if Restrict::locks_out(edit) => Arrived::Yes,
            None => Arrived::No,
        })
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        if let Some((site, _)) = Restrict::look(to, edit)? {
            to.store.put_limits(edit.content, site.limits())?;
            to.knows_limits(edit.content);
        }
        // What this person may do can be different now.
        to.refresh(edit.content)?;
        Ok(Next::Done)
    }

    fn replace(&self, old: &Value, new: &mut Value) -> bool {
        // Only what differs is in it, so what the old one changed has to go too.
        let sides = |data: &Value| {
            Some([
                Side::read(&data["from"]).ok()?,
                Side::read(&data["to"]).ok()?,
            ])
        };
        if let (Some([old_from, old_to]), Some([mut from, mut to])) = (sides(old), sides(new)) {
            from.who.extend(old_from.who);
            from.state = old_from.state.or(from.state);
            from.all = old_from.all;
            let newer = std::mem::replace(&mut to.who, old_to.who);
            to.who.extend(newer);
            to.state = to.state.or(old_to.state);
            new["from"] = json!(from);
            new["to"] = json!(to);
        }
        true
    }

    fn lay(&self, _: &str, to: &Value, on: &mut Content) -> bool {
        if let Ok(to) = Side::read(to) {
            on.limits = Some(to.all.limits());
        }
        // The site can have more than the copy, so it always looks.
        false
    }
}
