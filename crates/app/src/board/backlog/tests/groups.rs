//! The epics and versions next to the backlog.

use gpui_kit::Modifiers;
use jirst_core::{
    ask::FormField,
    backlog::SidePanel,
    edits::Change,
    forms::May,
    query::{FieldFilter, Test},
    site_changes::SiteChange,
    sync::SyncEvent,
};

use super::*;
use crate::{
    board::tests::click_in_menu,
    create::tests::dialog,
    edit::tests::edits,
    ui::{EPIC_COLOURS, epic_colour},
};

const COLOUR: &str = "customfield_5";
const EPIC_STATUS: &str = "customfield_6";
const START: &str = "customfield_9";

fn epic(id: u64, name: &str, fields: Value) -> WorkItem {
    let mut all = json!({"summary": name, "issuetype": {"id": "10", "name": "Epic"}});
    for (field, value) in fields.as_object().unwrap() {
        all[field] = value.clone();
    }
    item(id, TO_DO, all)
}

fn within_epic(id: u64) -> Value {
    json!({"parent": {"id": id.to_string(), "key": format!("AB-{id}")}})
}

fn everything() -> May {
    May {
        create: true,
        edit: true,
        schedule: true,
        manage_versions: true,
        ..May::default()
    }
}

/// A backlog with 1 to 6. 1 and 2 are in Harbour (20), and 2 is done. Quay (21) is empty, and
/// Beta (30) is an epic of a team-managed space that is on the board too. Version 2.0 has 1.
fn board(cx: &mut TestAppContext) -> TestApp<'_> {
    let colour = json!({COLOUR: "dark_blue", START: "2026-01-05", "duedate": "2026-03-01"});
    let mut first = within_epic(20);
    first["fixVersions"] = json!([{"id": "70", "name": "2.0"}]);
    first[POINTS] = json!(3.0);
    let mut beta = epic(
        30,
        "Beta",
        json!({"project": {"id": "2", "key": "CD", "name": "Beta"}}),
    );
    beta.key = "CD-30".into();
    beta.space_key = "CD".into();
    let items = vec![
        item(1, TO_DO, first),
        item(2, DONE, within_epic(20)),
        item(3, TO_DO, json!({})),
        subtask(4, 3, TO_DO),
        item(5, TO_DO, json!({})),
        item(6, TO_DO, json!({})),
        epic(20, "Harbour", colour),
        epic(21, "Quay", json!({})),
        beta,
    ];
    let mut app = open_with(cx, scrum(), items);
    prepare(&mut app, story(), &everything());
    app
}

fn prepare(app: &mut TestApp, story: Vec<FormField>, may: &May) {
    store(app, |store| {
        let mut fields = store.references(RefKind::Field).unwrap();
        let more = [
            (
                COLOUR,
                "Issue color",
                "string",
                "com.pyxis.greenhopper.jira:jsw-issue-color",
            ),
            (
                EPIC_STATUS,
                "Epic Status",
                "option",
                "com.pyxis.greenhopper.jira:gh-epic-status",
            ),
            (
                START,
                "Start date",
                "date",
                "com.atlassian.jira.plugin.system.customfieldtypes:datepicker",
            ),
        ];
        fields.extend(more.map(|(id, name, kind, custom)| Reference {
            kind: RefKind::Field,
            id: id.into(),
            name: name.into(),
            json: json!({"id": id, "name": name, "clauseNames": [name], "schema": {"type": kind, "custom": custom}}),
        }));
        store.replace_references(RefKind::Field, &fields).unwrap();
        let mut beta = space("2", "CD", "Beta");
        beta.json["simplified"] = json!(true);
        store
            .replace_references(RefKind::Space, &[space("1", "AB", "Alpha"), beta])
            .unwrap();
        let version = |id: &str, name: &str, space: u64| Reference {
            kind: RefKind::Version,
            id: id.into(),
            name: name.into(),
            json: json!({"id": id, "name": name, "projectId": space, "released": false, "releaseDate": "2026-02-01"}),
        };
        let versions = [
            version("70", "2.0", 1),
            version("71", "3.0", 1),
            version("72", "9.0", 2),
        ];
        store
            .replace_references(RefKind::Version, &versions)
            .unwrap();
        know_forms(store, "1", story.clone(), may);
        know_forms(store, "2", story, may);
    });
    news(app, SyncEvent::ReferencesChanged);
    app.sync_says(SyncEvent::ReferencesChanged);
}

