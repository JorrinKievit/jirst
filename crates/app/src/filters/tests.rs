use std::sync::Arc;

use gpui_kit::{
    TestAppContext,
    test::{TestQueryExt, TestWindowExt},
};
use jirst_core::{
    edits::Person,
    forms::May,
    model::RefKind,
    site_changes::{ChangeError, FilterForm, Share, SiteChange},
    sync::SyncEvent,
};
use serde_json::{Value, json};

use super::*;
use crate::{
    all_work::tests::{connect, five, frames, jql, rows, search, start, view},
    board::tests::{click_label, has_label, is_on_screen, news, press, store, type_text},
    edit::tests::{Fake, named, with},
    testing::TestApp,
    window_tabs::InTab,
};

const ME: &str = "70121:sam";

type Answers = Vec<Result<Option<String>, ChangeError>>;

fn filter(id: &str, name: &str, more: Value) -> Reference {
    let mut json = json!({
        "id": id, "name": name, "jql": "assignee = Kim ORDER BY created ASC", "favourite": false,
        "favouritedCount": 0, "isWritable": true, "sharePermissions": [], "editPermissions": [],
        "owner": {"accountId": ME, "displayName": "Sam"},
    });
    for (name, value) in more.as_object().unwrap() {
        json[name] = value.clone();
    }
    Reference {
        kind: RefKind::Filter,
        id: id.into(),
        name: name.into(),
        json,
    }
}

fn theirs(id: &str, name: &str, more: Value) -> Reference {
    let mut filter = filter(id, name, more);
    filter.json["owner"] = json!({"accountId": "kim", "displayName": "Kim"});
    filter
}

fn group(id: &str) -> Value {
    json!({"id": 1, "type": "group", "group": {"groupId": id, "name": format!("Group {id}")}})
}

fn role() -> Value {
    json!({"id": 2, "type": "project", "project": {"id": "1", "name": "Alpha"},
        "role": {"id": 10002, "name": "Administrators"}})
}

fn save(app: &mut TestApp, filters: &[Reference]) {
    store(app, |store| {
        store.replace_references(RefKind::Filter, filters).unwrap();
    });
    news(app, SyncEvent::ReferencesChanged);
    frames(app);
}

/// "All work" with these filters, and Jira with these answers to changes.
fn open<'a>(
    cx: &'a mut TestAppContext,
    filters: &[Reference],
    answers: Answers,
) -> (TestApp<'a>, Arc<Fake>) {
    let mut app = start(cx, five());
    save(&mut app, filters);
    let fake = Fake::default();
    *fake.changing.lock().unwrap() = answers.into();
    *fake.people.lock().unwrap() = vec![Person {
        id: "lee".into(),
        name: "Lee".into(),
        email: None,
    }];
    *fake.roles.lock().unwrap() = vec![named("10002", "Administrators")];
    let fake = connect(&mut app, fake);
    (app, fake)
}

/// What this person may do in the space Alpha.
fn may(app: &mut TestApp, may: May) {
    store(app, |store| {
        let saved = store.save_space("1", &[], &vec![], &may, chrono::Utc::now());
        saved.unwrap();
    });
}

fn open_filter(app: &mut TestApp, id: &str) {
    with(app, |shell, window, cx| shell.open_filter(id, window, cx));
    frames(app);
}

fn sent(fake: &Fake) -> SiteChange {
    let mut changes = fake.changes.lock().unwrap();
    assert_eq!(changes.len(), 1);
    changes.remove(0)
}

fn made(fake: &Fake) -> FilterForm {
    match sent(fake) {
        SiteChange::CreateFilter(form) => form,
        _ => panic!("no new filter"),
    }
}

fn edited(fake: &Fake) -> (FilterForm, FilterForm) {
    match sent(fake) {
        SiteChange::EditFilter { from, to, .. } => (from, to),
        _ => panic!("no edit"),
    }
}

fn refused(reason: &str, fields: &[(&str, &str)]) -> ChangeError {
    let fields = fields.iter();
    ChangeError::Refused {
        reason: reason.into(),
        fields: fields
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
    }
}

fn label(app: &mut TestApp, id: &'static str) -> Option<String> {
    app.window(|window, _| Some(window.try_find(id)?.label()?.to_string()))
}

/// Opens the menu of the open filter and chooses something.
fn choose(app: &mut TestApp, act: &str) {
    app.click("filter-actions");
    click_label(app, act);
    app.settle();
}

