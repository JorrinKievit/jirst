//! People, groups, profiles and the card on a name.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::Utc;
use gpui_kit::{
    TestAppContext,
    test::{TestEventExt, TestWindowExt},
};
use jirst_core::wiki::{
    Asked, Content, Version, WikiEvent,
    calls::people::{Account, FORMER, Found, Group, Profile, Standing},
};
use serde_json::json;

use super::{
    links::How,
    page_tests as pages,
    people::PeopleView,
    profile::{AskPeople, ProfileView},
    screens::WikiScreen,
    tests::{go, here, page as screen, with},
    tree_tests::{HOME, content, says, small, start as start_wiki, wiki},
};
use crate::{
    board::tests::{click_label, has_label, is_on_screen, press, type_text},
    screens::Screen,
    testing::TestApp,
};

/// What Confluence would say.
#[derive(Default)]
struct Made {
    is_offline: Mutex<bool>,
    asked: Mutex<Vec<String>>,
}

fn profile(id: &str, name: &str) -> Profile {
    Profile {
        id: id.into(),
        name: name.into(),
        email: Some(format!("{id}@example.com")),
        zone: Some("Asia/Tokyo".parse().unwrap()),
        standing: Standing::Active,
        is_app: false,
        space: None,
    }
}

fn group(id: &str) -> Group {
    Group {
        id: id.into(),
        name: format!("Group {id}"),
    }
}

impl Made {
    fn answer<T>(&self, asked: String, answer: Result<T, Asked>) -> Result<T, Asked> {
        self.asked.lock().unwrap().push(asked);
        match *self.is_offline.lock().unwrap() {
            true => Err(Asked::Offline),
            false => answer,
        }
    }

    fn times(&self, asked: &str) -> usize {
        let all = self.asked.lock().unwrap();
        all.iter().filter(|it| *it == asked).count()
    }
}

impl AskPeople for Made {
    fn profile(&self, id: &str) -> Result<Profile, Asked> {
        let it = match id {
            "gone" => Profile {
                email: None,
                zone: None,
                standing: Standing::Former,
                ..profile(id, FORMER)
            },
            "bo" => Profile {
                email: None,
                zone: None,
                ..profile(id, "Bo")
            },
            "sam" => Profile {
                standing: Standing::Missing,
                ..profile(id, FORMER)
            },
            id => profile(id, "Kim"),
        };
        self.answer(format!("profile {id}"), Ok(it))
    }

    fn groups_of(&self, id: &str) -> Result<Vec<Group>, Asked> {
        let groups = match id {
            "bo" => Err(Asked::NotAllowed),
            "ann" => Err(Asked::Offline),
            _ => Ok(vec![group("1"), group("2")]),
        };
        self.answer(format!("groups of {id}"), groups)
    }

    fn people(&self, typed: &str, next: Option<&str>) -> Result<Found<Profile>, Asked> {
        let found = match (typed, next) {
            ("", None) => Found {
                all: vec![profile("kim", "Kim"), profile("ann", "Ann")],
                next: Some("2".into()),
            },
            ("", Some(_)) => Found {
                all: vec![profile("zoe", "Zoe")],
                next: None,
            },
            _ => Found {
                all: Vec::new(),
                next: None,
            },
        };
        self.answer(format!("people {typed}"), Ok(found))
    }

    fn groups(&self, typed: &str, _: Option<&str>) -> Result<Found<Group>, Asked> {
        let found = Found {
            all: vec![group("1"), group("2")],
            next: None,
        };
        self.answer(format!("groups {typed}"), Ok(found))
    }

    fn group_name(&self, id: &str) -> Result<String, Asked> {
        self.answer(format!("name {id}"), Ok(group(id).name))
    }

    fn members(&self, group: &str, _: Option<&str>) -> Result<Found<Profile>, Asked> {
        let found = match group {
            "2" => Err(Asked::NotAllowed),
            _ => Ok(Found {
                all: vec![profile("kim", "Kim")],
                next: None,
            }),
        };
        self.answer(format!("members {group}"), found)
    }
}

