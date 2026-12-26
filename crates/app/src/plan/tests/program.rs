use jirst_core::{
    board::{BoardKind, BoardSettings},
    model::{RefKind, Reference},
    plan::{Estimate, ProgramBoard},
};

use super::*;
use crate::space::list::tests::timeline::{SPRINT, field_of};

const TEAM: &str = "customfield_9";

fn team(id: &str, name: &str, style: &str, board: Value) -> plan::PlanTeam {
    let team = json!({"id": id, "name": name, "people": [], "style": style, "source": board,
        "weeks": 2, "capacity": 5.0, "other": {}});
    serde_json::from_value(team).unwrap()
}

/// The first column has today in it.
fn quarter() -> ProgramBoard {
    ProgramBoard::new("Quarter".into(), day(-3))
}

/// With "Harbour", which has sprints 31 and 32, and "Crew", which works by the week.
fn planned(boards: Vec<ProgramBoard>) -> Plan {
    let board = json!({"Board": "10"});
    Plan {
        teams: vec![
            team("harbour", "Harbour", "Sprints", board),
            team("plan:crew", "Crew", "Weeks", Value::Null),
        ],
        boards,
        ..spring()
    }
}

fn sprint(id: u64, state: &str, first: i64, last: i64) -> Reference {
    let name = format!("Sprint {id}");
    let at = |by: i64| format!("{}T10:00:00.000Z", day(by));
    Reference {
        kind: RefKind::Sprint,
        id: id.to_string(),
        name: name.clone(),
        json: json!({"id": id, "name": name, "state": state, "startDate": at(first),
            "endDate": at(last), "originBoardId": 10, "boardId": 10}),
    }
}

/// Epic 1 ends in the second column. Story 2 ends in the first and blocks 4, which has no dates.
/// Story 3 is done, and epic 6 has no dates.
fn work() -> Vec<WorkItem> {
    let mut items = work_of_plan();
    let harbour = json!({"id": "harbour", "name": "Harbour"});
    for at in [1, 3] {
        items[at].fields[TEAM] = harbour.clone();
    }
    let link = |side: &str, other: u64| {
        json!([{"id": "900", "type": {"id": "20", "name": "Blocks", "inward": "is blocked by",
            "outward": "blocks"}, side: {"id": other.to_string(), "key": format!("AB-{other}"),
            "fields": {"summary": "x"}}}])
    };
    items[1].fields["timeoriginalestimate"] = json!(12 * 3600);
    items[1].fields["issuelinks"] = link("outwardIssue", 4);
    items[3].fields["issuelinks"] = link("inwardIssue", 2);
    items
}

fn begin_board(cx: &mut TestAppContext, plan: Plan) -> TestApp<'_> {
    let settings = BoardSettings {
        kind: BoardKind::Scrum,
        ..settings("10")
    };
    let mut app = with_dates(cx, settings, work(), move |store| {
        let mut fields = store.references(RefKind::Field).unwrap();
        let custom = "com.atlassian.jira.plugin.system.customfieldtypes:atlassian-team";
        fields.push(field_of(TEAM, "Team", custom));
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
        let sprints = [sprint(31, "active", -3, 11), sprint(32, "future", 11, 25)];
        store.replace_references(RefKind::Sprint, &sprints).unwrap();
        store.add_plan(&plan).unwrap();
    });
    connect(&mut app, Fake::default());
    go(&mut app);
    click_label(&mut app, "Program board");
    frames(&mut app);
    app
}