fn side(app: &mut TestApp) -> Option<SidePanel> {
    let area = area(app);
    app.cx.read(|cx| area.read(cx).side())
}

fn show(app: &mut TestApp, side: SidePanel) {
    change_view(app, |view| view.backlog.panel = Some(side));
}

/// The names in the panel, in its order.
fn names(app: &mut TestApp, side: SidePanel) -> Vec<String> {
    let area = area(app);
    app.cx.read(|cx| {
        let groups = area.read(cx).groups_of(side).iter();
        groups.map(|it| it.name.clone()).collect()
    })
}

fn parents(app: &mut TestApp) -> Vec<Option<String>> {
    let area = area(app);
    app.cx.read(|cx| {
        let open = area.read(cx).open.as_ref().unwrap();
        open.view.filters.parents.clone()
    })
}

/// The ids of the versions in the filter. An empty one is "No version".
fn versions(app: &mut TestApp) -> Vec<String> {
    let area = area(app);
    app.cx.read(|cx| {
        let open = area.read(cx).open.as_ref().unwrap();
        let more = open.view.filters.more.iter();
        let all = more.flat_map(|filter| match &filter.test {
            Test::Any(all) if filter.field == "fixVersions" => all.clone(),
            _ => panic!("another filter"),
        });
        all.map(|it| it.map_or(String::new(), |it| it.ids.join(" ")))
            .collect()
    })
}

fn middle(app: &mut TestApp, id: &'static str) -> Point<Pixels> {
    app.window(|window, _| window.find(id).bounds().center())
}

/// Drags a row, with the others that are selected, to an epic or version.
fn drop_on(app: &mut TestApp, row: u64, id: &'static str) {
    pick(app, row);
    let to = middle(app, id);
    release(app, to);
}

/// The parent that each work item has now.
fn parent_of(app: &mut TestApp, id: u64) -> Option<String> {
    let item = store(app, |store| store.work_item(&format!("AB-{id}")).unwrap());
    let parent = item.unwrap().fields["parent"]["id"].clone();
    parent.as_str().map(String::from)
}

fn versions_of(app: &mut TestApp, id: u64) -> Vec<String> {
    let item = store(app, |store| store.work_item(&format!("AB-{id}")).unwrap());
    let all = item.unwrap().fields["fixVersions"].clone();
    let all = all.as_array().cloned().unwrap_or_default();
    all.iter()
        .map(|it| it["id"].as_str().unwrap().into())
        .collect()
}

fn last_said(app: &mut TestApp) -> String {
    let shell = app.shell();
    app.cx.read(|cx| shell.read(cx).last_said())
}

/// A click with Ctrl.
fn add(app: &mut TestApp, id: &'static str) {
    app.window(|window, cx| {
        window.click_with_modifiers(id, Modifiers::secondary_key(cx), cx);
    });
    app.settle();
}

#[gpui_kit::test]
fn epic_panel(cx: &mut TestAppContext) {
    let mut app = board(cx);
    assert_eq!(side(&mut app), None);
    press(&mut app, "e");
    assert_eq!(side(&mut app), Some(SidePanel::Epics));
    assert!(is_on_screen(&mut app, "side-panel"));
    // It stays after a restart.
    app.restart();
    news(&mut app, changed(&[1]));
    assert!(is_on_screen(&mut app, "epic-20"));
    // One at a time.
    press(&mut app, "v");
    assert_eq!(side(&mut app), Some(SidePanel::Versions));
    assert!(is_on_screen(&mut app, "version-70") && !is_on_screen(&mut app, "epic-20"));
    press(&mut app, "v");
    assert_eq!(side(&mut app), None);
    // The switch below the list of the filter does it too.
    app.click("Parent");
    app.click("side");
    assert_eq!(side(&mut app), Some(SidePanel::Epics));
    app.click("close-side");
    assert_eq!(side(&mut app), None);

    // In the panel of a work item, E is about that one.
    click(&mut app, ("row", 1usize));
    let shell = app.shell();
    app.window(|window, cx| {
        let focus = shell.read(cx).panel().read(cx).focus.clone();
        focus.focus(window, cx);
    });
    press(&mut app, "e");
    assert_eq!(side(&mut app), None);
    // The board has no such panel, and E is about the card there.
    show(&mut app, SidePanel::Epics);
    go(&mut app, Screen::Board("10".into()));
    assert!(!is_on_screen(&mut app, "side-panel"));
}

