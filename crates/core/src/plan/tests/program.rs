use super::*;
use crate::site::SiteUrl;

/// Six columns of two weeks from 4 January. The first is as long as sprint 6, and sprint 7 goes from
/// 17 to 31 January.
fn board() -> ProgramBoard {
    ProgramBoard::new("Q1".into(), day("01-04"))
}

fn team(id: &str, style: Style) -> PlanTeam {
    PlanTeam {
        id: id.into(),
        name: id.into(),
        people: Vec::new(),
        style,
        source: Some(Source::Board("3".into())),
        weeks: 2,
        capacity: 10.0,
        other: BTreeMap::new(),
    }
}

fn teams() -> Plan {
    let all = ["scrum", "other", "plan:1"].map(|id| team(id, Style::Sprints));
    let weeks = team("week", Style::Weeks);
    Plan {
        teams: all.into_iter().chain([weeks]).collect(),
        ..plan()
    }
}

fn of(team: &str) -> Value {
    json!({TEAM: {"id": team, "name": team}})
}

fn all(parts: &[Value]) -> Value {
    parts.iter().cloned().fold(json!({}), and)
}

/// With sprint 6 in the first column and 7 in the second.
fn linked() -> ProgramBoard {
    let mut board = board();
    let sprints = vec![vec![6], vec![7]];
    board.sprints.insert("scrum".into(), sprints);
    board
}

/// Such as `scrum 1: 4 5`, and first what is unplanned.
fn show(board: &ProgramBoard, plan: &Plan, site: &Site) -> Vec<String> {
    let placed = placed(board, plan, &opened(plan, site), &site.names);
    let ids = |ids: &[u64]| ids.iter().map(u64::to_string).collect::<Vec<_>>().join(" ");
    let mut lines = vec![ids(&placed.unplanned)];
    for (team, cells) in &placed.lanes {
        let team = team.as_deref().unwrap_or("-");
        let cells = cells.iter().enumerate().filter(|(_, it)| !it.is_empty());
        lines.extend(cells.map(|(at, it)| format!("{team} {at}: {}", ids(it))));
    }
    lines
}

fn applied(plan: &Plan, change: PlanChange) -> Plan {
    let mut plan = plan.clone();
    for step in change.steps {
        plan.scenarios[0].add(step).unwrap();
    }
    for (id, team) in change.teams {
        match team {
            Some(team) => drop(plan.scenarios[0].teams.insert(id, team)),
            None => drop(plan.scenarios[0].teams.remove(&id)),
        }
    }
    plan
}

/// The plan after a move, and what changed, such as `duedate 2027-01-17`.
fn moved(
    board: &ProgramBoard,
    plan: &Plan,
    site: &Site,
    item: u64,
    team: Option<&str>,
    column: Option<usize>,
) -> (Plan, Vec<String>) {
    let change = put(
        board,
        plan,
        &opened(plan, site),
        &site.names,
        item,
        team,
        column,
    );
    let steps = change.steps.iter().map(|step| match &step.change {
        Change::Field { field, to, .. } => {
            let to = match to {
                Value::Object(it) => it["id"].to_string(),
                to => to.to_string(),
            };
            format!("{field} {}", to.replace('"', ""))
        }
        change => change.words(),
    });
    let mut said: Vec<String> = steps.collect();
    let teams = change.teams.iter();
    said.extend(teams.map(|(_, team)| format!("team {}", team.as_deref().unwrap_or("-"))));
    let after = applied(plan, change);
    // The second time there is nothing left to do.
    let again = put(
        board,
        &after,
        &opened(&after, site),
        &site.names,
        item,
        team,
        column,
    );
    assert!(again == PlanChange::default());
    (after, said)
}

#[test]
fn where_work_goes() {
    let site = site(vec![
        item(
            1,
            STORY,
            all(&[of("scrum"), in_sprint(7), dates("", "03-20")]),
        ),
        item(2, STORY, all(&[of("scrum"), dates("", "03-20")])),
        item(
            3,
            EPIC,
            all(&[of("scrum"), in_sprint(7), dates("", "01-04")]),
        ),
        item(4, STORY, all(&[of("scrum"), dates("", "03-29")])),
        item(5, STORY, all(&[of("scrum"), dates("01-04", "")])),
        item(6, FEATURE, dates("", "01-05")),
        item(7, SUBTASK, all(&[parent(1), dates("", "01-05")])),
        item(8, STORY, all(&[done("2027-01-09"), dates("", "01-05")])),
        item(9, STORY, all(&[status(3), dates("", "01-17")])),
        item(10, STORY, all(&[of("elsewhere"), dates("", "01-18")])),
        // Its only end is that of its child.
        item(11, EPIC, of("other")),
        item(
            12,
            STORY,
            all(&[parent(11), of("other"), dates("", "02-01")]),
        ),
        // The sprint isn't linked for this team.
        item(13, STORY, all(&[of("other"), in_sprint(7)])),
    ]);
    let (mut plan, mut board) = (teams(), linked());
    let wanted = [
        "4 5 11 13",
        "scrum 0: 3",
        "scrum 1: 1",
        "scrum 5: 2",
        "other 2: 12",
        "- 0: 9",
        "- 1: 10",
    ];
    assert_eq!(show(&board, &plan, &site), wanted);
    // With the dates of sprints in the plan, it ends with its sprint.
    plan.dates.sprints = true;
    assert_eq!(show(&board, &plan, &site)[0], "4 5 11");
    board.only = Some((TEAM.into(), "scrum".into()));
    let wanted = ["4 5", "scrum 0: 3", "scrum 1: 1", "scrum 5: 2"];
    assert_eq!(show(&board, &plan, &site), wanted);
}

