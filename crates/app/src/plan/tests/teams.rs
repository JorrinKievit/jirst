//! Teams, how full they are, and the schedule.

use jirst_core::plan::{Estimate, PlanTeam, Style};

use super::*;

const TEAM: &str = "customfield_9";

fn team(id: &str, name: &str) -> PlanTeam {
    PlanTeam {
        id: id.into(),
        name: name.into(),
        people: Vec::new(),
        style: Style::Sprints,
        source: Some(Source::Board("10".into())),
        weeks: 2,
        capacity: 4.,
        other: BTreeMap::new(),
    }
}

/// In hours, with 8 of them in a sprint of two weeks.
fn hours(teams: Vec<PlanTeam>) -> Plan {
    Plan {
        estimate: Estimate::Hours,
        teams,
        ..spring()
    }
}

fn estimated(mut item: WorkItem, hours: u64) -> WorkItem {
    item.fields["timeoriginalestimate"] = json!(hours * 3600);
    item
}

fn of_team(mut item: WorkItem, id: &str, name: &str) -> WorkItem {
    item.fields[TEAM] = json!({"id": id, "name": name});
    item
}

fn in_sprint(mut item: WorkItem, id: u64) -> WorkItem {
    let state = if id == 31 { "active" } else { "future" };
    let name = format!("Sprint {id}");
    item.fields[SPRINT] = json!([{"id": id, "name": name, "state": state, "boardId": 10}]);
    item
}

/// Sprint 31 is active, 32 and 33 follow. Work item 4 has 6 hours in 32 and 7 has 5 without a
/// sprint. 2 is due in the active one.
fn work_with_sprints() -> Vec<WorkItem> {
    let mut items = work_of_plan();
    items[3] = in_sprint(of_team(estimated(items[3].clone(), 6), "crew", "Crew"), 32);
    let seven = item(7, TO_DO, dates(8, 12, json!({"summary": "Wire it"})));
    items.push(of_team(estimated(seven, 5), "crew", "Crew"));
    items
}

fn start(cx: &mut TestAppContext, plan: Plan, items: Vec<WorkItem>) -> TestApp<'_> {
    let mut app = with_dates(cx, settings("10"), items, move |store| {
        let mut fields = store.references(RefKind::Field).unwrap();
        let mut field = field_of(
            TEAM,
            "Team",
            "com.atlassian.jira.plugin.system.customfieldtypes:atlassian-team",
        );
        field.json["schema"]["type"] = json!("team");
        fields.push(field);
        let estimate = field_of("timeoriginalestimate", "Original estimate", "");
        fields.push(estimate);
        store.replace_references(RefKind::Field, &fields).unwrap();
        let sprints = [
            sprint(31, "active", -7, 6),
            sprint(32, "future", 7, 20),
            sprint(33, "future", 21, 34),
        ];
        store.replace_references(RefKind::Sprint, &sprints).unwrap();
        store.add_plan(&plan).unwrap();
    });
    let kim = Person {
        id: "kim".into(),
        name: "Kim".into(),
        email: None,
    };
    let fake = Fake {
        people: vec![kim].into(),
        ..Fake::default()
    };
    connect(&mut app, fake);
    go(&mut app);
    app
}

fn show_capacity(app: &mut TestApp) {
    app.click("timeline-settings");
    frames(app);
    click_label(app, "Capacity");
    frames(app);
}

fn go_to_teams(app: &mut TestApp) {
    click_label(app, "Teams");
    frames(app);
}

fn has(app: &mut TestApp, part: &str) -> bool {
    !labels(app, part).is_empty()
}

fn replace(app: &mut TestApp, id: &'static str, text: &str) {
    app.click(id);
    press(app, "secondary-a");
    type_text(app, text);
}

fn ask_for_schedule(app: &mut TestApp) {
    app.click("schedule");
    frames(app);
    app.click("start-schedule");
    wait(app);
}