/// Adds someone to the viewers.
fn add(app: &mut TestApp, list: &'static str, kind: &str) {
    app.click(list);
    click_label(app, kind);
    app.settle();
}

/// Chooses the first one in the open list that has this in its name.
fn pick(app: &mut TestApp, text: &str) {
    type_text(app, text);
    app.wait(std::time::Duration::from_secs(1));
    press(app, "enter");
}

#[gpui_kit::test]
fn save_a_search(cx: &mut TestAppContext) {
    let taken = Err(refused("", &[("name", "This name is taken")]));
    let (mut app, fake) = open(cx, &[], vec![taken, Ok(Some("9".into()))]);
    search(&mut app, "assignee = Ann");
    app.click("save-filter");
    assert!(has_label(
        &mut app,
        "Private. Only the owner and people who can change it can see it"
    ));
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Fill this in"));
    app.click("name");
    type_text(&mut app, "Of Ann");
    app.click("send");
    let form = made(&fake);
    assert_eq!((&*form.name, &*form.jql), ("Of Ann", "assignee = Ann"));
    assert!(form.viewers.is_empty() && form.editors.is_empty());
    assert_eq!(label(&mut app, "wrong-name").unwrap(), "This name is taken");

    // The next one works, and it is open then.
    let new = filter("9", "Of Ann 2", json!({"jql": "assignee = Ann"}));
    save(&mut app, &[new]);
    type_text(&mut app, " 2");
    app.click("send");
    frames(&mut app);
    assert_eq!(made(&fake).name, "Of Ann 2");
    assert_eq!(label(&mut app, "filter-name").unwrap(), "Of Ann 2");
    assert!(!is_on_screen(&mut app, "save-filter"));
}

#[gpui_kit::test]
fn shared_by_default(cx: &mut TestAppContext) {
    let (mut app, fake) = open(cx, &[], vec![Ok(None)]);
    *fake.shares_new_ones.lock().unwrap() = true;
    app.click("save-filter");
    assert!(has_label(
        &mut app,
        "As you chose in Jira for everything new"
    ));
    let said = "Everyone on example.atlassian.net will see this filter";
    assert!(has_label(&mut app, said));
    app.click("name");
    type_text(&mut app, "All");
    app.click("send");
    assert!(made(&fake).viewers == [Share::Everyone]);
}

#[gpui_kit::test]
fn undo_half_shared(cx: &mut TestAppContext) {
    let half = || {
        Err(ChangeError::HalfShared {
            share: Share::Group { id: "g".into() },
            added: true,
            reason: String::new(),
            made: None,
        })
    };
    let mine = filter("7", "Of Kim", json!({}));
    let (mut app, fake) = open(cx, &[mine], vec![half(), half(), Ok(None)]);
    open_filter(&mut app, "7");
    choose(&mut app, "Edit details…");
    add(&mut app, "add-viewer", "A group…");
    pick(&mut app, "inst");
    app.click("send");
    let group = vec![Share::Group { id: "g".into() }];
    let (from, to) = edited(&fake);
    assert!(from.viewers.is_empty() && to.viewers == group);
    // The same again is still a change, and so is going back.
    app.click("send");
    let (from, to) = edited(&fake);
    assert!(from.viewers.is_empty() && to.viewers == group);
    app.click("remove-viewer-Installers");
    app.click("send");
    let (from, to) = edited(&fake);
    assert!(from.viewers == group && to.viewers.is_empty());
}

#[gpui_kit::test]
fn half_made(cx: &mut TestAppContext) {
    let half = ChangeError::HalfShared {
        share: Share::Group { id: "g".into() },
        added: true,
        reason: String::new(),
        made: Some("9".into()),
    };
    let (mut app, fake) = open(cx, &[], vec![Err(half), Ok(None)]);
    app.click("save-filter");
    type_text(&mut app, "New");
    app.click("send");
    made(&fake);
    save(&mut app, &[filter("9", "New", json!({}))]);
    // The next try changes that one, also with another name, and it is open then.
    app.click("name");
    type_text(&mut app, "er");
    app.click("send");
    frames(&mut app);
    let change = sent(&fake);
    let SiteChange::EditFilter { id, to, .. } = change else {
        panic!("not an edit");
    };
    assert_eq!((&*id, &*to.name), ("9", "Newer"));
    let shell = app.shell();
    assert!(app.window(|_, cx| shell.read(cx).is_filter_open("9", cx)));
}

