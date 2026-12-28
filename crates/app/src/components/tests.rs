use std::sync::Arc;

use gpui_kit::{
    TestAppContext,
    test::{TestQueryExt, TestWindowExt},
};
use jirst_core::{
    forms::May,
    model::Reference,
    site_changes::{ChangeError, SiteChange},
    sync::SyncEvent,
};

use super::*;
use crate::{
    all_work::tests::{frames, jql},
    board::tests::{
        DONE, TO_DO, click_label, has_label, is_on_screen, item, news, press, settings, start,
        store, type_text,
    },
    create::tests::know,
    edit::tests::{Fake, jira, with},
    testing::TestApp,
    window_tabs::tests::{ctrl, tabs},
};

fn component(id: &str, name: &str, more: Value) -> Reference {
    let mut json = json!({"id": id, "name": name, "projectId": 1,
        "assigneeType": "PROJECT_DEFAULT"});
    let more = more.as_object().unwrap().clone();
    json.as_object_mut().unwrap().extend(more);
    Reference {
        kind: RefKind::Component,
        id: id.into(),
        name: name.into(),
        json,
    }
}

fn components() -> Vec<Reference> {
    let kim = json!({"accountId": "kim", "displayName": "Kim"});
    vec![
        component(
            "31",
            "Web app",
            json!({"description": "Quotes\nand orders", "lead": kim,
                "assigneeType": "COMPONENT_LEAD"}),
        ),
        component("32", "api", json!({"assigneeType": "UNASSIGNED"})),
        component("33", "2024", json!({"assigneeType": "PROJECT_LEAD"})),
        component("34", "Phone", json!({"assigneeType": "COMPONENT_LEAD"})),
        component("39", "Elsewhere", json!({"projectId": 2})),
    ]
}

fn save(app: &mut TestApp, all: &[Reference]) {
    store(app, |store| {
        store.replace_references(RefKind::Component, all).unwrap();
    });
    news(app, SyncEvent::ReferencesChanged);
}

fn open(cx: &mut TestAppContext) -> TestApp<'_> {
    let of = |ids: &[&str]| {
        let all: Vec<_> = ids.iter().map(|id| json!({"id": id, "name": id})).collect();
        json!({"components": all})
    };
    let items = vec![
        item(1, TO_DO, of(&["31"])),
        item(2, DONE, of(&["31", "32"])),
        item(3, DONE, of(&[])),
    ];
    let mut app = start(cx, settings("10"), items);
    store(&mut app, |store| {
        store
            .set_features("1", &["jsw.classic.components"])
            .unwrap();
    });
    save(&mut app, &components());
    app.click("tab-components");
    app
}

fn answers(app: &mut TestApp, answers: Vec<Result<Option<String>, ChangeError>>) -> Arc<Fake> {
    let fake = Fake::default();
    *fake.changing.lock().unwrap() = answers.into();
    *fake.people.lock().unwrap() = vec![Person {
        id: "lee".into(),
        name: "Lee".into(),
        email: None,
    }];
    jira(app, fake)
}

fn sent(fake: &Fake) -> SiteChange {
    let mut changes = fake.changes.lock().unwrap();
    assert_eq!(changes.len(), 1);
    changes.remove(0)
}

fn label(app: &mut TestApp, id: &'static str) -> Option<String> {
    app.window(|window, _| Some(window.try_find(id)?.label()?.to_string()))
}

/// What a screen reader hears of the components.
fn rows(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let rows = window.elements().into_iter().filter(|it| {
            let last = it.path().last().map(ToString::to_string);
            last.is_some_and(|id| id.starts_with("component-row-"))
        });
        rows.filter_map(|it| it.label().map(ToString::to_string))
            .collect()
    })
}

fn names(app: &mut TestApp) -> Vec<String> {
    let rows = rows(app).into_iter();
    rows.map(|it| it.split(", ").next().unwrap().to_string())
        .collect()
}

fn choose(app: &mut TestApp, component: &str, act: &str) {
    app.click(format!("more-component-{component}"));
    click_label(app, act);
}