#[gpui_kit::test]
fn teams(cx: &mut TestAppContext) {
    let mut app = start(cx, hours(Vec::new()), work_with_sprints());
    go_to_teams(&mut app);
    // One that work items have.
    app.click("add-team");
    frames(&mut app);
    click_label(&mut app, "Crew");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "team-name"));
    replace(&mut app, "capacity", "lots");
    app.click("save-team");
    frames(&mut app);
    assert!(has_label(&mut app, "Enter a number, such as 30"));
    replace(&mut app, "capacity", "12,5");
    app.click("team-people");
    wait(&mut app);
    type_text(&mut app, "Kim");
    wait(&mut app);
    press(&mut app, "enter");
    press(&mut app, "escape");
    frames(&mut app);
    app.click("save-team");
    frames(&mut app);
    let crew = stored_plan(&mut app).teams.remove(0);
    assert_eq!(
        (&*crew.id, &*crew.name, crew.capacity),
        ("crew", "Crew", 12.5)
    );
    assert_eq!(crew.people.len(), 1);
    // The only board of the plan.
    assert_eq!(crew.source, Some(Source::Board("10".into())));

    // One for this plan only needs a name.
    app.click("add-team");
    frames(&mut app);
    click_label(&mut app, "A team for this plan only…");
    frames(&mut app);
    app.click("save-team");
    frames(&mut app);
    assert!(has_label(&mut app, "Fill this in"));
    replace(&mut app, "team-name", "Hire two");
    app.click("by-week");
    app.click("save-team");
    frames(&mut app);
    let own = stored_plan(&mut app).teams.remove(1);
    assert!(own.id.starts_with("plan:"));
    assert_eq!((&*own.name, own.style), ("Hire two", Style::Weeks));
    assert!(has(&mut app, "Hire two. Works by the week"));

    app.click("remove-crew");
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).teams.len(), 1);
    app.click("undo-plan");
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).teams.len(), 2);
    assert_eq!(edits(&mut app).len(), 0);
}

#[gpui_kit::test]
fn a_week_has_no_points(cx: &mut TestAppContext) {
    let mut plan = hours(vec![team("crew", "Crew")]);
    plan.estimate = Estimate::Points;
    let mut app = start(cx, plan, work_with_sprints());
    go_to_teams(&mut app);
    app.click("edit-crew");
    frames(&mut app);
    assert!(app.window(|window, _| window.find("by-week").disabled().unwrap()));
}

#[gpui_kit::test]
fn team_from_outside(cx: &mut TestAppContext) {
    let plan = hours(vec![team("plan:x", "Hire two")]);
    let mut app = start(cx, plan, work_with_sprints());
    // Its card says so too.
    with(&mut app, |shell, window, cx| shell.open_item(4, window, cx));
    frames(&mut app);
    assert!(has(&mut app, "Crew is a team that isn't in this plan"));
    press(&mut app, "escape");
    go_to_teams(&mut app);
    assert!(has_label(&mut app, "Crew, 2 work items. Not in this plan"));
    app.click("add-crew");
    frames(&mut app);
    app.click("save-team");
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).teams[1].id, "crew");
    assert!(!has(&mut app, "Not in this plan"));
}

#[gpui_kit::test]
fn team_of_the_plan_only(cx: &mut TestAppContext) {
    let plan = hours(vec![team("plan:x", "Hire two"), team("crew", "Crew")]);
    let mut app = start(cx, plan, work_with_sprints());
    menu(&mut app, 2);
    click_label(&mut app, "Change team");
    frames(&mut app);
    click_label(&mut app, "Hire two");
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).scenario().teams[&2], "plan:x");
    with(&mut app, |shell, window, cx| shell.open_item(2, window, cx));
    frames(&mut app);
    assert!(has(&mut app, "Team in this plan: Hire two"));
    change(&mut app, 3, due(14));
    app.click("review-changes");
    frames(&mut app);
    app.click("review-3-0");
    frames(&mut app);
    assert!(has(&mut app, "Jira doesn't have this team"));
    assert!(app.window(|window, _| window.find("save-to-jira").disabled().unwrap()));
    assert!(has_label(&mut app, "Create Hire two in browser"));
    click_label(&mut app, "Use another team than Hire two");
    frames(&mut app);
    // Only those that Jira has.
    assert_eq!(entries(&mut app), ["Crew"]);
    click_label(&mut app, "Crew");
    frames(&mut app);
    assert!(stored_plan(&mut app).scenario().teams.is_empty());
    let mut now = changed(&mut app);
    now.sort();
    assert_eq!(now, [format!("2 {TEAM}"), "3 duedate".into()]);
    let disabled = app.window(|window, _| window.find("save-to-jira").disabled());
    assert_ne!(disabled, Some(true));
    assert_eq!(edits(&mut app).len(), 0);
    // What someone didn't want to save still isn't chosen.
    app.click("save-to-jira");
    frames(&mut app);
    let saved = edits(&mut app);
    assert_eq!(saved.iter().map(|it| it.item).collect::<Vec<_>>(), [2]);
}

