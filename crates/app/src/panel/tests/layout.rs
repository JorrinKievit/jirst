//! The fields that Jira shows, in the order of an admin.

use jirst_core::{ask::FieldKind, item_layout::Part, model::RefKind};

use super::{
    fields::{Jira, asks, field, row_top, show},
    pins::{choose, rows},
    *,
};

const LAYOUT: [(&str, Part); 7] = [
    ("description", Part::Text),
    ("customfield_23", Part::Text),
    ("labels", Part::Always),
    ("assignee", Part::Always),
    ("customfield_24", Part::Always),
    ("customfield_21", Part::WhenFilled),
    ("customfield_20", Part::WhenFilled),
];

fn form() -> Vec<FormField> {
    let text = |id: &str, name: &str| field(id, name, FieldKind::Text);
    vec![
        text("customfield_20", "Boat"),
        text("customfield_21", "Crew"),
        text("customfield_22", "Pier"),
        field("customfield_23", "Story", FieldKind::LongText),
        field("labels", "Labels", FieldKind::Labels),
        field("duedate", "Due date", FieldKind::Date),
    ]
}

/// Jira shows two of these: "Pier" and the priority are hidden there.
fn start_with<'a>(
    cx: &'a mut TestAppContext,
    layout: Option<&[(&'static str, Part)]>,
) -> (TestApp<'a>, Arc<Jira>) {
    let filled = json!({"customfield_20": "Sea Breeze", "customfield_22": "Pier 1",
        "created": "2026-12-24T20:59:18.731+0100"});
    let items = vec![item(1, TO_DO, filled), item(2, TO_DO, json!({}))];
    let mut app = start(cx, settings("10"), items);
    store(&mut app, |store| {
        let mut all = store.references(RefKind::Field).unwrap();
        // Nobody can fill this one in.
        all.push(Reference {
            kind: RefKind::Field,
            id: "customfield_24".into(),
            name: "Captain".into(),
            json: json!({"id": "customfield_24", "name": "Captain", "schema": {"type": "string"}}),
        });
        store.replace_references(RefKind::Field, &all).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    let jira = asks(&mut app, Some(Ok(form())));
    *jira.layout.lock().unwrap() = layout.map(<[_]>::to_vec);
    show(&mut app);
    app.window(|_, _| {});
    (app, jira)
}

/// With a value, with the empty ones that always show, and with when it was made at the end.
const SHOWN: [&str; 6] = [
    "customfield_23",
    "labels",
    "assignee",
    "customfield_24",
    "customfield_20",
    "created",
];

#[gpui_kit::test]
fn shows_what_jira_shows(cx: &mut TestAppContext) {
    let (mut app, _) = start_with(cx, Some(&LAYOUT));
    assert_eq!(rows(&mut app), SHOWN);
    // Only what Jira hides while it is empty is there, and not what it always hides.
    assert!(has(&mut app, "Show 1 more field"));
    app.click("more-fields");
    let all = rows(&mut app);
    assert!(all.contains(&"customfield_21".into()));
    assert!(!all.contains(&"customfield_22".into()) && !all.contains(&"duedate".into()));
    // Another work item of this type has the same layout.
    app.click("card-AB-2");
    assert_eq!(rows(&mut app), SHOWN[..4]);
    assert!(has(&mut app, "Show 2 more fields"));
}

#[gpui_kit::test]
fn long_texts_are_below_the_description(cx: &mut TestAppContext) {
    let (mut app, _) = start_with(cx, Some(&LAYOUT));
    let details = |app: &mut TestApp| app.window(|it, _| it.find("Details").bounds().top());
    assert!(row_top(&mut app, "customfield_23") < details(&mut app));
    assert!(row_top(&mut app, "labels") > details(&mut app));
    // A pinned one is in the details, like every pinned field.
    choose(&mut app, "customfield_23", "Pin");
    assert!(row_top(&mut app, "customfield_23") > details(&mut app));
}

/// Pins of someone come first, but don't bring back what Jira hides.
#[gpui_kit::test]
fn pins_on_top(cx: &mut TestAppContext) {
    let (mut app, _) = start_with(cx, Some(&LAYOUT));
    choose(&mut app, "customfield_20", "Pin");
    assert_eq!(rows(&mut app)[..2], ["customfield_23", "customfield_20"]);
    store(&mut app, |store| {
        let value = json!({"pinned": ["customfield_22", "assignee"]}).to_string();
        store.set_setting("app.fields.1.11", &value).unwrap();
    });
    news(&mut app, changed(&[1]));
    let all = rows(&mut app);
    assert_eq!(all[..3], ["customfield_23", "assignee", "labels"]);
    assert!(!all.contains(&"customfield_22".into()));
}

#[gpui_kit::test]
fn stays_after_a_restart(cx: &mut TestAppContext) {
    let (mut app, _) = start_with(cx, Some(&LAYOUT));
    app.restart();
    let jira = asks(&mut app, Some(Ok(form())));
    app.click("card-AB-1");
    app.wait(REST);
    assert_eq!(rows(&mut app), SHOWN);
    // It is still fresh.
    assert_eq!(*jira.layouts_asked.lock().unwrap(), 0);
}

/// Without a layout nothing is hidden, and only a missing connection is worth another question.
#[gpui_kit::test]
fn nobody_knows_the_layout(cx: &mut TestAppContext) {
    let (mut app, jira) = start_with(cx, Some(&[]));
    let all = rows(&mut app);
    assert!(all.contains(&"customfield_22".into()) && all.contains(&"priority".into()));
    app.click("card-AB-2");
    app.wait(REST);
    assert_eq!(*jira.layouts_asked.lock().unwrap(), 1);
}

#[gpui_kit::test]
fn comes_with_the_connection(cx: &mut TestAppContext) {
    let (mut app, jira) = start_with(cx, None);
    assert!(rows(&mut app).contains(&"customfield_22".into()));
    *jira.layout.lock().unwrap() = Some(LAYOUT.to_vec());
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app.wait(REST);
    app.window(|_, _| {});
    assert_eq!(rows(&mut app), SHOWN);
}
