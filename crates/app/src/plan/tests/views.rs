//! Looking at a plan in several ways, changing several work items, and files.

use jirst_core::{
    plan::{ByDependency, DateTo, PlanFilter, PlanTeam, Style},
    query::Choice,
    timeline::{BarColour, Zoom},
};

use super::*;
use crate::{
    plan::views::{INCOMING, OUTGOING},
    space::list::tests::timeline::{SPRINT, field_of, scrum, sprint},
};

const TEAM_FIELD: &str = "customfield_700";
const BOARD: &str = "The board Alpha board";

/// 2 blocks 3 and has a version, labels and a sprint. 3 is of a team in Jira.
fn work() -> Vec<WorkItem> {
    let mut items = work_of_plan();
    let link = |id: &str, name: &str, key: &str, side: &str| {
        json!([{"id": id, "type": {"id": "20", "name": name, "inward": "is blocked by",
            "outward": "blocks"}, side: {"id": key.trim_start_matches("AB-"), "key": key}}])
    };
    items[1].fields["issuelinks"] = link("90", "Blocks", "AB-3", "outwardIssue");
    items[2].fields["issuelinks"] = link("90", "Blocks", "AB-2", "inwardIssue");
    items[1].fields["labels"] = json!(["ui", "web"]);
    items[3].fields["labels"] = json!(["web"]);
    items[1].fields["fixVersions"] = json!([{"id": "70", "name": "1.0"}]);
    items[1].fields[SPRINT] =
        json!([{"id": 32, "name": "Sprint 32", "state": "future", "boardId": 10}]);
    items[3].fields[SPRINT] = items[1].fields[SPRINT].clone();
    items[2].fields[TEAM_FIELD] = json!({"id": "t1", "name": "Tigers"});
    items
}

fn teams() -> Vec<PlanTeam> {
    vec![PlanTeam {
        id: "plan:crew".into(),
        name: "Crew".into(),
        people: Vec::new(),
        style: Style::Weeks,
        source: None,
        weeks: 2,
        capacity: 30.,
        other: Default::default(),
    }]
}

/// The same plan with more in it. 2 is of a team of the plan.
fn start(cx: &mut TestAppContext) -> TestApp<'_> {
    start_with(cx, work())
}

fn start_with(cx: &mut TestAppContext, items: Vec<WorkItem>) -> TestApp<'_> {
    let mut plan = spring();
    plan.teams = teams();
    plan.scenarios[0].teams.insert(2, "plan:crew".into());
    let mut app = with_dates(cx, scrum(), items, move |store| {
        store.add_plan(&plan).unwrap();
        let mut fields = store.references(RefKind::Field).unwrap();
        fields.push(field_of(TEAM_FIELD, "Squad", "atlassian-team"));
        store.replace_references(RefKind::Field, &fields).unwrap();
        let blocks = Reference {
            kind: RefKind::LinkType,
            id: "20".into(),
            name: "Blocks".into(),
            json: json!({"id": "20", "name": "Blocks", "inward": "is blocked by",
                "outward": "blocks"}),
        };
        store
            .replace_references(RefKind::LinkType, &[blocks])
            .unwrap();
        let sprints = [sprint(31, "active", -7, 6), sprint(32, "future", 7, 20)];
        store.replace_references(RefKind::Sprint, &sprints).unwrap();
    });
    connect(&mut app, Fake::default());
    go(&mut app);
    app
}

/// Someone wants to see something else.
fn look(app: &mut TestApp, change: impl FnOnce(&mut PlanView)) {
    let plan = plan(app);
    app.window(|window, cx| {
        plan.update(cx, |plan, cx| {
            change(&mut plan.view);
            plan.show_view(plan.view.clone(), window, cx);
        });
    });
    frames(app);
}

fn view(app: &mut TestApp) -> PlanView {
    let plan = plan(app);
    app.cx.read(|cx| plan.read(cx).view.clone())
}

/// What a column of the plan says about a work item.
fn text(app: &mut TestApp, item: u64, column: &str) -> String {
    let plan = plan(app);
    let text = app.cx.read(|cx| plan.read(cx).marks.text(item, column));
    text.unwrap_or_default().into()
}

fn columns(app: &mut TestApp) -> Vec<String> {
    let plan = plan(app);
    app.cx.read(|cx| {
        let table = plan.read(cx).table.read(cx);
        table.fields(cx).iter().map(|it| it.id.clone()).collect()
    })
}

