//! Making, changing and deleting spaces, and who has which role.

use super::*;
use crate::{
    fake_wiki::{ADMINISTRATOR, APP, MEMBER, OTHER_ID},
    wiki::{
        NewSpace, Principal, Space, SpaceChange, Watched,
        calls::{
            classification, space_people,
            space_people::{ADMINISTRATORS, EVERYONE, Member, SpacePeople},
            spaces,
        },
        sync::WikiEvent,
    },
};

type Changed = Result<Result<Undo, NotNow>, StoreError>;

impl Page {
    fn on(&mut self, act: impl FnOnce(&mut Store, u64, DateTime<Utc>) -> Changed) -> Undo {
        let (space, now) = (self.it.space, self.now());
        act(self.store(), space, now).unwrap().unwrap()
    }

    fn make(&mut self, new: &NewSpace) -> u64 {
        let now = self.now();
        self.store().make_space(new, now).unwrap().unwrap()
    }

    fn spaces_there(&self) -> Vec<Space> {
        spaces::all(&self.it.wiki.client(), ACCOUNT_ID).unwrap()
    }

    fn space_there(&self) -> Space {
        spaces::one(&self.it.wiki.client(), self.it.space).unwrap()
    }

    fn space_here(&mut self) -> Space {
        let space = self.it.space;
        self.store().space(space).unwrap().unwrap()
    }

    fn people(&self) -> SpacePeople {
        space_people::of(&self.it.wiki.client(), self.it.space).unwrap()
    }

    fn role(&mut self, who: &Member, to: Option<&str>, own: bool) -> Result<Undo, NotNow> {
        let (space, now, people) = (self.it.space, self.now(), self.people());
        let done = self
            .store()
            .set_role(space, &people, (who, to), (ACCOUNT_ID, own), now);
        done.unwrap()
    }

    /// How many requests changed something at an address with this in it.
    fn sent(&self, part: &str) -> usize {
        let all = self.it.asked(part).into_iter();
        all.filter(|it| !it.starts_with("GET")).count()
    }
}

fn named(name: &str) -> NewSpace {
    NewSpace {
        name: name.into(),
        ..NewSpace::default()
    }
}

fn person(id: &str) -> Member {
    Member::One(Principal::Person(id.into()))
}

fn class(id: &str) -> Member {
    Member::Class(id.into())
}

#[test]
fn make_a_space() {
    let mut p = page(&["a"]);
    let was = p.make(&NewSpace {
        description: " Plans ".into(),
        ..named(" Amber blue ")
    });
    let now = p.now();
    // What already waits for it goes to the real one.
    let _ = p.store().star_space(was, true, now).unwrap().unwrap();
    assert_eq!(
        p.store().unsent().unwrap()[0].title.as_deref(),
        Some("Amber blue")
    );
    p.it.events();
    p.send();
    assert_eq!(p.states(), []);
    let id = p.store().real_id(was).unwrap();
    // AB is the space of the test.
    let here = p.store().space(id).unwrap().unwrap();
    assert_eq!((&*here.key, &*here.name), ("AB2", "Amber blue"));
    assert_eq!((&*here.description, here.starred), ("Plans", Some(true)));
    let there = p.spaces_there().into_iter().find(|it| it.id == id).unwrap();
    assert_eq!((there.home, there.starred), (here.home, Some(true)));
    assert_eq!(there.description, "Plans");
    let events = p.it.events();
    assert!(events.contains(&WikiEvent::Made { was, id }), "{events:?}");
    // Its overview comes along.
    p.it.settle();
    assert!(p.store().content(here.home.unwrap()).unwrap().is_some());
}

#[test]
fn space_that_cannot_be() {
    let mut p = page(&["a"]);
    let now = p.now();
    let mut make = |name: &str, key: &str| {
        let new = NewSpace {
            key: Some(key.into()),
            ..named(name)
        };
        p.store().make_space(&new, now).unwrap()
    };
    assert_eq!(make("  ", "X"), Err(NotNow::NoName));
    assert_eq!(make("X", "a-b"), Err(NotNow::InKey('-')));
    let taken = make("X", "ab").unwrap();
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::KeyTaken)]);
    // With what waited for it.
    let _ = p.store().star_space(taken, true, now).unwrap().unwrap();
    let first = p.store().edits().unwrap()[0].id;
    p.store().drop_edit(first).unwrap().unwrap();
    assert_eq!(p.states(), []);
    p.it.wiki.forbid("create space");
    p.make(&named("Other"));
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::NoSpaces)]);
}