/// Clicks the last one with this label: what lies on top, or the card that is furthest.
fn click_last(app: &mut TestApp, label: &str) {
    app.window(|window, cx| {
        let mut all = window.elements().into_iter();
        let last = all.rfind(|it| it.label().is_some_and(|it| *it == *label));
        let last = last.unwrap_or_else(|| panic!("no {label}"));
        let at = last.bounds().center();
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
    app.settle();
    frames(app);
}

fn put_menu(app: &mut TestApp, item: u64, entry: &str) {
    with(app, |shell, window, cx| {
        shell.open_card_menu(item, window, cx)
    });
    frames(app);
    click_last(app, entry);
}

fn span(day: NaiveDate) -> String {
    let last = day + chrono::TimeDelta::days(13);
    format!("{} – {}", day.format("%-d %b"), last.format("%-d %b"))
}

fn column(at: i64) -> String {
    span(day(-3 + at * 14))
}

/// Where the card of a work item is.
fn middle(app: &mut TestApp, item: u64) -> gpui_kit::Point<gpui_kit::Pixels> {
    bounds(app, format!("card-AB-{item}").leak() as &'static str).center()
}

/// Drags a card to the middle of a column in a lane.
fn drag(app: &mut TestApp, item: u64, label: &str) {
    let from = middle(app, item);
    let to = app.window(|window, _| {
        let mut all = window.elements().into_iter();
        let it = all.find(|it| it.label().is_some_and(|it| *it == *label));
        it.unwrap_or_else(|| panic!("no {label}")).bounds().center()
    });
    app.window(|window, cx| window.pointer_down(from, MouseButton::Left, cx));
    app.settle();
    for at in [from + point(px(8.), px(8.)), to, to] {
        app.window(|window, cx| window.pointer_move(at, Some(MouseButton::Left), cx));
        app.settle();
        frames(app);
    }
}

fn let_go(app: &mut TestApp) {
    app.window(|window, cx| {
        let at = window.mouse_position();
        window.pointer_up(at, MouseButton::Left, cx);
    });
    app.settle();
    frames(app);
}

#[gpui_kit::test]
fn make_a_board(cx: &mut TestAppContext) {
    let mut old = quarter();
    (old.name, old.start) = ("Last year".into(), day(-300));
    let mut app = begin_board(cx, planned(Vec::new()));
    assert!(has_label(&mut app, "No program board yet"));
    app.click("create-program-board");
    frames(&mut app);
    // It starts with six columns of two weeks.
    assert_eq!(labels(&mut app, "It covers").len(), 1);
    app.click("save-program-board");
    assert!(has_label(&mut app, "Fill this in"));
    click_label(&mut app, "Name");
    type_text(&mut app, "Spring board");
    click_label(&mut app, "Columns: 6");
    frames(&mut app);
    click_last(&mut app, "3");
    assert!(!labels(&mut app, "covers 7 to 16 weeks").is_empty());
    app.click("save-program-board");
    assert!(stored_plan(&mut app).boards.is_empty());
    click_label(&mut app, "Columns: 3");
    frames(&mut app);
    click_last(&mut app, "4");
    // Only work with a value.
    click_label(&mut app, "Work on this board: All work of the plan");
    frames(&mut app);
    click_label(&mut app, "Team");
    frames(&mut app);
    app.click("save-program-board");
    assert!(has_label(&mut app, "Choose a value too"));
    click_label(&mut app, "Value: Choose");
    frames(&mut app);
    click_label(&mut app, "Harbour");
    frames(&mut app);
    app.click("save-program-board");
    frames(&mut app);
    let board = stored_plan(&mut app).boards.remove(0);
    assert_eq!(
        (&*board.name, board.weeks, board.columns),
        ("Spring board", 2, 4)
    );
    assert_eq!(board.only, Some((TEAM.into(), "harbour".into())));
    assert!(is_on_screen(&mut app, "card-AB-2"));
    assert!(!is_on_screen(&mut app, "card-AB-1"));

    // Several in one plan, with those that are over apart.
    store(&mut app, move |store| {
        store.change_plan(ID, |plan| plan.boards.push(old)).unwrap();
    });
    with(&mut app, |shell, _, cx| {
        let plan = shell.screens.plan().unwrap();
        plan.update(cx, |plan, cx| plan.news(cx));
    });
    frames(&mut app);
    app.click("program-boards");
    frames(&mut app);
    let all = entries(&mut app);
    let place = |name: &str| all.iter().position(|it| it == name).unwrap();
    assert!(place("Spring board") < place("Last year"), "{all:?}");
    click_label(&mut app, "Last year");
    frames(&mut app);
    // All of the work is long after it.
    assert!(!labels(&mut app, "Unplanned work, 4").is_empty());
    app.click("program-boards");
    frames(&mut app);
    click_label(&mut app, "Delete program board");
    frames(&mut app);
    app.click("ok");
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).boards.len(), 1);
}

#[gpui_kit::test]
fn add_sprints(cx: &mut TestAppContext) {
    let mut app = begin_board(cx, planned(vec![quarter()]));
    // Only a team with a scrum board has them.
    assert!(!labels(&mut app, "Add sprints of Harbour").is_empty());
    assert!(labels(&mut app, "Add sprints of Crew").is_empty());
    click_label(&mut app, "Add sprints of Harbour");
    frames(&mut app);
    // Each is in the column that has most of it, until someone chooses another.
    let first = format!("Sprint 31: {}", column(0));
    assert!(
        has_label(&mut app, &first),
        "{:?}",
        labels(&mut app, "Sprint 31")
    );
    app.click("save-sprints");
    frames(&mut app);
    let plan = stored_plan(&mut app);
    let sprints = &plan.boards[0].sprints["harbour"];
    assert_eq!(sprints[..2], [vec![31], vec![32]]);
    // The story that ends there is in the sprint now.
    assert_eq!(changed(&mut app)[0], format!("2 {SPRINT}"));
    assert!(!labels(&mut app, "Change sprints of Harbour").is_empty());
    assert!(!labels(&mut app, "Sprint 31, 0 of 5 points").is_empty());
    assert!(edits(&mut app).is_empty());
    // One step to undo.
    with(&mut app, |shell, _, cx| shell.undo_in_plan(cx));
    frames(&mut app);
    let plan = stored_plan(&mut app);
    assert!(plan.boards[0].sprints.is_empty() && plan.scenario().steps.is_empty());
}

#[gpui_kit::test]
fn room(cx: &mut TestAppContext) {
    let mut board = quarter();
    let sprints = vec![vec![31], vec![32]];
    board.sprints.insert("harbour".into(), sprints);
    let plan = Plan {
        estimate: Estimate::Hours,
        ..planned(vec![board])
    };
    let mut app = begin_board(cx, plan);
    // 5 a week.
    // Each column with a sprint says so, and the others don't.
    let all = labels(&mut app, " of 10 hours");
    let wanted = [
        "Sprint 31, 12 of 10 hours, 2 too many",
        "Sprint 32, 0 of 10 hours",
    ];
    assert_eq!(all, wanted);
}

#[gpui_kit::test]
fn drag_a_card(cx: &mut TestAppContext) {
    let mut app = begin_board(cx, planned(vec![quarter()]));
    let crew = format!("Crew, {}", column(1));
    drag(&mut app, 4, &crew);
    // It says what letting go does.
    assert!(has_label(&mut app, &column(1)));
    let_go(&mut app);
    let mut all = changed(&mut app);
    all.sort();
    assert_eq!(all, [format!("4 {START}"), "4 duedate".to_string()]);
    assert_eq!(stored_plan(&mut app).scenario().teams[&4], "plan:crew");
    assert!(edits(&mut app).is_empty());

    // Escape puts it back.
    drag(&mut app, 4, &format!("Harbour, {}", column(3)));
    press(&mut app, "escape");
    let_go(&mut app);
    assert_eq!(changed(&mut app).len(), 2);

    // An epic only ends there, and the menu does the same as the hand.
    put_menu(&mut app, 6, "Move to");
    click_last(&mut app, &column(2));
    let last = changed(&mut app).pop().unwrap();
    assert_eq!(last, "6 duedate");
    let all = menu(&mut app, 6);
    for name in ["Move to", "Change team", "Change parent", "Link work item"] {
        assert!(all.iter().any(|it| it.starts_with(name)), "{name}: {all:?}");
    }
    press(&mut app, "escape");
    frames(&mut app);
    put_menu(&mut app, 4, "Change team");
    click_last(&mut app, "Harbour");
    assert!(stored_plan(&mut app).scenario().teams.is_empty());
    put_menu(&mut app, 4, "Move to");
    click_last(&mut app, "Unplanned work");
    // It had no dates in Jira either.
    assert_eq!(changed(&mut app), ["6 duedate"]);
}

#[gpui_kit::test]
fn lines_between_cards(cx: &mut TestAppContext) {
    let mut app = begin_board(cx, planned(vec![quarter()]));
    let open = |app: &mut TestApp| {
        click_last(app, "1 dependency");
    };
    open(&mut app);
    assert!(!labels(&mut app, "AB-2 blocks AB-4. Call back. Unplanned work").is_empty());
    app.click("show-lines");
    frames(&mut app);
    // Nothing goes to unplanned work.
    assert!(!is_on_screen(&mut app, ("line", 0usize)));
    put_menu(&mut app, 4, "Move to");
    click_last(&mut app, &column(1));
    assert!(is_on_screen(&mut app, ("line", 0usize)));
    assert!(has_label(&mut app, "AB-2 blocks AB-4"));
}

#[gpui_kit::test]
fn same_column(cx: &mut TestAppContext) {
    let mut app = begin_board(cx, planned(vec![quarter()]));
    put_menu(&mut app, 4, "Move to");
    click_last(&mut app, &column(0));
    assert!(!labels(&mut app, "1 dependency, late").is_empty());
    app.click("program-view");
    frames(&mut app);
    click_label(&mut app, "Show lines for all late dependencies");
    frames(&mut app);
    assert!(has_label(&mut app, "AB-2 blocks AB-4, late"));
    store(&mut app, |store| {
        store
            .change_plan(ID, |plan| plan.same_period = true)
            .unwrap();
    });
    with(&mut app, |shell, _, cx| {
        let plan = shell.screens.plan().unwrap();
        plan.update(cx, |plan, cx| plan.news(cx));
    });
    frames(&mut app);
    assert!(labels(&mut app, "late").is_empty());
}

#[gpui_kit::test]
fn hide_and_filter(cx: &mut TestAppContext) {
    let mut app = begin_board(cx, planned(vec![quarter()]));
    assert!(!labels(&mut app, "Unplanned work, 2").is_empty());
    app.click("program-view");
    frames(&mut app);
    click_label(&mut app, "Show unplanned work");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "unplanned"));
    click_label(&mut app, "Harbour, 1 work item");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "card-AB-2"));
    for (entry, is_open) in [
        ("Expand all swimlanes", true),
        ("Collapse all swimlanes", false),
    ] {
        app.click("program-view");
        frames(&mut app);
        click_label(&mut app, entry);
        frames(&mut app);
        assert_eq!(is_on_screen(&mut app, "card-AB-2"), is_open, "{entry}");
    }
    // It is remembered.
    app.restart();
    go(&mut app);
    click_label(&mut app, "Program board");
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "unplanned"));
    app.click("program-view");
    frames(&mut app);
    click_label(&mut app, "Expand all swimlanes");
    frames(&mut app);

    // Only epics.
    app.click("by-Work type");
    frames(&mut app);
    click_label(&mut app, "Epic");
    frames(&mut app);
    press(&mut app, "escape");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "card-AB-1") && !is_on_screen(&mut app, "card-AB-2"));
    assert!(!labels(&mut app, "Harbour, 0 of 1 work items").is_empty());
    app.click("clear-program-filters");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "card-AB-2"));
}