#[gpui_kit::test]
fn view_settings(cx: &mut TestAppContext) {
    let mut app = board(cx);
    app.click("view-settings");
    app.click("show-epics");
    assert_eq!(side(&mut app), Some(SidePanel::Epics));
    app.click("show-versions");
    assert_eq!(side(&mut app), Some(SidePanel::Versions));
    app.click("show-versions");
    assert_eq!(side(&mut app), None);
}

#[gpui_kit::test]
fn epic_row(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, SidePanel::Epics);
    assert_eq!(
        names(&mut app, SidePanel::Epics),
        ["Harbour", "Quay", "Beta", "No epic"]
    );
    assert!(has_label(
        &mut app,
        "Harbour: 1 to do, 0 in progress, 1 done"
    ));
    assert!(!said(&mut app, "Due date"));
    app.click("fold-epic-20");
    let day = |text: &str| crate::panel::day_text(text.parse().unwrap());
    let dates = [
        format!("Start date: {}", day("2026-01-05")),
        format!("Due date: {}", day("2026-03-01")),
    ];
    for line in dates.iter().map(String::as_str).chain([
        "To do: 1 · 3 points",
        "In progress: 0",
        "Done: 1",
        "Without an estimate: 1",
    ]) {
        assert!(has_label(&mut app, line), "{line} is missing");
    }
    // "Create work item" fills in the parent, and isn't about another epic.
    store(&mut app, |store| {
        store
            .set_setting(&crate::create::last_type("1"), "10")
            .unwrap();
    });
    app.click("create-in-epic-20");
    assert!(dialog(&mut app));
    type_text(&mut app, "Paint the crane");
    press(&mut app, "secondary-enter");
    let (_, new) = new_ones(&mut app).pop().unwrap();
    assert_eq!(new.fields["parent"]["id"], "20");
    assert_eq!(new.work_type["id"], "11");
    // "View details" opens it beside the backlog.
    app.click("view-epic-20");
    let shell = app.shell();
    let open = app.cx.read(|cx| shell.read(cx).panel().read(cx).item());
    assert_eq!(open, Some(20));
}

#[gpui_kit::test]
fn drop_on_an_epic(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, SidePanel::Epics);
    drop_on(&mut app, 5, "epic-20");
    assert_eq!(parent_of(&mut app, 5).as_deref(), Some("20"));
    // It stays where it was in the list.
    assert_eq!(rows(&mut app), "Sprint 5: | Sprint 6: | Backlog: 1 3 5 6");
    // Several at once, and the sub-task in one of them goes along by itself.
    select(&mut app, &[3, 6]);
    drop_on(&mut app, 3, "epic-21");
    let now = [3, 4, 6].map(|id| parent_of(&mut app, id));
    assert_eq!(now.map(Option::unwrap), ["21", "3", "21"]);
    // Again on the same one changes nothing.
    let before = edits(&mut app).len();
    drop_on(&mut app, 3, "epic-21");
    assert_eq!(edits(&mut app).len(), before);
    select(&mut app, &[1]);
    drop_on(&mut app, 1, "epic-none");
    assert_eq!(parent_of(&mut app, 1), None);

    // An epic of a team-managed space takes only its own.
    drop_on(&mut app, 5, "epic-30");
    assert_eq!(parent_of(&mut app, 5).as_deref(), Some("20"));
    assert!(last_said(&mut app).contains("AB-5 can't go there"));
    // A sub-task has another parent.
    change_view(&mut app, |view| view.backlog.open_parents = vec![3]);
    drop_on(&mut app, 4, "epic-20");
    assert_eq!(parent_of(&mut app, 4).as_deref(), Some("3"));
    assert!(last_said(&mut app).contains("AB-4 is a sub-task"));
}

#[gpui_kit::test]
fn dropped_nowhere(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, SidePanel::Epics);
    pick(&mut app, 5);
    let over = middle(&mut app, "epic-20");
    hold_at(&mut app, over);
    press(&mut app, "escape");
    app.window(|window, cx| window.pointer_up(over, MouseButton::Left, cx));
    app.settle();
    // Between the panel's own parts it does nothing either.
    let head = app.window(|window, _| window.find("side-panel").bounds().origin);
    pick(&mut app, 5);
    release(&mut app, head + point(px(20.), px(10.)));
    assert!(edits(&mut app).is_empty());
    assert!(!app.cx.update(|cx| cx.has_active_drag()));
}