/// Another key makes one space, also when the refused one went on by itself meanwhile.
#[test]
fn make_a_refused_space_again() {
    let mut p = page(&["a"]);
    let count = p.spaces_there().len();
    let with = |key: &str| NewSpace {
        key: Some(key.into()),
        ..named("Plans")
    };
    let was = p.make(&with("ab"));
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::KeyTaken)]);
    let edit = p.store().edits().unwrap()[0].id;
    let again = p.store().make_space_again(edit, &with("a-b")).unwrap();
    assert_eq!(again, Err(NotNow::InKey('-')));
    let again = p.store().make_space_again(edit, &with("PLN")).unwrap();
    assert_eq!(again, Ok(was));
    // It waits now, and nobody can change it a second time.
    let again = p.store().make_space_again(edit, &with("PLX")).unwrap();
    assert_eq!(again, Err(NotNow::NotRefused));
    p.send();
    assert_eq!(p.states(), []);
    let again = p.store().make_space_again(edit, &with("PLX")).unwrap();
    assert_eq!(again, Err(NotNow::NotRefused));
    assert_eq!(p.spaces_there().len(), count + 1);
    let id = p.store().real_id(was).unwrap();
    assert_eq!(p.store().space(id).unwrap().unwrap().key, "PLN");
}

/// A space that this person can't see has the key.
#[test]
fn key_of_a_hidden_space() {
    let mut p = page(&["a"]);
    p.kim.space("CD", "Secret");
    let hidden = p
        .spaces_there()
        .into_iter()
        .find(|it| it.key == "CD")
        .unwrap()
        .id;
    p.it.wiki.leave(hidden);
    let was = p.make(&named("Cool docs"));
    p.send();
    assert_eq!(p.states(), []);
    let id = p.store().real_id(was).unwrap();
    assert_eq!(p.store().space(id).unwrap().unwrap().key, "CD2");
    // A key that someone chose stays theirs.
    p.make(&NewSpace {
        key: Some("CD".into()),
        ..named("Cool docs")
    });
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::KeyTaken)]);
}

#[test]
fn space_answers_late() {
    let mut p = page(&["a"]);
    let was = p.make(&named("Cool docs"));
    p.it.wiki.trouble(Trouble::LoseAfter);
    p.send();
    assert_eq!(p.states(), [WikiState::Sending]);
    p.it.restart();
    p.wait(1);
    p.send();
    assert_eq!((p.states(), p.sent("/spaces")), (vec![], 1));
    assert_eq!(p.spaces_there().len(), 2);
    let id = p.store().real_id(was).unwrap();
    assert_eq!(p.store().space(id).unwrap().unwrap().key, "CD");

    // It never arrived, so it goes again, and not before it can't come any more.
    p.make(&named("Eager foxes"));
    p.it.wiki.trouble(Trouble::LoseBefore);
    p.send();
    p.wait(1);
    p.send();
    assert_eq!(p.spaces_there().len(), 2);
    p.finish();
    assert_eq!((p.states(), p.spaces_there().len()), (vec![], 3));

    // Someone else made one with that key meanwhile. That one isn't ours.
    let was = p.make(&named("Good hats"));
    p.it.wiki.trouble(Trouble::LoseBefore);
    p.send();
    let theirs = p.kim.space("GH", "Good hats");
    p.finish();
    let id = p.store().real_id(was).unwrap();
    assert_ne!(id, theirs);
    assert_eq!(p.store().space(id).unwrap().unwrap().key, "GH2");
}