fn answers(app: &mut TestApp) -> Arc<Made> {
    let made = Arc::new(Made::default());
    let ask = made.clone();
    with(app, |shell, _, cx| {
        let people = shell.wiki.people.clone();
        people.update(cx, |it, _| it.ask = Some(ask));
    });
    made
}

fn start<'a>(cx: &'a mut TestAppContext, all: &[Content]) -> (TestApp<'a>, Arc<Made>) {
    let mut app = start_wiki(cx, all);
    let made = answers(&mut app);
    (app, made)
}

fn person(id: &str) -> Screen {
    Screen::Wiki(WikiScreen::Person { id: id.into() })
}

fn members(id: &str) -> Screen {
    Screen::Wiki(WikiScreen::Group { id: id.into() })
}

fn names(app: &mut TestApp) -> Vec<String> {
    with(app, |shell, _, cx| {
        let view = shell.screens.view().unwrap();
        view.downcast::<PeopleView>().unwrap().read(cx).names()
    })
}

fn label(app: &mut TestApp, id: &'static str) -> String {
    app.window(|window, _| window.find(id).label().unwrap().to_string())
}

#[gpui_kit::test]
fn person_with_their_work(cx: &mut TestAppContext) {
    let mine = Content {
        made_by: Some("sam".into()),
        ..content(8, HOME, "By Sam")
    };
    let mut changed = content(9, HOME, "Changed by Sam");
    changed.changed_by = Some("sam".into());
    changed.version.as_mut().unwrap().number = 2;
    let mut all = small();
    all.extend([mine, changed]);
    let (mut app, _) = start(cx, &all);
    go(&mut app, person("sam"));
    assert!(is_on_screen(&mut app, "profile-0-8"));
    assert!(is_on_screen(&mut app, "profile-1-9"));
    // Making something isn't changing it, and what others did isn't here.
    assert!(!is_on_screen(&mut app, "profile-1-8"));
    assert!(!is_on_screen(&mut app, "profile-0-9"));

    // Someone limits who sees it.
    wiki(&mut app, |store| store.remove(&[8]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![8]));
    assert!(!is_on_screen(&mut app, "profile-0-8"));
    app.click("profile-1-9");
    assert_eq!(here(&mut app), screen("9"));
}

#[gpui_kit::test]
fn person_without_email(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, &small());
    go(&mut app, person("kim"));
    assert_eq!(label(&mut app, "profile-name"), "Kim");
    go(&mut app, person("bo"));
    assert_eq!(label(&mut app, "profile-name"), "Bo");
    // Not "null", and the groups say why they aren't there.
    let why = "Confluence doesn't show you the groups of this person.";
    assert!(has_label(&mut app, why));
    let fact = app.window(|window, _| window.try_find(("profile-fact", 0_usize)).is_some());
    assert!(!fact, "a line without an address");
    // Asking again doesn't help with what isn't allowed, and it does with a lost connection.
    assert!(!is_on_screen(&mut app, "profile-again"));
    go(&mut app, person("ann"));
    assert!(is_on_screen(&mut app, "profile-again"));
}

#[gpui_kit::test]
fn former_user(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, &small());
    go(&mut app, person("gone"));
    assert_eq!(label(&mut app, "profile-name"), FORMER);
    assert!(!is_on_screen(&mut app, "profile-in-browser"));

    // Left out by Confluence, and the copy still knows who it was.
    go(&mut app, person("sam"));
    assert_eq!(label(&mut app, "profile-name"), "Sam");
    assert!(has_label(
        &mut app,
        "This account is gone, or you can't see it."
    ));
}

#[gpui_kit::test]
fn link_to_a_profile(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, &small());
    let url = format!("{}/wiki/people/kim", pages::SITE);
    pages::follow(&mut app, &url, How::Here);
    app.settle();
    assert_eq!(here(&mut app), person("kim"));
}