#[gpui_kit::test]
fn components_tab(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.restart();
    assert_eq!(rows(&mut app).len(), 4);
    for features in [&["-jsw.classic.components"][..], &[]] {
        store(&mut app, |store| store.set_features("1", features).unwrap());
        app.sync_says(SyncEvent::ReferencesChanged);
        assert!(!is_on_screen(&mut app, "tab-components"));
    }
}

#[gpui_kit::test]
fn list(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let all = [
        "2024, no lead, default assignee: Space owner, 0 work items",
        "api, no lead, default assignee: Nobody, 1 work item",
        "Phone, no lead, default assignee: Component lead (none), 0 work items",
        "Web app, Quotes and orders, lead Kim, default assignee: Component lead, 2 work items",
    ];
    assert_eq!(rows(&mut app), all);
    assert_eq!(label(&mut app, "count").unwrap(), "4 components");

    for (by, first) in [
        ("Sort by work items", ["Web app", "api", "2024", "Phone"]),
        (
            "Sort by work items, sorted, most first",
            ["2024", "Phone", "api", "Web app"],
        ),
        ("Sort by lead", ["Web app", "2024", "api", "Phone"]),
        (
            "Sort by lead, sorted, A to Z",
            ["Web app", "2024", "api", "Phone"],
        ),
        ("Sort by description", ["Web app", "2024", "api", "Phone"]),
        (
            "Sort by default assignee",
            ["Web app", "Phone", "api", "2024"],
        ),
        ("Sort by name", ["2024", "api", "Phone", "Web app"]),
    ] {
        click_label(&mut app, by);
        assert_eq!(names(&mut app), first, "{by}");
    }

    app.click("search-components");
    type_text(&mut app, "ORDERS");
    assert_eq!(names(&mut app), ["Web app"]);
    assert_eq!(label(&mut app, "count").unwrap(), "1 of 4 components");
    type_text(&mut app, "x");
    assert!(rows(&mut app).is_empty());
    app.click("clear-search");
    assert_eq!(rows(&mut app).len(), 4);

    // The count follows the work items.
    let mut moved = item(
        3,
        DONE,
        json!({"components": [{"id": "33", "name": "2024"}]}),
    );
    moved.updated += chrono::TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[moved]).unwrap());
    news(&mut app, crate::board::tests::changed(&[3]));
    assert!(rows(&mut app)[0].ends_with("1 work item"));

    save(&mut app, &[]);
    assert!(is_on_screen(&mut app, "create-component"));
}

#[gpui_kit::test]
fn opens_its_work_items(cx: &mut TestAppContext) {
    let mut app = open(cx);
    for (id, query) in [
        ("31", "project = AB AND component = \"Web app\""),
        // Not the one with this id.
        ("33", "project = AB AND component = \"2024\""),
    ] {
        app.click(format!("open-component-{id}"));
        frames(&mut app);
        let here = with(&mut app, |shell, _, _| shell.screens.here.clone());
        assert_eq!(here.unwrap().screen, Screen::AllWork);
        assert_eq!(jql(&mut app), query);
        press(&mut app, "alt-left");
    }
    // The arrow keys go through the rows.
    app.click("components-table");
    let focus = |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
        let view = shell.screens.view().unwrap();
        let view = view.downcast::<Components>().ok().unwrap();
        view.read(cx).row_focus.clone().focus(window, cx);
    };
    with(&mut app, focus);
    press(&mut app, "down");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(jql(&mut app), "project = AB AND component = api");
}