#[test]
fn site_without_roles() {
    let mut p = page(&["a"]);
    let made_by = |p: &Page| {
        let all = p.it.wiki.requests().into_iter();
        let all = all.filter(|it| it.starts_with("POST") && it.contains("space"));
        all.collect::<Vec<_>>()
    };
    let private = NewSpace {
        private: true,
        ..named("My own")
    };
    let (new, old) = ("POST /wiki/api/v2/spaces", "POST /wiki/rest/api/space");
    // A free plan with roles can't do it the new way either.
    p.make(&private);
    p.send();
    assert_eq!(made_by(&p), [new, "POST /wiki/rest/api/space/_private"]);
    p.it.wiki.old_permissions();
    p.it.wiki.forget_requests();
    p.make(&private);
    p.make(&named("Ours"));
    p.send();
    let wanted = [new, "POST /wiki/rest/api/space/_private", new, old];
    assert_eq!(made_by(&p), wanted);
    assert_eq!((p.states(), p.spaces_there().len()), (vec![], 4));

    // Nobody can change the old permissions here.
    let people = p.people();
    assert_eq!((people.roles.len(), people.all.len()), (0, 0));
    assert_eq!(people.old[0].who, person(ACCOUNT_ID));
    assert_eq!(people.old[1].who, class(EVERYONE));
    let _ = p.role(&person(OTHER_ID), Some(MEMBER), false).unwrap();
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::RolesStay)]);

    // The new way works with a paid plan.
    let mut p = page(&["a"]);
    p.it.wiki.plan(Plan::Paid);
    let was = p.make(&private);
    p.send();
    assert_eq!(made_by(&p), [new]);
    p.it.space = p.store().real_id(was).unwrap();
    assert_eq!(p.people().role_of(&class(EVERYONE)), None);
}

#[test]
fn change_a_space() {
    let mut p = page(&["a"]);
    let id = p.id;
    let change = SpaceChange {
        name: Some(" Crew ".into()),
        description: Some("Who we are".into()),
        home: Some(id),
    };
    let old = p.space_here();
    let undo = p.on(|store, space, now| store.change_space(space, &change, now));
    let here = p.space_here();
    assert_eq!((&*here.name, &*here.description), ("Crew", "Who we are"));
    assert_eq!(here.home, Some(id), "at once");
    p.send();
    assert_eq!(p.states(), []);
    let there = p.space_there();
    assert_eq!((&*there.name, &*there.description), ("Crew", "Who we are"));
    assert_eq!((there.home, p.sent("/space/AB")), (Some(id), 3));

    // Only what someone changed goes out.
    let line = "PUT /wiki/rest/api/space/AB";
    let theirs = json!({"description": {"plain": {"value": "Theirs", "representation": "plain"}}});
    p.it.wiki.send(line, theirs);
    let name = |name: &str| SpaceChange {
        name: Some(name.into()),
        ..SpaceChange::default()
    };
    let _ = p.on(|store, space, now| store.change_space(space, &name("Team 2"), now));
    p.send();
    assert_eq!(p.space_there().description, "Theirs");
    assert_eq!(p.space_here().description, "Theirs");

    let _ = p.undo(&undo);
    p.send();
    assert_eq!(
        (p.space_there().name, p.space_there().home),
        (old.name, old.home)
    );

    let now = p.now();
    let space = p.it.space;
    let empty = p.store().change_space(space, &name(" "), now).unwrap();
    assert_eq!(empty, Err(NotNow::NoName));
    let new = SpaceChange {
        home: Some(crate::edits::new_id()),
        ..SpaceChange::default()
    };
    let made = p.store().change_space(space, &new, now).unwrap();
    assert_eq!(made, Err(NotNow::NotPublished));
}

#[test]
fn archive_and_back() {
    let mut p = page(&["a"]);
    let undo = p.on(|store, space, now| store.archive_space(space, true, now));
    assert!(p.space_here().archived);
    p.send();
    assert!(p.space_there().archived && p.space_here().archived);
    let _ = p.undo(&undo);
    p.send();
    assert!(!p.space_there().archived && !p.space_here().archived);
    assert_eq!(p.states(), []);
}

#[test]
fn categories() {
    let mut p = page(&["a"]);
    p.it.wiki.categorize(p.it.space, "old");
    p.it.only(Part::Details);
    let space = p.it.space;
    let one = spaces::one(&p.it.wiki.client(), space).unwrap();
    p.store().put_spaces(&[one]).unwrap();
    let undo = p.on(|store, space, now| store.set_categories(space, &["Two Words"], &["old"], now));
    assert_eq!(p.space_here().categories.unwrap(), ["two-words"], "at once");
    p.it.wiki.categorize(space, "theirs");
    p.send();
    assert_eq!(p.states(), []);
    assert_eq!(p.space_there().categories.unwrap(), ["theirs", "two-words"]);
    let _ = p.undo(&undo);
    p.send();
    assert_eq!(p.space_there().categories.unwrap(), ["theirs", "old"]);
    assert_eq!(p.space_here().categories.unwrap(), ["theirs", "old"]);
    let now = p.now();
    let wrong = p.store().set_categories(space, &["a:b"], &[], now).unwrap();
    assert_eq!(wrong, Err(NotNow::InLabel(':')));
}

