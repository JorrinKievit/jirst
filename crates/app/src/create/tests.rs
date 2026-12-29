mod board;
mod files;

use std::sync::Mutex;

use chrono::Utc;
use gpui_kit::{
    TestAppContext,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::{edits::LinkEnd, forms::May, store::Store, sync::SyncEvent};

use super::*;
use crate::{
    board::tests::{
        DOING, DONE, TO_DO, cards, click_label, has_label, is_on_screen, news, press, store,
        type_text,
    },
    edit::tests::{Fake, choice, edits, field, jira, open, status, with},
    testing::{TestApp, space},
};

fn named(id: &str, name: &str) -> Named {
    let (id, name) = (id.into(), name.into());
    Named { id, name }
}

pub(crate) fn story() -> Vec<FormField> {
    vec![
        field("summary", "Summary", true, FieldKind::Text),
        field("assignee", "Assignee", false, FieldKind::Person),
        field("description", "Description", false, FieldKind::LongText),
        field("customfield_7", "Effort", false, FieldKind::Number),
        field("labels", "Labels", false, FieldKind::Labels),
        field("parent", "Parent", false, FieldKind::Parent),
        field("customfield_8", "Team name", false, FieldKind::Text),
    ]
}

fn subtask() -> Vec<FormField> {
    vec![
        field("parent", "Parent", true, FieldKind::Parent),
        field("summary", "Summary", true, FieldKind::Text),
        field("description", "Description", false, FieldKind::LongText),
    ]
}

fn epic() -> Vec<FormField> {
    vec![field("summary", "Summary", true, FieldKind::Text)]
}

fn statuses() -> Vec<StatusRef> {
    [TO_DO, DOING, DONE].map(status).to_vec()
}

pub(crate) fn may_create() -> May {
    May {
        create: true,
        ..May::default()
    }
}

/// Has Jirst know these forms of the space with this id.
pub(crate) fn know(store: &mut Store, space: &str, story: Vec<FormField>, may: &May) {
    let kinds = [("11", "Story"), ("13", "Sub-task"), ("10", "Epic")];
    let forms = kinds.map(|(id, name)| named(id, name));
    let statuses = forms.clone().map(|kind| (kind, statuses())).to_vec();
    let fields = [story, subtask(), epic()];
    let forms: Vec<_> = forms.into_iter().zip(fields).collect();
    let saved = store.save_space(space, &forms, &statuses, may, Utc::now());
    saved.unwrap();
}

/// The board of [`open`], with the forms of its space.
fn start(cx: &mut TestAppContext) -> TestApp<'_> {
    start_with(cx, story())
}

fn start_with(cx: &mut TestAppContext, fields: Vec<FormField>) -> TestApp<'_> {
    let mut app = open(cx);
    store(&mut app, |store| know(store, "1", fields, &may_create()));
    // Room for a whole form.
    let large = gpui_kit::size(px(1200.), px(1400.));
    app.cx.simulate_window_resize(app.handle, large);
    app.settle();
    app
}

pub(crate) fn dialog(app: &mut TestApp) -> bool {
    is_on_screen(app, "create-form")
}

/// The new work items that wait, with their fields.
pub(crate) fn new_ones(app: &mut TestApp) -> Vec<(u64, NewItem)> {
    let edits = edits(app).into_iter();
    let new = edits.filter_map(|edit| match edit.change {
        Change::Create(new) => Some((edit.item, new)),
        _ => None,
    });
    new.collect()
}

fn setting(app: &mut TestApp, name: &str) -> String {
    store(app, |store| store.setting(name).unwrap()).unwrap_or_default()
}

/// Opens the dialog, types a summary and creates it.
pub(crate) fn make(app: &mut TestApp, summary: &str) -> u64 {
    press(app, "c");
    type_text(app, summary);
    press(app, "secondary-enter");
    assert!(!dialog(app));
    new_ones(app).last().unwrap().0
}

/// Chooses a row in the open list of a field.
pub(crate) fn choose(app: &mut TestApp, list: &str, text: &str) {
    click_label(app, list);
    type_text(app, text);
    press(app, "enter");
}

/// Jira refuses the only edit of a work item.
fn refuse(app: &mut TestApp, reason: &str) {
    let edit = edits(app).remove(0);
    store(app, |store| {
        let reason = reason.into();
        store
            .set_edit_state(edit.id, EditState::Refused { reason }, false, None)
            .unwrap()
    });
    let keys = vec![edit.key];
    news(app, SyncEvent::WorkItemsChanged { keys });
}