#[gpui_kit::test]
fn cards_by_key(cx: &mut TestAppContext) {
    let mut app = begin_board(cx, planned(vec![quarter()]));
    let now = |app: &mut TestApp| {
        let plan = plan(app);
        app.cx.read(|cx| plan.read(cx).current(cx))
    };
    press(&mut app, "j");
    assert_eq!(now(&mut app), Some(4));
    press(&mut app, "j");
    assert_eq!(now(&mut app), Some(6));
    press(&mut app, "right");
    assert_eq!(now(&mut app), Some(2));
    assert!(!is_on_screen(&mut app, "ring"));
    press(&mut app, "enter");
    frames(&mut app);
    let plan = plan(&mut app);
    assert!(app.cx.read(|cx| plan.read(cx).card.is_some()));
    press(&mut app, "escape");
    frames(&mut app);
    assert!(app.cx.read(|cx| plan.read(cx).card.is_none()));

    // Nobody sees it in a closed lane, so no key does something with it.
    click_label(&mut app, "Harbour, 1 work item");
    frames(&mut app);
    assert_eq!(now(&mut app), None);
    // The board itself shows that it has the focus then.
    let has_ring = (0..60).any(|_| {
        press(&mut app, "tab");
        frames(&mut app);
        is_on_screen(&mut app, "ring")
    });
    assert!(has_ring);
}