#[test]
fn delete_lost_answer() {
    let mut p = page(&["a"]);
    let (space, now, id) = (p.it.space, p.now(), p.id);
    // What was refused doesn't hold it up.
    p.it.wiki
        .trouble_at("/space/AB", Trouble::Refuse(400, "no"));
    let _ = p.on(|store, space, now| store.archive_space(space, true, now));
    p.send();
    p.it.wiki.forget_requests();
    p.store().delete_space(space, now).unwrap().unwrap();
    p.store().delete_space(space, now).unwrap().unwrap();
    p.it.wiki.trouble(Trouble::LoseAfter);
    p.send();
    assert_eq!(p.states(), [WikiState::Sending]);
    p.it.restart();
    p.wait(1);
    p.send();
    assert_eq!(p.states(), [WikiState::Sending], "Confluence is at work");
    assert!(p.store().space(space).unwrap().is_some());
    p.it.wiki.finish_deleting();
    p.it.events();
    p.wait(1);
    p.finish();
    assert_eq!((p.states(), p.sent("/space/AB")), (vec![], 1));
    assert_eq!(p.store().space(space).unwrap(), None);
    assert_eq!(p.store().content(id).unwrap(), None);
    assert!(p.it.events().contains(&WikiEvent::Spaces));
}

/// With an answer, it follows the task, also after a restart.
#[test]
fn delete_takes_long() {
    let mut p = page(&["a"]);
    let (space, now) = (p.it.space, p.now());
    p.store().delete_space(space, now).unwrap().unwrap();
    p.send();
    let edit = p.store().edits().unwrap().remove(0);
    let task = edit.data["task"].as_str().unwrap().to_string();
    assert_eq!(p.store().drop_edit(edit.id).unwrap(), Err(NotNow::OnItsWay));
    let doing = p.store().long_tasks().unwrap();
    assert_eq!(
        (doing[0].what, doing[0].content),
        (Doing::DeletingSpace, space)
    );
    let line = format!("GET /wiki/rest/api/longtask/{task}");
    let busy = json!({"id": task, "finished": false, "successful": false, "errors": []});
    p.it.wiki.answer_with(&line, 200, busy);
    p.it.restart();
    p.finish();
    assert_eq!(
        (p.states(), p.sent("/space/AB")),
        (vec![WikiState::Sending], 1)
    );
    // It waits at most a minute, not two.
    p.send();
    assert!(p.it.syncer.edits_due().unwrap() <= Duration::from_secs(60));

    let failed = json!({"id": task, "finished": true, "successful": false,
        "errors": [{"translation": "Something is in the way"}]});
    p.it.wiki.answer_with(&line, 200, failed);
    p.wait(1);
    p.send();
    let said = Why::Said("Something is in the way".into());
    assert_eq!(p.states(), [WikiState::Refused(said)]);
    assert!(p.store().space(space).unwrap().is_some());
    // "Try again" asks for it again.
    p.store().retry(edit.id).unwrap();
    p.send();
    assert_eq!(p.sent("/space/AB"), 2);
    p.it.wiki.finish_deleting();
    p.finish();
    assert_eq!(
        (p.states(), p.store().space(space).unwrap()),
        (vec![], None)
    );
}

/// The space is gone, and someone made another one with its key.
#[test]
fn delete_only_that_one() {
    let mut p = page(&["a"]);
    let (space, now) = (p.it.space, p.now());
    p.kim.send("DELETE /wiki/rest/api/space/AB", Value::Null);
    p.it.wiki
        .send("DELETE /wiki/rest/api/space/AB", Value::Null);
    p.it.wiki.finish_deleting();
    let other = p.it.wiki.space("AB", "Another");
    p.store().delete_space(space, now).unwrap().unwrap();
    p.send();
    assert_eq!((p.states(), p.sent("/space/AB")), (vec![], 0));
    assert_eq!(
        p.spaces_there().iter().map(|it| it.id).collect::<Vec<_>>(),
        [other]
    );

    // A login that stopped working sees no spaces, and nothing goes by that.
    let mut p = page(&["a"]);
    let space = p.it.space;
    p.store().delete_space(space, now).unwrap().unwrap();
    p.it.wiki.sign_out();
    p.send_in_vain();
    assert!(p.space_here().id == p.it.space && p.states().len() == 1);

    // Not an administrator.
    p.it.wiki.sign_in();
    p.it.wiki
        .trouble_at("DELETE /wiki/rest/api/space/AB", Trouble::Refuse(403, "no"));
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::NotAllowed)]);
}

