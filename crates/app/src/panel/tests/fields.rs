//! Changing fields in their place in the panel.

use std::sync::Mutex;

use jirst_core::{
    ask::{FieldKind, Level, SprintChoice},
    board::{BoardKind, Sprint},
    edits::Change,
    facts::Named,
    forms::May,
    goals::{Goal, HomeKind},
    item_layout::{ItemLayout, Part},
    model::RefKind,
};

use gpui_kit::component::WindowExt;

use super::*;
use crate::{
    board::tests::{click_label, type_text},
    edit::tests::edits,
};

/// Jira, as far as fields go. Offline without a form.
#[derive(Default)]
pub(super) struct Jira {
    form: Mutex<Option<Answer<Vec<FormField>>>>,
    /// Offline without one, and refused with an empty one.
    pub layout: Mutex<Option<Vec<(&'static str, Part)>>>,
    pub layouts_asked: Mutex<usize>,
    asked: Mutex<Vec<u64>>,
}

impl Questions for Jira {
    fn edit_form(&self, item: u64) -> Answer<Vec<FormField>> {
        self.asked.lock().unwrap().push(item);
        match &*self.form.lock().unwrap() {
            Some(Ok(form)) => Ok(form.clone()),
            Some(Err(ApiError::NotAllowed)) => Err(ApiError::NotAllowed),
            _ => Err(ApiError::Offline),
        }
    }
    fn item_layout(&self, _: u64) -> Answer<ItemLayout> {
        *self.layouts_asked.lock().unwrap() += 1;
        match &*self.layout.lock().unwrap() {
            Some(all) if all.is_empty() => Err(ApiError::NotAllowed),
            Some(all) => Ok(ItemLayout::new(
                all.iter().map(|(id, part)| (id.to_string(), *part)),
            )),
            None => Err(ApiError::Offline),
        }
    }
    fn estimate(&self, item: u64, _: &str) -> Answer<Option<f64>> {
        Ok((item == 3).then_some(8.))
    }
    fn assignable(&self, _: Among<'_>, _: &str) -> Answer<Vec<Person>> {
        Ok(vec![Person {
            id: "lee".into(),
            name: "Lee".into(),
            email: None,
        }])
    }
    fn labels(&self, _: &str) -> Answer<Vec<String>> {
        Ok(vec!["harbour".into()])
    }
    fn goals(&self, kind: HomeKind, _: &str) -> Answer<Vec<Goal>> {
        Ok(vec![home(kind, "Night boats", "pending")])
    }
    fn groups(&self, _: &str) -> Answer<Vec<Named>> {
        Ok(vec![named("g", "Captains")])
    }
    fn sprints(&self, _: &str) -> Answer<Vec<SprintChoice>> {
        Ok(vec![SprintChoice {
            id: 9,
            name: "Sprint 9".into(),
            active: true,
            board: "Alpha board".into(),
            board_id: 10,
        }])
    }
    fn levels(&self) -> Answer<Vec<Level>> {
        Ok(vec![Level {
            id: "3".into(),
            name: "Secret".into(),
            colour: Some("RED".into()),
            description: Some("Only for people who need it".into()),
        }])
    }

