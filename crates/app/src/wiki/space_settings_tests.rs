//! Making a space, its settings and its people. What goes to Confluence is tested in the core.

use std::{sync::Arc, time::Duration};

use gpui_kit::{TestAppContext, component::WindowExt, test::TestWindowExt};
use jirst_core::{
    sync::SyncEvent,
    wiki::{
        Content, Kind, Limits, Principal, Space, WikiEvent,
        calls::{
            space_people::{
                ADMINISTRATORS, EVERYONE, HasRole, Member, OldPermission, Role, SpacePeople,
            },
            spaces::Theme,
        },
        edits::{Why, WikiEdit, WikiState},
    },
};

use super::{
    action_tests::Made,
    page_tests::{click_id, content, main, open, resize, says, settle, wiki, with},
    space::overview,
    space_settings::settings,
};
use crate::{
    board::tests::{click_in_menu, click_label, has_label, is_on_screen, press, type_text},
    testing::TestApp,
};

fn stored(app: &mut TestApp) {
    app.wait(Duration::from_millis(400));
    settle(app);
}

fn edits(app: &mut TestApp) -> Vec<WikiEdit> {
    stored(app);
    wiki(app, |store| store.edits().unwrap())
}

fn person(id: &str) -> Member {
    Member::One(Principal::Person(id.into()))
}

fn me(app: &mut TestApp) -> String {
    with(app, |shell, _, _| {
        shell.session().account.account_id.clone()
    })
}

fn role(id: &str, name: &str, is_administrator: bool) -> Role {
    Role {
        id: id.into(),
        name: name.into(),
        description: format!("What a {name} does"),
        is_administrator,
    }
}

fn has(who: Member, role: &str) -> HasRole {
    HasRole {
        who,
        role: role.into(),
        is_someone: true,
    }
}

fn roles(all: Vec<HasRole>) -> SpacePeople {
    SpacePeople {
        roles: vec![role("r1", "Admin", true), role("r2", "Viewer", false)],
        all,
        old: Vec::new(),
    }
}

fn start<'a>(
    cx: &'a mut TestAppContext,
    people: impl FnOnce(&str) -> SpacePeople,
) -> (TestApp<'a>, Arc<Made>) {
    begin(cx, |me| Some(people(me)))
}

/// The settings of space 7, with what Confluence says about it. `None` without a connection.
fn begin<'a>(
    cx: &'a mut TestAppContext,
    people: impl FnOnce(&str) -> Option<SpacePeople>,
) -> (TestApp<'a>, Arc<Made>) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        store.set_setting("sync.lists_done", "yes").unwrap();
        let space = store.space(7).unwrap().unwrap();
        let space = Space {
            categories: Some(vec!["team".into()]),
            starred: Some(false),
            ..space
        };
        store.put_spaces(&[space]).unwrap();
    });
    let people = people(&me(&mut app));
    let made = Arc::new(Made {
        themes: vec![Theme {
            key: "dark".into(),
            name: "Dark blue".into(),
        }],
        ..Made::default()
    });
    *made.people.lock().unwrap() = people;
    let around = made.clone();
    with(&mut app, move |shell, window, cx| {
        shell.wiki.around = Some(around);
        shell.go(settings(7), window, cx);
    });
    stored(&mut app);
    (app, made)
}

/// Two administrators and everyone.
fn usual(me: &str) -> SpacePeople {
    roles(vec![
        has(person(me), "r1"),
        has(person("kim"), "r1"),
        has(Member::Class(EVERYONE.into()), "r2"),
    ])
}

fn choose_in_list(app: &mut TestApp, words: &str) {
    type_text(app, words);
    stored(app);
    press(app, "enter");
    stored(app);
}

fn new_space(app: &mut TestApp) {
    with(app, |shell, window, cx| shell.create_space(window, cx));
}