#[gpui_kit::test]
fn edited_query(cx: &mut TestAppContext) {
    let mine = filter("7", "Of Kim", json!({}));
    let all = [
        mine.clone(),
        theirs("8", "Theirs", json!({"isWritable": false})),
    ];
    let (mut app, fake) = open(cx, &all, vec![Ok(None)]);
    open_filter(&mut app, "7");
    assert_eq!(rows(&mut app), [1, 3]);
    assert!(!is_on_screen(&mut app, "filter-edited"));

    // The order counts as a change, and going back to it takes that away.
    let change = |app: &mut TestApp, jql: &str| {
        let view = view(app);
        app.window(|window, cx| {
            view.update(cx, |view, cx| {
                view.change_query(jql, window, cx);
            });
        });
        frames(app);
    };
    change(&mut app, "assignee = Kim ORDER BY created DESC");
    assert!(is_on_screen(&mut app, "filter-edited"));
    assert_eq!(rows(&mut app), [3, 1]);
    app.click("discard-changes");
    frames(&mut app);
    assert_eq!(jql(&mut app), "assignee = Kim ORDER BY created ASC");
    assert!(!is_on_screen(&mut app, "filter-edited"));

    // Also after a restart.
    change(&mut app, "assignee = Ann");
    app.restart();
    frames(&mut app);
    assert!(is_on_screen(&mut app, "filter-edited"));
    let fake = connect(&mut app, {
        let again = Fake::default();
        again.changing.lock().unwrap().push_back(Ok(None));
        drop(fake);
        again
    });
    app.click("save-changes");
    let (from, to) = edited(&fake);
    assert_eq!(from.jql, "assignee = Kim ORDER BY created ASC");
    assert_eq!(to.jql, "assignee = Ann");
    assert!(from.name == to.name && from.viewers == to.viewers);
    assert!(!is_on_screen(&mut app, "send"));
    assert!(!is_on_screen(&mut app, "filter-edited"));

    open_filter(&mut app, "8");
    change(&mut app, "assignee = Ann");
    assert!(!is_on_screen(&mut app, "save-changes") && is_on_screen(&mut app, "save-as"));
    app.click("save-as");
    assert_eq!(
        app.window(|window, _| window.find("name").value().unwrap().to_string()),
        "Copy of Theirs"
    );
    press(&mut app, "escape");

    app.sync_says(SyncEvent::Offline);
    frames(&mut app);
    let is_off = app.window(|window, _| window.find("save-as").disabled());
    assert_eq!(is_off, Some(true));
}

#[gpui_kit::test]
fn changed_elsewhere(cx: &mut TestAppContext) {
    let mine = filter("7", "Of Kim", json!({}));
    let theirs = Err(ChangeError::Changed {
        theirs: json!({"jql": "assignee = Ann"}),
    });
    let (mut app, fake) = open(cx, &[mine], vec![theirs, Ok(None)]);
    open_filter(&mut app, "7");
    let other = filter("7", "Of Kim", json!({"jql": "assignee = Ann"}));
    save(&mut app, &[other]);
    // What is on screen stays until someone wants it.
    assert_eq!(rows(&mut app), [1, 3]);
    assert!(is_on_screen(&mut app, "filter-changed"));
    assert!(has_label(&mut app, "Show it"));
    app.click("show-changed");
    frames(&mut app);
    assert_eq!(rows(&mut app), [4]);
    assert!(!is_on_screen(&mut app, "filter-changed"));

    // Saved at the same moment.
    save(&mut app, &[filter("7", "Of Kim", json!({}))]);
    app.click("show-changed");
    frames(&mut app);
    let view = view(&mut app);
    app.window(|window, cx| {
        view.update(cx, |view, cx| {
            view.change_query("labels = roof", window, cx)
        });
    });
    frames(&mut app);
    app.click("save-changes");
    frames(&mut app);
    assert!(has_label(&mut app, "Query, Theirs: assignee = Ann"));
    sent(&fake);
    app.click("use-theirs");
    frames(&mut app);
    assert_eq!(edited(&fake).1.jql, "assignee = Ann");
    assert_eq!(rows(&mut app), [4]);
}