#[gpui_kit::test]
fn teams_with_the_same_name(cx: &mut TestAppContext) {
    let own = [team("plan:x", "Hire two"), team("plan:y", "Hire two")];
    let mut plan = hours([&own[..], &[team("crew", "Crew")]].concat());
    // The last one is gone.
    for (item, team) in [(2, "plan:x"), (3, "plan:y"), (4, "plan:x"), (99, "plan:x")] {
        plan.scenarios[0].teams.insert(item, team.into());
    }
    let mut app = start(cx, plan, work_with_sprints());
    app.click("review-changes");
    frames(&mut app);
    app.click("use-team-2");
    frames(&mut app);
    click_label(&mut app, "Crew");
    frames(&mut app);
    let left = stored_plan(&mut app).scenario().teams.clone();
    let left: Vec<_> = left.into_iter().collect();
    assert_eq!(left, [(3, "plan:y".into()), (99, "plan:x".into())]);
}

#[gpui_kit::test]
fn source_of_a_team(cx: &mut TestAppContext) {
    let mut gone = team("crew", "Crew");
    gone.source = Some(Source::Board("999".into()));
    let mut app = start(cx, hours(vec![gone]), work_with_sprints());
    assert!(has(&mut app, "is gone, or you can't see it"));
    click_label(&mut app, "Remove from the plan");
    frames(&mut app);
    let plan = stored_plan(&mut app);
    assert_eq!(
        (plan.teams[0].source.as_ref(), plan.sources.len()),
        (None, 1)
    );
    assert!(!has(&mut app, "is gone, or you can't see it"));
}

#[gpui_kit::test]
fn capacity_on_the_timeline(cx: &mut TestAppContext) {
    let mut weekly = team("plan:x", "Hire two");
    weekly.style = Style::Weeks;
    let plan = hours(vec![team("crew", "Crew"), weekly]);
    let mut app = start(cx, plan, work_with_sprints());
    assert!(!is_on_screen(&mut app, "capacity"));
    show_capacity(&mut app);
    // 6 of the sprint and 5 of the work that only has dates in it.
    let full = "Crew, Sprint 32: 11 of 8, 3 too many hours";
    assert!(
        has_label(&mut app, full),
        "{:?}",
        labels(&mut app, "Crew, ")
    );
    assert!(has(&mut app, "Crew, Sprint 33: 0 of 8 hours"));
    assert!(has(&mut app, "Hire two, "));
    // It moves along when the plan changes.
    with(&mut app, |shell, _, cx| {
        let plan = shell.screens.plan().unwrap();
        plan.update(cx, |plan, cx| {
            let change = plan.give_team(&[7], None, cx);
            plan.change(change, cx);
        });
    });
    frames(&mut app);
    assert!(has_label(&mut app, "Crew, Sprint 32: 6 of 8 hours"));
    app.restart();
    frames(&mut app);
    assert!(is_on_screen(&mut app, "capacity"));
}