#[gpui_kit::test]
fn opens_ready_to_type(cx: &mut TestAppContext) {
    let mut app = start(cx);
    for way in ["key", "button", "palette"] {
        match way {
            "key" => press(&mut app, "c"),
            "button" => app.click("create"),
            _ => {
                press(&mut app, "secondary-k");
                type_text(&mut app, "create work");
                press(&mut app, "enter");
            }
        }
        assert!(dialog(&mut app), "{way}");
        assert!(has_label(&mut app, "Space, required: Alpha"));
        assert!(has_label(&mut app, "Work type, required: Story"));
        type_text(&mut app, "x");
        let shell = app.shell();
        let form = app.cx.read(|cx| shell.read(cx).creating.clone().unwrap());
        assert_eq!(app.cx.read(|cx| form.read(cx).summary(cx)), "x", "{way}");
        press(&mut app, "backspace");
        // There is nothing to keep.
        press(&mut app, "escape");
        assert!(!dialog(&mut app) && !is_on_screen(&mut app, "new-item-bar"));
    }
    // The next time, it has what was created last.
    press(&mut app, "c");
    choose(&mut app, "Work type, required: Story", "Epic");
    app.click("edit-summary");
    type_text(&mut app, "All of it");
    press(&mut app, "enter");
    assert_eq!(new_ones(&mut app)[0].1.work_type["name"], "Epic");
    press(&mut app, "c");
    assert!(has_label(&mut app, "Work type, required: Epic"));
}

#[gpui_kit::test]
fn another_space_or_type(cx: &mut TestAppContext) {
    let mut app = start(cx);
    store(&mut app, |store| {
        let both = [space("1", "AB", "Alpha"), space("2", "CD", "Beta")];
        store.replace_references(RefKind::Space, &both).unwrap();
        know(store, "2", epic(), &may_create());
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    press(&mut app, "c");
    type_text(&mut app, "Stays");
    choose(&mut app, "Labels: None", "web");
    press(&mut app, "tab");
    choose(&mut app, "Work type, required: Story", "Epic");
    let misfit = "Not on this form: labels. It comes back when you switch back.";
    assert!(has_label(&mut app, misfit));
    choose(&mut app, "Work type, required: Epic", "Story");
    assert!(!is_on_screen(&mut app, "misfits"));
    assert!(has_label(&mut app, "Labels: web"));
    // Another space has a Story too.
    choose(&mut app, "Space, required: Alpha", "Beta");
    assert!(has_label(&mut app, "Work type, required: Story"));
    assert!(has_label(&mut app, misfit));
    press(&mut app, "secondary-enter");
    let new = &new_ones(&mut app)[0].1;
    assert_eq!(new.space["key"], "CD");
    assert_eq!(
        new.fields,
        *json!({"summary": "Stays"}).as_object().unwrap()
    );
}

#[gpui_kit::test]
fn required_fields(cx: &mut TestAppContext) {
    let mut fields = story();
    fields[6].required = true;
    let mut app = start_with(cx, fields);
    press(&mut app, "c");
    press(&mut app, "secondary-enter");
    assert!(has_label(&mut app, "Summary, required. Fill this in"));
    assert!(has_label(&mut app, "Team name, required. Fill this in"));
    // The keyboard is in the first one.
    type_text(&mut app, "Now it has one");
    press(&mut app, "secondary-enter");
    assert!(dialog(&mut app) && edits(&mut app).is_empty());
    type_text(&mut app, "Web");
    press(&mut app, "secondary-enter");
    assert!(!dialog(&mut app));
    let new = &new_ones(&mut app)[0].1;
    assert_eq!(new.fields["summary"], "Now it has one");
    assert_eq!(new.fields["customfield_8"], "Web");
}

#[gpui_kit::test]
fn configure_fields(cx: &mut TestAppContext) {
    let mut app = start(cx);
    press(&mut app, "c");
    assert!(is_on_screen(&mut app, "edit-assignee"));
    assert!(!is_on_screen(&mut app, "edit-customfield_7"));
    app.click("configure");
    app.click("show-customfield_7");
    app.click("show-assignee");
    // Always there, so this does nothing.
    app.click("show-summary");
    press(&mut app, "escape");
    let shown = |app: &mut TestApp| {
        ["summary", "assignee", "customfield_7", "customfield_8"]
            .map(|id| is_on_screen(app, format!("edit-{id}")))
    };
    assert_eq!(shown(&mut app), [true, false, true, false]);
    press(&mut app, "escape");
    app.restart();
    press(&mut app, "c");
    assert_eq!(shown(&mut app), [true, false, true, false]);
    app.click("configure");
    app.click("show-all");
    assert_eq!(shown(&mut app), [true; 4]);
    press(&mut app, "escape");
    press(&mut app, "escape");
    app.restart();
    press(&mut app, "c");
    assert_eq!(shown(&mut app), [true; 4]);
}

#[gpui_kit::test]
fn required_field_we_cannot_fill(cx: &mut TestAppContext) {
    let mut fields = story();
    let matrix = field("customfield_9", "Severity matrix", true, FieldKind::Unknown);
    fields.push(matrix);
    let mut app = start_with(cx, fields);
    press(&mut app, "c");
    assert!(has_label(
        &mut app,
        "Jirst can't fill in 'Severity matrix' yet"
    ));
    press(&mut app, "secondary-enter");
    assert!(dialog(&mut app) && edits(&mut app).is_empty());
    app.click("create-in-browser");
    let url = app.cx.opened_url().unwrap();
    let page = "/secure/CreateIssueDetails!init.jspa?pid=1&issuetype=11";
    assert!(url.ends_with(page), "{url}");
}

#[gpui_kit::test]
fn create(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let id = make(&mut app, "Paint the shed");
    // Under the others, and before Jira knows of it.
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, id]);
    assert!(has_label(&mut app, "New Paint the shed"));
    assert!(has_label(&mut app, "Created New Paint the shed"));
    let made = crate::board::tests::item(4, TO_DO, json!({"summary": "Paint the shed"}));
    is_made(&mut app, id, made);
    assert!(has_label(&mut app, "Created AB-4 Paint the shed"));
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 4]);
    assert!(has_label(&mut app, "AB-4 Paint the shed"));
    app.click("open-item");
    assert!(has_label(&mut app, "Work item AB-4"));
}

