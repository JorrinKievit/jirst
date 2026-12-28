mod pages;
mod program;
mod teams;
mod views;

use gpui_kit::{
    Modifiers, MouseButton, TestAppContext,
    component::WindowExt,
    point, px,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::{
    edits::{EditState, LinkEnd, Person, is_new},
    model::WorkItem,
    plan::PlanState,
    sync::SyncEvent,
};
use serde_json::Value;

use super::*;
use crate::{
    all_work::tests::{cell_id, click_cell, connect, frames},
    board::tests::{
        DOING, TO_DO, click_label, has_label, is_on_screen, item, news, press, settings, store,
        type_text,
    },
    create::tests::is_made,
    edit::tests::{Fake, edits, field, jira, named, rows as menu_rows, status, with},
    space::list::tests::{
        EPIC, below, epic, open,
        timeline::{
            SPRINT, START, bounds, dates, day, field_of, plan as work_of_plan, pull, said, sprint,
            with_dates,
        },
    },
    testing::TestApp,
};

const ID: &str = "0000000000000001";

fn spring() -> Plan {
    Plan {
        id: ID.into(),
        name: "Spring".into(),
        sources: vec![Source::Board("10".into())],
        ..Plan::default()
    }
}

/// The plan of board 10, with epic 1 above 2 and 3, 5 below 2, 4 alone and epic 6 without dates.
fn begin(cx: &mut TestAppContext) -> TestApp<'_> {
    begin_with(cx, spring(), work_of_plan())
}

fn begin_with(cx: &mut TestAppContext, plan: Plan, items: Vec<WorkItem>) -> TestApp<'_> {
    let mut app = with_dates(cx, settings("10"), items, move |store| {
        store.add_plan(&plan).unwrap();
        store.save_transitions(2, "0", &ways()).unwrap();
    });
    let form = vec![
        field("summary", "Summary", true, jirst_core::ask::FieldKind::Text),
        field(
            "duedate",
            "Due date",
            false,
            jirst_core::ask::FieldKind::Date,
        ),
        field(START, "Start date", false, jirst_core::ask::FieldKind::Date),
    ];
    let fake = Fake {
        edit_form: Some(form).into(),
        moves: Some(ways()).into(),
        ..Fake::default()
    };
    connect(&mut app, fake);
    go(&mut app);
    app
}

fn ways() -> Vec<jirst_core::edits::Transition> {
    vec![jirst_core::edits::Transition {
        id: "1".into(),
        name: "Pick up".into(),
        to: status(DOING),
        has_form: true,
        looped: false,
    }]
}

fn go(app: &mut TestApp) {
    open(app, Screen::Plan { id: ID.into() });
}

fn plan(app: &mut TestApp) -> Entity<PlanScreen> {
    with(app, |shell, _, _| shell.screens.plan().unwrap())
}

/// As it is stored.
fn stored_plan(app: &mut TestApp) -> Plan {
    store(app, |store| {
        let all = store.plans().unwrap().into_iter();
        let mut all = all.filter_map(|(id, plan)| (id == ID).then_some(plan));
        all.next().unwrap().unwrap()
    })
}

fn steps(app: &mut TestApp) -> Vec<PlanStep> {
    stored_plan(app).scenario().steps.clone()
}

/// What the steps change, such as `2 duedate`.
fn changed(app: &mut TestApp) -> Vec<String> {
    let steps = steps(app).into_iter();
    let texts = steps.map(|step| {
        let what = match &step.change {
            Change::Field { field, .. } | Change::Items { field, .. } => field.clone(),
            Change::Status { .. } => "status".into(),
            Change::Assignee { .. } => "assignee".into(),
            Change::Create(_) => "new".into(),
            Change::Rank { .. } => "rank".into(),
            Change::Link { .. } => "link".into(),
            Change::Unlink { .. } => "unlink".into(),
            _ => "other".into(),
        };
        match is_new(step.item) {
            true => format!("n {what}"),
            false => format!("{} {what}", step.item),
        }
    });
    texts.collect()
}

fn rows(app: &mut TestApp) -> Vec<String> {
    let plan = plan(app);
    app.cx.read(|cx| {
        let rows = plan.read(cx).shown.iter().map(|row| match row {
            Row::Item { id, depth, .. } => {
                let id = if is_new(*id) {
                    "n".into()
                } else {
                    id.to_string()
                };
                format!("{}{id}", "  ".repeat((*depth).into()))
            }
            Row::Rest { .. } => "rest".into(),
            Row::Group { name, .. } => name.to_string(),
        });
        rows.collect()
    })
}

/// Opens the menu of a work item, and gives what is in it.
fn menu(app: &mut TestApp, item: u64) -> Vec<String> {
    with(app, |shell, window, cx| {
        shell.open_card_menu(item, window, cx)
    });
    frames(app);
    entries(app)
}

fn entries(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let all = window
            .elements()
            .into_iter()
            .filter(|it| it.role() == Some(gpui_kit::Role::MenuItem));
        all.filter_map(|it| it.label().map(ToString::to_string))
            .collect()
    })
}

fn due(by: i64) -> Change {
    Change::Field {
        field: "duedate".into(),
        name: "Due date".into(),
        from: Value::Null,
        to: json!(day(by).to_string()),
    }
}

fn change(app: &mut TestApp, item: u64, mut change: Change) {
    if let Change::Field { field, from, .. } = &mut change {
        *from = with(app, |shell, _, _| {
            shell.item(item).unwrap().fields[&*field].clone()
        });
    }
    with(app, |shell, _, cx| assert!(shell.edit(item, change, cx)));
    frames(app);
}

fn wait(app: &mut TestApp) {
    app.settle();
    frames(app);
}

/// Every label that has this in it.
fn labels(app: &mut TestApp, part: &str) -> Vec<String> {
    app.window(|window, _| {
        let all = window.elements().into_iter();
        let all = all.filter_map(|it| it.label().map(ToString::to_string));
        all.filter(|it| it.contains(part)).collect()
    })
}

#[gpui_kit::test]
fn make_a_plan(cx: &mut TestAppContext) {
    let mut app = with_dates(cx, settings("10"), work_of_plan(), |_| {});
    app.click("entry-Plans");
    frames(&mut app);
    assert!(has_label(&mut app, "No plans yet"));
    // Without a connection there is nothing to copy.
    assert!(!is_on_screen(&mut app, "copy-from-jira"));
    app.click("create-plan");
    // Both are missing.
    app.click("make-plan");
    assert!(has_label(&mut app, "Fill this in"));
    assert!(has_label(&mut app, "Choose at least one"));
    type_text(&mut app, "Spring");
    let list = "Search boards, spaces and filters";
    click_label(&mut app, list);
    type_text(&mut app, "alpha board");
    press(&mut app, "enter");
    app.click("make-plan");
    frames(&mut app);
    let plan = plan(&mut app);
    let (name, sources) = app.cx.read(|cx| {
        let plan = plan.read(cx).plan.as_ref().unwrap();
        (plan.name.clone(), plan.sources.clone())
    });
    assert_eq!(name, "Spring");
    assert_eq!(sources, [Source::Board("10".into())]);
    assert_eq!(rows(&mut app).len(), 7);

    app.click("entry-Plans");
    frames(&mut app);
    assert!(has_label(&mut app, "Spring"));
    app.restart();
    assert!(has_label(&mut app, "Spring"));
}

