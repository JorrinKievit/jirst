//! Who can see something after a change in the tree, and who can now.
//!
//! What a page restricts counts for everything below it. So whoever sees something is in the list
//! of everything above it, and a move can take one of those lists away.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ureq::http::Method;

use super::{Next, Target, Why, WikiEdit, WikiState, refuse};
use crate::{
    api::{ApiError, Client},
    edits::is_new,
    store::StoreError,
    wiki::{
        Asked, Kind, Life, Store, Who, WikiAsk,
        calls::{
            content::one,
            tree::{self, above, below, children, restrict, restricted, views},
        },
        publish::is_refusal,
        store::real_id,
        sync::{Halt, WikiSyncer},
    },
};

/// One list that someone has to be in.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub enum Only {
    These(Who),
    /// This content restricts something, or may do that, and this person can't read what.
    Unknown(u64),
}

impl Only {
    /// Whether nobody is in this who isn't in the other. Who is in a group is not known, so a person
    /// next to a group counts as someone else.
    fn is_within(&self, other: &Only) -> bool {
        match (self, other) {
            (Only::These(a), Only::These(b)) => {
                a.people.iter().all(|it| b.people.contains(it))
                    && a.groups.iter().all(|it| b.groups.contains(it))
            }
            (Only::Unknown(a), Only::Unknown(b)) => a == b,
            _ => false,
        }
    }
}

/// Everyone in the space who is in each of these lists.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Sight {
    pub space: u64,
    pub only: Vec<Only>,
}

impl Sight {
    /// Whether someone can see it like this who couldn't before. Another space always counts.
    fn shows_more(&self, before: &Sight) -> bool {
        let is_kept = |it: &Only| self.only.iter().any(|now| now.is_within(it));
        self.space != before.space || !before.only.iter().all(is_kept)
    }

    pub fn is_known(&self) -> bool {
        self.only.iter().all(|it| matches!(it, Only::These(_)))
    }

    /// Those who are in every list, as far as these say so themselves.
    fn everyone_in_it(&self) -> Option<Who> {
        let mut lists = self.only.iter().map(|it| match it {
            Only::These(who) => Some(who.clone()),
            Only::Unknown(_) => None,
        });
        let mut all = lists.next()??;
        for list in lists {
            let list = list?;
            all.people.retain(|it| list.people.contains(it));
            all.groups.retain(|it| list.groups.contains(it));
        }
        Some(all)
    }
}

/// Something that more people can see after a change, with all that is below it. See
/// [`Store::opened`].
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Audience {
    pub content: u64,
    pub before: Sight,
    pub after: Sight,
}

impl Audience {
    /// `false` when something above it can't be read. Then nobody knows who could see it.
    pub fn is_known(&self) -> bool {
        self.before.is_known() && self.after.is_known()
    }

    /// Whether "Keep it restricted" can do something about it.
    pub fn can_be_kept(&self) -> bool {
        !self.before.only.is_empty() && self.before.is_known()
    }
}

/// What this person said about who can see it. The change asks when it finds more than that.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub enum Agreed {
    /// Without a connection there is nothing to agree to. It is checked before it goes.
    #[default]
    NotAsked,
    /// These may be seen by more people.
    Open(Vec<Audience>),
    /// "Keep it restricted": they get restrictions of their own first. The others may be seen.
    Keep(Vec<Audience>),
}

/// A change in the tree that isn't made yet.
#[derive(Clone)]
pub enum TreeChange {
    Move {
        ids: Vec<u64>,
        to: Target,
    },
    Copy {
        id: u64,
        to: Target,
        children: bool,
        restrictions: bool,
    },
    Trash(Vec<u64>),
    Archive(Vec<u64>),
    Restore(u64),
}

type It = (Kind, u64);

/// What to ask the site. It has nothing of the store, so it can go to another thread.
pub struct Weighing(Vec<What>);