/// Jira gives a new work item its real id and key, as sync tells it.
pub(crate) fn is_made(app: &mut TestApp, was: u64, real: WorkItem) {
    let (id, key) = (real.id, real.key.clone());
    let keys = store(app, |store| {
        let create = store.edits().unwrap().into_iter();
        let mut create = create.filter(|it| it.item == was);
        let create = create.next().unwrap();
        store.make_real(create.id, &real).unwrap()
    });
    app.sync_says(SyncEvent::Created { was, id, key });
    news(app, SyncEvent::WorkItemsChanged { keys });
}

/// The list that opens at `/` lies above the dialog, so a click on it arrives.
#[gpui_kit::test]
fn insert_with_the_mouse(cx: &mut TestAppContext) {
    let mut app = start(cx);
    press(&mut app, "c");
    type_text(&mut app, "Paint the shed");
    app.click("editor");
    type_text(&mut app, "/quote");
    click_label(&mut app, "Quote");
    press(&mut app, "secondary-enter");
    let new = &new_ones(&mut app)[0].1;
    assert_eq!(
        new.fields["description"]["content"][0]["type"],
        "blockquote"
    );
}

#[gpui_kit::test]
fn create_another(cx: &mut TestAppContext) {
    let mut app = start(cx);
    press(&mut app, "c");
    app.click("another");
    app.click("edit-summary");
    type_text(&mut app, "One");
    choose(&mut app, "Labels: None", "web");
    press(&mut app, "tab");
    press(&mut app, "secondary-enter");
    assert!(dialog(&mut app));
    assert!(has_label(&mut app, "Created 'One'"));
    // In the summary, which is empty again.
    type_text(&mut app, "Two");
    assert!(has_label(&mut app, "Labels: web"));
    press(&mut app, "secondary-enter");
    let new = new_ones(&mut app);
    let all = |field: &str| -> Vec<Value> {
        new.iter().map(|(_, it)| it.fields[field].clone()).collect()
    };
    assert_eq!(all("summary"), ["One", "Two"]);
    assert_eq!(all("labels"), [json!(["web"]), json!(["web"])]);
    // Only what is the same for the next one is left, and that is nothing to keep.
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "new-item-bar"));
}