/// Jirst's own view for it: a lane for each team in a sprint, with how full they are below that.
#[gpui_kit::test]
fn capacity_by_sprint(cx: &mut TestAppContext) {
    let mut items = work_with_sprints();
    let other = estimated(item(8, TO_DO, json!({"summary": "Tiles"})), 3);
    items.push(in_sprint(of_team(other, "roof", "Roofers"), 32));
    let teams = vec![team("crew", "Crew"), team("roof", "Roofers")];
    let mut app = start(cx, hours(teams), items);
    app.click("views");
    frames(&mut app);
    app.click("built-in-Sprint capacity");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "capacity"));
    with(&mut app, |shell, _, cx| {
        let plan = shell.screens.plan().unwrap();
        plan.update(cx, |plan, cx| {
            plan.view.timeline.rows.group = Some(SPRINT.into());
            plan.view_changed(cx);
        });
    });
    frames(&mut app);
    let plan = plan(&mut app);
    let lanes = app.cx.read(|cx| {
        let rows = plan.read(cx).shown.iter().filter_map(|row| match row {
            Row::Group { name, .. } => Some(name.to_string()),
            _ => None,
        });
        rows.collect::<Vec<_>>()
    });
    assert_eq!(lanes, ["Sprint 32, Crew", "Sprint 32, Roofers"]);
    assert!(is_on_screen(&mut app, "capacity"));
    assert!(has(&mut app, "Roofers, Sprint 32: 3 of 8 hours"));
}

/// Someone who opens a sprint on the calendar sees how full it is.
#[gpui_kit::test]
fn capacity_on_the_calendar(cx: &mut TestAppContext) {
    let teams = vec![team("crew", "Crew"), team("roof", "Roofers")];
    let mut app = start(cx, hours(teams), work_with_sprints());
    app.click("tab-calendar");
    frames(&mut app);
    with(&mut app, |shell, window, cx| {
        let calendar = shell.calendar(cx).unwrap();
        calendar.update(cx, |it, cx| it.look_at_sprint(32, window, cx));
    });
    frames(&mut app);
    // The strip counts work item 7 there too, because of its dates.
    let said = labels(&mut app, "Capacity of ");
    let expected = [
        "Capacity of Crew in hours: 11 of 8, 3 too many",
        "Capacity of Roofers in hours: 0 of 8",
    ];
    assert_eq!(said, expected);
}

#[gpui_kit::test]
fn a_period(cx: &mut TestAppContext) {
    let mut items = work_with_sprints();
    items.push(in_sprint(
        of_team(item(8, TO_DO, json!({"summary": "Guess"})), "crew", "Crew"),
        32,
    ));
    let mut app = start(cx, hours(vec![team("crew", "Crew")]), items);
    show_capacity(&mut app);
    click_label(&mut app, "Crew, Sprint 32: 11 of 8, 3 too many hours");
    frames(&mut app);
    for part in [
        "11 of 8 hours planned, 3 too many",
        "0 hours done",
        "To do: 3",
    ] {
        assert!(has(&mut app, part), "{part}");
    }
    // These open the work.
    assert!(is_on_screen(&mut app, "no-sprint-7"));
    assert!(is_on_screen(&mut app, "no-estimate-8"));
    replace(&mut app, "period-capacity", "20");
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).teams[0].other["sprint:32"], 20.);
    let now = "Crew, Sprint 32: 11 of 20 hours";
    assert!(has_label(&mut app, now));
    click_label(&mut app, now);
    frames(&mut app);
    app.click("usual-capacity");
    frames(&mut app);
    assert!(stored_plan(&mut app).teams[0].other.is_empty());
    click_label(&mut app, "Crew, Sprint 32: 11 of 8, 3 too many hours");
    frames(&mut app);
    app.click("no-sprint-7");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "plan-card"));
}