#[gpui_kit::test]
fn copy_from_jira(cx: &mut TestAppContext) {
    let mut app = with_dates(cx, settings("10"), work_of_plan(), |_| {});
    let fake = Fake {
        plans: Some(vec![named("7", "Summer"), named("8", "Autumn")]).into(),
        ..Fake::default()
    };
    jira(&mut app, fake);
    open(&mut app, Screen::Plans);
    wait(&mut app);
    app.click("copy-from-jira");
    for what in ["scenarios", "views", "program boards", "weren't saved"] {
        assert!(!labels(&mut app, what).is_empty(), "{what}");
    }
    app.click("copy-plan");
    wait(&mut app);
    assert!(said(&mut app).contains("A custom source"));
    let plan = plan(&mut app);
    let name = app.cx.read(|cx| plan.read(cx).name().unwrap());
    assert_eq!(name, "From Jira 7");
}

#[gpui_kit::test]
fn every_level(cx: &mut TestAppContext) {
    let mut items = work_of_plan();
    let kind = json!({"id": "20", "name": "Theme"});
    items.push(item(
        8,
        TO_DO,
        json!({"summary": "Homes", "issuetype": kind}),
    ));
    let theme = json!({"parent": {"id": "8", "key": "AB-8"}});
    items[0].fields["parent"] = theme["parent"].clone();
    let mut app = with_dates(cx, settings("10"), items, |store| {
        let mut kinds = store.references(RefKind::WorkType).unwrap();
        kinds.push(Reference {
            kind: RefKind::WorkType,
            id: "20".into(),
            name: "Theme".into(),
            json: json!({"id": "20", "name": "Theme", "subtask": false, "hierarchyLevel": 2}),
        });
        store.replace_references(RefKind::WorkType, &kinds).unwrap();
        let mut elsewhere = item(9, TO_DO, below(1, json!({"summary": "Elsewhere"})));
        elsewhere.key = "CD-9".into();
        elsewhere.fields["project"] = json!({"id": "2", "key": "CD", "name": "Beta"});
        store.save_work_items(&[elsewhere]).unwrap();
        let mut plan = spring();
        plan.sources = vec![Source::Space("1".into()), Source::Space("2".into())];
        store.add_plan(&plan).unwrap();
        let mut spaces = store.references(RefKind::Space).unwrap();
        spaces.push(crate::testing::space("2", "CD", "Beta"));
        store.replace_references(RefKind::Space, &spaces).unwrap();
    });
    go(&mut app);
    let shown = rows(&mut app);
    let trimmed: Vec<&str> = shown.iter().map(|it| it.trim()).collect();
    assert_eq!(trimmed[..5], ["8", "1", "2", "5", "3"], "{shown:?}");
    assert!(trimmed.contains(&"9"));
    // Sync gets the forms of both, and a new work item starts in the first.
    let screen = plan(&mut app);
    let spaces = app.cx.read(|cx| screen.read(cx).spaces.clone());
    assert_eq!(spaces, ["1", "2"]);
    assert_eq!(
        trimmed[trimmed.len() - 3..],
        ["rest", "4", "6"],
        "{shown:?}"
    );
    assert!(!labels(&mut app, "without a parent").is_empty());
    // Levels go by the names of their work types.
    app.click("plan-levels");
    frames(&mut app);
    click_label(&mut app, "From");
    frames(&mut app);
    assert!(has_label(&mut app, "Theme"));
}

#[gpui_kit::test]
fn nothing_goes_to_jira(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let before = store(&mut app, |store| store.work_item("AB-2").unwrap().unwrap());
    // A bar.
    pull(&mut app, ("bar", 1usize), 120.);
    let mut now = changed(&mut app);
    now.sort();
    assert!(now.contains(&"2 duedate".to_string()), "{now:?}");
    let count = |app: &mut TestApp| steps(app).len();

    // A cell.
    let was = count(&mut app);
    click_cell(&mut app, 1, 1, Modifiers::none());
    press(&mut app, "secondary-a");
    type_text(&mut app, "Zoo");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(count(&mut app), was + 1);

    // Making one, in a row and with the dialog.
    let plan = plan(&mut app);
    let table = app.cx.read(|cx| plan.read(cx).table.clone());
    app.window(|_, cx| table.update(cx, |table, cx| table.create_below(1, cx)));
    wait(&mut app);
    let new = |app: &mut TestApp| changed(app).iter().filter(|it| *it == "n new").count();
    for (name, count) in [("Windows", 1), ("Frames", 2)] {
        type_text(&mut app, name);
        press(&mut app, "enter");
        frames(&mut app);
        assert_eq!(new(&mut app), count);
    }
    press(&mut app, "escape");
    press(&mut app, "c");
    frames(&mut app);
    assert!(!labels(&mut app, "It goes into the plan").is_empty());
    type_text(&mut app, "Doors");
    press(&mut app, "secondary-enter");
    frames(&mut app);
    assert_eq!(new(&mut app), 3);

    // Links, status, assignee, parent, order, one by one and for several at once.
    let kim = Person {
        id: "kim".into(),
        name: "Kim".into(),
        email: None,
    };
    with(&mut app, |shell, window, cx| {
        let other = shell.item(4).unwrap();
        let link = Change::Link {
            kind: json!({"id": "1", "name": "Blocks", "inward": "is blocked by", "outward": "blocks"}),
            outward: true,
            other: LinkEnd {
                id: 4,
                shown: json!({"id": "4", "key": other.key}),
            },
        };
        assert!(shell.edit(3, link, cx));
        shell.move_to(2, ways().remove(0), None, window, cx);
        shell.assign_to_me(3, cx);
        shell.assign_all(vec![2, 4], Some(kim), cx);
        shell.put_rows(&[(4, Some(6))], Some((vec![3], Place::Before(2))), cx);
    });
    frames(&mut app);
    let now = changed(&mut app);
    for what in [
        "3 link",
        "2 status",
        "3 assignee",
        "4 assignee",
        "4 parent",
        "3 rank",
    ] {
        assert!(now.contains(&what.to_string()), "{what}: {now:?}");
    }

    // Every entry of the menus.
    let item = 2;
    for entry in with(&mut app, |shell, _, cx| shell.actions(item, cx)) {
        if entry.name == OPEN_OUTSIDE {
            continue;
        }
        with(&mut app, |shell, window, cx| {
            (entry.run)(shell, item, window, cx)
        });
        frames(&mut app);
        press(&mut app, "enter");
        press(&mut app, "escape");
        press(&mut app, "escape");
        app.window(|window, cx| window.close_all_dialogs(cx));
        frames(&mut app);
        assert_eq!(edits(&mut app).len(), 0, "{}", entry.name);
    }
    let items = vec![4, 6];
    for entry in with(&mut app, |shell, _, cx| {
        shell.actions_of_several(&items, cx)
    }) {
        let (act, items) = (entry.several.unwrap(), items.clone());
        with(&mut app, |shell, window, cx| act(shell, items, window, cx));
        frames(&mut app);
        press(&mut app, "enter");
        press(&mut app, "escape");
        app.window(|window, cx| window.close_all_dialogs(cx));
        frames(&mut app);
    }
    assert_eq!(edits(&mut app).len(), 0);
    let after = store(&mut app, |store| store.work_item("AB-2").unwrap().unwrap());
    assert_eq!(before.fields, after.fields);

    // The board of the same work.
    open(&mut app, Screen::Board("10".into()));
    let cards = crate::board::tests::cards(&mut app);
    assert!(cards[TO_DO].contains(&2), "{cards:?}");
    assert!(cards.iter().flatten().all(|it| !is_new(*it)));
    assert_eq!(edits(&mut app).len(), 0);
    // And from there on a change goes to Jira again.
    with(&mut app, |shell, _, cx| shell.assign_to_me(2, cx));
    assert_eq!(edits(&mut app).len(), 1);
}