/// The groups with how many are in each.
fn groups(app: &mut TestApp, field: &str) -> Vec<String> {
    let field = field.to_string();
    look(app, |view| view.timeline.rows.group = Some(field));
    let plan = plan(app);
    app.cx.read(|cx| {
        let rows = plan.read(cx).shown.iter().filter_map(|row| match row {
            Row::Group { name, count, .. } => Some(format!("{name} {count}")),
            _ => None,
        });
        rows.collect()
    })
}

/// The numbers of the work items, from the first row.
fn items(app: &mut TestApp) -> Vec<u64> {
    let rows = rows(app).into_iter();
    rows.filter_map(|it| it.trim().parse().ok()).collect()
}

fn several(app: &mut TestApp, items: &[u64], name: &str) {
    let items = items.to_vec();
    with(app, |shell, window, cx| {
        let all = shell.actions_of_several(&items, cx);
        let names: Vec<_> = all.iter().map(|it| it.name).collect();
        let entry = all.into_iter().find(|it| it.name == name);
        let act = entry.unwrap_or_else(|| panic!("{name}: {names:?}"));
        act.several.unwrap()(shell, items, window, cx);
    });
    frames(app);
}

#[gpui_kit::test]
fn list_and_timeline(cx: &mut TestAppContext) {
    let mut app = start(cx);
    assert!(is_on_screen(&mut app, "bars"));
    let before = rows(&mut app);
    assert_eq!(columns(&mut app)[1..], ["status"]);
    app.click("show-as-List");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "bars"));
    assert_eq!(rows(&mut app), before);
    let of_list = columns(&mut app);
    assert_eq!(of_list[1..], ["status", "assignee", INCOMING, OUTGOING]);
    assert_eq!(text(&mut app, 3, INCOMING), "AB-2");
    assert_eq!(text(&mut app, 2, OUTGOING), "AB-3");
    assert!(!labels(&mut app, "Incoming dependencies").is_empty());
    assert!(has_label(&mut app, "AB-2"));
    // Nobody types in those.
    click_cell(&mut app, 1, 5, Modifiers::none());
    press(&mut app, "enter");
    assert!(!is_on_screen(&mut app, "editing"));

    // The filter and order are of both.
    app.click("plan-search");
    type_text(&mut app, "roof");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(items(&mut app), [1, 2]);
    app.click("show-as-Bars");
    frames(&mut app);
    assert_eq!(items(&mut app), [1, 2]);
    assert_eq!(columns(&mut app)[1..], ["status"]);
    app.click("show-as-List");
    app.restart();
    go(&mut app);
    assert!(!is_on_screen(&mut app, "bars"));
    assert_eq!(items(&mut app), [1, 2]);
}

#[gpui_kit::test]
fn four_views(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let choose = |app: &mut TestApp, name: &str| {
        app.click("views");
        frames(app);
        app.click(SharedString::from(format!("built-in-{name}")));
        frames(app);
        assert!(has_label(app, &format!("Saved views: {name}")), "{name}");
        view(app)
    };
    look(&mut app, |view| {
        let labels = vec!["labels:urgent".to_string()];
        view.groups.insert("Front end".into(), labels);
        view.program.hides_unplanned = true;
    });
    let basic = choose(&mut app, "Basic");
    assert!(basic.program.hides_unplanned, "a view is of the timeline");
    assert!(basic.groups.contains_key("Front end"), "names stay");
    assert_eq!(basic.timeline.colour, BarColour::Status);
    assert_eq!(columns(&mut app)[1..], [START, "duedate", "status"]);

    let linked = choose(&mut app, "Dependencies");
    assert_eq!(linked.narrow.dependencies, Some(ByDependency::Any));
    assert_eq!(items(&mut app), [1, 2, 3]);
    assert!(columns(&mut app).contains(&INCOMING.to_string()));

    choose(&mut app, "Top level");
    assert!(!items(&mut app).contains(&5), "a sub-task is below stories");
    assert_eq!(groups(&mut app, "project").len(), 1);

    let capacity = choose(&mut app, "Sprint capacity");
    assert!(capacity.capacity);
    assert_eq!(items(&mut app), [2, 4]);

    // Next to your own.
    look(&mut app, |view| view.narrow.warnings = true);
    assert!(has_label(&mut app, "Saved views: Sprint capacity, changed"));
    app.click("views");
    frames(&mut app);
    // Nobody can change that of Jirst.
    assert!(!is_on_screen(&mut app, "save-changes"));
    app.click("new-view");
    type_text(&mut app, "Mine");
    press(&mut app, "enter");
    press(&mut app, "escape");
    frames(&mut app);
    assert!(has_label(&mut app, "Saved views: Mine"));
    app.restart();
    go(&mut app);
    assert!(has_label(&mut app, "Saved views: Mine"));
}