#[gpui_kit::test]
fn create_and_edit(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let taken = ChangeError::Refused {
        reason: String::new(),
        fields: vec![("name".into(), "That name is taken".into())],
    };
    let fake = answers(
        &mut app,
        vec![Err(taken), Ok(None), Ok(None), Ok(None), Ok(None)],
    );
    app.click("create-component");
    // It needs a name.
    app.click("send");
    assert!(is_on_screen(&mut app, "wrong-name"));
    app.click("name");
    type_text(&mut app, "  Desktop ");
    click_label(&mut app, "Default assignee, required: Space default");
    for choice in ["Space owner", "Component lead", "Nobody"] {
        assert!(has_label(&mut app, choice), "{choice}");
    }
    click_label(&mut app, "Component lead");

    let text = "Choose a lead, or another default assignee than the component lead";
    app.click("send");
    assert!(fake.changes.lock().unwrap().is_empty());
    assert_eq!(label(&mut app, "wrong-leadAccountId").unwrap(), text);
    click_label(&mut app, "Description");
    type_text(&mut app, "x");
    assert!(is_on_screen(&mut app, "wrong-leadAccountId"));
    // Another assignee solves it too.
    click_label(&mut app, "Default assignee, required: Component lead");
    click_label(&mut app, "Nobody");
    assert!(!is_on_screen(&mut app, "wrong-leadAccountId"));
    click_label(&mut app, "Default assignee, required: Nobody");
    click_label(&mut app, "Component lead");
    app.click("edit-leadAccountId");
    type_text(&mut app, "lee");
    app.wait(std::time::Duration::from_secs(1));
    press(&mut app, "enter");

    app.click("send");
    sent(&fake);
    assert_eq!(label(&mut app, "wrong-name").unwrap(), "That name is taken");
    app.click("send");
    let SiteChange::CreateComponent { space, component } = sent(&fake) else {
        panic!("not created");
    };
    assert_eq!((&*space, &*component.name), ("1", "Desktop"));
    assert_eq!(component.lead.unwrap().id, "lee");
    assert_eq!(component.assignee, DefaultAssignee::Lead);
    assert!(!is_on_screen(&mut app, "send"));

    choose(&mut app, "31", "Edit…");
    app.click("name");
    press(&mut app, "secondary-a");
    type_text(&mut app, "Site");
    app.click("send");
    let SiteChange::EditComponent { id, from, to } = sent(&fake) else {
        panic!("not edited");
    };
    assert_eq!((&*id, &*from.name, &*to.name), ("31", "Web app", "Site"));
    // The rest stays as it is.
    let same = ComponentForm {
        name: "Web app".into(),
        ..to
    };
    assert!(from == same);

    // It has no lead already.
    choose(&mut app, "34", "Edit…");
    type_text(&mut app, "s");
    app.click("send");
    assert!(matches!(sent(&fake), SiteChange::EditComponent { .. }));
}

#[gpui_kit::test]
fn changed_elsewhere(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let theirs = json!({"assignee": "UNASSIGNED",
        "lead": {"id": "max", "name": "Max", "email": null}});
    let changed = Err(ChangeError::Changed { theirs });
    let fake = answers(&mut app, vec![changed, Ok(None)]);
    choose(&mut app, "32", "Edit…");
    click_label(&mut app, "Default assignee, required: Nobody");
    click_label(&mut app, "Space owner");
    app.click("send");
    sent(&fake);
    app.click("use-theirs");
    let SiteChange::EditComponent { to, .. } = sent(&fake) else {
        panic!("not edited");
    };
    assert_eq!(to.assignee, DefaultAssignee::Nobody);
    let lead = to.lead.unwrap();
    assert_eq!((&*lead.id, &*lead.name), ("max", "Max"));
}

#[gpui_kit::test]
fn delete(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let fake = answers(&mut app, vec![Ok(None), Ok(None), Ok(None)]);
    let gone = |fake: &Fake| match sent(fake) {
        SiteChange::DeleteComponent { id, move_to } => (id, move_to),
        _ => panic!("not deleted"),
    };
    choose(&mut app, "31", "Delete…");
    let row = "Component of 2 work items, required: Remove Web app";
    click_label(&mut app, row);
    assert!(!has_label(&mut app, "Replace with Elsewhere"));
    assert!(!has_label(&mut app, "Replace with Web app"));
    click_label(&mut app, "Replace with Phone");
    app.click("send");
    assert_eq!(gone(&fake), ("31".into(), Some("34".into())));

    choose(&mut app, "32", "Delete…");
    assert!(has_label(
        &mut app,
        "Component of 1 work item, required: Remove api"
    ));
    app.click("send");
    assert_eq!(gone(&fake), ("32".into(), None));

    choose(&mut app, "33", "Delete…");
    let about = "Jirst knows no work items with this component. This can't be undone.";
    assert_eq!(label(&mut app, "about").unwrap(), about);
    let row = "Work items that Jirst doesn't know yet, required: Remove 2024";
    assert!(has_label(&mut app, row));
    app.click("send");
    assert_eq!(gone(&fake), ("33".into(), None));
}

