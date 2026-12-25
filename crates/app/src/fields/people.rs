//! People and groups to choose from. Those we know come at once, the others from Jira.

use std::sync::Arc;

use jirst_core::{
    ask::{Among, Questions},
    edits::Person,
    facts::Named,
};
use serde_json::{Value, json};

use super::{
    FieldPlace,
    choice::{Find, Look, Pick},
};
use crate::editor::Mentionable;

/// Where Jira looks for people, by key.
#[derive(Clone)]
enum Where {
    Item(String),
    Space(String),
}

impl Where {
    fn of(place: &FieldPlace) -> Where {
        match &place.item {
            Some(key) => Where::Item(key.clone()),
            None => Where::Space(place.space_key.clone()),
        }
    }

    fn among(&self) -> Among<'_> {
        match self {
            Where::Item(key) => Among::Item(key),
            Where::Space(key) => Among::Space(key),
        }
    }
}

pub fn pick(person: &Person) -> Pick {
    Pick {
        // An email address says more than the name only when two people share that.
        detail: person.email.clone().map(Into::into),
        look: Look::Person,
        value: json!({"accountId": person.id, "displayName": person.name}),
        ..Pick::new(&*person.id, person.name.clone(), Value::Null)
    }
}

pub fn find(place: &FieldPlace) -> Find {
    // Without a space it is about the whole site, such as who owns a filter.
    let is_anywhere = place.item.is_none() && place.space_key.is_empty();
    let help = &place.help;
    let me = help.people.first().filter(|_| help.is_for_others);
    let me = me.map(|it| it.id.clone());
    let place = Where::of(place);
    Arc::new(move |jira, text| {
        let mut people = match (&me, is_anywhere) {
            (Some(_), _) => jira.mentionable(place.among(), text)?,
            (None, true) => jira.people_on_site(text)?,
            (None, false) => jira.assignable(place.among(), text)?,
        };
        people.retain(|it| Some(&it.id) != me.as_ref());
        Ok(people.iter().map(pick).collect())
    })
}

pub fn group(group: &Named) -> Pick {
    let value = json!({"groupId": &*group.id, "name": &*group.name});
    Pick::new(&*group.id, group.name.to_string(), value)
}

pub fn find_groups() -> Find {
    Arc::new(|jira: &dyn Questions, text: &str| Ok(jira.groups(text)?.iter().map(group).collect()))
}

/// Who can be mentioned in a long text. `None` without a connection to ask.
pub fn mentionable(place: &FieldPlace) -> Option<Mentionable> {
    let questions = place.help.questions.clone()?;
    let known = place.help.people.clone().into();
    let place = Where::of(place);
    Some(Mentionable {
        known,
        find: Arc::new(move |text| questions.mentionable(place.among(), text)),
    })
}