#[gpui_kit::test]
fn group_and_colour(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let team = groups(&mut app, TEAM);
    // The sub-task goes with its story.
    assert_eq!(team, ["Crew 2", "Tigers 1", "No team 3"]);
    let sprints = groups(&mut app, SPRINT);
    assert_eq!(
        sprints,
        ["Sprint 32, Crew 2", "Sprint 32, no team 1", "None 3"]
    );
    assert_eq!(groups(&mut app, "fixVersions"), ["1.0 1", "None 5"]);
    assert_eq!(groups(&mut app, "assignee"), ["Kim 1", "Unassigned 5"]);
    assert_eq!(groups(&mut app, "issuetype").len(), 3);
    assert_eq!(groups(&mut app, "project").len(), 1);
    let all = groups(&mut app, "labels");
    assert_eq!(all, ["ui 1", "web 2", "No label 4"]);

    // Two labels under one name.
    app.click("name-groups");
    frames(&mut app);
    type_text(&mut app, "Front");
    app.click("save-groups");
    let missing = "Choose at least one for every group";
    assert!(has_label(&mut app, missing));
    click_label(&mut app, "ui");
    click_label(&mut app, "web");
    app.click("save-groups");
    frames(&mut app);
    let all = groups(&mut app, "labels");
    assert_eq!(all, ["Front 2", "No label 4"]);

    // The number in front stays that of the whole order.
    let screen = plan(&mut app);
    let places = app.cx.read(|cx| screen.read(cx).marks.places.clone());
    assert_eq!((places[&1], places.len()), (1, 6));

    // The menu has them by name.
    app.click("plan-group");
    frames(&mut app);
    type_text(&mut app, "Team");
    press(&mut app, "enter");
    frames(&mut app);
    let group = view(&mut app).timeline.rows.group;
    assert_eq!(group.as_deref(), Some(TEAM));
    assert!(has_label(&mut app, "Group: Team"));

    // Bars of one team have one colour, and those of another a different one.
    let fill = |app: &mut TestApp, item| {
        app.cx
            .read(|cx| screen.read(cx).chart.read(cx).fill_of(item, cx))
            .unwrap()
    };
    for field in [TEAM, "project", "issuetype", "priority", "assignee"] {
        let by = BarColour::Field(field.into(), Default::default());
        look(&mut app, |view| view.timeline.colour = by);
        let (two, five) = (fill(&mut app, 2), fill(&mut app, 5));
        match field {
            TEAM => {
                assert_eq!(two, five);
                assert_ne!(two, fill(&mut app, 3));
                assert_ne!(two, fill(&mut app, 4));
            }
            "project" => assert_eq!(two, fill(&mut app, 4)),
            "assignee" => assert_ne!(two, fill(&mut app, 4)),
            _ => {}
        }
    }
    app.click("timeline-settings");
    frames(&mut app);
    click_label(&mut app, "Colour of the bars");
    frames(&mut app);
    let all = entries(&mut app);
    for name in ["Epic colour", "Status", "Team"] {
        assert!(all.contains(&name.to_string()), "{name}: {all:?}");
    }
    // The field with that team would be a second one.
    assert!(!all.contains(&"Squad".to_string()));
}