/// A link that someone draws stays in the scenario, and so does taking it away.
#[gpui_kit::test]
fn links_in_a_plan(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let plan = plan(&mut app);
    let chart = app.cx.read(|cx| plan.read(cx).chart.clone());
    let link = |app: &mut TestApp| {
        app.window(|_, cx| {
            let step = {
                let opened = plan.read(cx).opened().unwrap().clone();
                let kind = json!({"id": "20", "name": "Blocks", "inward": "is blocked by",
                    "outward": "blocks"});
                jirst_core::timeline::connect(2, 3, &opened.spans, &kind, &opened.index)
            };
            chart.update(cx, |_, cx| cx.emit(TimelineEvent::Link(Box::new(step))));
        });
        frames(app);
    };
    link(&mut app);
    assert_eq!(steps(&mut app).len(), 1);
    assert!(changed(&mut app)[0].ends_with(" link"));
    for item in [2, 3] {
        let id = with(&mut app, |shell, _, _| {
            let item = shell.item(item).unwrap();
            item.fields["issuelinks"][0]["id"]
                .as_str()
                .map(String::from)
        });
        let link_id = id.expect("both ends show it");
        app.window(|_, cx| {
            let event = TimelineEvent::Unlink {
                item,
                link: link_id,
            };
            chart.update(cx, |_, cx| cx.emit(event));
        });
        frames(&mut app);
        app.click("ok");
        frames(&mut app);
        // It was only here, so nothing is left to do.
        assert_eq!(changed(&mut app), Vec::<String>::new());
        link(&mut app);
    }
    assert_eq!(edits(&mut app).len(), 0);
}

/// What can't be in a plan is refused with a message, whatever asks for it.
#[gpui_kit::test]
fn keys_in_a_plan(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    click_cell(&mut app, 1, 2, Modifiers::none());
    press(&mut app, "escape");
    for key in ["m", "e", "l"] {
        press(&mut app, key);
        frames(&mut app);
        assert_eq!(edits(&mut app).len(), 0);
        let has_panel = with(&mut app, |shell, _, cx| shell.panel().read(cx).item());
        assert_eq!(has_panel, None, "{key}");
    }
    assert!(said(&mut app).contains("A plan can't hold"));
}

#[gpui_kit::test]
fn menu_in_a_plan(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let all = menu(&mut app, 2);
    let has = |name: &str| all.iter().any(|it| it == name);
    for name in [
        "Change status",
        "Assign to",
        "Link work item",
        "Change parent",
        "Change estimate",
        "Move to top",
        "Remove from plan",
        "Open outside the plan",
    ] {
        assert!(has(name), "{name}: {all:?}");
    }
    for name in [
        "Delete",
        "Move",
        "Archive",
        "Comment",
        "Clone",
        "Watch",
        "Select cover",
    ] {
        assert!(!has(name), "{name}");
    }
    click_label(&mut app, "Remove from plan");
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).leave_out.items, [2]);
    press(&mut app, "secondary-z");
    frames(&mut app);
    assert!(stored_plan(&mut app).leave_out.items.is_empty());

    // From here on it goes to Jira.
    menu(&mut app, 2);
    click_label(&mut app, "Open outside the plan");
    frames(&mut app);
    let open = with(&mut app, |shell, _, cx| shell.panel().read(cx).item());
    assert_eq!(open, Some(2));
    assert!(!labels(&mut app, "go to Jira at once").is_empty());
    with(&mut app, |shell, _, cx| shell.assign_to_me(2, cx));
    assert_eq!(edits(&mut app).len(), 1);
    assert!(steps(&mut app).is_empty());
    press(&mut app, "escape");
    frames(&mut app);
    with(&mut app, |shell, _, cx| shell.assign_to_me(3, cx));
    assert_eq!(edits(&mut app).len(), 1);
    assert_eq!(steps(&mut app).len(), 1);
}

#[gpui_kit::test]
fn team_of_the_plan(cx: &mut TestAppContext) {
    let mut plan = spring();
    let team = json!({"id": "plan:x", "name": "Crew", "people": [], "style": "Weeks", "source": null, "weeks": 1, "capacity": 40.0, "other": {}});
    plan.teams = vec![serde_json::from_value(team).unwrap()];
    let mut app = begin_with(cx, plan, work_of_plan());
    menu(&mut app, 2);
    click_label(&mut app, "Change team");
    frames(&mut app);
    click_label(&mut app, "Crew");
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).scenario().teams[&2], "plan:x");
    app.click("review-changes");
    frames(&mut app);
    assert!(!labels(&mut app, "Jira doesn't have this team").is_empty());
    assert!(app.window(|window, _| window.find("save-to-jira").disabled().unwrap()));
}

#[gpui_kit::test]
fn card(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    with(&mut app, |shell, window, cx| shell.open_item(2, window, cx));
    frames(&mut app);
    assert!(is_on_screen(&mut app, "plan-card"));
    app.click("card-duedate");
    frames(&mut app);
    let style = crate::fields::DateStyle::of_system();
    press(&mut app, "secondary-a");
    type_text(&mut app, &style.write(day(9)));
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(changed(&mut app), ["2 duedate"]);
    assert!(!labels(&mut app, "Was ").is_empty());
    press(&mut app, "escape");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "plan-card"));

    // One that is only here.
    with(&mut app, |shell, window, cx| {
        let made = shell.add_child(1, Some(named("11", "Story")), "Windows", window, cx);
        assert!(matches!(made, Some(Some(_))));
    });
    frames(&mut app);
    let new = steps(&mut app).last().unwrap().item;
    with(&mut app, |shell, window, cx| {
        shell.open_item(new, window, cx)
    });
    frames(&mut app);
    assert!(is_on_screen(&mut app, "plan-card"));
    assert!(!is_on_screen(&mut app, "open-outside"));
    with(&mut app, |shell, _, cx| shell.assign_to_me(new, cx));
    frames(&mut app);
    assert!(!labels(&mut app, "Assignee: Aleksandra").is_empty());
    assert_eq!(edits(&mut app).len(), 0);
}