#[test]
fn put_a_story() {
    let points = json!({POINTS: 6.0});
    let site = site(vec![
        item(1, STORY, all(&[of("scrum"), points.clone()])),
        item(
            2,
            STORY,
            all(&[of("scrum"), points, dates("01-01", "03-20")]),
        ),
        item(3, STORY, all(&[of("scrum"), in_sprint(7)])),
        item(4, STORY, of("week")),
    ]);
    let (plan, mut board) = (teams(), linked());
    let to = |plan: &Plan, board: &ProgramBoard, item, column| {
        let team = if item == 4 { "week" } else { "scrum" };
        moved(board, plan, &site, item, Some(team), Some(column))
    };
    let sprint = |id: u64| format!("{SPRINT} {id}");
    assert_eq!(to(&plan, &board, 1, 1).1, [sprint(7)]);
    // Dates of its own that are outside the sprint.
    let dated = [
        sprint(7),
        format!("{START} 2027-01-17"),
        format!("{END} 2027-01-31"),
    ];
    assert_eq!(to(&plan, &board, 2, 1).1, dated);
    // No sprint there: the days, and not the old sprint.
    let dated = [
        format!("{SPRINT} null"),
        format!("{START} 2027-02-01"),
        format!("{END} 2027-02-14"),
    ];
    assert_eq!(to(&plan, &board, 3, 2).1, dated);
    let dated = [format!("{START} 2027-01-04"), format!("{END} 2027-01-17")];
    assert_eq!(to(&plan, &board, 4, 0).1, dated);

    // Two in one column: the first with room.
    board.sprints.insert("scrum".into(), vec![vec![6, 7]]);
    let (plan, said) = to(&plan, &board, 1, 0);
    assert_eq!(said, [sprint(6)]);
    assert_eq!(to(&plan, &board, 2, 0).1[0], sprint(7));
    // A closed one takes no work.
    board.sprints.insert("scrum".into(), vec![vec![9, 7]]);
    assert_eq!(to(&teams(), &board, 1, 0).1, [sprint(7)]);

    // Without a team of the plan, a sprint that goes on there stays.
    let site = site_of_one(all(&[in_sprint(7)]));
    let (_, said) = moved(&linked(), &teams(), &site, 1, None, Some(1));
    assert_eq!(
        said,
        [format!("{START} 2027-01-18"), format!("{END} 2027-01-31")]
    );
}

fn site_of_one(fields: Value) -> Site {
    site(vec![item(1, STORY, fields)])
}

#[test]
fn only_another_team() {
    let mut board = linked();
    for team in ["scrum", "other"] {
        board.sprints.insert(team.into(), vec![vec![6, 7]]);
    }
    let to = |fields: Value, kind, team| {
        let site = site(vec![item(1, kind, all(&[of("scrum"), fields]))]);
        moved(&board, &teams(), &site, 1, Some(team), Some(0)).1
    };
    // It is in that column already, by its sprint or by dates of its own.
    let (other, week) = ([format!("{TEAM} other")], [format!("{TEAM} week")]);
    assert_eq!(to(in_sprint(7), STORY, "other"), other);
    assert_eq!(to(dates("01-05", "01-10"), EPIC, "other"), other);
    assert_eq!(to(dates("01-05", "01-10"), STORY, "week"), week);
    let said = to(dates("01-05", "01-10"), STORY, "other");
    assert_eq!(said, [other[0].clone(), format!("{SPRINT} 6")]);
}