#[gpui_kit::test]
fn a_cleared_default_stays_empty(cx: &mut TestAppContext) {
    let mut fields = story();
    let mut priority = field("priority", "Priority", false, choice(&["Low", "High"]));
    let FieldKind::Choice(all) = &priority.kind else {
        unreachable!()
    };
    priority.default = Some(json!({"id": &*all[0].id, "name": "Low"}));
    fields.push(priority);
    let mut app = start_with(cx, fields);
    press(&mut app, "c");
    type_text(&mut app, "One");
    choose(&mut app, "Priority: Low", "None");
    // It opens again with what was left in it.
    press(&mut app, "escape");
    press(&mut app, "c");
    assert!(has_label(&mut app, "Priority: None"));
    press(&mut app, "secondary-enter");
    assert_eq!(new_ones(&mut app)[0].1.fields["priority"], Value::Null);
    assert!(new_ones(&mut app)[0].1.fields.contains_key("priority"));
}

#[gpui_kit::test]
fn what_is_not_right_yet_stays(cx: &mut TestAppContext) {
    let mut fields = story();
    fields[3].required = true;
    let mut app = start_with(cx, fields);
    press(&mut app, "c");
    app.click("edit-customfield_7");
    type_text(&mut app, "12a");
    app.click("configure");
    app.click("show-customfield_8");
    let shell = app.shell();
    let form = app.cx.read(|cx| shell.read(cx).creating.clone().unwrap());
    let is_wrong = app.cx.read(|cx| {
        let mut rows = form.read(cx).rows.iter();
        let effort = rows.find(|it| it.field.id == "customfield_7").unwrap();
        effort.editor.read(cx).value(cx).is_err()
    });
    assert!(is_wrong);
    // And what is right again counts, also when it is what the field started with.
    press(&mut app, "escape");
    app.click("edit-customfield_7");
    press(&mut app, "secondary-a");
    type_text(&mut app, "5");
    app.click("configure");
    app.click("show-customfield_8");
    press(&mut app, "escape");
    app.click("edit-customfield_7");
    press(&mut app, "secondary-a");
    type_text(&mut app, "5a");
    app.click("configure");
    app.click("show-customfield_8");
    press(&mut app, "escape");
    app.click("edit-customfield_7");
    press(&mut app, "secondary-a");
    type_text(&mut app, "5");
    app.click("configure");
    app.click("show-customfield_8");
    press(&mut app, "escape");
    app.click("edit-summary");
    type_text(&mut app, "Paint");
    press(&mut app, "secondary-enter");
    let new = &new_ones(&mut app)[0].1;
    assert_eq!(new.fields["customfield_7"].as_f64(), Some(5.));
}