/// What someone did with the query between "Save" and "Use theirs".
#[gpui_kit::test]
fn changed_while_saving(cx: &mut TestAppContext) {
    let mine = filter("7", "Of Kim", json!({}));
    let theirs = |jql: &str| {
        Err(ChangeError::Changed {
            theirs: json!({ "jql": jql }),
        })
    };
    let answers = vec![
        theirs("assignee = Ann"),
        Ok(None),
        theirs("assignee = Bob"),
        Ok(None),
        theirs("assignee = Ann"),
        Ok(None),
    ];
    let (mut app, _) = open(cx, &[mine], answers);
    let change = |app: &mut TestApp, jql: &str| {
        let view = view(app);
        app.window(|window, cx| view.update(cx, |view, cx| view.change_query(jql, window, cx)));
        frames(app);
    };
    let query = |app: &mut TestApp| {
        let view = view(app);
        app.cx.read(|cx| view.read(cx).jql().to_string())
    };
    // Typed since, so it stays, as an edit.
    open_filter(&mut app, "7");
    change(&mut app, "labels = roof");
    app.click("save-changes");
    frames(&mut app);
    change(&mut app, "labels = door");
    app.click("use-theirs");
    frames(&mut app);
    assert_eq!(query(&mut app), "labels = door");
    assert!(is_on_screen(&mut app, "filter-edited"));

    // Opened again, so nothing of it is typed.
    open_filter(&mut app, "7");
    change(&mut app, "labels = roof");
    app.click("save-changes");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "use-theirs"));
    open_filter(&mut app, "7");
    app.click("use-theirs");
    frames(&mut app);
    assert_eq!(query(&mut app), "assignee = Bob");
    assert!(!is_on_screen(&mut app, "filter-edited"));

    // Typed after opening it again.
    change(&mut app, "labels = roof");
    app.click("save-changes");
    frames(&mut app);
    open_filter(&mut app, "7");
    change(&mut app, "labels = door");
    app.click("use-theirs");
    frames(&mut app);
    assert_eq!(query(&mut app), "labels = door");
}

#[gpui_kit::test]
fn share(cx: &mut TestAppContext) {
    let mine = filter("7", "Of Kim", json!({}));
    let half = Err(ChangeError::HalfShared {
        share: Share::Role {
            space: "1".into(),
            role: "10002".into(),
        },
        added: true,
        reason: "You aren't in it.".into(),
        made: None,
    });
    let (mut app, fake) = open(cx, &[mine], vec![half, Ok(None), Ok(None)]);
    open_filter(&mut app, "7");
    choose(&mut app, "Edit details…");
    add(&mut app, "add-viewer", "A role in a space…");
    pick(&mut app, "alpha");
    pick(&mut app, "admin");
    let role = "Administrators in Alpha";
    let said = "Everyone with the role Administrators in Alpha will see this filter";
    assert!(has_label(&mut app, role) && has_label(&mut app, said));
    add(&mut app, "add-viewer", "A group…");
    pick(&mut app, "inst");
    add(&mut app, "add-editor", "A person…");
    pick(&mut app, "lee");
    add(&mut app, "add-editor", "A space…");
    pick(&mut app, "alpha");
    let said = "Lee and everyone in Alpha will be able to see and change this filter";
    assert!(has_label(&mut app, said));
    app.click("send");
    let (_, to) = edited(&fake);
    let group = Share::Group { id: "g".into() };
    let in_role = Share::Role {
        space: "1".into(),
        role: "10002".into(),
    };
    assert!(to.viewers == [in_role, group.clone()]);
    let lee = Share::Person { id: "lee".into() };
    assert!(to.editors == [lee, Share::Space { id: "1".into() }]);
    let trouble = "Saved, but Jira didn't share it with Administrators in Alpha. You aren't in it.";
    assert_eq!(label(&mut app, "trouble").unwrap(), trouble);

    app.click(format!("remove-viewer-{role}"));
    app.click("send");
    assert!(edited(&fake).1.viewers == [group]);

    // Everyone takes the place of all others.
    choose(&mut app, "Edit details…");
    add(&mut app, "add-viewer", "A group…");
    press(&mut app, "escape");
    assert!(is_on_screen(&mut app, "send"));
    add(&mut app, "add-viewer", "Everyone on example.atlassian.net");
    let said = "Everyone on example.atlassian.net will see this filter";
    assert!(has_label(&mut app, said));
    app.click("send");
    assert!(edited(&fake).1.viewers == [Share::Everyone]);
}