#[test]
fn sprint_of_the_old_team() {
    let to = |fields: Value, team, column| {
        let site = site_of_one(all(&[in_sprint(7), fields]));
        let plan = teams();
        let opened = opened(&plan, &site);
        let change = put(
            &linked(),
            &plan,
            &opened,
            &site.names,
            1,
            Some(team),
            column,
        );
        let steps = change.steps.iter().filter_map(|step| match &step.change {
            Change::Field { field, .. } => Some(field.clone()),
            _ => None,
        });
        steps.collect::<Vec<_>>()
    };
    // It stays behind, also when a date of its own is in the column.
    let left = [TEAM, SPRINT, START, END];
    assert_eq!(to(of("scrum"), "other", Some(1)), left);
    let dated = all(&[of("scrum"), dates("", "01-20")]);
    assert_eq!(to(dated.clone(), "other", Some(1)), left);
    assert_eq!(to(dated, "week", Some(1)), left);
    // Unplanned work that gets the team of its sprint keeps the sprint.
    assert_eq!(to(json!({}), "scrum", None), [TEAM]);
}

#[test]
fn put_an_epic() {
    let site = site(vec![
        item(1, EPIC, all(&[of("scrum"), dates("01-05", "01-10")])),
        item(2, EPIC, of("scrum")),
    ]);
    for id in [1, 2] {
        let (_, said) = moved(&linked(), &teams(), &site, id, Some("scrum"), Some(1));
        assert_eq!(said, [format!("{END} 2027-01-31")]);
    }
}

#[test]
fn sprints_come_later() {
    let points = json!({POINTS: 6.0});
    let in_first = |team: &str| all(&[of(team), points.clone(), dates("", "01-10")]);
    let site = site(vec![
        item(1, STORY, in_first("scrum")),
        item(2, STORY, in_first("scrum")),
        item(3, STORY, in_first("other")),
        item(4, EPIC, all(&[of("scrum"), dates("", "01-10")])),
        item(5, STORY, all(&[in_first("scrum"), in_sprint(8)])),
        item(6, STORY, all(&[of("scrum"), dates("", "02-10")])),
        // It is in one that isn't on the board.
        item(
            7,
            STORY,
            all(&[of("scrum"), in_sprint(40), dates("", "01-10")]),
        ),
    ]);
    let plan = teams();
    let sprints = vec![vec![6, 7], vec![8]];
    let (board, change) = add_sprints(
        &board(),
        &plan,
        &opened(&plan, &site),
        &site.names,
        "scrum",
        sprints.clone(),
    );
    assert_eq!(board.sprints["scrum"], sprints);
    let steps = change.steps.iter().filter_map(|step| match &step.change {
        Change::Field { field, to, .. } if field == SPRINT => {
            Some((step.item, to["id"].as_u64().unwrap()))
        }
        _ => None,
    });
    // The second one doesn't fit next to the first. The fifth is in one of them already.
    assert_eq!(steps.collect::<Vec<_>>(), [(1, 6), (2, 7)]);
    let after = applied(&plan, change);
    let wanted = [
        "",
        "scrum 0: 1 2 4 7",
        "scrum 1: 5",
        "scrum 2: 6",
        "other 0: 3",
    ];
    assert_eq!(show(&board, &after, &site), wanted);
    let opened = opened(&after, &site);
    let rooms = rooms(&board, &after, &opened, &site.names, "scrum");
    let room = rooms[0].unwrap();
    assert_eq!((room.planned, room.capacity), (12.0, 20.0));
    assert!(rooms[2].is_none());
    let none = add_sprints(
        &board,
        &after,
        &opened,
        &site.names,
        "scrum",
        vec![vec![]; 6],
    );
    assert!(none.0.sprints.is_empty() && none.1 == PlanChange::default());
}

#[test]
fn another_team() {
    let site = site(vec![
        item(1, STORY, all(&[of("scrum"), in_sprint(7)])),
        item(2, STORY, dates("", "01-20")),
        item(3, STORY, of("elsewhere")),
    ]);
    let (plan, board) = (teams(), linked());
    let to = |plan: &Plan, item, team, column| moved(&board, plan, &site, item, team, column);
    let dated = [format!("{START} 2027-01-18"), format!("{END} 2027-01-31")];
    // The sprint is on the board for the other team only.
    let (week, said) = to(&plan, 1, Some("week"), Some(1));
    let mut wanted = vec![format!("{TEAM} week"), format!("{SPRINT} null")];
    wanted.extend(dated.clone());
    assert_eq!(said, wanted);
    let back = to(&week, 1, Some("scrum"), Some(1)).0;
    assert_eq!(show(&board, &back, &site)[1], "scrum 1: 1");

    // One of the plan only, and from there to a real one.
    let (own, said) = to(&plan, 2, Some("plan:1"), Some(1));
    // Its date is in that column already.
    assert_eq!(said, ["team plan:1"]);
    let (_, said) = to(&own, 2, Some("scrum"), Some(1));
    assert_eq!(said[0], format!("{TEAM} scrum"));
    assert_eq!(said.last().unwrap(), "team -");
    let (_, said) = to(&own, 2, None, Some(1));
    assert_eq!(said, ["team -"]);
    // Unplanned work can get a team too, and one that isn't in the plan stays.
    assert_eq!(to(&plan, 3, Some("week"), None).1, [format!("{TEAM} week")]);
    assert_eq!(to(&plan, 3, None, Some(1)).1, dated);
}