#[gpui_kit::test]
fn what_changed_is_marked(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let was = format!("Was {}", crate::panel::day_text(day(5)));
    assert!(labels(&mut app, &was).is_empty());
    change(&mut app, 2, due(12));
    let on_bar = labels(&mut app, &was);
    assert!(!on_bar.is_empty());
    let with_status = Change::Status {
        from: status(TO_DO),
        to: status(DOING),
        transition: "1".into(),
        form: None,
    };
    change(&mut app, 2, with_status);
    let cell = app.window(|window, _| {
        let cell = window.find(cell_id(1, 2));
        cell.label().map(ToString::to_string).unwrap_or_default()
    });
    assert!(cell.contains("Was x"), "{cell}");

    // Jira has it by now, so nothing is different any more.
    let mut same = work_of_plan().remove(1);
    same.fields["duedate"] = json!(day(12).to_string());
    same.updated = Utc::now() + chrono::TimeDelta::seconds(9);
    store(&mut app, |store| store.save_work_items(&[same]).unwrap());
    let keys = vec!["AB-2".into()];
    news(&mut app, SyncEvent::WorkItemsChanged { keys });
    frames(&mut app);
    let same = format!("Was {}", crate::panel::day_text(day(12)));
    assert!(labels(&mut app, &same).is_empty());
    app.click("review-changes");
    frames(&mut app);
    assert!(!labels(&mut app, "Jira already has this").is_empty());
}

#[gpui_kit::test]
fn news_waits_after_a_slow_read(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let plan = plan(&mut app);
    let read = |app: &mut TestApp| app.window(|_, cx| plan.read(cx).opened().unwrap().clone());
    let rest = Duration::from_millis(800);
    let start = |app: &mut TestApp| {
        app.window(|_, cx| plan.update(cx, |plan, cx| plan.rest(rest, cx)));
    };
    let answer = |app: &mut TestApp| {
        let keys = vec!["AB-2".into()];
        news(app, SyncEvent::WorkItemsChanged { keys });
        frames(app);
    };
    start(&mut app);
    let was = read(&mut app);
    answer(&mut app);
    assert!(Arc::ptr_eq(&read(&mut app), &was));
    app.wait(rest * 2);
    frames(&mut app);
    let later = read(&mut app);
    assert!(!Arc::ptr_eq(&later, &was));

    // What someone does here shows at once.
    start(&mut app);
    change(&mut app, 2, due(12));
    let own = read(&mut app);
    assert!(!Arc::ptr_eq(&own, &later));
    app.window(|_, cx| plan.update(cx, |plan, cx| plan.news(cx)));
    frames(&mut app);
    assert!(!Arc::ptr_eq(&read(&mut app), &own));
}

#[gpui_kit::test]
fn a_new_work_item_doesnt_wait(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let new = with(&mut app, |shell, window, cx| {
        let made = shell.add_child(1, Some(named("11", "Story")), "Windows", window, cx);
        made.unwrap().unwrap()
    });
    frames(&mut app);
    app.click("review-changes");
    frames(&mut app);
    app.click("save-to-jira");
    frames(&mut app);
    let plan = plan(&mut app);
    let slow = |app: &mut TestApp| {
        app.window(|_, cx| plan.update(cx, |plan, cx| plan.rest(Duration::from_secs(1), cx)));
    };
    slow(&mut app);
    let real = item(77, TO_DO, below(1, json!({"summary": "Windows"})));
    let keys = store(&mut app, |store| {
        let create = store.edits().unwrap().remove(0);
        store.make_real(create.id, &real).unwrap()
    });
    let key = real.key.clone();
    app.sync_says(SyncEvent::Created {
        was: new,
        id: 77,
        key,
    });
    frames(&mut app);
    // It was read again, without the work item, and that took long too.
    slow(&mut app);
    news(&mut app, SyncEvent::WorkItemsChanged { keys });
    frames(&mut app);
    assert!(!labels(&mut app, "Windows").is_empty());
    // Now that it is here, the plan can rest.
    let rests = |app: &mut TestApp| {
        slow(app);
        app.window(|_, cx| plan.read(cx).resting.is_some())
    };
    assert!(rests(&mut app));

    // Someone can make one that they can't see, so it never comes.
    let key = "AB-78".into();
    app.sync_says(SyncEvent::Created {
        was: 5,
        id: 78,
        key,
    });
    frames(&mut app);
    assert!(!rests(&mut app));
    app.wait(Duration::from_secs(1));
    let keys = vec!["AB-2".into()];
    news(&mut app, SyncEvent::WorkItemsChanged { keys });
    frames(&mut app);
    assert!(rests(&mut app));
}

#[gpui_kit::test]
fn undo(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    change(&mut app, 2, due(12));
    change(&mut app, 3, due(14));
    press(&mut app, "secondary-z");
    frames(&mut app);
    assert_eq!(changed(&mut app), ["2 duedate"]);
    app.click("undo-plan");
    frames(&mut app);
    assert!(steps(&mut app).is_empty());
    assert!(app.window(|window, _| window.find("undo-plan").disabled().unwrap()));
}

/// A start that goes to Jira without its end can be after the end that someone else gave it.
#[gpui_kit::test]
fn dates_go_together(cx: &mut TestAppContext) {
    one_or_both_dates(cx, false);
}

#[gpui_kit::test]
fn both_dates_go_together(cx: &mut TestAppContext) {
    one_or_both_dates(cx, true);
}

/// Someone else changes the due date, or both.
fn one_or_both_dates(cx: &mut TestAppContext, both: bool) {
    let mut app = begin(cx);
    change(&mut app, 3, due(14));
    change(
        &mut app,
        3,
        Change::Field {
            field: START.into(),
            name: "Start date".into(),
            from: Value::Null,
            to: json!(day(12).to_string()),
        },
    );
    let mut theirs = work_of_plan().remove(2);
    theirs.fields["duedate"] = json!(day(9).to_string());
    if both {
        theirs.fields[START] = json!(day(8).to_string());
    }
    theirs.updated = Utc::now() + chrono::TimeDelta::seconds(9);
    store(&mut app, |store| store.save_work_items(&[theirs]).unwrap());
    let keys = vec!["AB-3".into()];
    news(&mut app, SyncEvent::WorkItemsChanged { keys });
    frames(&mut app);
    app.click("review-changes");
    frames(&mut app);
    let is_off = |app: &mut TestApp| {
        app.window(|window, _| window.find("save-to-jira").disabled() == Some(true))
    };
    assert!(is_off(&mut app));
    // The one brings the other, in both directions.
    for (on, off) in [("review-3-0", "review-3-1"), ("review-3-1", "review-3-0")] {
        app.click(on);
        assert!(!is_off(&mut app));
        app.click(off);
        assert!(is_off(&mut app));
    }
    let why = "Goes together with Due date, which changed in Jira";
    assert!(
        both || app.window(|window, _| {
            ["change-3-0", "change-3-1"].iter().any(|id| {
                let line = window.find(*id);
                line.label().is_some_and(|it| it.contains(why))
            })
        })
    );
    if both {
        // Discarding goes the same way.
        app.click("review-3-0");
        app.click("discard-changes");
        frames(&mut app);
        app.click("ok");
        frames(&mut app);
        assert!(steps(&mut app).is_empty());
        return;
    }
    // Both, or none.
    app.click("review-3");
    let says = app.window(|window, _| window.find("what-is-saved").label().unwrap().to_string());
    assert!(says.contains("Changes 1 work item"), "{says}");
    app.click("save-to-jira");
    wait(&mut app);
    assert_eq!(edits(&mut app).len(), 2);
}