#[gpui_kit::test]
fn a_parent_is_in_the_same_space(cx: &mut TestAppContext) {
    let mut app = start(cx);
    store(&mut app, |store| {
        let both = [space("1", "AB", "Alpha"), space("2", "CD", "Beta")];
        store.replace_references(RefKind::Space, &both).unwrap();
        know(store, "2", story(), &may_create());
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    press(&mut app, "c");
    choose(&mut app, "Work type, required: Story", "Sub-task");
    let parents = |app: &mut TestApp, now: &str| -> usize {
        click_label(app, now);
        let found = app.window(|window, _| {
            let all = window.elements().into_iter();
            all.filter(|it| it.label().is_some_and(|it| it.starts_with("AB-")))
                .count()
        });
        press(app, "escape");
        found
    };
    let none = "Parent, required: None";
    let before = parents(&mut app, none);
    choose(&mut app, "Space, required: Alpha", "Beta");
    assert!(parents(&mut app, none) < before);
    choose(&mut app, "Space, required: Beta", "Alpha");
    choose(&mut app, none, "AB-2");
    choose(&mut app, "Space, required: Alpha", "Beta");
    assert!(has_label(&mut app, none));
    choose(&mut app, "Space, required: Beta", "Alpha");
    assert!(has_label(&mut app, "Parent, required: AB-2 Work item 2"));
}

#[gpui_kit::test]
fn what_is_wrong_comes_into_view(cx: &mut TestAppContext) {
    let mut fields = story();
    let kind = choice(&["Low", "High"]);
    fields.push(field("priority", "Priority", true, kind));
    let mut app = start_with(cx, fields);
    let small = gpui_kit::size(px(1200.), px(560.));
    app.cx.simulate_window_resize(app.handle, small);
    app.settle();
    press(&mut app, "c");
    type_text(&mut app, "Paint");
    press(&mut app, "secondary-enter");
    app.window(|_, _| {});
    let bottom = app.window(|window, _| {
        let field = window.find_by_label("Priority, required. Choose one: None");
        field.bounds().bottom()
    });
    // The buttons are below the fields.
    assert!(bottom < px(560. - 100.), "{bottom:?}");
}

#[gpui_kit::test]
fn a_parent_gets_its_key(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let id = make(&mut app, "All of it");
    let parent =
        json!({"id": id.to_string(), "key": new_key(id), "fields": {"summary": "All of it"}});
    with(&mut app, |shell, window, cx| {
        let fields = json!({"parent": parent}).as_object().unwrap().clone();
        let start = Start {
            fields,
            ..Start::default()
        };
        shell.create(start, window, cx)
    });
    type_text(&mut app, "Paint");
    let shell = app.shell();
    app.window(|window, cx| {
        let form = shell.read(cx).creating.clone().unwrap();
        form.update(cx, |form, cx| form.focus_field("description", window, cx));
    });
    type_text(&mut app, "Hello");
    let real = crate::board::tests::item(4, TO_DO, json!({"summary": "All of it"}));
    is_made(&mut app, id, real);
    type_text(&mut app, " you");
    press(&mut app, "secondary-enter");
    let new = &new_ones(&mut app)[0].1;
    assert_eq!(new.fields["summary"], "Paint");
    let text = jirst_core::adf::plain(&new.fields["description"]);
    assert_eq!(text, "Hello you");
    assert_eq!(new.fields["parent"]["id"], "4");
}

/// What the editor opens lies over the dialog, where a click reaches it.
#[gpui_kit::test]
fn choose_what_to_insert(cx: &mut TestAppContext) {
    let mut app = start(cx);
    press(&mut app, "c");
    type_text(&mut app, "Paint");
    let shell = app.shell();
    app.window(|window, cx| {
        let form = shell.read(cx).creating.clone().unwrap();
        form.update(cx, |form, cx| form.focus_field("description", window, cx));
    });
    type_text(&mut app, "/quo");
    app.window(|_, _| {});
    click_label(&mut app, "Quote");
    type_text(&mut app, "Hello");
    press(&mut app, "secondary-enter");
    let new = &new_ones(&mut app)[0].1;
    assert_eq!(
        new.fields["description"]["content"][0]["type"],
        "blockquote"
    );
}

/// "Clear selection" is in the same corner.
#[gpui_kit::test]
fn put_away_above_the_selection(cx: &mut TestAppContext) {
    let mut app = start(cx);
    press(&mut app, "c");
    type_text(&mut app, "Not yet");
    press(&mut app, "escape");
    press(&mut app, "j");
    press(&mut app, "shift-j");
    app.window(|_, _| {});
    let bars = ["new-item-bar", "several"];
    let [new, several] = app.window(|window, _| bars.map(|id| window.find(id).bounds()));
    assert!(new.bottom() <= several.top(), "{new:?} {several:?}");

    // In a narrow window the buttons take more rows.
    let window = gpui_kit::VisualTestContext::from_window(app.handle, app.cx);
    window.simulate_resize(gpui_kit::size(px(700.), px(600.)));
    app.settle();
    for _ in 0..3 {
        app.window(|_, _| {});
    }
    let [new, higher] = app.window(|window, _| bars.map(|id| window.find(id).bounds()));
    assert!(higher.size.height > several.size.height, "{higher:?}");
    assert!(new.bottom() <= higher.top(), "{new:?} {higher:?}");
}

/// It lies over the bottom of the panel, where the buttons of a new comment are.
#[gpui_kit::test]
fn put_away_below_a_comment(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let window = gpui_kit::VisualTestContext::from_window(app.handle, app.cx);
    window.simulate_resize(gpui_kit::size(px(1200.), px(420.)));
    press(&mut app, "c");
    type_text(&mut app, "Not yet");
    press(&mut app, "escape");
    press(&mut app, "j");
    press(&mut app, "enter");
    press(&mut app, "m");
    app.peek(|_, _| {});
    let ids = ["cancel-new-comment", "new-item-bar"];
    let [cancel, bar] = app.window(|window, _| ids.map(|id| window.find(id).bounds()));
    assert!(cancel.bottom() <= bar.top(), "{cancel:?} {bar:?}");
}

#[gpui_kit::test]
fn put_away(cx: &mut TestAppContext) {
    let mut app = start(cx);
    for way in ["escape", "outside", "minimize"] {
        press(&mut app, "c");
        type_text(&mut app, "Not yet");
        match way {
            "escape" => press(&mut app, "escape"),
            "outside" => {
                app.window(|window, cx| {
                    let at = gpui_kit::point(px(20.), px(400.));
                    window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
                    window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
                });
                app.settle();
            }
            _ => app.click("put-away"),
        }
        assert!(!dialog(&mut app), "{way}");
        assert!(has_label(&mut app, "Continue with Not yet"), "{way}");
        app.click("discard-docked");
        // It is still there until someone is sure.
        assert!(is_on_screen(&mut app, "new-item-bar"));
        click_label(&mut app, "Discard");
        assert!(!is_on_screen(&mut app, "new-item-bar"), "{way}");
        assert_eq!(setting(&mut app, DRAFT), "");
    }
    // In the dialog too.
    press(&mut app, "c");
    type_text(&mut app, "Not at all");
    app.click("discard-new");
    click_label(&mut app, "Keep editing");
    assert!(dialog(&mut app));
    app.click("discard-new");
    app.click("ok");
    assert!(!dialog(&mut app) && !is_on_screen(&mut app, "new-item-bar"));
}

#[gpui_kit::test]
fn after_a_restart(cx: &mut TestAppContext) {
    let mut app = start(cx);
    press(&mut app, "c");
    type_text(&mut app, "Later");
    choose(&mut app, "Labels: None", "web");
    press(&mut app, "tab");
    // Without putting it away first.
    app.restart();
    app.click("open-new");
    assert!(has_label(&mut app, "Labels: web"));
    type_text(&mut app, "!");
    press(&mut app, "secondary-enter");
    assert_eq!(new_ones(&mut app)[0].1.fields["summary"], "Later!");
    app.restart();
    assert!(!is_on_screen(&mut app, "new-item-bar"));
}

#[gpui_kit::test]
fn one_at_a_time(cx: &mut TestAppContext) {
    let mut app = start(cx);
    press(&mut app, "c");
    type_text(&mut app, "First");
    press(&mut app, "escape");
    press(&mut app, "c");
    type_text(&mut app, " of all");
    press(&mut app, "secondary-enter");
    assert_eq!(new_ones(&mut app).len(), 1);
    assert_eq!(new_ones(&mut app)[0].1.fields["summary"], "First of all");
}

#[gpui_kit::test]
fn refused(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let id = make(&mut app, "Paint the shed");
    refuse(&mut app, "Team name is required. Try another day.");
    app.click("change-item");
    assert!(dialog(&mut app));
    assert!(has_label(&mut app, "Team name. Team name is required."));
    assert!(has_label(&mut app, "Try another day."));
    // This throws away only what changed here.
    type_text(&mut app, "Wrong");
    app.click("discard-new");
    let question = "\"Paint the shed\" stays as it was, and Jira still doesn't have it.";
    app.window(|window, _| {
        let mut all = window.elements().into_iter();
        assert!(all.any(|it| it.description() == Some(question)));
    });
    app.click("ok");
    assert_eq!(new_ones(&mut app).len(), 1);
    app.click("change-item");
    // The keyboard is where something has to change.
    type_text(&mut app, "Web");
    press(&mut app, "secondary-enter");
    assert!(!dialog(&mut app));
    let all = edits(&mut app);
    assert_eq!((all.len(), &all[0].state), (1, &EditState::Waiting));
    let (same, new) = &new_ones(&mut app)[0];
    assert_eq!(*same, id);
    assert_eq!(new.fields["summary"], "Paint the shed");
    assert_eq!(new.fields["customfield_8"], "Web");
}

#[gpui_kit::test]
fn not_in_jira_yet(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let id = make(&mut app, "Paint the shed");
    app.click("open-item");
    assert!(has_label(&mut app, "Work item New"));
    assert!(has_label(&mut app, "Jira doesn't have this yet. Waiting."));
    // Another one gets a link to it, and two go below it.
    let link = Change::Link {
        kind: json!({"id": "1", "name": "Blocks", "inward": "is blocked by", "outward": "blocks"}),
        outward: true,
        other: LinkEnd {
            id,
            shown: json!({"id": id.to_string(), "key": new_key(id)}),
        },
    };
    let parent = json!({"id": id.to_string(), "key": new_key(id)});
    with(&mut app, |shell, _, cx| {
        assert!(shell.edit(3, link, cx));
        for name in ["One", "Two"] {
            let new = NewItem {
                space: json!({"id": "1", "key": "AB"}),
                work_type: json!({"id": "13", "name": "Sub-task", "subtask": true}),
                fields: json!({"summary": name, "parent": parent})
                    .as_object()
                    .unwrap()
                    .clone(),
                status: status(TO_DO),
                chosen: false,
            };
            shell.add_new(new_id(), new, Vec::new(), cx).unwrap();
        }
    });
    assert_eq!(edits(&mut app).len(), 4);
    app.click("discard-new-item");
    let question = "AB-3 loses its new link. 2 new sub-tasks go too.";
    app.window(|window, _| {
        let mut all = window.elements().into_iter();
        assert!(all.any(|it| it.description() == Some(question)));
    });
    app.click("ok");
    assert!(edits(&mut app).is_empty());
    assert_eq!(cards(&mut app)[TO_DO], [1, 2]);
}

#[gpui_kit::test]
fn move_a_new_one(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let id = make(&mut app, "Paint the shed");
    with(&mut app, |shell, window, cx| {
        shell.choose_status(id, window, cx)
    });
    let rows = crate::edit::tests::rows(&mut app);
    assert_eq!(rows, ["To do, chosen", "Doing", "Done"]);
    click_label(&mut app, "Doing");
    assert_eq!(cards(&mut app)[DOING], [3, id]);
    let is_free = |edit: &Edit| matches!(&edit.change, Change::Status { transition, form: None, .. } if transition.is_empty());
    assert!(edits(&mut app).iter().any(is_free));
    // From there it can go on, and back.
    with(&mut app, |shell, window, cx| {
        shell.choose_status(id, window, cx)
    });
    let rows = crate::edit::tests::rows(&mut app);
    assert_eq!(rows, ["To do, undo your change", "Doing, chosen", "Done"]);
    click_label(&mut app, "Done");
    assert_eq!(cards(&mut app)[DONE], [id]);

    // Jira says later that it can't.
    let made = crate::board::tests::item(4, TO_DO, json!({"summary": "Paint the shed"}));
    is_made(&mut app, id, made);
    refuse(&mut app, "Jira doesn't allow this move any more");
    let edit = edits(&mut app).remove(0);
    let said = with(&mut app, |shell, _, cx| shell.not_in_column(&edit, cx));
    let text = "Jira doesn't allow a move from there to Done";
    assert_eq!(said, Some(("AB-4 is in To do".into(), text.into())));
}

#[gpui_kit::test]
fn gets_its_key_while_someone_writes(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let id = make(&mut app, "Paint the shed");
    app.click("open-item");
    let shell = app.shell();
    let panel = app.cx.read(|cx| shell.read(cx).panel.clone());
    app.window(|window, cx| panel.update(cx, |panel, cx| panel.write_comment(window, cx)));
    app.settle();
    app.window(|_, _| {});
    type_text(&mut app, "Which colour?");
    let made = crate::board::tests::item(4, TO_DO, json!({"summary": "Paint the shed"}));
    is_made(&mut app, id, made);
    type_text(&mut app, " Red.");
    let written = app.cx.read(|cx| panel.read(cx).written(None, cx));
    assert_eq!(written.as_deref(), Some("Which colour? Red."));
    press(&mut app, "secondary-enter");
    let edit = edits(&mut app).remove(0);
    assert_eq!(edit.item, 4);
    assert!(matches!(&edit.change, Change::AddComment { body, .. }
        if jirst_core::adf::plain(body) == "Which colour? Red."));
    let left = store(&mut app, |store| store.draft_places(4).unwrap());
    assert!(left.is_empty());
}

#[gpui_kit::test]
fn gets_its_key(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let id = make(&mut app, "Paint the shed");
    app.click("open-item");
    let shell = app.shell();
    let panel = app.cx.read(|cx| shell.read(cx).panel.clone());
    panel.update(app.cx, |panel, cx| panel.go_to(3, cx));
    press(&mut app, "secondary-k");
    let made = crate::board::tests::item(4, TO_DO, json!({"summary": "Paint the shed"}));
    is_made(&mut app, id, made);
    press(&mut app, "escape");
    let selected = app
        .cx
        .read(|cx| shell.read(cx).board_area.read(cx).selected().to_vec());
    assert_eq!(selected, [4]);
    // The message is over the top of the panel.
    app.wait(Duration::from_secs(10));
    app.click("back");
    assert!(has_label(&mut app, "Work item AB-4"));
    // A menu that was open still has the old id.
    with(&mut app, |shell, _, cx| shell.assign_to_me(id, cx));
    assert_eq!(edits(&mut app)[0].item, 4);
}

#[gpui_kit::test]
fn sub_task(cx: &mut TestAppContext) {
    let mut app = start(cx);
    press(&mut app, "c");
    type_text(&mut app, "Buy paint");
    choose(&mut app, "Work type, required: Story", "Sub-task");
    press(&mut app, "secondary-enter");
    assert!(has_label(&mut app, "Parent, required. Choose one: None"));
    choose(&mut app, "Parent, required. Choose one: None", "AB-2");
    press(&mut app, "secondary-enter");
    assert_eq!(new_ones(&mut app)[0].1.fields["parent"]["id"], "2");
    // From a parent, in its space.
    store(&mut app, |store| {
        let both = [space("1", "AB", "Alpha"), space("2", "CD", "Beta")];
        store.replace_references(RefKind::Space, &both).unwrap();
        store.set_setting("app.recent_boards", "[]").unwrap();
    });
    app.restart();
    let parent = json!({"id": "1", "key": "AB-1", "fields": {"summary": "Work item 1", "issuetype": {"id": "11"}}});
    let fields = json!({"parent": parent}).as_object().unwrap().clone();
    with(&mut app, |shell, window, cx| {
        let work_type = Some("13".to_string());
        let start = Start {
            work_type,
            fields,
            ..Start::default()
        };
        assert!(shell.create(start, window, cx));
    });
    assert!(has_label(&mut app, "Space, required: Alpha"));
    assert!(has_label(&mut app, "Parent, required: AB-1 Work item 1"));
}

#[gpui_kit::test]
fn unknown_form(cx: &mut TestAppContext) {
    let mut app = open(cx);
    press(&mut app, "c");
    let offline = "Jirst doesn't know the fields of this space yet, and there's no connection";
    assert!(has_label(&mut app, offline));
    let in_space = with(&mut app, |shell, window, cx| {
        let space = shell.creating.as_ref()?.read(cx).space.clone()?;
        Some(space.focus_handle(cx).contains_focused(window, cx))
    });
    assert_eq!(in_space, Some(true));
    let story = (named("11", "Story"), story(), statuses());
    // Jira can have this one first.
    let epic = (named("10", "Epic"), epic(), statuses());
    jira(
        &mut app,
        Fake {
            creates: Mutex::new(vec![epic, story]),
            ..Fake::default()
        },
    );
    app.click("ask-again");
    type_text(&mut app, "Paint the shed");
    press(&mut app, "secondary-enter");
    let new = &new_ones(&mut app)[0].1;
    assert_eq!(new.work_type["name"], "Story");
    assert_eq!((&new.status, new.chosen), (&status(TO_DO), false));
}

#[gpui_kit::test]
fn what_follows(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let link = Change::Link {
        kind: json!({"id": "1", "name": "Blocks"}),
        outward: true,
        other: LinkEnd {
            id: 0,
            shown: json!({"fields": {}}),
        },
    };
    let step = |item, change, after| Step {
        item,
        change,
        after,
    };
    let then = vec![
        step(3, link, vec![]),
        step(0, Change::Vote { on: true }, vec![0]),
    ];
    with(&mut app, |shell, window, cx| {
        let start = Start {
            then,
            ..Start::default()
        };
        shell.create(start, window, cx)
    });
    type_text(&mut app, "Linked");
    press(&mut app, "secondary-enter");
    let all = edits(&mut app);
    let (id, id_of_create) = (all[0].item, all[0].id);
    assert_eq!(all[1].change.names(), [id]);
    assert_eq!(
        (all[2].item, &all[2].after),
        (id, &vec![id_of_create, all[1].id])
    );
}

#[test]
fn fields_to_copy() {
    let form = Form {
        fields: vec![
            field("summary", "Summary", true, FieldKind::Text),
            field("labels", "Labels", false, FieldKind::Labels),
            field("priority", "Priority", false, choice(&["Low"])),
            field("customfield_2", "Sprint", false, FieldKind::Sprint),
        ],
        statuses: Vec::new(),
        at: Utc::now(),
    };
    let from = crate::board::tests::item(
        1,
        TO_DO,
        json!({"summary": "S", "labels": [], "priority": {"id": "9"}, "duedate": "2026-01-01",
            "customfield_2": [{"id": 1, "state": "closed"}, {"id": 2, "state": "active"}]}),
    );
    let copied = copy_fields(&from, &form);
    let expected = json!({"summary": "S", "customfield_2": [{"id": 2, "state": "active"}]});
    assert_eq!(Value::Object(copied), expected);
}