#[gpui_kit::test]
fn compass(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let ari = json!({"ari": "ari:cloud:compass:1:component/2/3"});
    save(&mut app, &[component("35", "Payments", ari)]);
    app.click("more-component-35");
    assert!(!has_label(&mut app, "Edit…") && !has_label(&mut app, "Delete…"));
    click_label(&mut app, "Open in browser");
    let url = "https://example.atlassian.net/jira/software/c/projects/AB/components";
    assert_eq!(app.cx.opened_url().as_deref(), Some(url));
}

#[gpui_kit::test]
fn may_not(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert!(is_on_screen(&mut app, "create-component"));
    app.sync_says(SyncEvent::Offline);
    let is_off = app.window(|window, _| window.find("create-component").disabled());
    assert_eq!(is_off, Some(true));

    store(&mut app, |store| {
        let may = May {
            administer_space: false,
            administer: false,
            ..May::everything()
        };
        know(store, "1", Vec::new(), &may);
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    assert_eq!(rows(&mut app).len(), 4);
    assert!(!is_on_screen(&mut app, "create-component"));
    assert!(!is_on_screen(&mut app, "more-component-31"));
}

/// Whether a tooltip is on the screen, as a screen reader finds it.
pub(crate) fn has_tooltip(app: &mut TestApp) -> bool {
    app.wait(std::time::Duration::from_secs(1));
    let mut cx = gpui_kit::VisualTestContext::from_window(app.handle, app.cx);
    cx.simulate_accessibility_activation();
    app.window(|window, _| window.refresh());
    let tree = app.window(|window, _| window.debug_a11y_tree_json().expect("a tree"));
    tree.to_string().to_lowercase().contains("\"tooltip\"")
}

/// The tooltip of a button is where its menu comes.
#[gpui_kit::test]
fn no_tooltip_over_a_menu(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let button = "more-component-31";
    let over = |app: &mut TestApp, id: &'static str| {
        app.window(|window, cx| window.hover(id, cx));
        app.settle();
    };
    over(&mut app, button);
    assert!(has_tooltip(&mut app));
    app.click(button);
    assert!(has_label(&mut app, "Edit…"));
    assert!(!has_tooltip(&mut app));
    // Someone looks at the menu and goes back.
    over(&mut app, "tab-components");
    over(&mut app, button);
    assert!(has_label(&mut app, "Edit…"));
    assert!(!has_tooltip(&mut app));
    press(&mut app, "escape");
    over(&mut app, "tab-components");
    over(&mut app, button);
    assert!(has_tooltip(&mut app));
}

#[gpui_kit::test]
fn in_a_tab(cx: &mut TestAppContext) {
    let mut app = open(cx);
    for id in ["31", "33", "31"] {
        ctrl(&mut app, &format!("open-component-{id}"));
    }
    let all = tabs(&mut app);
    assert!(all.len() == 3 && all[0].starts_with('*'), "{all:?}");
    press(&mut app, "secondary-2");
    frames(&mut app);
    assert_eq!(jql(&mut app), "project = AB AND component = \"Web app\"");
    press(&mut app, "secondary-3");
    frames(&mut app);
    assert_eq!(jql(&mut app), "project = AB AND component = \"2024\"");
    // With the keyboard on a row.
    press(&mut app, "secondary-1");
    let focus = |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
        let view = shell.screens.view().unwrap();
        let view = view.downcast::<Components>().ok().unwrap();
        view.read(cx).row_focus.clone().focus(window, cx);
    };
    with(&mut app, focus);
    press(&mut app, "down");
    press(&mut app, "secondary-enter");
    let all = tabs(&mut app);
    assert!(all.len() == 4 && all[0].starts_with('*'), "{all:?}");
}