#[gpui_kit::test]
fn review_changes(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    change(&mut app, 2, due(12));
    change(&mut app, 3, due(14));
    let kind = json!({"id": EPIC, "name": "Epic"});
    with(&mut app, |shell, window, cx| {
        let fields = |summary: &str| {
            let mut all = Map::new();
            all.insert("summary".into(), json!(summary));
            all
        };
        let id = kind["id"].as_str().unwrap();
        let kind = Some(named(id, "Epic"));
        let made = shell.make("1".into(), kind, fields("Heat pumps"), None, window, cx);
        let epic = made.unwrap().unwrap();
        shell
            .add_child(epic, Some(named("11", "Story")), "Pipes", window, cx)
            .unwrap()
            .unwrap();
    });
    // Someone else changes one in Jira.
    let mut theirs = work_of_plan().remove(2);
    theirs.fields["duedate"] = json!(day(30).to_string());
    theirs.updated = Utc::now() + chrono::TimeDelta::seconds(9);
    store(&mut app, |store| store.save_work_items(&[theirs]).unwrap());
    news(
        &mut app,
        SyncEvent::WorkItemsChanged {
            keys: vec!["AB-3".into()],
        },
    );
    frames(&mut app);
    app.click("review-changes");
    frames(&mut app);
    let now = crate::panel::day_text(day(30));
    let meanwhile = labels(&mut app, "Changed in Jira meanwhile");
    assert!(
        meanwhile[0].contains(&format!("now {now}")),
        "{meanwhile:?}"
    );
    let says = |app: &mut TestApp| {
        app.window(|window, _| window.find("what-is-saved").label().unwrap().to_string())
    };
    // The keyboard is in the filter, and Enter there sends nothing.
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(edits(&mut app).len(), 0);
    // One that is there, and two new ones.
    let text = says(&mut app);
    assert!(text.contains("Changes 1 work item"), "{text}");
    assert!(text.contains("makes 2 work items"), "{text}");
    assert!(text.contains("get an email"), "{text}");

    let steps = steps(&mut app);
    let new: Vec<u64> = steps
        .iter()
        .map(|it| it.item)
        .filter(|it| is_new(*it))
        .collect();
    let of = |item: u64| format!("review-{item}");
    // Without the epic its child can't go, and with the child the epic comes too.
    app.click(of(new[0]));
    assert!(!says(&mut app).contains("makes"));
    app.click(of(*new.last().unwrap()));
    assert!(says(&mut app).contains("makes 2 work items"));
    app.click(of(2));

    // The filter only hides.
    app.click("filter-changes");
    type_text(&mut app, "pipes");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, of(2)));
    assert!(says(&mut app).contains("Makes 2 work items"));

    // The epic only came along with its child, so it stays.
    app.click("discard-changes");
    frames(&mut app);
    assert!(!labels(&mut app, "Discard 1 change?").is_empty());
    app.click("ok");
    frames(&mut app);
    assert_eq!(changed(&mut app), ["2 duedate", "3 duedate", "n new"]);
    assert_eq!(edits(&mut app).len(), 0);
}

#[gpui_kit::test]
fn after_saving(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    change(&mut app, 2, due(12));
    change(&mut app, 3, due(14));
    app.click("review-changes");
    frames(&mut app);
    app.click("save-to-jira");
    frames(&mut app);
    assert!(steps(&mut app).is_empty());
    let waiting = edits(&mut app);
    assert_eq!(waiting.len(), 2);
    // Jira refuses one.
    let refused = waiting.iter().find(|it| it.item == 2).unwrap().id;
    store(&mut app, |store| {
        let reason = "Not a date".into();
        let state = EditState::Refused { reason };
        store.set_edit_state(refused, state, false, None).unwrap();
    });
    news(
        &mut app,
        SyncEvent::WorkItemsChanged {
            keys: vec!["AB-2".into()],
        },
    );
    frames(&mut app);
    let plan = plan(&mut app);
    let end = |app: &mut TestApp, item: u64| {
        app.cx.read(|cx| {
            let opened = plan.read(cx).opened().unwrap().clone();
            opened.spans[&item].end.map(|it| it.0)
        })
    };
    assert_eq!(end(&mut app, 2), Some(day(5)));
    assert_eq!(end(&mut app, 3), Some(day(14)));
}

#[gpui_kit::test]
fn created_while_open(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let new = with(&mut app, |shell, window, cx| {
        let made = shell.add_child(1, Some(named("11", "Story")), "Windows", window, cx);
        made.unwrap().unwrap()
    });
    frames(&mut app);
    // A copy has the same one.
    with(&mut app, |shell, _, cx| {
        let plan = shell.screens.plan().unwrap();
        plan.update(cx, |plan, cx| {
            let copy = |plan: &mut Plan| plan.scenarios.push(plan.scenarios[0].clone());
            plan.set(copy, cx);
        });
    });
    app.click("review-changes");
    frames(&mut app);
    app.click("save-to-jira");
    frames(&mut app);
    assert_eq!(edits(&mut app).len(), 1);
    let real = item(77, TO_DO, below(1, json!({"summary": "Windows"})));
    // The hand is on a bar while the answer comes.
    let at = bounds(&mut app, ("bar", 1usize)).center();
    app.window(|window, cx| window.pointer_down(at, MouseButton::Left, cx));
    let to = at + point(px(60.), px(0.));
    app.window(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
    app.settle();
    is_made(&mut app, new, real);
    let to = at + point(px(120.), px(0.));
    app.window(|window, cx| window.pointer_move(to, Some(MouseButton::Left), cx));
    app.settle();
    app.window(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    app.settle();
    frames(&mut app);
    let text = serde_json::to_string(&stored_plan(&mut app)).unwrap();
    assert!(!text.contains(&new.to_string()), "{text}");
    assert!(rows(&mut app).iter().any(|it| it.trim() == "77"));
    assert!(changed(&mut app).contains(&"2 duedate".into()));
    // Saving the other one makes nothing.
    with(&mut app, |shell, _, cx| {
        let plan = shell.screens.plan().unwrap();
        plan.update(cx, |plan, cx| plan.set(|plan| plan.open = 1, cx));
    });
    frames(&mut app);
    assert!(!changed(&mut app).contains(&"n new".into()));
}

#[gpui_kit::test]
fn scenarios(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    change(&mut app, 2, due(12));
    let choose = |app: &mut TestApp, entry: &str| {
        app.click("scenario");
        frames(app);
        click_label(app, entry);
        frames(app);
    };
    choose(&mut app, "Copy this scenario");
    let plan = stored_plan(&mut app);
    assert_eq!((plan.open, plan.scenarios.len()), (1, 2));
    assert_ne!(plan.scenarios[0].colour, plan.scenarios[1].colour);
    assert_eq!(plan.scenarios[1].steps.len(), 1);
    choose(&mut app, "New empty scenario");
    app.click("scenario");
    frames(&mut app);
    let all = entries(&mut app);
    assert!(all.contains(&"Scenario 1, 1 change".into()), "{all:?}");
    assert!(all.contains(&"Scenario 3, no changes".into()), "{all:?}");
    press(&mut app, "escape");
    choose(&mut app, "Rename");
    press(&mut app, "secondary-a");
    type_text(&mut app, "Fast");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).scenario().name, "Fast");
    // Another name can be undone too, and looking at another scenario is no step.
    choose(&mut app, "Scenario 1, 1 change");
    press(&mut app, "secondary-z");
    frames(&mut app);
    let plan = stored_plan(&mut app);
    assert_eq!((plan.open, &*plan.scenario().name), (2, "Scenario 3"));

    // The place on screen stays.
    app.window(|window, cx| {
        let by = gpui_kit::ScrollDelta::Pixels(point(px(-240.), px(0.)));
        window.scroll("bars", by, cx)
    });
    frames(&mut app);
    let here = bounds(&mut app, "today-line");
    choose(&mut app, "Scenario 1, 1 change");
    assert_eq!(bounds(&mut app, "today-line"), here);

    choose(&mut app, "Delete");
    assert!(!labels(&mut app, "Delete Scenario 1 with 1 change?").is_empty());
    app.click("ok");
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).scenarios.len(), 2);
}