#[gpui_kit::test]
fn key_exists(cx: &mut TestAppContext) {
    let mut app = open(cx);
    new_space(&mut app);
    type_text(&mut app, "Team plans");
    click_id(&mut app, "space-key");
    type_text(&mut app, "hr");
    click_id(&mut app, "save-space");
    stored(&mut app);
    assert!(is_on_screen(&mut app, "save-space"), "it stays open");
    assert!(edits(&mut app).is_empty());
    // One that only Confluence knows of comes back later, with what was filled in.
    press(&mut app, "secondary-a");
    type_text(&mut app, "TP");
    click_id(&mut app, "save-space");
    let made = edits(&mut app);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].step, "make space");
    assert!(!is_on_screen(&mut app, "save-space"));
    wiki(&mut app, |store| {
        let refused = WikiState::Refused(Why::KeyTaken);
        store
            .stand_in_answer(made[0].content, &refused, None)
            .unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    stored(&mut app);
    click_id(&mut app, "change-new-space");
    stored(&mut app);
    click_id(&mut app, "space-key");
    press(&mut app, "secondary-a");
    type_text(&mut app, "TPL");
    click_id(&mut app, "save-space");
    let now = edits(&mut app);
    assert_eq!(now.len(), 1, "it takes the place of the old one");
    assert_eq!(now[0].data["key"], "TPL");
    assert_eq!(now[0].data["name"], "Team plans");
    assert!(now[0].state == WikiState::Waiting);
    // Refused again, it says so again.
    wiki(&mut app, |store| {
        let refused = WikiState::Refused(Why::KeyTaken);
        store
            .stand_in_answer(now[0].content, &refused, None)
            .unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    stored(&mut app);
    assert!(is_on_screen(&mut app, "change-new-space"));
}

/// The pending edits had "Try again" too, and Confluence can have made it meanwhile.
#[gpui_kit::test]
fn refused_space_goes_on_meanwhile(cx: &mut TestAppContext) {
    let mut app = open(cx);
    new_space(&mut app);
    type_text(&mut app, "Team plans");
    press(&mut app, "enter");
    let made = edits(&mut app).pop().unwrap();
    let change = |app: &mut TestApp| {
        with(app, |shell, window, cx| {
            shell.change_new_space(made.id, window, cx)
        });
        stored(app);
    };
    change(&mut app);
    assert!(!is_on_screen(&mut app, "save-space"), "it still waits");
    let refused = WikiState::Refused(Why::KeyTaken);
    wiki(&mut app, |store| {
        store.stand_in_answer(made.content, &refused, None).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    change(&mut app);
    wiki(&mut app, |store| {
        let _ = store.drop_edit(made.id).unwrap();
    });
    type_text(&mut app, "More plans");
    press(&mut app, "enter");
    assert!(edits(&mut app).is_empty(), "never a second space");
    assert!(is_on_screen(&mut app, "save-space"), "the text stays");
}

/// It opens when it is there, but not when someone went on with something else.
#[gpui_kit::test]
fn made_after_a_while(cx: &mut TestAppContext) {
    let mut app = open(cx);
    for goes_on in [false, true] {
        with(&mut app, |shell, window, cx| {
            shell.go(settings(7), window, cx)
        });
        new_space(&mut app);
        type_text(&mut app, "Team plans");
        press(&mut app, "enter");
        let was = edits(&mut app).pop().unwrap();
        let id = 70 + u64::from(goes_on);
        if goes_on {
            with(&mut app, |shell, window, cx| {
                shell.go(overview(7), window, cx)
            });
        }
        wiki(&mut app, |store| {
            let _ = store.drop_edit(was.id).unwrap();
            let old = store.space(7).unwrap().unwrap();
            let new = Space {
                id,
                key: format!("TP{id}"),
                name: "Team plans".into(),
                home: Some(900 + id),
                ..old
            };
            store.put_spaces(&[new]).unwrap();
        });
        let was = was.content;
        says(&mut app, WikiEvent::Made { was, id });
        says(&mut app, WikiEvent::Spaces);
        settle(&mut app);
        let here = with(&mut app, |shell, _, _| {
            shell.screens.here.clone().unwrap().screen
        });
        assert_eq!(here == overview(id), !goes_on);
        if goes_on {
            assert_eq!(main(&mut app), Some(1));
            // The message slides in.
            app.wait(Duration::from_secs(1));
            click_id(&mut app, "open-made-space");
            settle(&mut app);
        }
        // Its overview isn't in the copy yet, and nobody limited it.
        assert!(!has_label(
            &mut app,
            "You can't see the overview of this space. Someone limited who can see that page. The \
             rest of the space is in the sidebar."
        ));
    }
}

#[gpui_kit::test]
fn leaving_asks(cx: &mut TestAppContext) {
    let mut app = open(cx);
    new_space(&mut app);
    press(&mut app, "escape");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "save-space"), "nothing to lose");
    new_space(&mut app);
    type_text(&mut app, "Team");
    press(&mut app, "escape");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "save-space"));
    click_id(&mut app, "ok");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "save-space"));
    assert!(edits(&mut app).is_empty());
}