#[test]
fn roles() {
    let mut p = page(&["a"]);
    p.it.wiki.plan(Plan::Paid);
    let kim = person(OTHER_ID);
    let undo = p.role(&kim, Some(MEMBER), false).unwrap();
    let (space, asked) = (p.it.space, p.people());
    let shown = p.store().space_people(space, asked).unwrap();
    assert_eq!(shown.role_of(&kim), Some(MEMBER), "at once");
    p.send();
    assert_eq!(p.states(), []);
    let people = p.people();
    assert_eq!(people.role_of(&kim), Some(MEMBER));
    assert_eq!(
        people.role_of(&class(EVERYONE)),
        Some(MEMBER),
        "the others stay"
    );
    assert_eq!(people.all.len(), 5);
    let _ = p.undo(&undo);
    p.send();
    assert_eq!(p.people().role_of(&kim), None);
    let open = p.role(&class("anonymous-users"), Some(MEMBER), false);
    assert_eq!(open, Err(NotNow::OnlyInBrowser));

    p.it.wiki.plan(Plan::Free);
    let _ = p.role(&kim, Some(MEMBER), false).unwrap();
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::RolesStay)]);
}

#[test]
fn last_administrator() {
    let mut p = page(&["a"]);
    p.it.wiki.plan(Plan::Paid);
    let (me, kim) = (person(ACCOUNT_ID), person(OTHER_ID));
    assert_eq!(p.role(&me, None, false), Err(NotNow::OwnRole));
    assert_eq!(p.role(&me, Some(MEMBER), false), Err(NotNow::OwnRole));
    let _ = p.role(&class(ADMINISTRATORS), None, false).unwrap();
    // That one still waits. An app is an administrator too, and doesn't count.
    assert_eq!(p.people().role_of(&person(APP)), Some(ADMINISTRATOR));
    assert_eq!(p.role(&me, None, true), Err(NotNow::LastAdministrator));
    p.send();
    assert_eq!(
        p.role(&me, Some(MEMBER), true),
        Err(NotNow::LastAdministrator)
    );

    let _ = p.role(&kim, Some(ADMINISTRATOR), false).unwrap();
    p.send();
    let _ = p.role(&me, Some(MEMBER), true).unwrap();
    // Kim loses it before this goes out.
    let line = format!("POST /wiki/api/v2/spaces/{}/role-assignments", p.it.space);
    let away = json!([{"principal": {"principalType": "USER", "principalId": OTHER_ID}}]);
    assert_eq!(p.it.wiki.send(&line, away).0, 200);
    p.it.wiki.forget_requests();
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::LastAdministrator)]);
    assert_eq!(p.sent("/role-assignments"), 0, "before it is sent");
}

/// Who takes away their own role doesn't see the space afterwards.
#[test]
fn own_role_with_a_lost_answer() {
    let mut p = page(&["a"]);
    p.it.wiki.plan(Plan::Paid);
    let _ = p.role(&person(ACCOUNT_ID), None, true).unwrap();
    p.it.wiki.trouble(Trouble::LoseAfter);
    p.send();
    p.it.wiki.leave(p.it.space);
    p.finish();
    assert_eq!((p.states(), p.sent("/role-assignments")), (vec![], 1));
}