#[gpui_kit::test]
fn warnings(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let start = labels(&mut app, "Ends after its parent").len();
    assert_eq!(start, 0);
    change(&mut app, 2, due(40));
    let on_bar = labels(&mut app, "Ends after its parent");
    assert!(!on_bar.is_empty());
    app.click("warnings");
    frames(&mut app);
    assert!(!labels(&mut app, "AB-2, Fix the roof").is_empty());
    // It is below an epic that is closed.
    let screen = self::plan(&mut app);
    app.window(|_, cx| {
        screen.update(cx, |plan, cx| {
            plan.view.timeline.rows.closed.push("1/".into());
            plan.view_changed(cx);
        });
    });
    frames(&mut app);
    assert!(!rows(&mut app).iter().any(|it| it.trim() == "2"));
    click_label(&mut app, "AB-2, Fix the roof");
    frames(&mut app);
    let row = app
        .cx
        .read(|cx| screen.read(cx).table.read(cx).chosen_row(cx));
    assert_eq!(rows(&mut app)[row.unwrap()].trim(), "2");
    if !is_on_screen(&mut app, "EndsAfterParent") {
        app.click("warnings");
        frames(&mut app);
    }
    app.click("EndsAfterParent");
    frames(&mut app);
    press(&mut app, "escape");
    frames(&mut app);
    let plan = plan(&mut app);
    let wrong = app.cx.read(|cx| plan.read(cx).marks.wrong.get(&2).cloned());
    assert!(!wrong.is_some_and(|it| it.contains("after its parent")));
    app.restart();
    frames(&mut app);
    let plan = self::plan(&mut app);
    let off = app.cx.read(|cx| plan.read(cx).view.warnings_off.clone());
    assert_eq!(off, [WarningKind::EndsAfterParent]);
}

#[gpui_kit::test]
fn number_and_rank(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let words = |app: &mut TestApp, row: usize| {
        app.window(|window, _| window.find(cell_id(row, 1)).label().unwrap().to_string())
    };
    assert!(
        words(&mut app, 0).starts_with("1. "),
        "{}",
        words(&mut app, 0)
    );
    let shown = rows(&mut app);
    let at = |id: &str| shown.iter().position(|it| it.trim() == id).unwrap();
    assert!(at("2") < at("3"));
    with(&mut app, |shell, _, cx| {
        let plan = shell.screens.plan().unwrap();
        plan.update(cx, |plan, cx| plan.rank(3, End::Top, cx));
    });
    frames(&mut app);
    let shown = rows(&mut app);
    let at = |id: &str| shown.iter().position(|it| it.trim() == id).unwrap();
    assert!(at("3") < at("2"), "{shown:?}");
    assert_eq!(changed(&mut app), ["3 rank"]);
    assert_eq!(edits(&mut app).len(), 0);
}

#[gpui_kit::test]
fn plan_settings(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let tall = gpui_kit::size(px(1300.), px(2200.));
    app.cx.simulate_window_resize(app.handle, tall);
    app.settle();
    click_label(&mut app, "More actions for Spring");
    click_label(&mut app, "Plan settings");
    frames(&mut app);
    app.click("version-dates");
    app.click("same-period");
    frames(&mut app);
    let plan = stored_plan(&mut app);
    assert!(plan.dates.versions && plan.same_period);
    app.click("Hours");
    app.click("done-after");
    frames(&mut app);
    click_label(&mut app, "At once");
    frames(&mut app);
    let plan = stored_plan(&mut app);
    assert_eq!(plan.estimate, jirst_core::plan::Estimate::Hours);
    assert_eq!(plan.leave_out.done_after, Some(0));
    app.click("missing");
    type_text(&mut app, "ab-4");
    frames(&mut app);
    assert!(!labels(&mut app, "AB-4 is in the plan").is_empty());
    press(&mut app, "secondary-a");
    type_text(&mut app, "AB-99");
    frames(&mut app);
    assert!(!labels(&mut app, "AB-99 isn't on this computer").is_empty());
    app.click("Work types");
    frames(&mut app);
    type_text(&mut app, "Epic");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).leave_out.work_types, [EPIC]);
}