#[gpui_kit::test]
fn filters(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let screen = plan(&mut app);
    let known = |app: &mut TestApp| {
        app.cx.read(|cx| {
            let opened = screen.read(cx).opened().unwrap().clone();
            let sums = opened.estimates.clone();
            (opened.spans.clone(), sums, opened.warnings.clone())
        })
    };
    let before = known(&mut app);
    let none = PlanFilter::default;
    let by = |app: &mut TestApp, filter: PlanFilter| {
        look(app, |view| view.narrow = filter);
        items(app)
    };
    let levels = PlanFilter {
        levels: vec![1],
        ..none()
    };
    assert_eq!(by(&mut app, levels), [1, 6]);
    let version = PlanFilter {
        versions: vec!["70".into()],
        ..none()
    };
    // Its parent stays, muted.
    assert_eq!(by(&mut app, version), [1, 2]);
    assert!(has_label(&mut app, "1 of 6 work items"));
    let team = PlanFilter {
        teams: vec!["plan:crew".into()],
        ..none()
    };
    assert_eq!(by(&mut app, team), [1, 2, 5]);
    let future = PlanFilter {
        future_sprints: true,
        ..none()
    };
    assert_eq!(by(&mut app, future), [1, 2, 5, 4]);
    let of = |it| PlanFilter {
        dependencies: Some(it),
        ..none()
    };
    assert_eq!(by(&mut app, of(ByDependency::Of(3))), [1, 2, 3]);
    assert_eq!(by(&mut app, of(ByDependency::Of(4))), [4]);
    let days = PlanFilter {
        dates: Some((day(8), day(9))),
        ..none()
    };
    assert_eq!(by(&mut app, days), [1, 3]);

    // With the whole hierarchy, what is below a match shows too.
    let version = PlanFilter {
        versions: vec!["70".into()],
        ..none()
    };
    look(&mut app, |view| view.full_hierarchy = true);
    assert_eq!(by(&mut app, version), [1, 2, 5]);
    look(&mut app, |view| view.full_hierarchy = false);

    // Together with those of a list.
    let kim = Choice {
        name: "Kim".into(),
        ids: vec!["kim".into()],
    };
    let kim = FieldFilter {
        field: "assignee".into(),
        test: Test::Any(vec![Some(kim)]),
    };
    look(&mut app, |view| {
        view.narrow = PlanFilter::default();
        view.timeline.filter.fields.push(kim);
    });
    assert_eq!(items(&mut app), [1, 2]);
    app.click("clear-all");
    frames(&mut app);
    assert_eq!(items(&mut app).len(), 6);

    // From the menu.
    app.click("plan-filter");
    frames(&mut app);
    // It stays open for the next choice.
    click_label(&mut app, "1.0");
    frames(&mut app);
    click_label(&mut app, "No version");
    frames(&mut app);
    assert_eq!(view(&mut app).narrow.versions, ["70", ""]);
    click_label(&mut app, "No version, chosen");
    frames(&mut app);
    // One way to look at dependencies takes the place of the other.
    type_text(&mut app, "dependency");
    frames(&mut app);
    click_label(&mut app, "With a dependency");
    frames(&mut app);
    click_label(&mut app, "With a late dependency");
    frames(&mut app);
    let now = view(&mut app).narrow;
    assert_eq!(now.dependencies, Some(ByDependency::Late));
    assert_eq!(now.versions, ["70"]);
    click_label(&mut app, "With a late dependency, chosen");
    frames(&mut app);
    // With the keyboard, by name.
    press(&mut app, "secondary-a");
    type_text(&mut app, "crew");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(view(&mut app).narrow.teams, ["plan:crew"]);
    press(&mut app, "escape");
    frames(&mut app);
    assert!(has_label(&mut app, "In the plan: 2"));
    // What is gone has its own heading, and "Only these" can come back.
    look(&mut app, |view| {
        view.narrow = PlanFilter {
            versions: vec!["99".into()],
            only: vec![1, 3],
            ..PlanFilter::default()
        };
    });
    app.click("plan-filter");
    frames(&mut app);
    type_text(&mut app, "gone");
    frames(&mut app);
    click_label(&mut app, "Gone (99), chosen");
    frames(&mut app);
    press(&mut app, "secondary-a");
    type_text(&mut app, "only");
    frames(&mut app);
    click_label(&mut app, "Only these 2, chosen");
    frames(&mut app);
    assert_eq!(view(&mut app).narrow, PlanFilter::default());
    click_label(&mut app, "Only these 2");
    frames(&mut app);
    assert_eq!(view(&mut app).narrow.only, [1, 3]);
    press(&mut app, "escape");
    frames(&mut app);
    look(&mut app, |view| view.narrow = PlanFilter::default());
    app.click("plan-filter");
    frames(&mut app);
    app.click("plan-dates");
    frames(&mut app);
    // Without dates, the keyboard is back on the button.
    press(&mut app, "escape");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "set-period"));
    press(&mut app, "enter");
    frames(&mut app);
    app.click("plan-dates");
    frames(&mut app);
    app.click("set-period");
    frames(&mut app);
    assert!(view(&mut app).narrow.dates.is_some());

    // Nothing is left.
    look(&mut app, |view| {
        view.timeline.filter.text = "nothing like it".into()
    });
    assert!(has_label(&mut app, "No work items match"));
    app.click("clear-filters");
    frames(&mut app);
    assert_eq!(view(&mut app).narrow, PlanFilter::default());
    // Looking at it changed no date and no sum.
    assert_eq!(known(&mut app), before);
    assert!(steps(&mut app).is_empty());
}