pub(super) enum What {
    /// The copy doesn't have it.
    Gone,
    /// The copy doesn't have it, and the site can: something in the trash from before there was a
    /// copy. The change goes on once it is known what this is.
    Unseen(u64, Box<What>),
    Move {
        it: It,
        from: u64,
        space: u64,
        below: Option<It>,
    },
    /// These leave the tree, and what is below them moves up.
    Leave(Vec<(It, u64)>),
    Restore {
        it: It,
        space: u64,
        /// Who could see it before it went to the trash.
        was: Sight,
        /// Where it is for a moment, and where it ends.
        places: Vec<Option<It>>,
    },
    Copy {
        it: It,
        from: u64,
        /// The same, for a copy of something in the trash.
        was: Option<Sight>,
        space: u64,
        below: Option<It>,
        children: bool,
        restrictions: bool,
    },
}

impl Store {
    pub fn weigh(&self, change: &TreeChange, now: DateTime<Utc>) -> Result<Weighing, StoreError> {
        let it = |id: u64| -> Result<Option<(It, u64)>, StoreError> {
            let found = self.content(real_id(&self.db, id)?)?;
            Ok(found.map(|it| ((it.kind, it.id), it.space)))
        };
        let home = |space: u64| self.space(space).map(|it| it.and_then(|it| it.home));
        // For a parent that is only here, the nearest one that the site has.
        let place = |id: Option<u64>, space: u64| -> Result<Option<It>, StoreError> {
            let mut up = id;
            while let Some(id) = up {
                let id = real_id(&self.db, id)?;
                let found = self.content(id)?;
                if !is_new(id) {
                    return Ok(found.map(|it| (it.kind, it.id)));
                }
                up = found.and_then(|it| it.parent);
            }
            Ok(home(space)?.map(|id| (Kind::Page, id)))
        };
        let known = |all: &[u64]| -> Result<Vec<_>, StoreError> {
            all.iter().filter_map(|id| it(*id).transpose()).collect()
        };
        let what = match change {
            TreeChange::Move { ids, to } => {
                let below = match to.parent {
                    Some(_) => place(to.parent, to.space)?,
                    None => None,
                };
                if to.parent.is_some() && below.is_none() {
                    return Ok(Weighing(vec![What::Gone]));
                }
                let one = |(it, from)| What::Move {
                    it,
                    from,
                    space: to.space,
                    below,
                };
                known(ids)?.into_iter().map(one).collect()
            }
            TreeChange::Copy {
                id,
                to,
                children,
                restrictions,
            } => {
                let below = place(to.parent, to.space)?;
                if below.is_none() {
                    return Ok(Weighing(vec![What::Gone]));
                }
                let copy = |it, from, was| What::Copy {
                    it,
                    from,
                    was,
                    space: to.space,
                    below,
                    children: *children,
                    restrictions: *restrictions,
                };
                let id = real_id(&self.db, *id)?;
                vec![match self.content(id)? {
                    Some(page) => {
                        let was = match page.status {
                            Life::Trashed => Some(self.sight_before(id, page.space, now)?),
                            _ => None,
                        };
                        copy((page.kind, id), page.space, was)
                    }
                    None => What::Unseen(id, Box::new(copy((Kind::Page, id), 0, None))),
                }]
            }
            TreeChange::Trash(ids) | TreeChange::Archive(ids) => vec![What::Leave(known(ids)?)],
            TreeChange::Restore(id) => {
                vec![match self.content(*id)? {
                    None => What::Unseen(*id, Box::new(What::Gone)),
                    Some(page) => {
                        let parent = self.was_at(*id)?.and_then(|it| it.place.parent);
                        let parent = parent.map(|it| self.content(it)).transpose()?.flatten();
                        let parent = parent.filter(|it| it.status != Life::Trashed);
                        let parent = parent.map(|it| (it.kind, it.id));
                        let home = home(page.space)?.map(|id| (Kind::Page, id));
                        let places = match page.kind {
                            // The new one is made in its place at once.
                            Kind::Folder | Kind::Link => vec![parent.or(home)],
                            _ => [Some(home), parent.map(Some)]
                                .into_iter()
                                .flatten()
                                .collect(),
                        };
                        What::Restore {
                            it: (page.kind, *id),
                            space: page.space,
                            was: self.sight_before(*id, page.space, now)?,
                            places,
                        }
                    }
                }]
            }
        };
        Ok(Weighing(what))
    }