#[gpui_kit::test]
fn not_allowed_to_share(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, &[filter("7", "Of Kim", json!({}))], vec![]);
    may(&mut app, May::default());
    open_filter(&mut app, "7");
    choose(&mut app, "Edit details…");
    assert!(is_on_screen(&mut app, "why-not-shared") && !is_on_screen(&mut app, "add-viewer"));
}

#[gpui_kit::test]
fn unknown_share(cx: &mut TestAppContext) {
    let hidden = json!([{"id": 1, "type": "project-unknown"}, group("g")]);
    let all = [
        filter("5", "Hidden", json!({"sharePermissions": hidden})),
        filter("6", "Editor", json!({"editPermissions": [role()]})),
        theirs("7", "Theirs", json!({"sharePermissions": [role()]})),
        filter("8", "Mine", json!({"sharePermissions": [role()]})),
    ];
    let (mut app, fake) = open(cx, &all, vec![Ok(None)]);
    for (id, why) in [
        ("5", "Shared with a space you can't see"),
        (
            "6",
            "A role can change this filter, and only Jira itself can edit that",
        ),
        ("7", "Only the owner can change sharing with a role"),
    ] {
        open_filter(&mut app, id);
        choose(&mut app, "Edit details…");
        assert!(has_label(&mut app, why), "{why}");
        assert!(!is_on_screen(&mut app, "add-viewer"));
        if id == "5" {
            app.click("share-in-browser");
            let url = app.cx.opened_url().unwrap();
            assert!(url.ends_with("/issues/?filter=5"), "{url}");
            // The rest can change, and the shares go along as they are.
            app.click("name");
            type_text(&mut app, " too");
            app.click("send");
            let (from, to) = edited(&fake);
            assert_eq!(to.name, "Hidden too");
            assert!(from.viewers == to.viewers && to.viewers[0] == Share::Hidden);
        } else {
            press(&mut app, "escape");
        }
    }
    open_filter(&mut app, "8");
    choose(&mut app, "Edit details…");
    assert!(is_on_screen(&mut app, "add-viewer"));
}

/// What a screen reader hears of the rows on the page.
fn page(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let rows = window.elements().into_iter().filter(|it| {
            let last = it.path().last().map(ToString::to_string);
            last.is_some_and(|id| id.starts_with("filter-row-"))
        });
        rows.filter_map(|it| it.label().map(ToString::to_string))
            .collect()
    })
}

fn names(app: &mut TestApp) -> Vec<String> {
    let first = |row: String| row.split(", ").next().unwrap().to_string();
    page(app).into_iter().map(first).collect()
}

#[gpui_kit::test]
fn all_filters(cx: &mut TestAppContext) {
    let everyone = json!([{"id": 3, "type": "loggedin"}]);
    let space = json!([{"id": 4, "type": "project", "project": {"id": "1", "name": "Alpha"}}]);
    let all = [
        filter(
            "5",
            "bugs",
            json!({"favourite": true, "favouritedCount": 3, "sharePermissions": everyone}),
        ),
        theirs(
            "6",
            "Ferry",
            json!({"sharePermissions": [group("g")], "editPermissions": space, "favouritedCount": 1}),
        ),
        filter("7", "Anchor", json!({})),
    ];
    let (mut app, _) = open(cx, &all, vec![]);
    app.click("entry-Filters");
    let expected = [
        "Anchor, owner Sam, viewers: Private, editors: Only the owner, starred by nobody",
        "bugs, owner Sam, viewers: Everyone on example.atlassian.net, editors: Only the owner, starred by 3 people",
        "Ferry, owner Kim, viewers: Group g, editors: Alpha, starred by 1 person",
    ];
    assert_eq!(page(&mut app), expected);
    app.click("Starred by");
    assert_eq!(names(&mut app), ["bugs", "Ferry", "Anchor"]);
    app.click("Starred by");
    assert_eq!(names(&mut app), ["Anchor", "Ferry", "bugs"]);
    for (text, found) in [
        ("kim", "Ferry"),
        ("alpha", "Ferry"),
        ("group g", "Ferry"),
        ("ANCH", "Anchor"),
    ] {
        app.click("search-filters");
        press(&mut app, "secondary-a");
        type_text(&mut app, text);
        assert_eq!(names(&mut app), [found], "{text}");
    }
    type_text(&mut app, "zzz");
    app.click("clear-search");
    assert_eq!(page(&mut app).len(), 3);

    // The arrows go through the rows, and Tab only through the buttons of one.
    press(&mut app, "tab");
    while !app.window(|window, _| window.find("open-filter-7").focused() == Some(true)) {
        press(&mut app, "tab");
    }
    press(&mut app, "down");
    let is_on = |id: &'static str, app: &mut TestApp| {
        app.window(|window, _| window.find(id).focused() == Some(true))
    };
    assert!(is_on("open-filter-6", &mut app));
    press(&mut app, "end");
    press(&mut app, "shift-tab");
    assert!(is_on("page-star-5", &mut app));
    press(&mut app, "home");
    press(&mut app, "shift-tab");
    press(&mut app, "shift-tab");
    assert!(!is_on("page-star-5", &mut app) && !is_on("page-star-7", &mut app));
    app.click("open-filter-7");
    frames(&mut app);
    assert_eq!(label(&mut app, "filter-name").unwrap(), "Anchor");
}