    fn mentionable(&self, _: Among<'_>, _: &str) -> Answer<Vec<Person>> {
        Err(ApiError::Offline)
    }
    fn transitions(&self, _: u64) -> Answer<Vec<Transition>> {
        Err(ApiError::Offline)
    }
    fn form(&self, _: u64, _: &str) -> Answer<Vec<FormField>> {
        Err(ApiError::Offline)
    }
    fn query(&self, _: &str, _: u32) -> Answer<Vec<u64>> {
        Err(ApiError::Offline)
    }
    fn query_page(&self, _: &str, _: Option<&str>) -> Answer<(Vec<u64>, Option<String>)> {
        Err(ApiError::Offline)
    }
    fn check(&self, _: &str) -> Answer<Vec<String>> {
        Err(ApiError::Offline)
    }
    fn suggestions(
        &self,
        _: &str,
        _: &str,
        _: Option<&str>,
    ) -> Answer<Vec<jirst_core::query::Suggestion>> {
        Err(ApiError::Offline)
    }
    fn columns(&self, _: Option<&str>) -> Answer<jirst_core::query::Columns> {
        Err(ApiError::Offline)
    }
    fn find_key(&self, _: &str) -> Answer<Option<u64>> {
        Err(ApiError::Offline)
    }
    fn pictures(&self, _: u64, _: Option<&str>) -> Answer<Vec<String>> {
        Err(ApiError::Offline)
    }
    fn threads(&self, _: u64) -> Answer<Threads> {
        Err(ApiError::Offline)
    }
    fn file(&self, _: &str, _: bool) -> Answer<Vec<u8>> {
        Err(ApiError::Offline)
    }
}

pub(super) fn named(id: &str, name: &str) -> Named {
    Named {
        id: id.into(),
        name: name.into(),
    }
}

fn home(kind: HomeKind, name: &str, status: &str) -> Goal {
    let word = match kind {
        HomeKind::Goal => "goal",
        HomeKind::Project => "project",
    };
    Goal {
        id: format!("ari:cloud:townsquare:site:{word}/{name}"),
        key: "BOAT-1".into(),
        name: name.into(),
        url: format!("https://home.atlassian.com/{word}/{name}"),
        status: Some(status.into()),
        target: None,
        owner: None,
    }
}

pub(super) fn field(id: &str, name: &str, kind: FieldKind) -> FormField {
    FormField {
        id: id.into(),
        name: name.into(),
        required: false,
        kind,
        default: None,
        operations: ["add", "set", "remove"].map(Into::into).into(),
    }
}

pub(super) fn asks(app: &mut TestApp, form: Option<Answer<Vec<FormField>>>) -> Arc<Jira> {
    let jira = Arc::new(Jira {
        form: Mutex::new(form),
        ..Jira::default()
    });
    let to_ask = jira.clone();
    panel(app).update(app.cx, |panel, _| panel.questions = Some(to_ask));
    jira
}

/// Work item 1 with these fields is open, and Jira gave this form.
pub(super) fn open<'a>(
    cx: &'a mut TestAppContext,
    fields: Value,
    form: Vec<FormField>,
) -> TestApp<'a> {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    asks(&mut app, Some(Ok(form)));
    show(&mut app);
    app
}

pub(super) fn show(app: &mut TestApp) {
    app.click("card-AB-1");
    app.wait(REST);
}

pub(super) fn wait(app: &mut TestApp) {
    app.window(|_, _| {});
    app.wait(Duration::from_millis(300));
    app.window(|_, _| {});
}

pub(super) fn edit(app: &mut TestApp, field: &str) {
    app.click(format!("change-{field}"));
    wait(app);
}

/// The only change that waits, taken away again.
#[track_caller]
pub(super) fn saved(app: &mut TestApp) -> Change {
    let all = edits(app);
    let [edit] = &all[..] else { panic!("{all:?}") };
    let (id, change) = (edit.id, edit.change.clone());
    store(app, |store| store.discard_edit(id).unwrap());
    news(app, changed(&[1]));
    change
}

pub(super) fn row_top(app: &mut TestApp, field: &str) -> Pixels {
    let id = format!("field-{field}");
    app.window(|window, _| window.find(id).bounds().top())
}

/// The kind, what someone types, and what the panel says after it.
fn kinds() -> Vec<(FormField, &'static str, &'static str)> {
    let two = || vec![named("1", "One"), named("2", "Two")];
    let levels = vec![named("1", "Highest"), named("2", "High")];
    let f = |id: &str, kind| field(id, id, kind);
    vec![
        (f("priority", FieldKind::Choice(levels)), "high", "High"),
        (f("customfield_20", FieldKind::Choice(two())), "two", "Two"),
        (f("customfield_21", FieldKind::Text), "Boat", "Boat"),
        (f("customfield_22", FieldKind::Number), "2,5", "2.5"),
        (f("duedate", FieldKind::Date), "2026-12-24", "24 Dec 2026"),
        (
            f("customfield_23", FieldKind::DateTime),
            "2026-12-24 10:30",
            "24 Dec 2026, 10:30",
        ),
        (f("timeoriginalestimate", FieldKind::Time), "1,5h", "1h 30m"),
        (f("reporter", FieldKind::Person), "lee", "Lee"),
        (f("customfield_24", FieldKind::Group), "capt", "Captains"),
        (f("customfield_25", FieldKind::Sprint), "sprint", "Sprint 9"),
        (
            f(
                "customfield_26",
                FieldKind::Cascade(vec![(named("1", "Fruit"), two())]),
            ),
            "fruit - two",
            "Fruit - Two",
        ),
        (f("customfield_27", FieldKind::Team), "crew", "Crew"),
        (
            f("customfield_28", FieldKind::Classification),
            "secret",
            "Secret",
        ),
    ]
}