#[gpui_kit::test]
fn full_screen(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let around = |app: &mut TestApp| ["boards", "search"].map(|id| is_on_screen(app, id));
    app.click("full-screen");
    frames(&mut app);
    assert_eq!(around(&mut app), [false, false]);
    assert!(is_on_screen(&mut app, "bars"));
    // The other parts of the plan are still there.
    click_label(&mut app, "Program board");
    frames(&mut app);
    assert_eq!(around(&mut app), [false, false]);
    press(&mut app, "escape");
    frames(&mut app);
    assert_eq!(around(&mut app), [true, true]);

    // A page without this gives everything back.
    app.click("full-screen");
    open(&mut app, Screen::Plans);
    frames(&mut app);
    assert_eq!(around(&mut app), [true, true]);
}

#[gpui_kit::test]
fn from_the_palette(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let names = |app: &mut TestApp| {
        let all = with(app, |shell, _, _| shell.other_plans());
        all.into_iter()
            .map(|it| it.0.to_string())
            .collect::<Vec<_>>()
    };
    // It is open already.
    assert!(names(&mut app).is_empty());
    open(&mut app, Screen::Plans);
    frames(&mut app);
    assert_eq!(names(&mut app), ["Go to Spring"]);
    press(&mut app, "secondary-k");
    type_text(&mut app, "spring");
    press(&mut app, "enter");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "bars"));
}

#[gpui_kit::test]
fn settings_without_bars(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let settings = |app: &mut TestApp| {
        app.click("timeline-settings");
        frames(app);
        let all = entries(app);
        press(app, "escape");
        frames(app);
        all
    };
    let of_bars = ["Sprints", "Releases", "Colour of the bars"].map(String::from);
    let all = settings(&mut app);
    assert!(of_bars.iter().all(|it| all.contains(it)), "{all:?}");
    app.click("show-as-List");
    frames(&mut app);
    let all = settings(&mut app);
    assert!(!of_bars.iter().any(|it| all.contains(it)), "{all:?}");
    for name in ["Show inline hierarchy", "Progress"] {
        assert!(all.contains(&name.to_string()), "{name}: {all:?}");
    }
}

#[gpui_kit::test]
fn progress_columns(cx: &mut TestAppContext) {
    let mut app = start(cx);
    app.click("plan-columns");
    frames(&mut app);
    type_text(&mut app, "Progress by");
    press(&mut app, "enter");
    let added = view(&mut app).timeline.columns;
    assert_eq!(added.last().unwrap().field, "plan:progress_estimate");
    look(&mut app, |view| {
        // There is room for every column.
        view.list = true;
        view.list_columns = added;
        view.list_columns.push(Column {
            field: "plan:progress".into(),
            width: None,
        })
    });
    // Of 2, 3 and 5. Only 3 is done.
    assert_eq!(text(&mut app, 1, "plan:progress"), "1 of 3");
    assert!(has_label(&mut app, "1 of 3"));
    let of_estimate = text(&mut app, 1, "plan:progress_estimate");
    assert_eq!(of_estimate, "2 without an estimate");
    // Nothing is below it.
    assert_eq!(text(&mut app, 4, "plan:progress"), "");
    // A filter leaves the numbers alone.
    look(&mut app, |view| {
        view.narrow.versions = vec!["70".into()];
    });
    assert_eq!(text(&mut app, 1, "plan:progress"), "1 of 3");
}