#[test]
fn theme_and_level() {
    let mut p = page(&["a"]);
    p.it.wiki.plan(Plan::Paid);
    let (space, client) = (p.it.space, p.it.wiki.client());
    assert_eq!(spaces::themes(&client).unwrap()[0].key, "theme:docs");
    let theme = p.on(|store, space, now| store.set_theme(space, None, Some("theme:docs"), now));
    let level = p.on(|store, space, now| {
        store.set_default_classification(space, None, Some("level-2"), now)
    });
    assert_eq!(
        p.store().theme(space).unwrap(),
        Some(Some("theme:docs".into()))
    );
    let waits = p.store().default_classification(space).unwrap();
    assert_eq!(waits, Some(Some("level-2".into())));
    p.send();
    assert_eq!(p.states(), []);
    assert_eq!(
        spaces::theme(&client, "AB").unwrap().as_deref(),
        Some("theme:docs")
    );
    assert_eq!(
        classification::default_of(&client, space).unwrap().id,
        "level-2"
    );
    let _ = (p.undo(&theme), p.undo(&level));
    p.send();
    assert_eq!(
        (p.states(), spaces::theme(&client, "AB").unwrap()),
        (vec![], None)
    );
    assert!(classification::default_of(&client, space).is_err());
    // Taking away what isn't there is fine.
    let _ = p.on(|store, space, now| store.set_theme(space, Some("x"), None, now));
    let _ = p.on(|store, space, now| store.set_default_classification(space, Some("x"), None, now));
    p.send();
    assert_eq!(p.states(), []);
}

#[test]
fn space_is_gone() {
    let mut p = page(&["a"]);
    let _ = p.on(|store, space, now| store.archive_space(space, true, now));
    p.it.wiki.leave(p.it.space);
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::SpaceGone)]);
}

/// Lost after Confluence did it, nothing goes twice. Lost before, it goes again in the end.
#[test]
fn answers_lost() {
    type Act = fn(&mut Store, u64, bool, DateTime<Utc>) -> Changed;
    let all: [(&str, Act); 5] = [
        ("PUT /wiki/rest/api/space/AB", |store, space, on, now| {
            let change = SpaceChange {
                description: Some(if on { "x" } else { "y" }.into()),
                ..SpaceChange::default()
            };
            store.change_space(space, &change, now)
        }),
        ("PUT /wiki/rest/api/space/AB", |store, space, on, now| {
            store.archive_space(space, on, now)
        }),
        ("/space/AB/label", |store, space, on, now| match on {
            true => store.set_categories(space, &["x"], &[], now),
            false => store.set_categories(space, &[], &["x"], now),
        }),
        ("/space/AB/theme", |store, space, on, now| {
            store.set_theme(space, None, on.then_some("theme:docs"), now)
        }),
        ("/classification-level/default", |store, space, on, now| {
            store.set_default_classification(space, None, on.then_some("level-2"), now)
        }),
    ];
    for (sent, act) in all {
        let mut p = page(&["a"]);
        p.it.wiki.plan(Plan::Paid);
        for (on, trouble, times) in [
            (true, Trouble::LoseAfter, 1),
            (false, Trouble::LoseAfter, 1),
            (true, Trouble::LoseBefore, 2),
        ] {
            let _ = p.on(|store, space, now| act(store, space, on, now));
            p.it.wiki.forget_requests();
            p.it.wiki.trouble(trouble);
            p.send();
            p.it.restart();
            p.finish();
            assert_eq!(
                (p.states(), p.sent(sent)),
                (vec![], times),
                "{sent} {trouble:?}"
            );
        }
    }
    let mut p = page(&["a"]);
    p.it.wiki.plan(Plan::Paid);
    for (trouble, role) in [
        (Trouble::LoseAfter, Some(MEMBER)),
        (Trouble::LoseBefore, None),
    ] {
        let _ = p.role(&person(OTHER_ID), role, false).unwrap();
        p.it.wiki.trouble(trouble);
        p.send();
        p.it.restart();
        p.finish();
        assert_eq!(
            (p.states(), p.people().role_of(&person(OTHER_ID))),
            (vec![], role)
        );
    }
}

/// Everything about spaces that waits still goes when the copy has no spaces yet.
#[test]
fn copy_again_with_changes() {
    let mut p = page(&["a"]);
    p.it.wiki.plan(Plan::Paid);
    let space = p.it.space;
    let name = SpaceChange {
        name: Some("Crew".into()),
        ..SpaceChange::default()
    };
    let _ = p.on(|store, space, now| store.change_space(space, &name, now));
    let _ = p.on(|store, space, now| store.set_categories(space, &["x"], &[], now));
    let _ = p.on(|store, space, now| store.set_theme(space, None, Some("theme:docs"), now));
    let _ = p.on(|store, space, now| store.star_space(space, true, now));
    let _ = p.on(|store, space, now| store.watch(&Watched::Space(space), false, now));
    p.store().copy_again().unwrap();
    assert!(p.store().spaces().unwrap().is_empty());
    p.send();
    assert_eq!(p.states(), []);
    let there = p.space_there();
    assert_eq!(
        (&*there.name, there.categories.unwrap()),
        ("Crew", vec!["x".into()])
    );
    assert_eq!(p.spaces_there()[0].starred, Some(true));
    p.store().copy_again().unwrap();
    let now = p.now();
    p.store().delete_space(space, now).unwrap().unwrap();
    p.send();
    p.it.wiki.finish_deleting();
    p.finish();
    assert_eq!((p.states(), p.spaces_there().len()), (vec![], 0));
}

