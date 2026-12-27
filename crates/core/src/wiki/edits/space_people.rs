//! Roles in a space. Only the one that this person changed goes out. The copy doesn't have them,
//! so a screen asks with [`calls::space_people`](crate::wiki::calls::space_people).

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{
    Arrived, Next, NotNow, ROLE, Step, Undo, Why, WikiEdit, WikiState, around::Set, refuse, rows,
};
use crate::{
    store::StoreError,
    wiki::{
        Asked, Principal, Store,
        calls::space_people::{ADMINISTRATORS, EVERYONE, Member, SpacePeople, assign, of},
        sync::{Halt, WikiSyncer},
    },
};

impl Store {
    /// Gives someone a role by its id, or takes theirs away. `asked` is what the site said, and `me`
    /// is this person.
    ///
    /// It gives [`NotNow::LastAdministrator`] when nobody could set up the space afterwards, and
    /// [`NotNow::OwnRole`] when this person takes away their own role or their right to set it up.
    /// After a question about that, `own` does it anyway.
    pub fn set_role(
        &mut self,
        space: u64,
        asked: &SpacePeople,
        (who, to): (&Member, Option<&str>),
        (me, own): (&str, bool),
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        let people = self.space_people(space, asked.clone())?;
        let from = people.role_of(who).map(String::from);
        let edits = rows::edits_of(&self.db, space)?;
        // Choosing what is there is also the answer to one that was stopped.
        let is_stopped = edits
            .iter()
            .any(|it| it.step == ROLE && it.about == who.key() && !it.is_going());
        if from.as_deref() == to && !is_stopped {
            return self.set(&[], now);
        }
        if takes_last(&people, who, to) {
            return Ok(Err(NotNow::LastAdministrator));
        }
        let is_me = *who == Member::One(Principal::Person(me.into()));
        let loses = |from: Option<&str>, to: Option<&str>| {
            let is_less = people.is_administrator(from) && !people.is_administrator(to);
            is_me && from != to && (to.is_none() || is_less)
        };
        let from = from.as_deref();
        if loses(from, to) && !own {
            return Ok(Err(NotNow::OwnRole));
        }
        let mut set = Set::new(space, ROLE, json!(from), json!(to)).about(&who.key());
        // What waits can still be refused, and then the site has this.
        set.data["site"] = json!(asked.role_of(who));
        set.data["loses"] = loses(from, to).into();
        set.data["loses_back"] = loses(to, from).into();
        self.set(&[set], now)
    }

    /// What [`space_people::of`](crate::wiki::calls::space_people::of) gave, with what waits.
    pub fn space_people(
        &self,
        space: u64,
        mut asked: SpacePeople,
    ) -> Result<SpacePeople, StoreError> {
        for edit in rows::edits_of(&self.db, space)? {
            if edit.step == ROLE
                && edit.is_going()
                && let Some(who) = Member::read(&edit.about)
            {
                asked.set(&who, edit.to().as_str());
            }
        }
        Ok(asked)
    }
}

/// Whether it gives a role to more than the people of this site. One wrong click would show them the
/// whole space.
pub(super) fn opens_up(set: &Set) -> bool {
    let is_wide = |who| match who {
        Member::Class(class) => ![EVERYONE, ADMINISTRATORS].contains(&&*class),
        Member::One(_) => false,
    };
    set.step == ROLE && !set.data["to"].is_null() && Member::read(&set.about).is_none_or(is_wide)
}

fn takes_last(people: &SpacePeople, who: &Member, to: Option<&str>) -> bool {
    let mut new = people.clone();
    new.set(who, to);
    people.has_administrator() && !new.has_administrator()
}

pub(super) struct Role;

impl Step for Role {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some(who) = Member::read(&edit.about) else {
            return Ok(refuse(Why::Unreadable));
        };
        let role = edit.to().as_str();
        let people = match to.ask(|client| of(client, edit.content)) {
            Ok(people) => people,
            Err(Halt::Asked(why @ (Asked::Gone | Asked::NotAllowed))) => {
                return to.space_refused(edit, why, Why::RolesStay);
            }
            Err(halt) => return Err(halt),
        };
        if people.roles.is_empty() {
            return Ok(refuse(Why::RolesStay));
        }
        // Also one that was taken back before it went out, whatever someone made of it since.
        if people.role_of(&who) == role || edit.data["from"] == *edit.to() {
            return Ok(Next::Done);
        }
        // Someone else gave them another role, or took theirs away. "Try again" goes over that.
        let theirs = json!(people.role_of(&who));
        if ![&edit.data["from"], &edit.data["site"]].contains(&&theirs) {
            let mut data = edit.data.clone();
            data["theirs"] = theirs;
            to.store.set_edit_data(edit.id, &data)?;
            return Ok(Next::Stop(WikiState::Conflict));
        }
        // Someone else can have taken away another one meanwhile.
        if takes_last(&people, &who, role) {
            return Ok(refuse(Why::LastAdministrator));
        }
        let (path, body) = assign(edit.content, &who, role);
        to.change_space(edit, Method::POST, &path, &body, Why::RolesStay)
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let Some(who) = Member::read(&edit.about) else {
            return Ok(Arrived::No);
        };
        match to.ask(|client| of(client, edit.content)) {
            Ok(people) => Ok(Arrived::when(people.role_of(&who) == edit.to().as_str())),
            Err(Halt::Asked(Asked::Gone | Asked::NotAllowed)) => {
                let me = Principal::Person(to.way.site.account_id().into());
                // Who takes away their own role may not see the space any more.
                let is_out = who == Member::One(me)
                    && *edit.to() == Value::Null
                    && !to.space_is_there(edit.content)?;
                Ok(if is_out { Arrived::Yes } else { Arrived::No })
            }
            Err(halt) => Err(halt),
        }
    }

    fn replace(&self, old: &Value, new: &mut Value) -> bool {
        // The person saw what waited, and the site still has what was before that.
        if new["from"] == old["to"] {
            new["from"] = old["from"].clone();
        }
        true
    }

    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        // What this person may do can be different now.
        to.want_details(edit.content);
        Ok(Next::Done)
    }
}