#[gpui_kit::test]
fn who_may_not_edit(cx: &mut TestAppContext) {
    let mut app = board(cx);
    prepare(&mut app, story(), &May::default());
    show(&mut app, SidePanel::Epics);
    assert!(!is_on_screen(&mut app, "create-group"));
    drop_on(&mut app, 5, "epic-20");
    assert_eq!(parent_of(&mut app, 5), None);
    assert!(last_said(&mut app).contains("1 work item stays as it is"));
    press(&mut app, "v");
    assert!(!is_on_screen(&mut app, "create-group"));
}

#[gpui_kit::test]
fn filter_by_epic(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, SidePanel::Epics);
    app.click("choose-epic-20");
    assert_eq!(rows(&mut app), "Sprint 5: | Sprint 6: | Backlog: 1");
    // The same as in the bar.
    assert!(said(&mut app, "Parent: 1"));
    add(&mut app, "choose-epic-none");
    assert_eq!(parents(&mut app), [Some("20".into()), None]);
    app.click("choose-epic-21");
    assert_eq!(parents(&mut app), [Some("21".into())]);
    // The panel stays when nothing matches, or there would be no way back.
    assert!(is_on_screen(&mut app, "epic-21"));
    app.click("choose-epic-21");
    assert!(parents(&mut app).is_empty());
}

#[gpui_kit::test]
fn keys_in_the_panel(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, SidePanel::Epics);
    // One row has the tab stops.
    while !app.window(|window, _| window.find("choose-epic-20").focused() == Some(true)) {
        press(&mut app, "tab");
    }
    press(&mut app, "down");
    press(&mut app, "enter");
    let second = parents(&mut app);
    assert!(second.len() == 1 && second != [Some("20".into())]);
    press(&mut app, "end");
    press(&mut app, "secondary-enter");
    assert_eq!(parents(&mut app), [second[0].clone(), None]);
    press(&mut app, "home");
    press(&mut app, "tab");
    let is_menu = app.window(|window, _| window.find("more-epic-20").focused());
    assert_eq!(is_menu, Some(true));
}

#[gpui_kit::test]
fn epic_order(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, SidePanel::Epics);
    pick_epic(&mut app, "epic-21");
    let to = middle(&mut app, "epic-20") - point(px(0.), px(8.));
    release(&mut app, to);
    assert_eq!(
        names(&mut app, SidePanel::Epics),
        ["Quay", "Harbour", "Beta", "No epic"]
    );
    // That was no click.
    assert!(parents(&mut app).is_empty());
    // Without a mouse.
    app.click("more-epic-20");
    click_label(&mut app, "Move to top");
    assert_eq!(
        names(&mut app, SidePanel::Epics),
        ["Harbour", "Quay", "Beta", "No epic"]
    );
    let all = edits(&mut app);
    assert!(
        all.iter()
            .all(|it| matches!(it.change, Change::Rank { .. }))
    );
}

/// Picks up the epic with this id in its place.
fn pick_epic(app: &mut TestApp, id: &'static str) {
    let at = middle(app, id);
    app.window(|window, cx| {
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_move(at + point(px(0.), px(-4.)), Some(MouseButton::Left), cx);
    });
    app.settle();
}

#[gpui_kit::test]
fn narrow_window(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, SidePanel::Epics);
    let window = app.handle;
    for (width, fits) in [(720., false), (1280., true)] {
        let size = gpui_kit::size(px(width), px(800.));
        app.cx.simulate_window_resize(window, size);
        app.settle();
        app.window(|_, _| {});
        app.settle();
        // What someone chose stays.
        assert_eq!(side(&mut app), Some(SidePanel::Epics));
        assert_eq!(is_on_screen(&mut app, "side-panel"), fits, "{width}");
        assert_eq!(is_on_screen(&mut app, "hide-side"), !fits);
    }
    let size = gpui_kit::size(px(720.), px(800.));
    app.cx.simulate_window_resize(window, size);
    app.settle();
    app.window(|_, _| {});
    app.click("hide-side");
    assert_eq!(side(&mut app), None);
}

#[gpui_kit::test]
fn epic_dropped_elsewhere(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, SidePanel::Epics);
    let area = area(&mut app);
    pick_epic(&mut app, "epic-21");
    assert!(app.cx.read(|cx| area.read(cx).groups.ranking.is_some()));
    let at = row(&mut app, 3).center();
    release(&mut app, at);
    app.window(|_, _| {});
    assert!(app.cx.read(|cx| area.read(cx).groups.ranking.is_none()));
    assert!(edits(&mut app).is_empty());

    // Someone who may not change the order hears why nothing happens.
    prepare(
        &mut app,
        story(),
        &May {
            edit: true,
            ..May::default()
        },
    );
    pick_epic(&mut app, "epic-21");
    let to = middle(&mut app, "epic-20") - point(px(0.), px(8.));
    release(&mut app, to);
    assert!(edits(&mut app).is_empty());
    assert!(last_said(&mut app).contains("can't change the order"));
}