fn assign(p: &Page, kind: &str, id: &str, role: Option<&str>) {
    let line = format!("POST /wiki/api/v2/spaces/{}/role-assignments", p.it.space);
    let mut one = json!({"principal": {"principalType": kind, "principalId": id}});
    if let Some(role) = role {
        one["roleId"] = role.into();
    }
    assert_eq!(p.it.wiki.send(&line, json!([one])).0, 200);
}

#[test]
fn undo_never_opens_a_space() {
    let mut p = page(&["a"]);
    p.it.wiki.plan(Plan::Paid);
    let anyone = class("anonymous-users");
    assign(&p, "ACCESS_CLASS", "anonymous-users", Some(MEMBER));
    let undo = p.role(&anyone, None, false).unwrap();
    assert!(undo.is_empty());
    p.send();
    assert_eq!(p.people().role_of(&anyone), None);

    // Giving oneself more, and taking that back, asks too.
    let me = person(ACCOUNT_ID);
    assign(&p, "USER", ACCOUNT_ID, Some(MEMBER));
    let undo = p.role(&me, Some(ADMINISTRATOR), false).unwrap();
    p.send();
    let now = p.now();
    assert_eq!(p.store().undo(&undo, now).unwrap(), Err(NotNow::OwnRole));
    // And taking back that one was taken away doesn't.
    let undo = p.role(&me, Some(MEMBER), true).unwrap();
    p.send();
    let _ = p.undo(&undo);
    p.send();
    assert_eq!(p.people().role_of(&me), Some(ADMINISTRATOR));
}

#[test]
fn role_that_someone_else_changed() {
    let mut p = page(&["a"]);
    p.it.wiki.plan(Plan::Paid);
    let kim = person(OTHER_ID);
    assign(&p, "USER", OTHER_ID, Some(MEMBER));
    let _ = p.role(&kim, Some(ADMINISTRATOR), false).unwrap();
    assign(&p, "USER", OTHER_ID, None);
    p.send();
    assert_eq!(
        (p.states(), p.sent("/role-assignments")),
        (vec![WikiState::Conflict], 0)
    );
    // Leaving it as they made it.
    let _ = p.role(&kim, None, false).unwrap();
    p.send();
    assert_eq!((p.states(), p.people().role_of(&kim)), (vec![], None));

    // "Try again" does it anyway.
    assign(&p, "USER", OTHER_ID, Some(MEMBER));
    let _ = p.role(&kim, Some(ADMINISTRATOR), false).unwrap();
    assign(&p, "USER", OTHER_ID, None);
    p.send();
    let edit = p.store().edits().unwrap()[0].id;
    p.store().retry(edit).unwrap();
    p.send();
    assert_eq!(
        (p.states(), p.people().role_of(&kim)),
        (vec![], Some(ADMINISTRATOR))
    );

    // Taken back before it goes out, it leaves alone what they did.
    let undo = p.role(&kim, Some(MEMBER), false).unwrap();
    assign(&p, "USER", OTHER_ID, None);
    let _ = p.undo(&undo);
    p.send();
    assert_eq!((p.states(), p.people().role_of(&kim)), (vec![], None));

    // One behind a change that never came is on what the site has.
    let _ = p.role(&kim, Some(MEMBER), false).unwrap();
    p.it.wiki.trouble(Trouble::LoseBefore);
    p.send();
    let _ = p.role(&kim, Some(ADMINISTRATOR), false).unwrap();
    p.it.wiki.trouble(Trouble::Refuse(403, "no"));
    p.wait(3);
    p.send();
    let first = p.store().edits().unwrap()[0].id;
    p.store().drop_edit(first).unwrap().unwrap();
    p.send();
    let there = p.people();
    assert_eq!(
        (p.states(), there.role_of(&kim)),
        (vec![], Some(ADMINISTRATOR))
    );

    // Two choices before it goes out are one, on what the site has.
    let _ = p.role(&kim, Some(MEMBER), false).unwrap();
    let _ = p.role(&kim, Some("role-manager"), false).unwrap();
    p.send();
    assert_eq!(
        (p.states(), p.people().role_of(&kim)),
        (vec![], Some("role-manager"))
    );
}