#[test]
fn back_to_unplanned() {
    let site = site(vec![
        item(1, STORY, all(&[of("scrum"), in_sprint(7)])),
        item(2, STORY, all(&[of("scrum"), dates("01-05", "01-20")])),
        item(
            3,
            STORY,
            all(&[of("scrum"), in_sprint(7), dates("", "01-20")]),
        ),
        item(4, EPIC, dates("01-05", "01-20")),
        item(5, STORY, all(&[of("scrum"), dates("", "05-20")])),
    ]);
    let out = |item| moved(&linked(), &teams(), &site, item, Some("scrum"), None).1;
    let (sprint, start) = (format!("{SPRINT} null"), format!("{START} null"));
    let end = format!("{END} null");
    assert_eq!(out(1), std::slice::from_ref(&sprint));
    assert_eq!(out(2), [start, end.clone()]);
    assert_eq!(out(3), [sprint, end.clone()]);
    assert_eq!(moved(&linked(), &teams(), &site, 4, None, None).1, [end]);
    assert!(out(5).is_empty());
}

#[test]
fn seven_to_sixteen_weeks() {
    let mut board = board();
    assert_eq!((board.columns, board.weeks), (6, 2));
    assert!(board.trouble().is_none());
    let days = board.days();
    assert_eq!(days[0], (day("01-04"), day("01-17")));
    assert_eq!(days[5], (day("03-15"), day("03-28")));
    assert!(!board.is_finished(day("03-28")) && board.is_finished(day("03-29")));
    for (weeks, columns, is_fine) in [(1, 6, false), (1, 7, true), (4, 4, true), (3, 6, false)] {
        (board.weeks, board.columns) = (weeks, columns);
        assert_eq!(board.trouble().is_none(), is_fine, "{weeks} x {columns}");
    }
    assert!(board.trouble().unwrap().ends_with("and this is 18 weeks"));
    // One from a file can be anything.
    (board.weeks, board.columns, board.start) = (255, 255, NaiveDate::MAX);
    assert!(board.trouble().is_some() && board.days().is_empty());
    board.weeks = 0;
    assert!(board.days().is_empty());
}

#[test]
fn late_in_the_same_column() {
    let blocks = |id: &str, other| json!({"issuelinks": [link(id, BLOCKS, true, other)]});
    let site = site(vec![
        item(1, STORY, all(&[blocks("1", 2), dates("", "01-10")])),
        item(2, STORY, all(&[blocks("2", 3), dates("", "01-12")])),
        item(3, STORY, all(&[blocks("3", 1), dates("", "01-20")])),
        item(4, STORY, blocks("4", 3)),
    ]);
    let late = |plan: &Plan| {
        let opened = opened(plan, &site);
        let placed = placed(&board(), plan, &opened, &site.names);
        let all = placed.dependencies(plan, &opened).into_iter();
        all.filter(|it| it.late)
            .map(|it| it.from)
            .collect::<Vec<_>>()
    };
    let mut plan = teams();
    assert_eq!(late(&plan), [1, 3]);
    plan.same_period = true;
    assert_eq!(late(&plan), [3]);
}

#[test]
fn board_from_a_file() {
    let site = site(Vec::new());
    let url = SiteUrl::parse("example.atlassian.net").unwrap();
    let mut endless = ProgramBoard::new("Endless".into(), day("01-04"));
    (endless.weeks, endless.columns) = (255, 255);
    let mut plan = teams();
    plan.boards = vec![endless, linked()];
    let file = to_file(&plan, &url);
    let taken = from_file(
        read_file(&file).unwrap(),
        &url,
        &site.store,
        &site.index,
        &site.names,
    )
    .unwrap();
    assert!(taken.plan.boards == [linked()]);
    assert_eq!(taken.left_out, ["Endless"]);
}

#[test]
fn room_of_a_sprint_without_dates() {
    let mut site = site(Vec::new());
    // It would start long after the last column.
    schedule::save_sprint(&mut site, 50, "future", "06-01", "06-14");
    schedule::save_sprint(&mut site, 51, "future", "", "");
    let (plan, mut board) = (teams(), board());
    board.sprints.insert("scrum".into(), vec![vec![51]]);
    let opened = opened(&plan, &site);
    let rooms = rooms(&board, &plan, &opened, &site.names, "scrum");
    assert_eq!(rooms[0].unwrap().capacity, 10.0);
}