#[gpui_kit::test]
fn epics_keep_their_own_parent(cx: &mut TestAppContext) {
    let initiative = json!({"parent": {"id": "90", "key": "AB-90"}});
    let items = vec![epic(20, "Harbour", json!({})), epic(21, "Quay", initiative)];
    let mut app = open_with(cx, scrum(), items);
    prepare(&mut app, story(), &everything());
    let shell = app.shell();
    for group in [None, Some("20".to_string())] {
        let event = GroupEvent::PutIn {
            items: vec![21],
            side: SidePanel::Epics,
            group,
        };
        app.window(|window, cx| {
            shell.update(cx, |shell, cx| shell.act_on_group(event, window, cx));
        });
        app.settle();
        assert!(edits(&mut app).is_empty());
        assert!(last_said(&mut app).contains("AB-21 can't be in an epic"));
    }
}

#[gpui_kit::test]
fn colour_and_done(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, SidePanel::Epics);
    // Jira knows each of them, and each has a name of its own.
    let all: Vec<&str> = app.cx.update(|cx| {
        let named = EPIC_COLOURS.iter();
        named.map(|it| epic_colour(Some(it), cx).0).collect()
    });
    for (at, colour) in EPIC_COLOURS.into_iter().enumerate() {
        let is_known = store(&mut app, |store| store.epic_colour(20, colour).unwrap());
        assert!(is_known.is_some(), "{colour}");
        assert!(!all[..at].contains(&all[at]), "{colour}");
    }
    let shell = app.shell();
    let act = |app: &mut TestApp, event: GroupEvent| {
        let shell = shell.clone();
        app.window(|window, cx| {
            shell.update(cx, |shell, cx| shell.act_on_group(event, window, cx));
        });
        app.settle();
    };
    let colour = "yellow";
    act(&mut app, GroupEvent::Colour { epic: 20, colour });
    let area = area(&mut app);
    let now = app.cx.read(|cx| {
        let group = &area.read(cx).groups_of(SidePanel::Epics)[0];
        group.colour.clone()
    });
    assert_eq!(now.as_deref(), Some("yellow"));
    // Beta is done when its status says so.
    app.click("more-epic-30");
    assert!(!has_label(&mut app, "Mark as done"));
    press(&mut app, "escape");
    app.click("more-epic-20");
    assert!(has_label(&mut app, "Colour"));
    click_label(&mut app, "Mark as done");
    assert_eq!(
        names(&mut app, SidePanel::Epics),
        ["Quay", "Beta", "No epic"]
    );
    app.wait(std::time::Duration::from_millis(500));
    app.click("undo-finish");
    assert_eq!(names(&mut app, SidePanel::Epics)[0], "Harbour");
}

#[gpui_kit::test]
fn create_epic(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, SidePanel::Epics);
    // With several spaces it asks which.
    app.click("create-group");
    click_in_menu(&mut app, "Alpha");
    // Only spaces are no name.
    type_text(&mut app, "  ");
    press(&mut app, "enter");
    assert!(new_ones(&mut app).is_empty());
    type_text(&mut app, "Lighthouse");
    press(&mut app, "enter");
    let (was, new) = new_ones(&mut app).pop().unwrap();
    assert_eq!(new.fields["summary"], "Lighthouse");
    assert_eq!(new.work_type["id"], "10");
    assert!(names(&mut app, SidePanel::Epics).contains(&"Lighthouse".to_string()));
    // The field is ready for the next one.
    type_text(&mut app, "Ferry");
    press(&mut app, "enter");
    assert_eq!(new_ones(&mut app).len(), 2);
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "epic-name"));
    assert_eq!(side(&mut app), Some(SidePanel::Epics));

    // A filter on it, and its details, stay when Jira gives it its real id.
    let area = area(&mut app);
    app.click(format!("choose-epic-{was}"));
    app.click(format!("fold-epic-{was}"));
    app.cx.update(|cx| {
        area.update(cx, |area, cx| area.is_real(was, 50, "AB-50", cx));
    });
    assert_eq!(parents(&mut app), [Some("50".into())]);
    let saved = store(&mut app, |store| store.board_view("10").unwrap());
    assert_eq!(saved.filters.parents, [Some("50".into())]);
    let open = app.cx.read(|cx| area.read(cx).groups.open.clone());
    assert_eq!(open, [(SidePanel::Epics, "50".to_string())]);
}