#[gpui_kit::test]
fn several_at_once(cx: &mut TestAppContext) {
    let mut app = start(cx);
    // Dates, with the dialog.
    several(&mut app, &[2, 3], "Set dates");
    assert!(has_label(&mut app, "Set dates of 2 work items"));
    // The keyboard starts at the first choice.
    press(&mut app, "tab");
    press(&mut app, "enter");
    frames(&mut app);
    app.click("End date Set");
    frames(&mut app);
    type_text(&mut app, "soon");
    app.click("set-dates");
    assert!(is_on_screen(&mut app, "dates-problem"));
    let style = crate::fields::DateStyle::of_system();
    press(&mut app, "secondary-a");
    type_text(&mut app, &style.write(day(30)));
    press(&mut app, "enter");
    frames(&mut app);
    let mut now = changed(&mut app);
    now.sort();
    let start = |id: u64| format!("{id} {START}");
    let due = |id: u64| format!("{id} duedate");
    assert_eq!(now, [start(2), due(2), start(3), due(3)]);
    // One step to undo.
    press(&mut app, "secondary-z");
    frames(&mut app);
    assert!(changed(&mut app).is_empty());

    // From what is below it, and nothing for one without that.
    let screen = plan(&mut app);
    screen.update(&mut *app.cx, |plan, cx| {
        let done = plan.set_dates_of(&[1, 4], (DateTo::Children, DateTo::Keep), cx);
        assert!(done.is_ok());
    });
    frames(&mut app);
    assert_eq!(changed(&mut app), [start(1)]);
    assert!(said(&mut app).contains("nothing below it has a date"));

    several(&mut app, &[2, 4], "Change team");
    click_label(&mut app, "Crew");
    frames(&mut app);
    let teams = stored_plan(&mut app).scenario().teams.clone();
    assert_eq!(teams.len(), 2);

    several(&mut app, &[2, 4, 1], "Change sprint");
    click_label(&mut app, "Sprint 31");
    frames(&mut app);
    let now = changed(&mut app);
    let in_sprint = |id: u64| format!("{id} {SPRINT}");
    assert!(now.contains(&in_sprint(2)) && now.contains(&in_sprint(4)));
    assert!(!now.contains(&in_sprint(1)), "an epic has no sprint");

    several(&mut app, &[2, 4], "Change parent");
    type_text(&mut app, "Garden");
    wait(&mut app);
    press(&mut app, "enter");
    frames(&mut app);
    let now = changed(&mut app);
    for what in ["2 parent", "4 parent"] {
        assert!(now.contains(&what.to_string()), "{now:?}");
    }
    several(&mut app, &[1, 4], "Change parent");
    assert!(said(&mut app).contains("same level"));

    // They keep their order at the end.
    several(&mut app, &[1], "Move to bottom");
    let shown = items(&mut app);
    assert_eq!(shown[0], 6, "{shown:?}");

    several(&mut app, &[2, 4], "Remove from plan");
    let left = stored_plan(&mut app).leave_out.items;
    assert!(left.contains(&2) && left.contains(&4));
    let all = with(&mut app, |shell, _, cx| {
        shell.actions_of_several(&[3, 6], cx)
    });
    let names: Vec<_> = all.iter().map(|it| it.name).collect();
    for name in ["Change status", "Assign to", "Edit fields"] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
    assert_eq!(edits(&mut app).len(), 0);
}

#[gpui_kit::test]
fn file(cx: &mut TestAppContext) {
    let mut app = start(cx);
    change(&mut app, 2, due(9));
    let id = SharedString::from(format!("more-plan-{ID}"));
    app.click(id);
    frames(&mut app);
    click_label(&mut app, "Save to a file");
    frames(&mut app);
    assert!(app.window(|window, _| {
        let mut all = window.elements().into_iter();
        all.any(|it| {
            it.description()
                .is_some_and(|it| it.contains("isn't encrypted"))
        })
    }));
    click_label(&mut app, "Choose where");
    let path = app.dir.path().join("spring.jirst-plan");
    let to = path.clone();
    app.cx
        .simulate_new_path_selection(move |_| Some(to.clone()));
    app.settle();
    // The file is written on another thread.
    app.cx.executor().allow_parking();
    app.settle();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("Spring"));

    open(&mut app, Screen::Plans);
    frames(&mut app);
    app.click("open-plan-file");
    let from = path.clone();
    app.cx
        .simulate_path_prompt_response(move |_| Some(vec![from.clone()]));
    app.settle();
    frames(&mut app);
    assert!(has_label(&mut app, "Name: Spring"));
    assert!(has_label(&mut app, &format!("Sources: {BOARD}")));
    let counts = labels(&mut app, "Changes that aren't in Jira");
    assert!(counts[0].contains("2 changes"), "{counts:?}");
    let count = |app: &mut TestApp| store(app, |store| store.plans().unwrap().len());
    // Nothing is there before someone wants it.
    assert_eq!(count(&mut app), 1);
    app.click("take-plan");
    frames(&mut app);
    assert_eq!(count(&mut app), 2);
    let screen = plan(&mut app);
    assert_ne!(app.cx.read(|cx| screen.read(cx).id.clone()), ID);

    // One that isn't a plan.
    std::fs::write(&path, "{}").unwrap();
    open(&mut app, Screen::Plans);
    app.click("open-plan-file");
    app.cx
        .simulate_path_prompt_response(move |_| Some(vec![path.clone()]));
    app.settle();
    assert_eq!(count(&mut app), 2);
    assert!(!is_on_screen(&mut app, "take-plan"));
}