#[gpui_kit::test]
fn every_field_in_the_panel(cx: &mut TestAppContext) {
    let form: Vec<_> = kinds().into_iter().map(|it| it.0).collect();
    let mut app = open(cx, json!({"priority": null}), form);
    // A team is only offered when some work item has it.
    store(&mut app, |store| {
        let mut all = store.references(RefKind::Field).unwrap();
        let json =
            json!({"id": "customfield_27", "name": "customfield_27", "schema": {"type": "team"}});
        all.push(Reference {
            kind: RefKind::Field,
            id: "customfield_27".into(),
            name: "customfield_27".into(),
            json,
        });
        store.replace_references(RefKind::Field, &all).unwrap();
        let team = json!({"customfield_27": {"id": "t", "name": "Crew"}});
        store.save_work_items(&[item(2, TO_DO, team)]).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    news(&mut app, changed(&[2]));
    app.click("more-fields");
    for (field, typed, shown) in kinds() {
        let id = field.id;
        edit(&mut app, &id);
        assert!(is_on_screen(&mut app, format!("edit-{id}")), "{id}");
        type_text(&mut app, typed);
        wait(&mut app);
        press(&mut app, "enter");
        app.window(|_, _| {});
        assert!(!is_on_screen(&mut app, format!("edit-{id}")), "{id}");
        // At once, and the keyboard is on it again.
        let label = app.window(|window, _| {
            let it = window.find(format!("change-{id}"));
            it.label().unwrap().to_string()
        });
        assert_eq!(label, format!("{id}: {shown}"));
        let fields = panel(&mut app);
        assert!(app.window(|window, cx| {
            let open = fields.read(cx).open.as_ref().unwrap();
            open.fields.buttons[&id].is_focused(window)
        }));
        assert!(matches!(saved(&mut app), Change::Field { field, .. } if field == id));
    }
}

#[gpui_kit::test]
fn leaves_as_the_editor_says(cx: &mut TestAppContext) {
    let form = vec![
        field("customfield_20", "Boat", FieldKind::Text),
        field("customfield_21", "Crew", FieldKind::Text),
    ];
    let fields = json!({"customfield_20": "Sea Breeze", "customfield_21": "Kim"});
    let mut app = open(cx, fields, form);
    let is_open = |app: &mut TestApp, id: &str| is_on_screen(app, format!("edit-{id}"));
    edit(&mut app, "customfield_20");
    type_text(&mut app, "x");
    press(&mut app, "escape");
    assert!(!is_open(&mut app, "customfield_20") && edits(&mut app).is_empty());
    assert!(is_on_screen(&mut app, "panel"));
    // Enter opens it again, because the keyboard is on it. The same value is no change.
    press(&mut app, "enter");
    assert!(is_open(&mut app, "customfield_20"));
    press(&mut app, "enter");
    assert!(edits(&mut app).is_empty());
    // Tab goes on to the next one.
    press(&mut app, "enter");
    type_text(&mut app, "Night Boat");
    press(&mut app, "tab");
    app.window(|_, _| {});
    app.peek(|_, _| {});
    assert!(matches!(saved(&mut app), Change::Field { to, .. } if to == "Night Boat"));
    press(&mut app, "enter");
    assert!(is_open(&mut app, "customfield_21"));
    // A click on another one saves this one and opens that one.
    type_text(&mut app, "Lee");
    edit(&mut app, "customfield_20");
    assert!(is_open(&mut app, "customfield_20") && !is_open(&mut app, "customfield_21"));
    assert!(matches!(saved(&mut app), Change::Field { to, .. } if to == "Lee"));
}

/// Someone goes to another work item, or closes Jirst, with a field still open.
#[gpui_kit::test]
fn nothing_typed_is_lost(cx: &mut TestAppContext) {
    let form = vec![field("customfield_20", "Boat", FieldKind::Text)];
    let mut app = open(cx, json!({"customfield_20": "x"}), form);
    let to = |app: &mut TestApp| match saved(app) {
        Change::Field { to, .. } => to,
        change => panic!("{change:?}"),
    };
    edit(&mut app, "customfield_20");
    type_text(&mut app, "One");
    panel(&mut app).update(app.cx, |panel, cx| panel.close(cx));
    app.settle();
    assert_eq!(to(&mut app), "One");
    show(&mut app);
    edit(&mut app, "customfield_20");
    type_text(&mut app, "Two");
    app.restart();
    assert_eq!(to(&mut app), "Two");
}

/// A label that isn't chosen yet counts too, and something wrong never goes without a word.
#[gpui_kit::test]
fn half_typed(cx: &mut TestAppContext) {
    let form = vec![
        field("labels", "Labels", FieldKind::Labels),
        field("customfield_20", "Boats", FieldKind::Number),
        field("customfield_21", "Crew", FieldKind::Text),
        field("customfield_22", "Pier", FieldKind::Text),
        field("customfield_23", "Guests", FieldKind::Number),
    ];
    let fields = json!({"labels": ["a"], "customfield_20": 1, "customfield_21": "Kim",
        "customfield_22": "Pier 1"});
    let mut app = open(cx, fields, form);
    // It stays open while something is wrong.
    edit(&mut app, "customfield_20");
    type_text(&mut app, "12 boats");
    edit(&mut app, "customfield_22");
    assert!(is_on_screen(&mut app, "edit-customfield_20"));
    assert!(!is_on_screen(&mut app, "edit-customfield_22"));
    assert!(has(&mut app, "Boats. Enter a number"));
    // A restart for an update doesn't happen then.
    let can_save = app.shell().update(app.cx, |shell, cx| shell.can_save(cx));
    assert!(can_save.is_err());
    assert!(is_on_screen(&mut app, "edit-customfield_20"));
    // Another work item, or closing, says that it isn't saved.
    panel(&mut app).update(app.cx, |panel, cx| panel.close(cx));
    app.settle();
    let said = app.window(|window, cx| window.notifications(cx).len());
    assert!(said == 1 && edits(&mut app).is_empty());

    // Folding it away does too, and the others still open.
    show(&mut app);
    app.click("more-fields");
    edit(&mut app, "customfield_23");
    type_text(&mut app, "x");
    app.click("more-fields");
    edit(&mut app, "customfield_22");
    assert!(is_on_screen(&mut app, "edit-customfield_22"));
    press(&mut app, "escape");

    edit(&mut app, "labels");
    type_text(&mut app, "night");
    app.restart();
    let is_night = |change| matches!(change, Change::Items { add, .. } if add == [json!("night")]);
    assert!(is_night(saved(&mut app)));
}

#[gpui_kit::test]
fn labels_key(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    let jira = asks(
        &mut app,
        Some(Ok(vec![field("labels", "Labels", FieldKind::Labels)])),
    );
    press(&mut app, "j");
    press(&mut app, "l");
    // The form isn't here yet.
    assert!(!is_on_screen(&mut app, "edit-labels"));
    app.wait(REST);
    wait(&mut app);
    assert!(is_on_screen(&mut app, "edit-labels"));
    type_text(&mut app, "night");
    press(&mut app, "tab");
    let is_night = |change| matches!(change, Change::Items { add, .. } if add == [json!("night")]);
    assert!(is_night(saved(&mut app)));
    // The next time it opens at once.
    press(&mut app, "l");
    app.window(|_, _| {});
    assert!(is_on_screen(&mut app, "edit-labels"));
    assert_eq!(*jira.asked.lock().unwrap(), [1]);
}

#[gpui_kit::test]
fn labels_key_without_labels(cx: &mut TestAppContext) {
    let mut app = open(cx, json!({}), vec![]);
    press(&mut app, "l");
    app.window(|_, _| {});
    assert!(!is_on_screen(&mut app, "edit-labels"));
    // It says why nothing opened.
    let said = app.window(|window, cx| window.notifications(cx).len());
    assert_eq!(said, 1);
}

#[gpui_kit::test]
fn every_action_in_the_palette(cx: &mut TestAppContext) {
    let mut app = open(cx, json!({}), vec![]);
    let shell = app.shell();
    let actions = app.window(|_, cx| {
        shell.update(cx, |shell, cx| {
            let all = shell.actions(1, cx).into_iter();
            all.map(|it| it.name).collect::<Vec<_>>()
        })
    });
    assert!(actions.contains(&"Edit labels") && actions.len() > 5);
    for name in &actions {
        press(&mut app, "secondary-k");
        type_text(&mut app, name);
        assert!(has(&mut app, &format!("{name}, AB-1")), "{name}");
        press(&mut app, "escape");
        press(&mut app, "escape");
    }
    // The "..." of the panel, and the menu of the card.
    app.click("item-menu");
    let menu = labels(&mut app, Role::MenuItem);
    assert_eq!(menu, actions);
    press(&mut app, "escape");
    app.window(|window, cx| {
        shell.update(cx, |shell, cx| shell.open_card_menu(1, window, cx));
    });
    assert_eq!(labels(&mut app, Role::MenuItem), actions);
}

#[gpui_kit::test]
fn actions_go_by_permissions(cx: &mut TestAppContext) {
    let mut app = open(cx, json!({}), vec![]);
    let shell = app.shell();
    let all = crate::panel::menu::entries();
    let (item, nothing) = (item(1, TO_DO, json!({})), May::default());
    let left: Vec<_> = all
        .iter()
        .filter(|it| (it.shown)(&item, &nothing))
        .collect();
    let left: Vec<_> = left.iter().map(|it| it.name).collect();
    let mine = [
        "Watch",
        "Add vote",
        "Select cover",
        "Remove cover",
        "Mute",
        "Unmute",
    ];
    let links = [
        "Share",
        "Copy link",
        "Copy key",
        "Open in browser",
        "Open in a tab",
    ];
    assert_eq!(left, [&mine[..], &links].concat());
    // It is mine already.
    app.window(|_, cx| shell.update(cx, |shell, cx| shell.assign_to_me(1, cx)));
    let has_it = app.window(|_, cx| {
        shell.update(cx, |shell, cx| {
            let mut all = shell.actions(1, cx).into_iter();
            all.any(|it| it.name == "Assign to me")
        })
    });
    assert!(!has_it);
}

#[gpui_kit::test]
fn security(cx: &mut TestAppContext) {
    let levels = FieldKind::Security(vec![named("7", "Staff"), named("8", "Board")]);
    let form = vec![
        field("security", "Security level", levels),
        field("customfield_20", "Boat", FieldKind::Text),
    ];
    let mut app = open(cx, json!({}), form);
    let label = "Security level: Everyone in the space can see this";
    assert!(has(&mut app, label));
    // Not in the list too.
    assert!(!is_on_screen(&mut app, "field-security"));
    let top = row_top(&mut app, "assignee");
    app.click("lock");
    wait(&mut app);
    assert_eq!(row_top(&mut app, "assignee"), top);
    assert!(has(&mut app, "Show 1 more field"));
    assert!(has(&mut app, "None, chosen") || has(&mut app, "None"));
    type_text(&mut app, "staff");
    press(&mut app, "enter");
    assert!(has(&mut app, "Security level: Staff"));
    assert!(matches!(saved(&mut app), Change::Field { to, .. } if to["id"] == "7"));
}

#[gpui_kit::test]
fn restricted_to_roles(cx: &mut TestAppContext) {
    let roles = json!({"issuerestrictions": {"projectrole": [{"id": "4", "name": "Members"}]}});
    let fields = json!({"issuerestriction": roles});
    let form = vec![field(
        "issuerestriction",
        "Restrict to",
        FieldKind::Restriction,
    )];
    let mut app = open(cx, fields.clone(), form);
    assert!(has(&mut app, "Restrict to: Only Members can see this"));
}

/// A lock would say that everyone can see it, or lose a part when someone changes it.
#[gpui_kit::test]
fn restricted_to_something_else(cx: &mut TestAppContext) {
    let kinds =
        json!({"projectrole": [{"id": "4", "name": "Members"}], "group": [{"name": "Crew"}]});
    let form = vec![field(
        "issuerestriction",
        "Restrict to",
        FieldKind::Restriction,
    )];
    let fields = json!({"issuerestriction": {"issuerestrictions": kinds}});
    let mut app = open(cx, fields, form);
    assert!(!is_on_screen(&mut app, "lock"));
    assert!(has(&mut app, "Edit Restrict to in browser"));
}

/// Without the field in the form there is no lock. A value still shows.
#[gpui_kit::test]
fn no_lock(cx: &mut TestAppContext) {
    let roles = json!({"issuerestrictions": {"projectrole": [{"id": "4", "name": "Members"}]}});
    let mut app = open(cx, json!({"issuerestriction": roles}), vec![]);
    assert!(!is_on_screen(&mut app, "lock"));
    assert!(is_on_screen(&mut app, "field-issuerestriction"));
    assert!(!is_on_screen(&mut app, "change-issuerestriction"));
}

#[gpui_kit::test]
fn classification(cx: &mut TestAppContext) {
    let form = vec![field(
        "customfield_28",
        "Classification",
        FieldKind::Classification,
    )];
    let mut app = open(cx, json!({}), form);
    // Also when it is empty, because the space has one then.
    assert!(has(&mut app, "Classification: Space default"));
    edit(&mut app, "customfield_28");
    click_label(&mut app, "Secret, Only for people who need it");
    assert!(has(&mut app, "Classification: Secret"));
    assert!(matches!(saved(&mut app), Change::Field { to, .. } if to["id"] == "3"));
}

/// A value of a field that isn't in the form, or that Jirst has no editor for.
#[gpui_kit::test]
fn cannot_edit_yet(cx: &mut TestAppContext) {
    let fields = json!({"customfield_28": {"id": "3", "name": "Secret"},
        "customfield_29": [{"id": "g1", "name": "Sail faster"}]});
    let items = vec![item(1, TO_DO, fields)];
    let mut app = start(cx, settings("10"), items);
    store(&mut app, |store| {
        let mut all = store.references(RefKind::Field).unwrap();
        let json = json!({"id": "customfield_28", "name": "Level", "schema": {"type": "data-classification"}});
        all.push(Reference {
            kind: RefKind::Field,
            id: "customfield_28".into(),
            name: "Level".into(),
            json,
        });
        store.replace_references(RefKind::Field, &all).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    asks(
        &mut app,
        Some(Ok(vec![field(
            "customfield_29",
            "Goals",
            FieldKind::Unknown,
        )])),
    );
    show(&mut app);
    for name in ["Level", "Goals"] {
        assert!(has(&mut app, &format!("Edit {name} in browser")), "{name}");
    }
    app.click("browse-customfield_29");
    let url = "https://example.atlassian.net/browse/AB-1";
    assert_eq!(app.cx.opened_url().as_deref(), Some(url));
}

/// They open in the browser, so a pencil changes them.
#[gpui_kit::test]
fn goals_and_projects(cx: &mut TestAppContext) {
    let harbour = home(HomeKind::Project, "New harbour", "at_risk").json();
    let gone = json!({"id": "ari:cloud:townsquare:site:goal/gone"});
    let goals = json!([home(HomeKind::Goal, "On time", "on_track").json(), gone]);
    let mut app = open(
        cx,
        json!({"customfield_30": goals, "customfield_31": harbour}),
        vec![
            field("customfield_30", "Goals", FieldKind::Goals),
            field("customfield_31", "Project", FieldKind::AtlassianProject),
        ],
    );
    app.click("home-customfield_30-0");
    let url = "https://home.atlassian.com/goal/On time";
    assert_eq!(app.cx.opened_url().as_deref(), Some(url));
    // Nothing to open for one that this person can't see.
    assert!(!is_on_screen(&mut app, "home-customfield_30-1"));
    assert!(has(&mut app, "Open New harbour (At risk) in browser"));
    app.click("update-customfield_31-0");
    let url = "https://home.atlassian.com/project/New harbour";
    assert_eq!(app.cx.opened_url().as_deref(), Some(url));

    edit(&mut app, "customfield_30");
    type_text(&mut app, "night");
    wait(&mut app);
    press(&mut app, "enter");
    press(&mut app, "enter");
    app.window(|_, _| {});
    assert!(has(&mut app, "Open Night boats (Pending) in browser"));
    assert!(matches!(saved(&mut app), Change::Items { add, remove, .. }
        if add.len() == 1 && remove.is_empty()));

    edit(&mut app, "customfield_31");
    type_text(&mut app, "night");
    wait(&mut app);
    press(&mut app, "enter");
    assert!(matches!(saved(&mut app), Change::Field { to, .. } if to["name"] == "Night boats"));
}

/// A press shows the work items with a label, and the pencil changes them.
#[gpui_kit::test]
fn labels_lead_to_work_items(cx: &mut TestAppContext) {
    let form = vec![field("labels", "Labels", FieldKind::Labels)];
    let mut app = open(cx, json!({"labels": ["night", "and"]}), form);
    app.click("change-labels");
    assert!(is_on_screen(&mut app, "edit-labels"));
    press(&mut app, "escape");
    app.click("label-1");
    wait(&mut app);
    let jql = crate::edit::tests::with(&mut app, |shell, _, cx| {
        shell.screens.all_work().unwrap().read(cx).jql().to_string()
    });
    // A word of JQL needs quotes.
    assert_eq!(jql, "labels = \"and\"");
}

/// Jira gives a child item nothing. What it has itself goes first.
#[gpui_kit::test]
fn inherited_project(cx: &mut TestAppContext) {
    let harbour = home(HomeKind::Project, "New harbour", "at_risk").json();
    let below = |id: u64| json!({"parent": {"id": id.to_string(), "key": format!("AB-{id}")}});
    let items = vec![
        item(1, TO_DO, below(2)),
        item(2, TO_DO, below(3)),
        item(3, TO_DO, json!({"customfield_31": harbour})),
    ];
    let mut app = start(cx, settings("10"), items);
    store(&mut app, |store| {
        let custom = "com.atlassian.jira.plugin.system.customfieldtypes:atlas-project";
        let mut all = store.references(RefKind::Field).unwrap();
        all.push(Reference {
            kind: RefKind::Field,
            id: "customfield_31".into(),
            name: "Projet".into(),
            json: json!({"id": "customfield_31", "name": "Projet", "clauseNames": ["Projet"],
                "schema": {"type": "atlas-project", "custom": custom}}),
        });
        store.replace_references(RefKind::Field, &all).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    let form = vec![field(
        "customfield_31",
        "Projet",
        FieldKind::AtlassianProject,
    )];
    asks(&mut app, Some(Ok(form)));
    show(&mut app);
    assert!(has(&mut app, "Open New harbour (At risk) in browser"));
    assert!(has(&mut app, "Inherited from AB-3"));
    // The one between them gets its own, while AB-1 stays open.
    for (project, from) in [
        (home(HomeKind::Project, "Old pier", "done").json(), "AB-2"),
        (Value::Null, "AB-3"),
    ] {
        let mut fields = below(3);
        fields["customfield_31"] = project;
        store(&mut app, |store| {
            store.save_work_items(&[item(2, TO_DO, fields)]).unwrap()
        });
        app.sync_says(SyncEvent::WorkItemsChanged {
            keys: vec!["AB-2".into()],
        });
        app.window(|_, _| {});
        assert!(has(&mut app, &format!("Inherited from {from}")));
    }

    edit(&mut app, "customfield_31");
    assert!(has(&mut app, "Inherited from AB-3, chosen"));
    type_text(&mut app, "night");
    wait(&mut app);
    press(&mut app, "enter");
    app.window(|_, _| {});
    assert!(has(&mut app, "Open Night boats (Pending) in browser"));
    assert!(!is_on_screen(&mut app, "inherited"));

    app.click("card-AB-2");
    app.wait(REST);
    app.click("inherited");
    app.wait(REST);
    assert!(!is_on_screen(&mut app, "inherited"));
    assert!(has(&mut app, "Open New harbour (At risk) in browser"));
}

/// Also when it isn't on the screen of the work item.
#[gpui_kit::test]
fn estimate(cx: &mut TestAppContext) {
    let mut board = settings("10");
    board.kind = BoardKind::Scrum;
    board.estimate = Some("customfield_16".into());
    board.sprints = vec![Sprint {
        id: 7,
        name: "Sprint 7".into(),
        goal: None,
        end: None,
        active: true,
        start: None,
        board: 10,
        completed: None,
    }];
    let sprint = json!([{"id": 7, "name": "Sprint 7", "state": "active", "boardId": 10}]);
    let items = vec![
        item(1, TO_DO, json!({"customfield_2": sprint})),
        item(2, TO_DO, json!({})),
        // Jira leaves the estimate out of this one.
        item(3, TO_DO, json!({"customfield_2": sprint})),
    ];
    let mut app = start(cx, board, items);
    store(&mut app, |store| {
        let custom = "com.pyxis.greenhopper.jira:gh-sprint";
        let field = |id: &str, name: &str, custom: &str| Reference {
            kind: RefKind::Field,
            id: id.into(),
            name: name.into(),
            json: json!({"id": id, "name": name, "clauseNames": [name], "schema": {"custom": custom}}),
        };
        let mut all = store.references(RefKind::Field).unwrap();
        all.push(field("customfield_2", "Sprint", custom));
        all.push(field("customfield_16", "Story points", ""));
        store.replace_references(RefKind::Field, &all).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    asks(&mut app, Some(Ok(vec![])));
    show(&mut app);
    assert!(has(&mut app, "Story points: None"));
    edit(&mut app, "customfield_16");
    type_text(&mut app, "x");
    press(&mut app, "enter");
    assert!(has(&mut app, "Story points. Enter a number"));
    press(&mut app, "secondary-a");
    type_text(&mut app, "5");
    press(&mut app, "enter");
    assert!(has(&mut app, "Story points: 5"));
    let is_it =
        |change| matches!(change, Change::Estimate { board, to: Some(5.), .. } if board == "10");
    assert!(is_it(saved(&mut app)));
    let mut go = |id| {
        panel(&mut app).update(app.cx, |panel, cx| panel.open(id, cx));
        app.wait(REST);
        app.window(|window, _| {
            let all = window.elements().into_iter();
            let mut all = all.filter_map(|it| it.label().map(ToString::to_string));
            all.find(|it| it.starts_with("Story points: "))
        })
    };
    // This one isn't on the board.
    assert_eq!(go(2), None);
    assert_eq!(go(3).as_deref(), Some("Story points: 8"));
}

#[gpui_kit::test]
fn no_permission(cx: &mut TestAppContext) {
    let mut app = open(cx, json!({"labels": ["a"], "customfield_20": "x"}), vec![]);
    assert!(is_on_screen(&mut app, "field-labels"));
    assert!(!is_on_screen(&mut app, "change-labels"));
    assert!(!is_on_screen(&mut app, "more-fields"));
    assert!(!is_on_screen(&mut app, "no-form"));
}

#[gpui_kit::test]
fn offline_the_first_time(cx: &mut TestAppContext) {
    let items = vec![item(1, TO_DO, json!({"labels": ["a"]}))];
    let mut app = start(cx, settings("10"), items);
    let jira = asks(&mut app, None);
    show(&mut app);
    let text = "Jirst needs a connection once to know what you can change here";
    assert!(has(&mut app, text));
    assert!(!is_on_screen(&mut app, "change-labels"));
    // It comes by itself when there is one.
    *jira.form.lock().unwrap() = Some(Ok(vec![field("labels", "Labels", FieldKind::Labels)]));
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app.wait(REST);
    assert!(!has(&mut app, text));
    assert!(is_on_screen(&mut app, "change-labels"));
}

#[gpui_kit::test]
fn empty_fields(cx: &mut TestAppContext) {
    let form = vec![
        field("customfield_20", "Boat", FieldKind::Text),
        field("customfield_21", "Crew", FieldKind::Text),
        field("customfield_22", "Pier", FieldKind::Text),
    ];
    let items = vec![
        item(1, TO_DO, json!({"customfield_22": "Pier 1"})),
        item(2, TO_DO, json!({})),
    ];
    let mut app = start(cx, settings("10"), items);
    asks(&mut app, Some(Ok(form)));
    show(&mut app);
    assert!(has(&mut app, "Show 2 more fields"));
    let top = row_top(&mut app, "customfield_22");
    app.click("more-fields");
    // In place.
    assert_eq!(row_top(&mut app, "customfield_22"), top);
    let crew = row_top(&mut app, "customfield_21");
    // Someone who fills one in keeps it under the pointer.
    edit(&mut app, "customfield_20");
    type_text(&mut app, "Sea Breeze");
    press(&mut app, "enter");
    assert_eq!(row_top(&mut app, "customfield_21"), crew);
    // It stays in sight without the others.
    app.click("more-fields");
    assert!(is_on_screen(&mut app, "field-customfield_20"));
    assert!(!is_on_screen(&mut app, "field-customfield_21"));
    app.click("more-fields");
    // For this work item only, also after someone was elsewhere.
    app.click("card-AB-2");
    assert!(has(&mut app, "Show 3 more fields"));
    app.click("card-AB-1");
    assert!(is_on_screen(&mut app, "field-customfield_21"));
}

/// What is around a field stays where it is while someone edits it.
#[gpui_kit::test]
fn nothing_moves(cx: &mut TestAppContext) {
    let two = vec![named("1", "One"), named("2", "Two")];
    let form = vec![
        field("customfield_20", "Boat", FieldKind::Text),
        field("customfield_21", "Crew", FieldKind::People),
        field("customfield_22", "Pier", FieldKind::Choices(two)),
        field("duedate", "Due date", FieldKind::Date),
        field("customfield_29", "Zebra", FieldKind::Text),
    ];
    let who = |id: &str| person(id, id)["assignee"].clone();
    let fields = json!({"customfield_20": "x", "customfield_21": [who("kim"), who("lee")],
        "customfield_22": [{"id": "1", "value": "One"}], "duedate": "2026-12-24",
        "customfield_29": "z"});
    let mut app = open(cx, fields, form);
    let last = row_top(&mut app, "customfield_29");
    for id in [
        "customfield_20",
        "customfield_21",
        "customfield_22",
        "duedate",
    ] {
        edit(&mut app, id);
        assert_eq!(row_top(&mut app, "customfield_29"), last, "{id}");
        press(&mut app, "escape");
        app.window(|_, _| {});
        assert_eq!(row_top(&mut app, "customfield_29"), last, "{id}");
    }
}