    /// The pages that more people will see, as far as the copy knows: this one and those below it
    /// that don't restrict it themselves.
    pub fn opened(&self, audience: &Audience) -> Result<Vec<u64>, StoreError> {
        let mut found = vec![audience.content];
        let mut at = 0;
        while let Some(id) = found.get(at).copied() {
            at += 1;
            for it in self.children(id)? {
                let own = it.limits.map(|it| it.view).filter(|it| !it.is_everyone());
                let mut after = audience.after.clone();
                let mut before = audience.before.clone();
                for sight in [&mut after, &mut before] {
                    sight.only.extend(own.clone().map(Only::These));
                }
                if after.shows_more(&before) && !found.contains(&it.id) {
                    found.push(it.id);
                }
            }
        }
        Ok(found)
    }
}

impl Weighing {
    /// Asks the site who can see it after this and couldn't before. Nothing when that is nobody.
    pub fn audience(&self, ask: &WikiAsk) -> Result<Vec<Audience>, Asked> {
        let mut found = Vec::new();
        for what in &self.0 {
            found.extend(ask.ask(|client| weigh(client, what))?);
        }
        if found.iter().any(|it| !it.is_known()) {
            ask.check_sign_in()?;
        }
        Ok(found)
    }
}

/// What it restricts itself.
fn own(client: &Client, (kind, id): It) -> Result<Option<Only>, ApiError> {
    match restricted(client, kind, id) {
        Ok(it) => Ok(it.view.map(Only::These)),
        Err(ApiError::NotFound | ApiError::NotAllowed | ApiError::SignIn) => {
            Ok(Some(Only::Unknown(id)))
        }
        Err(why) => Err(why),
    }
}

/// What it and everything above it restrict.
fn chain(client: &Client, it: It) -> Result<Vec<(u64, Only)>, ApiError> {
    let mut found = Vec::new();
    for it in above(client, it.0, it.1)?.into_iter().chain([it]) {
        found.extend(own(client, it)?.map(|only| (it.1, only)));
    }
    Ok(found)
}

fn lists(chain: &[(u64, Only)]) -> Vec<Only> {
    chain.iter().map(|it| it.1.clone()).collect()
}

pub(super) fn sight(client: &Client, it: It, space: u64) -> Result<Sight, ApiError> {
    Ok(Sight {
        space,
        only: lists(&chain(client, it)?),
    })
}