/// The picture is in a row that opens something else.
#[gpui_kit::test]
fn picture_in_a_row(cx: &mut TestAppContext) {
    let mut changed = content(9, HOME, "Taxes");
    changed.changed_by = Some("kim".into());
    changed.version = Some(Version {
        number: 2,
        at: Utc::now(),
    });
    let (mut app, _) = start(cx, &[changed]);
    says(&mut app, WikiEvent::ExtrasComplete);
    go(&mut app, Screen::Wiki(WikiScreen::Home));
    app.window(|window, cx| {
        let at = window.find_all("by")[0].bounds().center();
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    });
    app.settle();
    assert_eq!(here(&mut app), person("kim"));
}

#[gpui_kit::test]
fn offline(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx, &small());
    *made.is_offline.lock().unwrap() = true;
    go(&mut app, person("kim"));
    // The copy has the name, and what Kim made.
    assert_eq!(label(&mut app, "profile-name"), "Kim");
    assert!(is_on_screen(&mut app, "profile-0-259"));
    let trouble = label(&mut app, "profile-trouble");
    let why = Asked::Offline;
    assert_eq!(trouble, format!("{why}. This is what Jirst has a copy of."));
    *made.is_offline.lock().unwrap() = false;
    app.click("profile-again");
    assert!(!is_on_screen(&mut app, "profile-again"));

    *made.is_offline.lock().unwrap() = true;
    go(&mut app, Screen::Wiki(WikiScreen::People));
    assert_eq!(names(&mut app), ["Kim", "Sam"]);
    let why = "No connection, so these are only people that Jirst knows.";
    assert_eq!(label(&mut app, "people-said"), why);
}

/// First who the copy knows, then the others, and nothing moves when they come.
#[gpui_kit::test]
fn search_people(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx, &small());
    wiki(&mut app, |store| {
        let app = Account {
            id: "app".into(),
            name: "Chat".into(),
            is_app: true,
            is_missing: false,
        };
        store.put_accounts(&[app]).unwrap();
        store.put_people(&[("x".into(), FORMER.into())]).unwrap();
    });
    go(&mut app, Screen::Wiki(WikiScreen::People));
    assert_eq!(names(&mut app), ["Kim", "Sam", "Ann", "More"]);
    app.click("person-row-more");
    assert_eq!(names(&mut app), ["Kim", "Sam", "Ann", "Zoe"]);

    with(&mut app, |shell, window, cx| {
        let view = shell.screens.view().unwrap();
        let view = view.downcast::<PeopleView>().unwrap();
        view.read(cx).search_focus(cx).focus(window, cx);
    });
    type_text(&mut app, "sa");
    assert_eq!(names(&mut app), ["Sam"]);
    assert_eq!(made.times("people sa"), 0, "someone is still typing");
    app.wait(Duration::from_millis(400));
    assert_eq!(made.times("people sa"), 1);
}

/// In a copy from before Jirst kept that.
#[gpui_kit::test]
fn app_goes_from_an_open_list(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, &small());
    wiki(&mut app, |store| {
        store.put_people(&[("bot".into(), "Bot".into())]).unwrap();
    });
    go(&mut app, Screen::Wiki(WikiScreen::People));
    assert_eq!(names(&mut app), ["Bot", "Kim", "Sam", "Ann", "More"]);
    wiki(&mut app, |store| {
        let bot = Account {
            id: "bot".into(),
            name: "Bot".into(),
            is_app: true,
            is_missing: false,
        };
        store.put_accounts(&[bot]).unwrap();
    });
    says(&mut app, WikiEvent::People);
    assert_eq!(names(&mut app), ["Kim", "Sam", "Ann", "More"]);
}

#[gpui_kit::test]
fn group_you_may_not_see(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, &small());
    go(&mut app, members("2"));
    let why = "Confluence doesn't show you who is in this group.";
    assert_eq!(label(&mut app, "people-said"), why);
    assert_eq!(label(&mut app, "group-name"), "Group 2");
    assert!(names(&mut app).is_empty());
    go(&mut app, members("1"));
    assert_eq!(names(&mut app), ["Kim"]);
    assert_eq!(label(&mut app, "group-name"), "Group 1");
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, &small());
    go(&mut app, Screen::Wiki(WikiScreen::People));
    with(&mut app, |shell, window, cx| {
        shell.wiki_focus(cx).unwrap().focus(window, cx);
    });
    press(&mut app, "end");
    press(&mut app, "home");
    press(&mut app, "down");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), person("sam"));
    press(&mut app, "alt-left");
    assert_eq!(here(&mut app), Screen::Wiki(WikiScreen::People));

    // One stop for each list on a profile.
    go(&mut app, person("kim"));
    let first = with(&mut app, |shell, _, cx| {
        let view = shell.screens.view().unwrap();
        let view = view.downcast::<ProfileView>().unwrap();
        view.read(cx).first_row()
    });
    app.window(|window, cx| first.focus(window, cx));
    press(&mut app, "down");
    press(&mut app, "enter");
    assert!(matches!(
        here(&mut app),
        Screen::Wiki(WikiScreen::Content { .. })
    ));
}