#[gpui_kit::test]
fn waits_for_jira(cx: &mut TestAppContext) {
    let mut plan = spring();
    plan.sources.push(Source::Board("999".into()));
    let mut app = begin_with(cx, plan, work_of_plan());
    assert!(!labels(&mut app, "is gone, or you can't see it").is_empty());
    click_label(&mut app, "Remove from the plan");
    frames(&mut app);
    let left = stored_plan(&mut app).sources;
    assert_eq!(left, [Source::Board("10".into())]);
    // One that is known, without its settings.
    store(&mut app, |store| {
        let mut boards = store.references(RefKind::Board).unwrap();
        boards.push(crate::testing::board(
            "20",
            "Beta board",
            Some(1),
            "software",
        ));
        store.replace_references(RefKind::Board, &boards).unwrap();
        let more = |plan: &mut Plan| plan.sources.push(Source::Board("20".into()));
        store.change_plan(ID, more).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    frames(&mut app);
    assert!(!labels(&mut app, "Waiting for Jira to answer The board Beta board").is_empty());
    let failed = SyncEvent::BoardFailed {
        id: "20".into(),
        reason: "It is broken.".into(),
    };
    news(&mut app, failed);
    frames(&mut app);
    assert!(!labels(&mut app, "It is broken.").is_empty());
}

#[gpui_kit::test]
fn duplicate_archive_delete(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let choose = |app: &mut TestApp, entry: &str| {
        app.click(format!("more-plan-{ID}"));
        frames(app);
        click_label(app, entry);
        frames(app);
    };
    let views = |app: &mut TestApp, id: &str| {
        let setting = format!("app.views.plan.{id}");
        store(app, |store| store.setting(&setting).unwrap())
    };
    let setting = format!("app.views.plan.{ID}");
    // A view can be about a new work item, which has another id in the copy.
    let was = jirst_core::edits::new_id();
    let new = jirst_core::edits::NewItem {
        space: json!({"id": "1", "key": "AB"}),
        work_type: json!({"id": "10", "name": "Task"}),
        fields: json!({"summary": "New"}).as_object().unwrap().clone(),
        status: status(TO_DO),
        chosen: false,
    };
    let step = jirst_core::edits::Step {
        item: was,
        change: Change::Create(new),
        after: Vec::new(),
    };
    store(&mut app, |store| {
        let add = |plan: &mut Plan| super::scenarios::scenario_of(plan).add(step).unwrap();
        store.change_plan(ID, add).unwrap();
    });
    let view = json!([{"of": was}]).to_string();
    store(&mut app, |store| {
        store.set_setting(&setting, &view).unwrap()
    });
    choose(&mut app, "Duplicate");
    let all = store(&mut app, |store| store.plans().unwrap());
    let (copy, plan) = all.into_iter().find(|(id, _)| id != ID).unwrap();
    let new = plan.unwrap().scenario().steps[0].item;
    assert_ne!(new, was);
    let view = json!([{"of": new}]).to_string();
    assert_eq!(views(&mut app, &copy), Some(view));
    open(&mut app, Screen::Plans);
    assert!(!labels(&mut app, "Copy of Spring").is_empty());
    choose(&mut app, "Archive");
    assert!(has_label(&mut app, "Archived"));
    assert!(matches!(
        stored_plan(&mut app).state,
        PlanState::Archived(_)
    ));
    choose(&mut app, "Restore");
    assert_eq!(stored_plan(&mut app).state, PlanState::Active);
    choose(&mut app, "Move to trash");
    let until = (Utc::now() + chrono::TimeDelta::days(60)).with_timezone(&chrono::Local);
    let until = crate::panel::day_text(until.date_naive());
    assert!(!labels(&mut app, &format!("Goes for good on {until}")).is_empty());
    choose(&mut app, "Delete now");
    assert!(app.window(|window, _| window.find("save-name").disabled().unwrap()));
    type_text(&mut app, "Spring");
    app.click("save-name");
    frames(&mut app);
    let left = store(&mut app, |store| store.plans().unwrap().len());
    assert_eq!(left, 1);
}

#[gpui_kit::test]
fn an_archived_plan_closes(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    app.click(format!("more-plan-{ID}"));
    frames(&mut app);
    click_label(&mut app, "Archive");
    frames(&mut app);
    let here = with(&mut app, |shell, _, _| shell.screens.here.clone().unwrap());
    assert_eq!(here.screen, Screen::Plans);
    press(&mut app, "alt-left");
    frames(&mut app);
    let here = with(&mut app, |shell, _, _| shell.screens.here.clone().unwrap());
    assert_ne!(here.screen, Screen::Plan { id: ID.into() });
}

#[gpui_kit::test]
fn damaged_plan(cx: &mut TestAppContext) {
    let mut app = with_dates(cx, settings("10"), work_of_plan(), |store| {
        store.set_setting("app.plan.bad", "{\"half").unwrap();
    });
    open(&mut app, Screen::Plans);
    assert!(!labels(&mut app, "Can't be read").is_empty());
    assert!(is_on_screen(&mut app, "save-bad"));
    assert!(!is_on_screen(&mut app, "open-plan-bad"));
    let has_it = with(&mut app, |shell, _, _| shell.has_plan("bad"));
    assert!(!has_it);
    app.click("save-bad");
    frames(&mut app);
    click_label(&mut app, "Choose where");
    let path = app.dir.path().join("saved.txt");
    let to = path.clone();
    app.cx
        .simulate_new_path_selection(move |_| Some(to.clone()));
    app.settle();
    // The file is written on another thread.
    app.cx.executor().allow_parking();
    app.settle();
    assert_eq!(std::fs::read_to_string(path).unwrap(), "{\"half");
    let text = store(&mut app, |store| store.setting("app.plan.bad").unwrap());
    assert_eq!(text.as_deref(), Some("{\"half"));
}

#[gpui_kit::test]
fn sign_out(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    app.shell()
        .update(app.cx, |_, cx| cx.emit(crate::shell::ShellEvent::SignOut));
    app.settle();
    frames(&mut app);
    assert!(has_label(&mut app, "Save Spring to a file"));
}

/// What someone typed in the plan is still in the plan after Jirst closes, and not in Jira.
#[gpui_kit::test]
fn closing_keeps_it_in_the_plan(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    click_cell(&mut app, 1, 1, Modifiers::none());
    press(&mut app, "secondary-a");
    type_text(&mut app, "Zoo");
    app.restart();
    frames(&mut app);
    assert_eq!(changed(&mut app), ["2 summary"]);
    assert_eq!(edits(&mut app).len(), 0);
}

#[gpui_kit::test]
fn ten_thousand(cx: &mut TestAppContext) {
    let items = (100..10_099).map(|id| item(id, TO_DO, dates(0, 3, json!({}))));
    let mut all: Vec<WorkItem> = items.collect();
    all.push(epic(1, "Roof works"));
    let mut app = begin_with(cx, spring(), all);
    assert_eq!(rows(&mut app).len(), 10_001);
    let _ = menu_rows(&mut app);
}

/// A new epic takes what is below it along, and that is said first. A plan that changed meanwhile
/// keeps everything.
#[gpui_kit::test]
fn discard_says_what_goes(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    change(&mut app, 2, due(12));
    with(&mut app, |shell, window, cx| {
        let mut fields = Map::new();
        fields.insert("summary".into(), json!("Heat pumps"));
        let made = shell.make(
            "1".into(),
            Some(named(EPIC, "Epic")),
            fields,
            None,
            window,
            cx,
        );
        let epic = made.unwrap().unwrap();
        for name in ["Pipes", "Valves"] {
            let made = shell.add_child(epic, Some(named("11", "Story")), name, window, cx);
            made.unwrap().unwrap();
        }
        // The review doesn't choose it by itself, because the plan doesn't have it.
        shell.leave_out(vec![2], cx);
    });
    frames(&mut app);
    let epic = steps(&mut app)
        .iter()
        .map(|it| it.item)
        .find(|it| is_new(*it));
    let epic = format!("review-{}", epic.unwrap());
    app.click("review-changes");
    frames(&mut app);
    assert!(!labels(&mut app, "You took this work item out of the plan").is_empty());
    let says = labels(&mut app, "in Jira. People can get an email");
    assert!(says[0].starts_with("Makes 3 work items"), "{says:?}");

    // Without all three, only the epic.
    app.click(epic.clone());
    app.click(epic);
    app.click("discard-changes");
    frames(&mut app);
    let title = "Discard 1 change, with 2 that can't stay without it?";
    assert!(!labels(&mut app, title).is_empty());
    with(&mut app, |shell, _, cx| {
        let step = PlanStep {
            item: 4,
            change: due(3),
            after: Vec::new(),
        };
        shell.steps_to(ID, vec![step], cx).unwrap();
    });
    app.click("ok");
    frames(&mut app);
    assert!(!labels(&mut app, "The plan changed in the meantime").is_empty());
    assert_eq!(steps(&mut app).len(), 5);
    app.click("cancel");
    frames(&mut app);

    app.click("review-changes");
    frames(&mut app);
    app.click("discard-changes");
    frames(&mut app);
    app.click("ok");
    frames(&mut app);
    assert_eq!(changed(&mut app), ["2 duedate"]);
}

/// What someone types goes where they typed it, also when the other one is on the screen by then.
#[gpui_kit::test]
fn typed_before_leaving(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    // In the panel, which is always about Jira.
    let summary = field("summary", "Summary", true, jirst_core::ask::FieldKind::Text);
    let fake = Fake {
        edit_form: Some(vec![summary]).into(),
        ..Fake::default()
    };
    let fake = connect(&mut app, fake);
    with(&mut app, |shell, window, cx| {
        shell.panel.update(cx, |it, _| it.questions = Some(fake));
        shell.open_outside(2, window, cx);
    });
    // The panel asks what can change when someone stays.
    app.wait(std::time::Duration::from_secs(1));
    frames(&mut app);
    app.click("change-summary");
    wait(&mut app);
    type_text(&mut app, " and the gutter");
    with(&mut app, |shell, window, cx| shell.close_panel(window, cx));
    frames(&mut app);
    assert!(with(&mut app, |shell, _, _| shell.in_plan()));
    assert_eq!(changed(&mut app), Vec::<String>::new());
    assert_eq!(edits(&mut app).len(), 1);

    // In a cell of the plan, and then in one of a list. A cell stays open until someone is back.
    click_cell(&mut app, 1, 1, Modifiers::none());
    press(&mut app, "secondary-a");
    type_text(&mut app, "Zoo");
    open(&mut app, Screen::AllWork);
    wait(&mut app);
    click_cell(&mut app, 0, 3, Modifiers::none());
    assert!(is_on_screen(&mut app, "editing"));
    press(&mut app, "secondary-a");
    type_text(&mut app, "Barn");
    go(&mut app);
    wait(&mut app);
    app.restart();
    frames(&mut app);
    assert_eq!(changed(&mut app), ["2 summary"]);
    let all = edits(&mut app).into_iter().map(|it| match it.change {
        Change::Field { to, .. } => to,
        change => panic!("{change:?}"),
    });
    let all: Vec<Value> = all.collect();
    assert_eq!(all, ["Fix the roof and the gutter", "Barn"]);
}

/// Nothing starts until the plan is saved, and that shows each change first.
#[gpui_kit::test]
fn several_to_an_agent_only_ask_outside(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    crate::edit::tests::know_robin(&mut app);
    let step = |item| jirst_core::edits::Step {
        item,
        change: Change::Assignee {
            from: None,
            to: Some(crate::edit::tests::robin()),
        },
        after: Vec::new(),
    };
    let asks = |app: &mut TestApp| {
        with(app, |shell, _, cx| {
            shell.asks_about_agents(&[step(1), step(2)], cx).is_some()
        })
    };
    open(&mut app, Screen::AllWork);
    assert!(asks(&mut app));
    go(&mut app);
    assert!(!asks(&mut app));
}

/// Jira can answer what someone did elsewhere when a plan is open already.
#[gpui_kit::test]
fn late_answers_stay_outside(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    let done = |id: &str, has_form| jirst_core::edits::Transition {
        id: id.into(),
        name: "Finish".into(),
        to: status(crate::board::tests::DONE),
        has_form,
        looped: false,
    };
    let fake = Fake {
        moves: Some(vec![done("7", true)]).into(),
        form: Some(Vec::new()).into(),
        ..Fake::default()
    };
    connect(&mut app, fake);
    store(&mut app, |store| {
        store.save_transitions(2, "0", &[done("7", false)]).unwrap();
    });
    open(&mut app, Screen::AllWork);

    // The last sub-task of 2 is done, which asks about 2.
    with(&mut app, |shell, window, cx| {
        shell.move_to(5, done("7", false), None, window, cx);
        shell.go(Screen::Plan { id: ID.into() }, window, cx);
    });
    wait(&mut app);
    assert!(with(&mut app, |shell, _, _| shell.in_plan()));
    assert_eq!(labels(&mut app, "All sub-tasks of AB-2 are done").len(), 1);
    click_label(&mut app, "Move to Done");
    wait(&mut app);
    let moved = |app: &mut TestApp| edits(app).iter().map(|it| it.item).collect::<Vec<_>>();
    assert_eq!(moved(&mut app), [5, 2]);

    // Jirst has to ask where 4 can go, and then what goes along.
    open(&mut app, Screen::AllWork);
    with(&mut app, |shell, window, cx| {
        let dropped = jirst_core::backlog::Dropped {
            to_status: vec![(4, vec!["2".into()])],
            ..Default::default()
        };
        shell.plan_items(dropped, "Done".into(), window, cx);
        shell.go(Screen::Plan { id: ID.into() }, window, cx);
    });
    wait(&mut app);
    app.click("send-form");
    wait(&mut app);
    assert_eq!(moved(&mut app), [5, 2, 4]);

    // The way back of something that was done in Jira.
    with(&mut app, |shell, _, cx| {
        let undo = |shell: &mut Shell, cx: &mut Context<Shell>| {
            shell.edit(3, due(9), cx);
        };
        shell.say_with_undo("undo-it", "Done".into(), undo, cx);
    });
    // It slides in.
    frames(&mut app);
    app.wait(std::time::Duration::from_secs(1));
    frames(&mut app);
    app.click("undo-it");
    frames(&mut app);
    assert_eq!(moved(&mut app), [5, 2, 4, 3]);
    assert_eq!(changed(&mut app), Vec::<String>::new());
    assert!(with(&mut app, |shell, _, _| shell.in_plan()));
}

/// The panel over a plan is about Jira, also after a look at Confluence.
#[gpui_kit::test]
fn outside_a_plan_and_back(cx: &mut TestAppContext) {
    let mut app = begin(cx);
    store(&mut app, |store| {
        store.set_setting("site.confluence", "true").unwrap()
    });
    app.sync_says(jirst_core::sync::SyncEvent::ReferencesChanged);
    with(&mut app, |shell, window, cx| {
        shell.open_outside(2, window, cx)
    });
    frames(&mut app);
    for _ in 0..2 {
        press(&mut app, "secondary-alt-j");
    }
    frames(&mut app);
    let (open, in_plan) = with(&mut app, |shell, _, cx| {
        (shell.panel.read(cx).item(), shell.in_plan())
    });
    assert_eq!((open, in_plan), (Some(2), false));
    change(&mut app, 2, due(3));
    assert_eq!(changed(&mut app), Vec::<String>::new());
    assert_eq!(edits(&mut app).len(), 1);
}