fn weigh(client: &Client, what: &What) -> Result<Vec<Audience>, ApiError> {
    if let What::Unseen(id, what) = what {
        let page = one(client, None, *id, "")?.ok_or(ApiError::NotFound)?.0;
        let (it, from) = ((page.kind, page.id), page.space);
        let unknown = Sight {
            space: from,
            only: vec![Only::Unknown(it.1)],
        };
        let what = match &**what {
            What::Copy {
                space,
                below,
                children,
                restrictions,
                ..
            } => What::Copy {
                it,
                from,
                was: Some(unknown),
                space: *space,
                below: *below,
                children: *children,
                restrictions: *restrictions,
            },
            _ => What::Restore {
                it,
                space: from,
                was: unknown,
                places: vec![None],
            },
        };
        return weigh(client, &what);
    }
    let place = |it: &Option<It>| match it {
        Some(it) => chain(client, *it).map(|it| lists(&it)),
        None => Ok(Vec::new()),
    };
    let mut found = Vec::new();
    let mut add = |content: u64, before: Sight, after: Sight| {
        let it = Audience {
            content,
            before,
            after,
        };
        if it.after.shows_more(&it.before) && !found.contains(&it) {
            found.push(it);
        }
    };
    match what {
        What::Gone | What::Unseen(..) => return Err(ApiError::NotFound),
        What::Move {
            it,
            from,
            space,
            below,
        } => {
            let before = chain(client, *it)?;
            let mut only = place(below)?;
            only.extend(
                before
                    .iter()
                    .filter(|(id, _)| *id == it.1)
                    .map(|it| it.1.clone()),
            );
            let before = Sight {
                space: *from,
                only: lists(&before),
            };
            add(
                it.1,
                before,
                Sight {
                    space: *space,
                    only,
                },
            );
        }
        What::Leave(all) => {
            let goes = |id: u64| all.iter().any(|((_, it), _)| *it == id);
            for (it, space) in all {
                let up = chain(client, *it)?;
                if !up.iter().any(|(id, _)| goes(*id)) {
                    continue;
                }
                for child in children(client, it.0, it.1)? {
                    if goes(child.id) {
                        continue;
                    }
                    let mut before = up.clone();
                    before.extend(own(client, (child.kind, child.id))?.map(|it| (child.id, it)));
                    let after: Vec<_> = before.iter().filter(|it| !goes(it.0)).cloned().collect();
                    let [before, after] = [before, after].map(|it| Sight {
                        space: *space,
                        only: lists(&it),
                    });
                    add(child.id, before, after);
                }
            }
        }
        What::Restore {
            it,
            space,
            was,
            places,
        } => {
            // Those come back as a new one, without the restrictions of the old one.
            let own = match it.0 {
                Kind::Folder | Kind::Link => None,
                _ => own(client, *it)?,
            };
            for below in places {
                let mut only = place(below)?;
                only.extend(own.clone());
                add(
                    it.1,
                    was.clone(),
                    Sight {
                        space: *space,
                        only,
                    },
                );
            }
        }
        What::Copy {
            it,
            from,
            was,
            space,
            below: under,
            children,
            restrictions,
        } => {
            let up = chain(client, *it)?;
            let there = place(under)?;
            let mut only = there.clone();
            if *restrictions {
                only.extend(
                    up.iter()
                        .filter(|(id, _)| *id == it.1)
                        .map(|it| it.1.clone()),
                );
            }
            let sight = |only: Vec<Only>| Sight { space: *from, only };
            // Nothing is above it in the trash, so who could see it comes from before that.
            let before = was.clone().unwrap_or_else(|| sight(lists(&up)));
            add(
                it.1,
                before,
                Sight {
                    space: *space,
                    only,
                },
            );
            if *children && !*restrictions {
                let all = below(client, it.0, it.1)?;
                let own = views(client, &all)?;
                let mut above: HashMap<u64, Vec<Only>> = HashMap::from([(it.1, lists(&up))]);
                for (child, own) in all.iter().zip(own) {
                    let mut before = above.get(&child.parent).cloned().unwrap_or_default();
                    let is_own = own.is_some();
                    before.extend(own.map(Only::These));
                    above.insert(child.id, before.clone());
                    if is_own {
                        let after = Sight {
                            space: *space,
                            only: there.clone(),
                        };
                        add(child.id, sight(before), after);
                    }
                }
            }
        }
    }
    Ok(found)
}

impl WikiSyncer {
    pub(super) fn audience(&mut self, what: &What) -> Result<Vec<Audience>, Halt> {
        let found = self.ask(|client| weigh(client, what))?;
        if found.iter().any(|it| !it.is_known()) {
            self.check_sign_in()?;
        }
        Ok(found)
    }

    /// Looks who can see it afterwards, right before it goes, and restricts what this person wants
    /// to keep restricted. Gives what to do instead when it can't go.
    pub(super) fn may_go(&mut self, edit: &WikiEdit, what: &What) -> Result<Option<Next>, Halt> {
        let found = self.audience(what)?;
        let (keeps, stop) = self.is_agreed(edit, &found)?;
        if stop.is_some() {
            return Ok(stop);
        }
        for it in keeps {
            let stop = self.keep_restricted(edit, it.content, &it.before)?;
            if stop.is_some() {
                return Ok(stop);
            }
        }
        Ok(None)
    }