#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, &small());
    go(&mut app, Screen::Wiki(WikiScreen::People));
    assert_eq!(label(&mut app, "person-row-kim"), "Kim, kim@example.com");
    app.click("show-groups");
    assert_eq!(label(&mut app, "person-row-1"), "Group 1, group");
}

/// The card comes after a moment, asks once, and pressing the name opens the profile.
#[gpui_kit::test]
fn card_on_a_name(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx, &small());
    go(&mut app, screen("2"));
    app.window(|window, cx| window.hover("byline-changed", cx));
    app.wait(Duration::from_secs(1));
    assert!(is_on_screen(&mut app, "person-card"));
    let said = label(&mut app, "person-card");
    assert!(said.starts_with("Kim, kim@example.com, "), "{said}");
    assert!(said.ends_with("local time (Tokyo)"), "{said}");
    assert_eq!(made.times("profile kim"), 1);
    app.click("byline-changed");
    assert_eq!(here(&mut app), person("kim"));
    assert_eq!(made.times("profile kim"), 1);
}

/// Without cards the name still opens the profile.
#[gpui_kit::test]
fn no_cards(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, &small());
    with(&mut app, |shell, _, cx| {
        let people = shell.wiki.people.clone();
        people.update(cx, |it, _| it.has_cards = false);
    });
    go(&mut app, screen("2"));
    app.window(|window, cx| window.hover("byline-changed", cx));
    app.wait(Duration::from_secs(1));
    assert!(!is_on_screen(&mut app, "person-card"));
    app.click("byline-changed");
    assert_eq!(here(&mut app), person("kim"));
}

/// A mention goes to someone, and "@all" to nobody.
#[gpui_kit::test]
fn mentions(cx: &mut TestAppContext) {
    let mut app = pages::open(cx);
    answers(&mut app);
    let mention =
        |id: &str, name: &str| json!({"type": "mention", "attrs": {"id": id, "text": name}});
    let line = json!({"type": "paragraph", "content": [mention("sam", "@Sam"),
        {"type": "text", "text": " and "}, mention("all", "@all")]});
    pages::wiki(&mut app, |store| {
        let text = pages::text("Long page", vec![line], 2);
        let content = Content {
            version: Some(pages::version(2)),
            ..pages::content(2, "Long page")
        };
        store.put_content(&[content]).unwrap();
        store.put_text(2, &text).unwrap();
    });
    go(&mut app, screen("2"));
    assert!(!has_label(&mut app, "@all, profile"));
    click_label(&mut app, "@Sam, profile");
    assert_eq!(here(&mut app), person("sam"));
}

/// Their own profile is in the menu of the account and in the palette.
#[gpui_kit::test]
fn own_profile(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, &small());
    let me = with(&mut app, |shell, _, _| {
        shell.session().account.account_id.clone()
    });
    press(&mut app, "secondary-k");
    type_text(&mut app, "Open your profile");
    press(&mut app, "enter");
    app.settle();
    assert_eq!(here(&mut app), person(&me));
    assert!(is_on_screen(&mut app, "manage-account"));
    app.click("profile-tasks");
    assert_eq!(here(&mut app), Screen::Wiki(WikiScreen::Tasks));
    go(&mut app, person("kim"));
    app.click("profile-tasks");
    let tasks = WikiScreen::PersonTasks { id: "kim".into() };
    assert_eq!(here(&mut app), Screen::Wiki(tasks));
}