#[gpui_kit::test]
fn sprint_from_outside(cx: &mut TestAppContext) {
    let mut items = work_with_sprints();
    items[3].fields[SPRINT] = json!([{"id": 40, "name": "Sprint 40", "state": "future"}]);
    let plan = hours(vec![team("crew", "Crew")]);
    let mut app = start(cx, plan, items);
    store(&mut app, |store| {
        let mut all = store.references(RefKind::Sprint).unwrap();
        let mut other = sprint(40, "future", 7, 20);
        other.json["originBoardId"] = json!(99);
        other.json["boardId"] = json!(99);
        all.push(other);
        store.replace_references(RefKind::Sprint, &all).unwrap();
    });
    app.restart();
    frames(&mut app);
    with(&mut app, |shell, window, cx| shell.open_item(4, window, cx));
    frames(&mut app);
    assert!(has(
        &mut app,
        "Sprint 40 is a sprint of a board that isn't in this plan"
    ));
    show_capacity(&mut app);
    assert!(!has(&mut app, "Crew, Sprint 40"));
    app.click("sprint-40");
    frames(&mut app);
    let plan = self::plan(&mut app);
    let outside = app.cx.read(|cx| {
        let plan = plan.read(cx);
        let names = plan.area.read(cx).names().unwrap();
        plan.sprints_outside(&names.sprints())
    });
    assert_eq!(outside, HashSet::from([40]));
}

#[gpui_kit::test]
fn no_board_no_sprints(cx: &mut TestAppContext) {
    let mut crew = team("crew", "Crew");
    crew.source = Some(Source::Space("1".into()));
    let mut app = start(cx, hours(vec![crew]), work_with_sprints());
    go_to_teams(&mut app);
    assert!(has(
        &mut app,
        "Its source isn't a board, so it has no sprints from Jira"
    ));
    app.click("edit-crew");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "no-sprints"));
}

#[gpui_kit::test]
fn schedules(cx: &mut TestAppContext) {
    let mut items = work_with_sprints();
    // Without a team that is in the plan.
    items.push(of_team(
        estimated(item(9, TO_DO, json!({"summary": "Paint"})), 2),
        "other",
        "Others",
    ));
    let mut app = start(cx, hours(vec![team("crew", "Crew")]), items);
    let before = stored_plan(&mut app);
    ask_for_schedule(&mut app);
    let bar = labels(&mut app, "got no place");
    assert!(bar[0].contains("change"), "{bar:?}");
    // Nothing is in the plan yet, and the old place shows.
    assert!(stored_plan(&mut app) == before);
    assert!(is_on_screen(&mut app, ("before", 7u64)));
    app.click("schedule-details");
    frames(&mut app);
    assert!(has(&mut app, "AB-7 Wire it"));
    assert!(has(&mut app, "→"));
    assert!(has(&mut app, "It has no team that is in this plan"));
    app.click("close-schedule");
    frames(&mut app);
    app.click("stop-schedule");
    frames(&mut app);
    assert!(stored_plan(&mut app) == before);
    assert!(!is_on_screen(&mut app, "schedule-bar"));

    ask_for_schedule(&mut app);
    app.click("accept-schedule");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "schedule-bar"));
    assert!(!steps(&mut app).is_empty());
    // One step to undo.
    app.click("undo-plan");
    frames(&mut app);
    assert!(stored_plan(&mut app) == before);
    assert_eq!(edits(&mut app).len(), 0);
}

#[gpui_kit::test]
fn schedule_a_choice(cx: &mut TestAppContext) {
    let mut app = start(cx, hours(vec![team("crew", "Crew")]), work_with_sprints());
    let screen = plan(&mut app);
    let row = rows(&mut app)
        .iter()
        .position(|it| it.trim() == "7")
        .unwrap();
    app.window(|_, cx| {
        let table = screen.read(cx).table.clone();
        table.update(cx, |table, cx| {
            let id = table.id_at(row, cx).unwrap();
            table.tick(id, false, cx);
        });
    });
    frames(&mut app);
    app.click("schedule");
    frames(&mut app);
    assert!(has_label(&mut app, "1 selected work item"));
    app.click("start-schedule");
    wait(&mut app);
    app.click("accept-schedule");
    frames(&mut app);
    let items: HashSet<u64> = steps(&mut app).iter().map(|it| it.item).collect();
    assert_eq!(items, HashSet::from([7]));
}

#[gpui_kit::test]
fn schedule_without_teams(cx: &mut TestAppContext) {
    let mut app = start(cx, hours(Vec::new()), work_with_sprints());
    app.click("schedule");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "no-teams"));
    app.click("go-to-teams");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "teams"));
}