    /// What has to be restricted first, or what to do when this person has to say something.
    pub(super) fn is_agreed(
        &mut self,
        edit: &WikiEdit,
        found: &[Audience],
    ) -> Result<(Vec<Audience>, Option<Next>), Halt> {
        let (agreed, keeps) = match agreed(edit)? {
            Agreed::NotAsked => (Vec::new(), false),
            Agreed::Open(all) => (all, false),
            Agreed::Keep(all) => (all, true),
        };
        let (mut keep, mut is_new) = (Vec::new(), false);
        for it in found {
            let known = agreed.iter().filter(|old| old.content == it.content);
            // Who chose to keep it restricted didn't agree to anything else.
            let is_known = known
                .clone()
                .any(|old| !it.after.shows_more(&old.after) && !(keeps && old.can_be_kept()));
            if keeps && it.can_be_kept() {
                // The people of another space are a question of their own.
                is_new |= it.before.space != it.after.space
                    && !known.clone().any(|old| old.after.space == it.after.space);
                keep.push(it.clone());
            } else {
                is_new |= !is_known;
            }
        }
        if !is_new {
            return Ok((keep, None));
        }
        let mut data = edit.data.clone();
        data["asks"] = json!(found);
        self.store.set_edit_data(edit.id, &data)?;
        Ok((Vec::new(), Some(Next::Stop(WikiState::Asks))))
    }

    /// Gives something restrictions of its own, for those who can see it now. Doing it twice is the
    /// same as once.
    pub(super) fn keep_restricted(
        &mut self,
        edit: &WikiEdit,
        id: u64,
        now: &Sight,
    ) -> Result<Option<Next>, Halt> {
        let cant = || Ok(Some(refuse(Why::CantRestrict)));
        let Some(mut view) = now.everyone_in_it() else {
            return cant();
        };
        if self.store.edit(edit.id)?.is_none() {
            return Ok(Some(Next::Dropped));
        }
        let Some((it, _)) = self.look_anywhere(id)? else {
            return cant();
        };
        if matches!(it.kind, Kind::Link) {
            return cant();
        }
        let me = self.way.site.account_id().to_string();
        let kind = it.kind;
        let edits = self.ask(|client| restricted(client, kind, id))?.edit;
        let mut edit = match edits {
            None => view.clone(),
            Some(mut who) => {
                who.people.retain(|it| view.people.contains(it));
                who.groups.retain(|it| view.groups.contains(it));
                who
            }
        };
        for who in [&mut view, &mut edit] {
            if !who.people.contains(&me) {
                who.people.push(me.clone());
            }
        }
        let requests = restrict(kind, id, &view, &edit);
        for (path, body) in requests.map_err(|_| Asked::NotAllowed)? {
            match self.write_again(Method::PUT, &path, &body) {
                Ok(_) => {}
                Err((halt, _)) if is_refusal(&halt) => return cant(),
                Err((halt, _)) => return Err(halt),
            }
        }
        self.ask_extras(id);
        Ok(None)
    }

    /// Whether Confluence lets this person restrict it at all, which it doesn't on a free plan.
    pub(super) fn can_restrict(&mut self, (kind, id): It) -> Result<bool, Halt> {
        let asked = self.ask(|client| tree::restrict_as_it_is(client, kind, id));
        let (path, body) = match asked {
            Err(halt) if is_refusal(&halt) => return Ok(false),
            asked => asked?,
        };
        match self.write_again(Method::PUT, &path, &body) {
            Ok(_) => Ok(true),
            Err((halt, _)) if is_refusal(&halt) => Ok(false),
            Err((halt, _)) => Err(halt),
        }
    }
}

pub(super) fn agreed(edit: &WikiEdit) -> Result<Agreed, StoreError> {
    match edit.data.get("agreed") {
        None => Ok(Agreed::NotAsked),
        Some(it) => serde_json::from_value(it.clone()).map_err(|_| StoreError::Damaged),
    }
}

impl WikiEdit {
    /// What it found right before it went, while it [`asks`](WikiState::Asks). Empty for a publish,
    /// see [`Store::browser_changes`].
    pub fn asks(&self) -> Vec<Audience> {
        serde_json::from_value(self.data["asks"].clone()).unwrap_or_default()
    }
}
