//! Who may use a space: giving someone a role, another one, or none. What the list looks like is in
//! the settings of the space.

use std::rc::Rc;

use gpui_kit::{App, Context, SharedString, Window, assets::IconName};
use jirst_core::wiki::{
    Principal, Store, Undo,
    calls::space_people::{ADMINISTRATORS, EVERYONE, Member, OldPermission, SpacePeople},
    edits::NotNow,
};

use super::{
    actions::{Refusal, ask, plainly},
    edit::NOT_NOW,
    owner,
    pick::{self, Choice, Found, Look, Source},
    space_settings::SettingsView,
};
use crate::shell::Shell;

pub(super) const ASKING: &str =
    "Jirst is still asking Confluence how it is after the last change. Try again in a moment";
pub(super) const MOVED: &str =
    "This changed while you were choosing. Look again, and choose once more";

/// What a kind of people is called. The others can be people outside the site.
pub fn class_name(class: &str) -> &'static str {
    match class {
        EVERYONE => "Everyone on this site",
        ADMINISTRATORS => "Administrators of Confluence",
        _ => "People from outside this site",
    }
}

/// Giving these a role is only for the browser.
pub fn is_wide(who: &Member) -> bool {
    matches!(who, Member::Class(class) if ![EVERYONE, ADMINISTRATORS].contains(&&**class))
}

/// Someone's role in a space becomes another one.
#[derive(Clone)]
pub struct RoleChange {
    pub space: u64,
    /// As the site said, without what waits.
    pub people: SpacePeople,
    pub who: Member,
    pub name: SharedString,
    /// The id of what they have now, with what waits.
    pub from: Option<String>,
    pub to: Option<String>,
    /// This person agreed to lose what they may do themselves.
    pub own: bool,
}

impl RoleChange {
    fn said(&self) -> String {
        let role = |id: &String| self.people.roles.iter().find(|it| it.id == *id);
        match self.to.as_ref().map(|it| role(it).map(|it| &it.name)) {
            Some(Some(role)) => format!("{} has the role {role} now", self.name),
            Some(None) => format!("{} has another role now", self.name),
            None => format!("{} has no role of their own in this space now", self.name),
        }
    }

    /// The way back, from how it is after this.
    fn back(&self) -> RoleChange {
        let mut back = self.clone();
        back.people.set(&self.who, self.to.as_deref());
        (back.from, back.to) = (self.to.clone(), self.from.clone());
        back
    }
}

impl Shell {
    /// Every way to give or take a role passes here. It starts from what the site said last, because
    /// a list or a question can have been open while something changed.
    pub(super) fn change_role(&mut self, mut change: RoleChange, cx: &mut Context<Self>) {
        let views = self.screens.all::<SettingsView>();
        let view = views.iter().find(|it| it.read(cx).id() == change.space);
        let mut waits = None;
        if let Some(view) = view {
            let Some((people, from, edits)) = view.read(cx).role_now(&change.who) else {
                return self.say_not_changed(&Refusal::Said(ASKING.into()), cx);
            };
            if from != change.from {
                return self.say_not_changed(&Refusal::Said(MOVED.into()), cx);
            }
            (change.people, waits) = (people, Some(edits));
        }
        let me = self.session().account.account_id.clone();
        let it = change.clone();
        let act = move |store: &mut Store, now| {
            // One can have arrived since the screen looked.
            if let Some(waits) = waits {
                let edits = store.edits().map_err(|_| Refusal::Said(NOT_NOW.into()))?;
                if !waits.iter().all(|id| edits.iter().any(|it| it.id == *id)) {
                    return Err(Refusal::Said(ASKING.into()));
                }
            }
            let to = (&it.who, it.to.as_deref());
            plainly(store.set_role(it.space, &it.people, to, (&me, it.own), now))
        };
        let changing = self.change_around(change.space, act, cx);
        cx.spawn(async move |shell, cx| {
            let done = changing.await;
            let _ = shell.update(cx, |shell, cx| match done {
                // Choosing what is there already.
                Ok(_) if change.from == change.to => {}
                Ok(undo) if undo.is_empty() => shell.say(change.said(), cx),
                Ok(undo) => {
                    let (space, said) = (change.space, change.said());
                    let back = move |shell: &mut Shell, cx: &mut Context<Shell>| {
                        shell.undo_role(change.back(), undo.clone(), cx);
                    };
                    let time = std::time::Duration::from_secs(10);
                    shell.say_with_undo_for((time, space), "undo-around", said, back, cx);
                }
                Err(why) => shell.role_refused(change, &why, cx),
            });
        })
        .detach();
    }

    fn undo_role(&mut self, back: RoleChange, undo: Undo, cx: &mut Context<Self>) {
        let act = move |store: &mut Store, now| plainly(store.undo(&undo, now));
        let changing = self.change_around(back.space, act, cx);
        cx.spawn(async move |shell, cx| {
            if let Err(why) = changing.await {
                let _ = shell.update(cx, |shell, cx| shell.role_refused(back, &why, cx));
            }
        })
        .detach();
    }

    fn role_refused(&mut self, change: RoleChange, why: &Refusal, cx: &mut Context<Self>) {
        if !matches!(why, Refusal::NotNow(NotNow::OwnRole)) {
            return self.say_not_changed(why, cx);
        }
        let (shell, window) = (cx.weak_entity(), self.window);
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let act = move |_: &mut Window, cx: &mut App| {
                    let change = RoleChange {
                        own: true,
                        ..change.clone()
                    };
                    let _ = shell.update(cx, |shell, cx| shell.change_role(change, cx));
                };
                ask(
                    "Take away your own role in this space?".into(),
                    "Afterwards you may not be able to change this space, or even see it. Only an \
                     administrator of the space can give it back to you.",
                    "Take it away",
                    act,
                    window,
                    cx,
                );
            });
        });
    }
}