#[gpui_kit::test]
fn many_filters(cx: &mut TestAppContext) {
    let all: Vec<_> = (0..2000)
        .map(|id| filter(&id.to_string(), &format!("Filter {id:04}"), json!({})))
        .collect();
    let (mut app, _) = open(cx, &all, vec![]);
    app.click("entry-Filters");
    assert!(has_label(&mut app, "2,000 filters"));
    // Only what is in view.
    let drawn = page(&mut app).len();
    assert!((10..60).contains(&drawn), "{drawn}");
    // After the wheel, a key still finds a row, and goes on from there.
    app.click("search-filters");
    for _ in 0..10 {
        press(&mut app, "tab");
        press(&mut app, "down");
    }
    app.window(|window, cx| {
        let down = gpui_kit::point(px(0.), px(-4000.));
        window.scroll("filters-table", gpui_kit::ScrollDelta::Pixels(down), cx);
    });
    frames(&mut app);
    press(&mut app, "down");
    let focused = app.window(|window, _| {
        let near = 95..115;
        let mut near = near.map(|id| SharedString::from(format!("open-filter-{id}")));
        near.any(|id| {
            window
                .try_find(id)
                .is_some_and(|it| it.focused() == Some(true))
        })
    });
    assert!(focused);
}

#[gpui_kit::test]
fn menu(cx: &mut TestAppContext) {
    let all = [
        filter("7", "Mine", json!({"description": "About Kim"})),
        theirs("8", "Theirs", json!({"isWritable": false})),
    ];
    let (mut app, fake) = open(cx, &all, vec![Ok(Some("9".into())), Ok(None)]);
    may(&mut app, May::default());
    app.click("entry-Filters");
    let act = |app: &mut TestApp, id: &str, act: &str| {
        app.click(format!("more-filter-{id}"));
        click_label(app, act);
    };
    act(&mut app, "7", "Copy…");
    app.click("send");
    let copy = made(&fake);
    assert_eq!(copy.name, "Copy of Mine");
    assert_eq!(copy.description, "About Kim");
    assert_eq!(copy.jql, "assignee = Kim ORDER BY created ASC");
    // It stays on the page.
    assert!(is_on_screen(&mut app, "filters-table"));

    act(&mut app, "7", "Change owner…");
    app.click("edit-owner");
    pick(&mut app, "lee");
    app.click("send");
    assert!(
        sent(&fake)
            == SiteChange::GiveFilter {
                id: "7".into(),
                to: "lee".into()
            }
    );

    act(&mut app, "7", "Copy link");
    let link = app.cx.read_from_clipboard().and_then(|it| it.text());
    assert!(link.unwrap().ends_with("/issues/?filter=7"));
    act(&mut app, "7", "Subscriptions in browser");
    assert!(app.cx.opened_url().unwrap().ends_with("filterId=7"));

    app.click("more-filter-8");
    for act in ["Edit details…", "Change owner…", "Delete…"] {
        assert!(!has_label(&mut app, act), "{act}");
    }
    press(&mut app, "escape");
    // An admin can give away what is someone else's.
    may(
        &mut app,
        May {
            administer: true,
            ..May::default()
        },
    );
    app.click("more-filter-8");
    assert!(has_label(&mut app, "Change owner…"));
}