#[gpui_kit::test]
fn while_it_works(cx: &mut TestAppContext) {
    let mut app = start(cx, hours(vec![team("crew", "Crew")]), work_with_sprints());
    let screen = plan(&mut app);
    let is_working = |app: &mut TestApp| {
        app.cx.read(|cx| {
            let scheduling = screen.read(cx).scheduling.as_ref();
            scheduling.map(|it| it.is_working())
        })
    };
    // Stopped before it is ready.
    let begin = |app: &mut TestApp| {
        app.window(|_, cx| {
            screen.update(cx, |plan, cx| {
                let always = jirst_core::plan::Overwrite::Always;
                let allowed = jirst_core::plan::Allowed {
                    sprint: always,
                    team: always,
                    version: always,
                };
                plan.start_schedule(allowed, None, cx);
            });
        });
    };
    begin(&mut app);
    assert_eq!(is_working(&mut app), Some(true));
    app.window(|_, cx| screen.update(cx, |plan, cx| plan.stop_schedule(cx)));
    wait(&mut app);
    assert_eq!(is_working(&mut app), None);

    // A change while the result is there starts it again, about the plan with that change.
    begin(&mut app);
    wait(&mut app);
    assert_eq!(is_working(&mut app), Some(false));
    let count = |app: &mut TestApp| {
        app.window(|window, _| window.find("schedule-bar").label().unwrap().to_string())
    };
    let first = count(&mut app);
    app.window(|_, cx| {
        screen.update(cx, |plan, cx| {
            plan.set(|plan| plan.leave_out.items.push(7), cx);
            assert!(plan.scheduling.as_ref().unwrap().is_working());
        });
    });
    wait(&mut app);
    assert_eq!(is_working(&mut app), Some(false));
    assert_ne!(count(&mut app), first);
}

#[gpui_kit::test]
fn a_period_with_the_keyboard(cx: &mut TestAppContext) {
    let teams = vec![team("crew", "Crew"), team("plan:x", "Hire two")];
    let mut app = start(cx, hours(teams), work_with_sprints());
    show_capacity(&mut app);
    let full = "Crew, Sprint 32: 11 of 8, 3 too many hours";
    // Escape forgets what someone typed.
    click_label(&mut app, full);
    frames(&mut app);
    replace(&mut app, "period-capacity", "20");
    press(&mut app, "escape");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "period-details"));
    assert!(stored_plan(&mut app).teams[0].other.is_empty());
    // A click next to it doesn't, and says it when that is no number.
    click_label(&mut app, full);
    frames(&mut app);
    replace(&mut app, "period-capacity", "abc");
    app.click("plan-tools");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "period-details"));
    replace(&mut app, "period-capacity", "20");
    app.click("plan-tools");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "period-details"));
    assert_eq!(stored_plan(&mut app).teams[0].other["sprint:32"], 20.);
    // One tab stop, and the arrow keys go through it.
    with(&mut app, |shell, window, cx| {
        let plan = shell.screens.plan().unwrap().read(cx);
        let strip = plan.capacity.clone().unwrap();
        strip.update(cx, |strip, cx| strip.take_focus(window, cx));
    });
    frames(&mut app);
    let here = |app: &mut TestApp, wanted: &str| {
        let now = with(app, |shell, window, cx| {
            let strip = shell.screens.plan().unwrap().read(cx).capacity.clone();
            strip.unwrap().read(cx).has_keyboard(window)
        });
        assert_eq!(now.as_deref(), Some(wanted));
    };
    here(&mut app, "crew sprint:32");
    press(&mut app, "right");
    frames(&mut app);
    here(&mut app, "crew sprint:33");
    press(&mut app, "down");
    frames(&mut app);
    here(&mut app, "plan:x sprint:33");
    press(&mut app, "enter");
    frames(&mut app);
    let shown = labels(&mut app, "Sprint 33");
    assert!(has_label(&mut app, "Hire two, Sprint 33"), "{shown:?}");
}