/// A list of the roles, for someone who has `change.from`. Choosing one gives it at once.
pub fn choose_role(change: RoleChange, window: &mut Window, cx: &mut Context<Shell>) {
    let title = format!("Role of {}", change.name);
    let (roles, now) = (change.people.roles.clone(), change.from.clone());
    let known = move |typed: &str, _: &App| {
        let words = typed.to_lowercase();
        let all = roles.iter();
        let all = all.filter(|it| it.name.to_lowercase().contains(&words));
        let all = all.map(|it| Choice {
            id: it.id.clone(),
            name: it.name.clone().into(),
            hint: Some(it.description.clone().into()).filter(|it: &SharedString| !it.is_empty()),
            look: Look::Icon(match it.is_administrator {
                true => IconName::Settings,
                false => IconName::User,
            }),
            is_on: now.as_ref() == Some(&it.id),
        });
        Found {
            all: all.collect(),
            note: Some("Someone who is in a group has what the group may do too".into()),
        }
    };
    let weak = cx.weak_entity();
    let choose = move |it: Choice, _: &mut Window, cx: &mut App| {
        let change = RoleChange {
            to: Some(it.id),
            ..change.clone()
        };
        let _ = weak.update(cx, |shell, cx| shell.change_role(change, cx));
    };
    let source = Source {
        hint: "Search a role",
        label: "Roles".into(),
        known: Rc::new(known),
        ask: None,
        stays: false,
        choose: Rc::new(choose),
    };
    pick::open(title, source, window, cx);
}

/// First who, then which role. `came` hears the name of whom was chosen.
pub fn add(
    shell: &mut Shell,
    (space, people, shown): (u64, SpacePeople, SpacePeople),
    came: impl Fn(&Member, &SharedString, &mut App) + 'static,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let weak = cx.weak_entity();
    let choose = move |it: Choice, window: &mut Window, cx: &mut App| {
        let who = match it.look {
            Look::Person(id) => Member::One(Principal::Person(id)),
            _ if [EVERYONE, ADMINISTRATORS].contains(&&*it.id) => Member::Class(it.id),
            _ => Member::One(Principal::Group(it.id)),
        };
        came(&who, &it.name, cx);
        let change = RoleChange {
            space,
            people: people.clone(),
            from: shown.role_of(&who).map(String::from),
            to: None,
            who,
            name: it.name,
            own: false,
        };
        let _ = weak.update(cx, |_, cx| choose_role(change, window, cx));
    };
    let mut source = owner::people(shell, "Add people and groups", true, false, choose);
    let people = source.known.clone();
    source.known = Rc::new(move |typed, cx| {
        let words = typed.to_lowercase();
        let classes = [EVERYONE, ADMINISTRATORS].into_iter();
        let classes = classes.filter(|it| class_name(it).to_lowercase().contains(&words));
        let mut all: Vec<Choice> = classes
            .map(|it| Choice {
                id: it.into(),
                name: class_name(it).into(),
                hint: None,
                look: Look::Icon(IconName::Globe),
                is_on: false,
            })
            .collect();
        let found = people(typed, cx);
        all.extend(found.all);
        Found { all, ..found }
    });
    pick::open("Add people", source, window, cx);
}

/// What someone may do on a site with old permissions, in words. Each member once, in the order
/// that they came.
pub fn old_ones(all: &[OldPermission]) -> Vec<(Member, String)> {
    let mut found: Vec<(Member, Vec<String>)> = Vec::new();
    for it in all {
        let words = old_words(&it.what, &it.about);
        match found.iter_mut().find(|(who, _)| *who == it.who) {
            Some((_, has)) if has.contains(&words) => {}
            Some((_, has)) => has.push(words),
            None => found.push((it.who.clone(), vec![words])),
        }
    }
    let found = found.into_iter();
    found.map(|(who, has)| (who, has.join(", "))).collect()
}

fn old_words(what: &str, about: &str) -> String {
    let about = match about {
        "blogpost" => "blog post",
        about => about,
    };
    match (what, about) {
        ("read", "space") => "see the space".into(),
        ("administer", "space") => "administer the space".into(),
        ("export", "space") => "export the space".into(),
        ("restrict_content", _) => "restrict content".into(),
        ("delete", "space") => "delete their own content".into(),
        ("create", about) => format!("add {about}s"),
        (what, about) => format!("{} {about}s", what.replace('_', " ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_permissions_in_words() {
        let kim = || Member::One(Principal::Person("kim".into()));
        let one = |who: Member, what: &str, about: &str| OldPermission {
            who,
            what: what.into(),
            about: about.into(),
        };
        let team = Member::One(Principal::Group("team".into()));
        let all = [
            one(kim(), "read", "space"),
            one(team.clone(), "read", "space"),
            one(kim(), "create", "blogpost"),
            one(kim(), "create", "blogpost"),
        ];
        let words = [
            (kim(), "see the space, add blog posts".to_string()),
            (team, "see the space".to_string()),
        ];
        assert!(old_ones(&all) == words);
    }

    #[test]
    fn only_outsiders_are_wide() {
        assert!(!is_wide(&Member::Class(EVERYONE.into())));
        assert!(!is_wide(&Member::Class(ADMINISTRATORS.into())));
        assert!(is_wide(&Member::Class("anonymous-users".into())));
        assert!(!is_wide(&Member::One(Principal::Person("kim".into()))));
    }
}