#[test]
fn site_that_is_changing_over() {
    let mut p = page(&["a"]);
    p.it.wiki.plan(Plan::Paid);
    p.it.wiki.roles_transition();
    let people = p.people();
    assert_eq!((people.roles.len(), people.old.len()), (3, 2));
    let _ = p.role(&person(OTHER_ID), Some(MEMBER), false).unwrap();
    p.send();
    assert_eq!(p.states(), []);
}

/// A change was on its way, and is refused after someone deleted the space.
#[test]
fn delete_behind_a_change() {
    let mut p = page(&["a"]);
    let (space, now) = (p.it.space, p.now());
    let _ = p.on(|store, space, now| store.archive_space(space, true, now));
    p.it.wiki.trouble(Trouble::LoseBefore);
    p.send();
    p.store().delete_space(space, now).unwrap().unwrap();
    assert_eq!(p.states().len(), 2);
    let late = p.store().archive_space(space, false, now).unwrap();
    assert_eq!(late, Err(NotNow::BeingDeleted));
    p.it.wiki.trouble(Trouble::Refuse(403, "no"));
    p.wait(3);
    p.send();
    p.it.wiki.finish_deleting();
    p.finish();
    assert_eq!(
        (p.states(), p.store().space(space).unwrap()),
        (vec![], None)
    );
}

/// Confluence says that it's done, and the space stays.
#[test]
fn deleted_and_still_there() {
    let mut p = page(&["a"]);
    let (space, now) = (p.it.space, p.now());
    p.store().delete_space(space, now).unwrap().unwrap();
    p.send();
    let task = p.store().edits().unwrap()[0].data["task"].clone();
    let line = format!("GET /wiki/rest/api/longtask/{}", task.as_str().unwrap());
    let busy = json!({"id": task, "finished": false, "successful": false, "errors": []});
    p.it.wiki.answer_with(&line, 200, busy);
    p.wait(11);
    p.send();
    let wait = p.it.syncer.edits_due().unwrap();
    assert!(wait > Duration::from_secs(30), "not so often");
    let done = json!({"id": task, "finished": true, "successful": true, "errors": []});
    p.it.wiki.answer_with(&line, 200, done);
    p.wait(1);
    p.send();
    assert_eq!(p.states(), [WikiState::Sending], "the list can be behind");
    p.it.restart();
    p.wait(11);
    p.send();
    assert_eq!(p.states(), [WikiState::Unsure]);

    // A task doesn't have to be a number.
    let mut p = page(&["a"]);
    let space = p.it.space;
    let line = "DELETE /wiki/rest/api/space/AB";
    p.it.wiki.answer_with(line, 202, json!({"id": "abc-1"}));
    p.store().delete_space(space, now).unwrap().unwrap();
    p.send();
    assert_eq!(p.store().edits().unwrap()[0].data["task"], "abc-1");
}

/// The screen still has the id from before Confluence made the space.
#[test]
fn page_in_a_new_space() {
    let mut p = page(&["a"]);
    let was = p.make(&named("Cool docs"));
    let draft = crate::edits::new_id();
    let now = p.now();
    let text = Text {
        title: "First".into(),
        doc: doc(&["x"]),
        version: None,
    };
    let act = |all: &mut Vec<_>, site: Option<&Text>| {
        store(all, site, editor(draft, None, text, now));
        close(all, site);
    };
    p.store().change_layers(draft, act).unwrap();
    let spot = Spot {
        make: MakeAs::Page,
        space: was,
        parent: None,
    };
    let early = p.store().create(draft, &spot, "", now).unwrap();
    assert_eq!(early, Err(NotNow::NoPlace));
    p.send();
    p.store().create(draft, &spot, "", now).unwrap().unwrap();
    p.finish();
    assert_eq!(p.states(), []);
    let (space, id) = (
        p.store().real_id(was).unwrap(),
        p.store().real_id(draft).unwrap(),
    );
    assert_eq!(p.store().content(id).unwrap().unwrap().space, space);
}