#[gpui_kit::test]
fn details(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, usual);
    assert!(has_label(&mut app, "Name: People"));
    assert!(has_label(&mut app, "Categories: team"));
    assert!(has_label(&mut app, "Theme: Confluence's own look"));
    click_id(&mut app, "change-details");
    press(&mut app, "secondary-a");
    type_text(&mut app, "Humans");
    press(&mut app, "enter");
    let all = edits(&mut app);
    assert_eq!(all.len(), 1, "only the name");
    assert_eq!((&*all[0].step, &*all[0].about), ("space", "name"));
    assert!(has_label(&mut app, "Name: Humans"));
    click_id(&mut app, "undo-around");
    assert!(edits(&mut app).is_empty());
    assert!(has_label(&mut app, "Name: People"));

    click_id(&mut app, "change-theme");
    choose_in_list(&mut app, "Dark");
    assert_eq!(edits(&mut app)[0].data["to"], "dark");
    assert!(has_label(&mut app, "Theme: Dark blue"));

    // Only a published page can be it, and page 2 is one.
    click_id(&mut app, "change-overview");
    choose_in_list(&mut app, "Long");
    assert!(has_label(&mut app, "Overview: Long page"));
}

#[gpui_kit::test]
fn roles_of_people(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx, usual);
    assert!(has_label(&mut app, "Everyone on this site, Viewer"));
    assert!(has_label(&mut app, "Named, Admin"));
    assert!(has_label(&mut app, "Named, You, Admin"));
    click_label(&mut app, "Everyone on this site: Viewer");
    choose_in_list(&mut app, "Admin");
    assert!(has_label(&mut app, "Everyone on this site, Admin"));
    let all = edits(&mut app);
    assert_eq!((&*all[0].step, &all[0].data["to"]), ("role", &"r1".into()));
    // It arrived. Until Confluence says who has what, the new one stays on the screen.
    *made.people.lock().unwrap() = None;
    wiki(&mut app, |store| {
        let _ = store.drop_edit(all[0].id).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    stored(&mut app);
    assert!(has_label(&mut app, "Everyone on this site, Admin"));
    assert!(is_on_screen(&mut app, "ask-settings-again"));
    // Nothing can change from what may be old.
    click_label(&mut app, "Everyone on this site: Admin");
    assert!(!is_on_screen(&mut app, "pick"));
    *made.people.lock().unwrap() = Some(usual("someone"));
    click_id(&mut app, "ask-settings-again");
    stored(&mut app);
    assert!(has_label(&mut app, "Everyone on this site, Viewer"));
}

/// The list opened with a role that someone has no longer.
#[gpui_kit::test]
fn role_list_open_while_one_arrives(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx, usual);
    click_label(&mut app, "Everyone on this site: Viewer");
    choose_in_list(&mut app, "Admin");
    let first = edits(&mut app).pop().unwrap();
    click_label(&mut app, "Everyone on this site: Admin");
    *made.people.lock().unwrap() = None;
    wiki(&mut app, |store| {
        let _ = store.drop_edit(first.id).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    choose_in_list(&mut app, "Viewer");
    assert!(edits(&mut app).is_empty());
    assert!(has_label(&mut app, "Everyone on this site, Admin"));
}

/// Nothing arrives without a connection, so what Confluence said last still counts.
#[gpui_kit::test]
fn undo_and_choose_again_offline(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx, usual);
    *made.people.lock().unwrap() = None;
    click_label(&mut app, "Everyone on this site: Viewer");
    choose_in_list(&mut app, "Admin");
    click_id(&mut app, "undo-around");
    stored(&mut app);
    assert!(has_label(&mut app, "Everyone on this site, Viewer"));
    click_label(&mut app, "Everyone on this site: Viewer");
    choose_in_list(&mut app, "Admin");
    let all = edits(&mut app);
    assert_eq!((all.len(), &all[0].data["to"]), (1, &"r1".into()));
    assert!(has_label(&mut app, "Everyone on this site, Admin"));
}

/// One arrived while a second choice waited, and then the second is refused.
#[gpui_kit::test]
fn second_choice_is_refused(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx, usual);
    *made.people.lock().unwrap() = None;
    click_label(&mut app, "Everyone on this site: Viewer");
    choose_in_list(&mut app, "Admin");
    let first = edits(&mut app).pop().unwrap();
    wiki(&mut app, |store| {
        store.stand_in_state(first.id, &WikiState::Sending).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    stored(&mut app);
    click_label(&mut app, "Everyone on this site: Admin");
    choose_in_list(&mut app, "Viewer");
    let second = edits(&mut app).pop().unwrap();
    assert_ne!(first.id, second.id);
    wiki(&mut app, |store| {
        store.stand_in_state(first.id, &WikiState::Waiting).unwrap();
        let _ = store.drop_edit(first.id).unwrap();
        let refused = WikiState::Refused(Why::NotAllowed);
        store.stand_in_state(second.id, &refused).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    stored(&mut app);
    assert!(has_label(&mut app, "Everyone on this site, Admin"));
    click_label(&mut app, "Everyone on this site: Admin");
    assert!(!is_on_screen(&mut app, "pick"));
}

/// "Use theirs" in the pending edits: the site has what someone else chose.
#[gpui_kit::test]
fn theirs_in_pending_edits(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx, usual);
    click_label(&mut app, "Everyone on this site: Viewer");
    choose_in_list(&mut app, "Admin");
    let mut edit = edits(&mut app).pop().unwrap();
    edit.data["theirs"] = "r3".into();
    wiki(&mut app, |store| {
        store.stand_in_data(edit.id, &edit.data).unwrap();
        store.stand_in_state(edit.id, &WikiState::Conflict).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    stored(&mut app);
    let mut people = usual("someone");
    people.roles.push(role("r3", "Editor", false));
    people.set(&Member::Class(EVERYONE.into()), Some("r3"));
    *made.people.lock().unwrap() = Some(people);
    click_id(&mut app, "pending");
    click_id(&mut app, ("drop-wiki-edit", edit.id as u64));
    stored(&mut app);
    assert!(has_label(&mut app, "Everyone on this site, Editor"));
}

/// Taking back what waits isn't an arrival, so it can change without an answer.
#[gpui_kit::test]
fn discard_offline(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx, usual);
    *made.people.lock().unwrap() = None;
    click_label(&mut app, "Everyone on this site: Viewer");
    choose_in_list(&mut app, "Admin");
    let edit = edits(&mut app).pop().unwrap();
    // Its button only comes when it waits longer.
    with(&mut app, |shell, window, cx| shell.show_pending(window, cx));
    click_id(&mut app, ("drop-wiki-edit", edit.id as u64));
    press(&mut app, "escape");
    stored(&mut app);
    click_label(&mut app, "Everyone on this site: Viewer");
    choose_in_list(&mut app, "Admin");
    assert_eq!(edits(&mut app).len(), 1);
}

#[gpui_kit::test]
fn last_administrator(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, |_| {
        roles(vec![
            has(person("kim"), "r1"),
            has(Member::Class(EVERYONE.into()), "r2"),
        ])
    });
    let messages = |app: &mut TestApp| app.window(|window, cx| window.notifications(cx).len());
    let before = messages(&mut app);
    click_label(&mut app, "Remove Named");
    assert!(edits(&mut app).is_empty());
    assert_eq!(messages(&mut app), before + 1, "it says why");
    assert!(has_label(&mut app, "Named, Admin"));
}

#[gpui_kit::test]
fn own_role_asks(cx: &mut TestAppContext) {
    let team = || Member::One(Principal::Group("team".into()));
    let (mut app, _) = start(cx, |me| {
        roles(vec![has(person(me), "r1"), has(team(), "r1")])
    });
    click_label(&mut app, "Remove Named");
    stored(&mut app);
    assert!(edits(&mut app).is_empty());
    click_id(&mut app, "cancel");
    assert!(edits(&mut app).is_empty());
    click_label(&mut app, "Remove Named");
    stored(&mut app);
    click_id(&mut app, "ok");
    let all = edits(&mut app);
    assert_eq!(all.len(), 1);
    assert!(all[0].data["to"].is_null());
}

/// Who gave themselves the right to set it up and presses "Undo" loses that.
#[gpui_kit::test]
fn undo_of_own_role_asks(cx: &mut TestAppContext) {
    let team = || Member::One(Principal::Group("team".into()));
    let (mut app, _) = start(cx, |me| {
        roles(vec![has(person(me), "r2"), has(team(), "r1")])
    });
    click_label(&mut app, "Named: Viewer");
    choose_in_list(&mut app, "Admin");
    assert!(has_label(&mut app, "Named, You, Admin"));
    click_id(&mut app, "undo-around");
    stored(&mut app);
    assert!(has_label(&mut app, "Named, You, Admin"), "it asks first");
    click_id(&mut app, "ok");
    stored(&mut app);
    assert!(has_label(&mut app, "Named, You, Viewer"));
}

/// Who may change nothing sees everything, and has no buttons for it.
#[gpui_kit::test]
fn not_an_administrator(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, usual);
    wiki(&mut app, |store| {
        let space = store.space(7).unwrap().unwrap();
        let space = Space {
            operations: Some(vec!["read".into()]),
            ..space
        };
        store.put_spaces(&[space]).unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    stored(&mut app);
    assert!(has_label(&mut app, "Everyone on this site, Viewer"));
    for id in [
        "change-details",
        "change-overview",
        "add-people",
        "archive-space",
        "delete-space",
    ] {
        assert!(!is_on_screen(&mut app, id), "{id}");
    }
}

/// A manager changes who may use it, and not the space itself.
#[gpui_kit::test]
fn manager(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, usual);
    wiki(&mut app, |store| {
        let space = store.space(7).unwrap().unwrap();
        let space = Space {
            operations: Some(vec!["read".into(), "manage_users".into()]),
            ..space
        };
        store.put_spaces(&[space]).unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    stored(&mut app);
    assert!(is_on_screen(&mut app, "add-people"));
    for id in [
        "change-details",
        "change-theme",
        "archive-space",
        "delete-space",
    ] {
        assert!(!is_on_screen(&mut app, id), "{id}");
    }
    click_label(&mut app, "Everyone on this site: Viewer");
    choose_in_list(&mut app, "Admin");
    assert_eq!(edits(&mut app).len(), 1);
}

/// The free plan has roles and refuses to change them.
#[gpui_kit::test]
fn free_plan(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, usual);
    click_label(&mut app, "Everyone on this site: Viewer");
    choose_in_list(&mut app, "Admin");
    let edit = edits(&mut app).pop().unwrap();
    wiki(&mut app, |store| {
        let refused = WikiState::Refused(Why::RolesStay);
        store.stand_in_answer(7, &refused, None).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    stored(&mut app);
    assert!(is_on_screen(&mut app, ("setting-refused", edit.id as u64)));
    assert!(has_label(&mut app, "Everyone on this site, Viewer"));
    click_id(&mut app, ("leave-setting", edit.id as u64));
    assert!(edits(&mut app).is_empty());
    assert!(!is_on_screen(&mut app, ("setting-refused", edit.id as u64)));
}

#[gpui_kit::test]
fn old_permissions(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, |_| SpacePeople {
        roles: Vec::new(),
        all: Vec::new(),
        old: vec![
            OldPermission {
                who: Member::Class(ADMINISTRATORS.into()),
                what: "read".into(),
                about: "space".into(),
            },
            OldPermission {
                who: Member::Class(ADMINISTRATORS.into()),
                what: "create".into(),
                about: "page".into(),
            },
        ],
    });
    assert!(has_label(
        &mut app,
        "Administrators of Confluence: see the space, add pages"
    ));
    assert!(is_on_screen(&mut app, "old-in-browser"));
    assert!(!is_on_screen(&mut app, "add-people"));
}

#[gpui_kit::test]
fn no_connection(cx: &mut TestAppContext) {
    let (mut app, _) = begin(cx, |_| None);
    app.sync_says(SyncEvent::Offline);
    stored(&mut app);
    // What the copy has still changes.
    assert!(has_label(&mut app, "Name: People"));
    assert!(is_on_screen(&mut app, "ask-settings-again"));
    assert!(!is_on_screen(&mut app, "space-people"));
    resize(&mut app, 1200., 3000.);
    click_id(&mut app, "archive-space");
    let all = edits(&mut app);
    assert_eq!((&*all[0].step, &*all[0].about), ("space", "archived"));
}

#[gpui_kit::test]
fn delete_needs_the_key(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, usual);
    resize(&mut app, 1200., 3000.);
    click_id(&mut app, "delete-space");
    settle(&mut app);
    type_text(&mut app, "People");
    press(&mut app, "enter");
    click_id(&mut app, "delete-space-now");
    assert!(edits(&mut app).is_empty());
    press(&mut app, "secondary-a");
    type_text(&mut app, "hr");
    press(&mut app, "enter");
    let all = edits(&mut app);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].step, "delete space");
    // Nothing else about it can change meanwhile.
    assert!(!is_on_screen(&mut app, "delete-space"));
    assert!(!is_on_screen(&mut app, "change-details"));
}

#[gpui_kit::test]
fn hidden_content(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, usual);
    wiki(&mut app, |store| {
        let old = jirst_core::wiki::Content {
            status: jirst_core::wiki::Life::Archived,
            ..content(8, "Old plan")
        };
        store.put_content(&[old]).unwrap();
    });
    says(&mut app, WikiEvent::Tree(7));
    stored(&mut app);
    assert!(has_label(&mut app, "Archived: 1 item"));
    click_id(&mut app, "see-archived");
    choose_in_list(&mut app, "Old");
    assert_eq!(main(&mut app), Some(8));
}

/// Blog posts aren't in the tree.
#[gpui_kit::test]
fn restricted_blog_post(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, usual);
    wiki(&mut app, |store| {
        let mut limits = Limits::default();
        limits.view.people = vec!["kim".into()];
        let post = Content {
            kind: Kind::Blog,
            parent: None,
            limits: Some(limits),
            ..content(9, "Secret news")
        };
        store.put_content(&[post]).unwrap();
    });
    says(&mut app, WikiEvent::Tree(7));
    stored(&mut app);
    click_id(&mut app, "see-restricted");
    choose_in_list(&mut app, "Secret");
    assert_eq!(main(&mut app), Some(9));
}

/// From the menu to a new role, without a pointer after that.
#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, usual);
    with(&mut app, |shell, window, cx| {
        shell.go(overview(7), window, cx)
    });
    click_id(&mut app, "open-space-menu");
    click_in_menu(&mut app, "Space settings");
    stored(&mut app);
    assert!(is_on_screen(&mut app, "space-settings"));
    let row = |app: &mut TestApp| {
        app.window(|window, _| window.find(("role", 0_usize)).focused() == Some(true))
    };
    for _ in 0..60 {
        if row(&mut app) {
            break;
        }
        press(&mut app, "tab");
    }
    assert!(row(&mut app));
    press(&mut app, "down");
    press(&mut app, "up");
    assert!(row(&mut app), "the list is one stop, with arrows");
    press(&mut app, "enter");
    stored(&mut app);
    choose_in_list(&mut app, "Admin");
    assert_eq!(edits(&mut app)[0].step, "role");
}