#[gpui_kit::test]
fn version_panel(cx: &mut TestAppContext) {
    let mut app = board(cx);
    let ok = Ok(Some("73".into()));
    let changing = std::sync::Mutex::new([ok].into());
    let fake = jira(
        &mut app,
        Fake {
            changing,
            ..Fake::default()
        },
    );
    show(&mut app, SidePanel::Versions);
    assert_eq!(
        names(&mut app, SidePanel::Versions),
        ["2.0", "3.0", "9.0", "No version"]
    );
    assert!(has_label(&mut app, "2.0: 1 to do, 0 in progress, 0 done"));
    app.click("fold-version-70");
    let day = crate::panel::day_text("2026-02-01".parse().unwrap());
    assert!(has_label(&mut app, &format!("Release date: {day}")));
    assert!(has_label(&mut app, "Start date: None"));

    app.click("choose-version-70");
    assert_eq!(rows(&mut app), "Sprint 5: | Sprint 6: | Backlog: 1");
    assert_eq!(versions(&mut app), ["70"]);
    add(&mut app, "choose-version-none");
    assert_eq!(versions(&mut app), ["70", ""]);
    add(&mut app, "choose-version-70");
    assert_eq!(versions(&mut app), [""]);
    // One without work can be chosen too.
    app.click("choose-version-71");
    assert_eq!(versions(&mut app), ["71"]);
    app.click("choose-version-71");
    assert!(versions(&mut app).is_empty());

    app.click("create-group");
    click_in_menu(&mut app, "Alpha");
    type_text(&mut app, "4.0");
    app.click("send");
    let sent = fake.changes.lock().unwrap().pop();
    let Some(SiteChange::CreateVersion { space, version }) = sent else {
        panic!("not created");
    };
    assert_eq!((&*space, &*version.name), ("1", "4.0"));
}

#[gpui_kit::test]
fn drop_on_a_version(cx: &mut TestAppContext) {
    let mut app = board(cx);
    show(&mut app, SidePanel::Versions);
    drop_on(&mut app, 1, "version-71");
    assert_eq!(versions_of(&mut app, 1), ["70", "71"]);
    // What others do to the list stays.
    let change = edits(&mut app).pop().unwrap().change;
    let is_added = |change: &Change| matches!(change, Change::Items { add, remove, .. } if add.len() == 1 && remove.is_empty());
    assert!(is_added(&change));
    // The filter in the bar has the new one, and the panel follows.
    let filter: FieldFilter = serde_json::from_value(json!({
        "field": "fixVersions",
        "test": {"Any": [{"name": "3.0", "ids": ["71"]}]},
    }))
    .unwrap();
    change_view(&mut app, |view| view.filters.more = vec![filter]);
    let area = area(&mut app);
    assert!(
        app.cx
            .read(|cx| area.read(cx).is_chosen_version(Some("71")))
    );
    change_view(&mut app, |view| view.filters.more.clear());
    drop_on(&mut app, 1, "version-none");
    assert!(versions_of(&mut app, 1).is_empty());
    // One of another space.
    drop_on(&mut app, 5, "version-72");
    assert!(versions_of(&mut app, 5).is_empty());
    assert!(last_said(&mut app).contains("that is a version of Beta"));
}

#[gpui_kit::test]
fn new_epic_as_a_row(cx: &mut TestAppContext) {
    let mut app = open_with(cx, kanban(), vec![item(1, 9, json!({}))]);
    prepare(&mut app, story(), &everything());
    change_view(&mut app, |view| view.epics = Some(true));
    show(&mut app, SidePanel::Epics);
    let shell = app.shell();
    let said = "Your filters on this board hide it";
    for (text, is_hidden) in [("", false), ("something else", true)] {
        change_view(&mut app, |view| view.filters.text = text.into());
        let event = GroupEvent::CreateEpic {
            space: "1".into(),
            name: "Lighthouse".into(),
        };
        app.window(|window, cx| {
            shell.update(cx, |shell, cx| shell.act_on_group(event, window, cx));
        });
        app.settle();
        app.wait(std::time::Duration::from_millis(500));
        assert!(!super::said(&mut app, "The filter of this board"));
        assert_eq!(super::said(&mut app, said), is_hidden);
    }
}