#[gpui_kit::test]
fn delete(cx: &mut TestAppContext) {
    let (mut app, fake) = open(cx, &[filter("7", "Mine", json!({}))], vec![Ok(None)]);
    store(&mut app, |store| {
        let mut settings = crate::board::tests::settings("10");
        settings.filter = Some("status = Done".into());
        settings.filter_id = Some("7".into());
        store.save_board(&settings, &[]).unwrap();
        let mut board = store.board_view("20").unwrap();
        board.queries = vec![jirst_core::board::NamedQuery {
            name: "Kim".into(),
            jql: "status = Done AND filter = mine".into(),
        }];
        store.set_board_view("20", &board).unwrap();
    });
    open_filter(&mut app, "7");
    choose(&mut app, "Delete…");
    let about = label(&mut app, "about").unwrap();
    assert!(
        about.contains("The board Alpha board uses this filter"),
        "{about}"
    );
    assert!(
        about.contains("Swimlanes of the board Beta board use this filter."),
        "{about}"
    );
    app.click("send");
    assert!(sent(&fake) == SiteChange::DeleteFilter { id: "7".into() });
}

#[gpui_kit::test]
fn star(cx: &mut TestAppContext) {
    let all = [filter("7", "Mine", json!({}))];
    let (mut app, fake) = open(cx, &all, vec![Err(refused("Not today", &[]))]);
    app.click("entry-Filters");
    let shell = app.shell();
    // Before Jira answers.
    app.window(|_, cx| shell.update(cx, |shell, cx| shell.star_filter("7", cx)));
    assert!(is_on_screen(&mut app, "row-filters-7"));
    let starred = app.cx.read(|cx| {
        let shell = shell.read(cx);
        let page = shell.screens.filters_page().unwrap();
        let page = page.read(cx);
        let all_work = shell.screens.hidden_all_work().unwrap();
        (
            page.all[0].is_starred(),
            page.all[0].stars,
            all_work.read(cx).filter_is_starred("7"),
        )
    });
    assert_eq!(starred, (true, 1, true));
    app.settle();
    // Jira refused.
    assert!(
        sent(&fake)
            == SiteChange::StarFilter {
                id: "7".into(),
                on: true
            }
    );
    assert!(!is_on_screen(&mut app, "row-filters-7"));
    assert!(app.window(|_, cx| !page_of(&shell, cx).all[0].is_starred()));
}

fn page_of<'a>(shell: &Entity<Shell>, cx: &'a gpui_kit::App) -> &'a FiltersPage {
    shell.read(cx).screens.filters_page().unwrap().read(cx)
}

#[gpui_kit::test]
fn sidebar(cx: &mut TestAppContext) {
    let all = [
        filter("7", "Mine", json!({"favourite": true})),
        filter("8", "Other", json!({})),
    ];
    let (mut app, fake) = open(cx, &all, vec![Ok(None)]);
    assert!(is_on_screen(&mut app, "row-filters-7") && !is_on_screen(&mut app, "row-filters-8"));
    app.click("board-spaces-10");
    app.click("sidebar-filter-7");
    frames(&mut app);
    assert_eq!(rows(&mut app), [1, 3]);
    let is_open = app.window(|window, _| window.find("row-filters-7").selected());
    assert_eq!(is_open, Some(true));

    // With the keyboard, from the row that was clicked.
    app.click("board-spaces-10");
    for _ in 0..10 {
        press(&mut app, "up");
    }
    press(&mut app, "down");
    press(&mut app, "down");
    press(&mut app, "down");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(label(&mut app, "filter-name").unwrap(), "Mine");
    press(&mut app, "s");
    assert!(
        sent(&fake)
            == SiteChange::StarFilter {
                id: "7".into(),
                on: false
            }
    );
}

/// What someone changed in a filter is still a change of that filter when they are back.
#[gpui_kit::test]
fn edited_in_a_tab(cx: &mut TestAppContext) {
    let (mut app, _) = open(cx, &[filter("7", "Of Kim", json!({}))], vec![]);
    open_filter(&mut app, "7");
    let view = view(&mut app);
    app.window(|window, cx| {
        view.update(cx, |view, cx| {
            view.change_query("assignee = Ann", window, cx)
        });
    });
    frames(&mut app);
    with(&mut app, |shell, window, cx| {
        shell.open_item_tab(1, None, InTab::Front, window, cx);
    });
    for restarts in [false, true] {
        if restarts {
            app.restart();
        }
        press(&mut app, "secondary-1");
        frames(&mut app);
        assert!(is_on_screen(&mut app, "filter-edited"), "{restarts}");
        assert_eq!(jql(&mut app), "assignee = Ann");
        press(&mut app, "secondary-2");
    }
}