#[gpui_kit::test]
fn csv_and_picture(cx: &mut TestAppContext) {
    let mut items = work();
    items[3].fields["summary"] = json!("=1+1");
    let mut app = start_with(cx, items);
    change(&mut app, 2, due(9));
    look(&mut app, |view| {
        view.list = true;
        let column = |field: &str| Column {
            field: field.into(),
            width: None,
        };
        view.list_columns = ["duedate", OUTGOING, TEAM_FIELD].map(column).to_vec();
        view.narrow.levels = vec![0];
    });
    app.click("export");
    frames(&mut app);
    let all = entries(&mut app);
    assert!(!all.contains(&"Picture of the timeline".to_string()));
    click_label(&mut app, crate::all_work::export::THESE);
    let path = app.dir.path().join("rows");
    let to = path.clone();
    app.cx
        .simulate_new_path_selection(move |_| Some(to.clone()));
    app.settle();
    app.cx.executor().allow_parking();
    app.settle();
    let text = std::fs::read_to_string(path.with_extension("csv")).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let heading = "Key,Work type,Summary,Due date,Outgoing dependencies,Squad";
    assert_eq!(lines[0].trim_start_matches('\u{feff}').trim(), heading);
    // 1 is on the screen for those below it.
    assert_eq!(lines.len(), 5, "{text}");
    let roof = lines.iter().find(|it| it.starts_with("AB-2")).unwrap();
    // As the scenario has it.
    assert!(roof.contains(&day(9).to_string()), "{roof}");
    assert!(roof.trim_end().ends_with("AB-3,Crew"), "{roof}");
    assert!(text.contains("'=1+1"), "{text}");

    look(&mut app, |view| view.list = false);
    app.click("export");
    frames(&mut app);
    click_label(&mut app, "Picture of the timeline");
    frames(&mut app);
    let screen = plan(&mut app);
    let named = app.cx.read(|cx| screen.read(cx).picture_name());
    assert_eq!(named, "Spring, Scenario 1");
}

#[gpui_kit::test]
fn shortcuts(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let screen = plan(&mut app);
    let zoom = |app: &mut TestApp| view(app).timeline.zoom;
    for (key, to) in [
        ("w", Zoom::Weeks),
        ("q", Zoom::Quarters),
        ("y", Zoom::Years),
        ("m", Zoom::Months),
    ] {
        press(&mut app, key);
        frames(&mut app);
        assert_eq!(zoom(&mut app), to, "{key}");
    }
    press(&mut app, "x");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "show-period"));
    press(&mut app, "escape");
    press(&mut app, "a");
    frames(&mut app);
    type_text(&mut app, "Priority");
    press(&mut app, "enter");
    frames(&mut app);
    assert!(columns(&mut app).contains(&"priority".to_string()));
    app.window(|window, cx| assert!(window.focused(cx).is_some()));
    press(&mut app, "secondary-f");
    frames(&mut app);
    type_text(&mut app, "roof");
    press(&mut app, "enter");
    frames(&mut app);
    let typed = app.cx.read(|cx| screen.read(cx).words.read(cx).value());
    assert_eq!(typed, "roof");
    assert_eq!(items(&mut app), [1, 2]);
    with(&mut app, |shell, window, cx| {
        shell.focus.clone().focus(window, cx)
    });
    press(&mut app, "r");
    frames(&mut app);
    let title = labels(&mut app, "Review changes");
    assert!(title.len() > 1, "{title:?}");
    app.window(|window, cx| window.close_all_dialogs(cx));
    frames(&mut app);
    // The rows alone have no days.
    app.click("show-as-List");
    with(&mut app, |shell, window, cx| {
        shell.focus.clone().focus(window, cx)
    });
    press(&mut app, "y");
    assert_eq!(zoom(&mut app), Zoom::Months);
}
