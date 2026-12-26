use super::*;
use crate::{plan::capacity::ALMOST, timeline::is_late};

const ALL: Allowed = Allowed {
    sprint: Overwrite::Always,
    team: Overwrite::Always,
    version: Overwrite::Always,
};
const NOTHING: Allowed = Allowed {
    sprint: Overwrite::Never,
    team: Overwrite::Never,
    version: Overwrite::Never,
};

fn today() -> NaiveDate {
    day("01-10")
}

fn people(count: usize) -> Vec<Person> {
    let all = (0..count).filter_map(|at| person(&format!("p{at}")));
    all.collect()
}

/// It has the sprints of the site: 5 and 9 are closed, 6 is active until 16 January, 7 goes from 17
/// to 31 January, and 8 has no dates, so it goes until 14 February.
fn scrum(count: usize, capacity: f64) -> PlanTeam {
    PlanTeam {
        id: "scrum".into(),
        name: "Scrum".into(),
        people: people(count),
        style: Style::Sprints,
        source: Some(Source::Board("3".into())),
        weeks: 2,
        capacity,
        other: BTreeMap::new(),
    }
}

fn weekly(count: usize, capacity: f64) -> PlanTeam {
    PlanTeam {
        id: "week".into(),
        name: "Week".into(),
        style: Style::Weeks,
        source: None,
        ..scrum(count, capacity)
    }
}

fn for_team(teams: Vec<PlanTeam>) -> Plan {
    Plan { teams, ..plan() }
}

/// Work of the team "scrum".
fn story(points: f64) -> Value {
    json!({POINTS: points, TEAM: {"id": "scrum", "name": "Scrum"}})
}

fn week_story(points: f64) -> Value {
    json!({POINTS: points, TEAM: {"id": "week", "name": "Week"}})
}

fn all(parts: &[Value]) -> Value {
    parts.iter().cloned().fold(json!({}), and)
}

/// Adds the links between these to both sides: the first of each pair blocks the second.
fn linked(mut items: Vec<WorkItem>, pairs: &[(u64, u64)]) -> Vec<WorkItem> {
    for item in &mut items {
        let links = pairs.iter().zip(100..).filter_map(|((from, to), id)| {
            let id = i32::to_string(&id);
            match item.id {
                it if it == *from => Some(link(&id, BLOCKS, true, *to)),
                it if it == *to => Some(link(&id, BLOCKS, false, *from)),
                _ => None,
            }
        });
        item.fields["issuelinks"] = json!(links.collect::<Vec<_>>());
    }
    items
}

fn run(plan: &Plan, site: &Site, allowed: &Allowed) -> Schedule {
    let opened = opened(plan, site);
    schedule(plan, &opened, None, allowed, &site.names, today())
}

/// The plan with what the schedule says.
fn applied(plan: &Plan, schedule: &Schedule) -> Plan {
    let mut plan = plan.clone();
    let scenario = &mut plan.scenarios[0];
    for step in &schedule.change.steps {
        scenario.add(step.clone()).unwrap();
    }
    for (id, team) in &schedule.change.teams {
        scenario.teams.insert(*id, team.clone().unwrap());
    }
    plan
}

fn sprint_of(item: &Facts, site: &Site) -> Option<String> {
    let open = crate::plan::capacity::open_of(item.items(SPRINT), &site.names);
    open.map(|it| it.id.to_string())
}

/// Such as `7 01-17>01-31`, or `- 02-15>02-28` without a sprint.
fn place(plan: &Plan, site: &Site, id: u64) -> String {
    let opened = opened(plan, site);
    let sprint = sprint_of(opened.index.item(id).unwrap(), site);
    let show = |side: Option<(NaiveDate, From)>| {
        side.map_or("?".into(), |(day, _)| day.format("%m-%d").to_string())
    };
    let span = &opened.spans[&id];
    let (start, end) = (show(span.start), show(span.end));
    format!("{} {start}>{end}", sprint.unwrap_or("-".into()))
}

/// Where everything is after the schedule, which has nothing to do the second time.
fn places(plan: &Plan, site: &Site, allowed: &Allowed, ids: &[u64]) -> Vec<String> {
    let after = applied(plan, &run(plan, site, allowed));
    let again = run(&after, site, allowed);
    assert!(again.change == PlanChange::default(), "{}", said(&again));
    ids.iter().map(|id| place(&after, site, *id)).collect()
}

fn said(schedule: &Schedule) -> String {
    let steps = schedule.change.steps.iter();
    let steps: Vec<String> = steps
        .map(|it| format!("{} {}", it.item, it.change.words()))
        .collect();
    steps.join("\n")
}

fn why(schedule: &Schedule) -> Vec<(u64, Why)> {
    let mut left = schedule.left.clone();
    left.sort_by_key(|it| it.0);
    left
}

fn planned(plan: &Plan, site: &Site, team: usize) -> Vec<(String, f64)> {
    let team = &plan.teams[team];
    let opened = opened(plan, site);
    let days = (day("01-01"), day("12-31"));
    let periods = periods(team, plan.estimate, days, &site.names, today());
    let loads = loads(team, &periods, &opened);
    let all = periods.into_iter().zip(loads);
    all.filter(|(_, load)| load.planned > 0.0)
        .map(|(period, load)| (period.id, load.planned))
        .collect()
}

fn amounts(all: &[(&str, f64)]) -> Vec<(String, f64)> {
    all.iter().map(|(id, it)| (id.to_string(), *it)).collect()
}

#[test]
fn spreads_like_jiras_help() {
    assert_eq!(spread(10.0, &[4.0; 5], false), [4.0, 4.0, 2.0]);
    assert_eq!(spread(16.0, &[4.0; 3], true), [4.0, 4.0, 8.0]);
    assert_eq!(spread(10.0, &[4.0, 2.0, 4.0], false), [4.0, 2.0, 4.0]);
    assert_eq!(spread(3.0, &[4.0; 3], true), [3.0]);
    assert_eq!(spread(0.0, &[4.0], true), [0.0; 0]);
    assert_eq!(spread(5.0, &[0.0; 3], false), [0.0; 3]);
    assert_eq!(spread(5.0, &[0.0; 3], true), [0.0, 0.0, 5.0]);
    assert_eq!(spread(5.0, &[], true), [0.0; 0]);
    // Nothing is left over because of rounding.
    assert_eq!(spread(0.3, &[0.1; 9], false).len(), 3);
}

#[test]
fn periods_of_a_team() {
    let site = site(Vec::new());
    let show = |team: &PlanTeam, estimate, from: &str, to: &str| -> Vec<String> {
        let days = (from.parse().unwrap(), day(to));
        let all = periods(team, estimate, days, &site.names, today());
        let show = |it: Period| {
            let (start, end) = (it.start.format("%m-%d"), it.end.format("%m-%d"));
            format!("{} {:?} {start}>{end} {}", it.id, it.state, it.capacity)
        };
        all.into_iter().map(show).collect()
    };
    let team = scrum(5, 30.0);
    assert_eq!(
        show(&team, Estimate::Points, "2026-12-20", "02-20"),
        [
            "sprint:9 Closed 12-20>01-03 30",
            "sprint:6 Active 01-04>01-16 30",
            "sprint:7 Future 01-17>01-31 30",
            "sprint:8 Future 02-01>02-14 30",
            "2027-02-15 Projected 02-15>02-28 30",
        ]
    );
    let team = scrum(5, 40.0);
    assert_eq!(
        show(&team, Estimate::Hours, "2027-01-12", "01-20"),
        [
            "sprint:6 Active 01-04>01-16 80",
            "sprint:7 Future 01-17>01-31 80",
        ]
    );
    let hours = show(&team, Estimate::Hours, "2027-02-14", "03-01");
    assert_eq!(hours.last().unwrap(), "2027-03-01 Projected 03-01>03-14 80");
    assert_eq!(
        show(&weekly(1, 40.0), Estimate::Hours, "2027-01-01", "01-17"),
        [
            "2026-12-28 Past 12-28>01-03 40",
            "2027-01-04 Active 01-04>01-10 40",
            "2027-01-11 Future 01-11>01-17 40",
        ]
    );
    // Without a board there are only sprints to come. One of no weeks doesn't run on.
    let team = PlanTeam {
        source: None,
        weeks: 0,
        ..scrum(1, 30.0)
    };
    assert_eq!(
        show(&team, Estimate::Points, "2027-01-01", "01-11"),
        [
            "2027-01-04 Projected 01-04>01-10 30",
            "2027-01-11 Projected 01-11>01-17 30",
        ]
    );
    let far = (NaiveDate::MAX, NaiveDate::MAX);
    assert!(periods(&weekly(1, 1.0), Estimate::Hours, far, &site.names, today()).is_empty());
}

pub(super) fn save_sprint(site: &mut Site, id: u64, state: &str, start: &str, end: &str) {
    let time = |text: &str| match text {
        "" => Value::Null,
        text => json!(format!("2027-{text}T09:00:00.000Z")),
    };
    let name = format!("Sprint {id}");
    let json = json!({"id": id, "name": name, "state": state, "originBoardId": 3,
        "startDate": time(start), "endDate": time(end)});
    let sprint = Reference {
        kind: RefKind::Sprint,
        id: id.to_string(),
        name,
        json,
    };
    site.store.save_references(&[sprint]).unwrap();
    reload(site);
}

#[test]
fn other_capacity() {
    let mut site = site(Vec::new());
    let mut team = scrum(5, 30.0);
    team.other = BTreeMap::from([("sprint:7".into(), 12.0), ("2027-02-15".into(), 0.0)]);
    let show = |site: &Site| -> Vec<(String, f64)> {
        let days = (day("01-15"), day("02-16"));
        let all = periods(&team, Estimate::Points, days, &site.names, today());
        let all = all.into_iter();
        all.map(|it| (it.start.format("%m-%d").to_string(), it.capacity))
            .collect()
    };
    let wanted = [
        ("01-04", 30.0),
        ("01-17", 12.0),
        ("02-01", 30.0),
        ("02-15", 0.0),
    ];
    assert_eq!(show(&site), amounts(&wanted));
    save_sprint(&mut site, 7, "future", "01-20", "02-02");
    let wanted = [("01-04", 30.0), ("01-20", 12.0), ("02-03", 30.0)];
    assert_eq!(show(&site)[..3], amounts(&wanted));
}

#[test]
fn loads_count() {
    let points = |points: f64| json!({ POINTS: points });
    let site = site(vec![
        item(1, EPIC, all(&[story(15.0), in_sprint(7)])),
        item(2, STORY, all(&[story(5.0), parent(1), in_sprint(7)])),
        item(3, STORY, all(&[story(5.0), parent(1), in_sprint(7)])),
        item(
            4,
            STORY,
            all(&[story(5.0), parent(1), dates("01-20", "01-31")]),
        ),
        // Its sub-tasks count for it.
        item(
            5,
            STORY,
            all(&[
                json!({TEAM: {"id": "scrum", "name": "Scrum"}}),
                in_sprint(8),
            ]),
        ),
        item(6, SUBTASK, all(&[points(4.0), parent(5)])),
        item(7, SUBTASK, all(&[story(4.0), parent(5), in_sprint(8)])),
        item(8, EPIC, all(&[story(8.0), dates("02-15", "02-20")])),
        item(
            9,
            STORY,
            all(&[
                json!({TEAM: {"id": "scrum", "name": "Scrum"}}),
                parent(8),
                dates("02-15", ""),
            ]),
        ),
        item(10, SUBTASK, all(&[points(4.0), parent(9)])),
        // Left over from a closed sprint.
        item(
            11,
            STORY,
            all(&[story(3.0), in_sprint(9), dates("03-01", "03-02")]),
        ),
        item(
            12,
            STORY,
            all(&[story(2.0), in_sprint(9), done("2027-01-02")]),
        ),
        item(
            13,
            STORY,
            all(&[
                json!({TEAM: {"id": "scrum", "name": "Scrum"}}),
                in_sprint(7),
            ]),
        ),
        // Over several, with 6 for each person.
        item(14, STORY, all(&[story(16.0), dates("03-15", "04-20")])),
        item(15, STORY, story(100.0)),
        item(16, STORY, all(&[week_story(100.0), in_sprint(7)])),
    ]);
    let plan = for_team(vec![scrum(5, 30.0)]);
    let days = (day("01-01"), day("06-01"));
    let team = &plan.teams[0];
    let periods = periods(team, plan.estimate, days, &site.names, today());
    let loads = loads(team, &periods, &opened(&plan, &site));
    let show: Vec<(&str, f64)> = periods
        .iter()
        .zip(&loads)
        .filter(|(_, load)| load.planned > 0.0)
        .map(|(period, load)| (&*period.id, load.planned))
        .collect();
    assert_eq!(
        show,
        [
            ("sprint:7", 15.0),
            ("sprint:8", 8.0),
            ("2027-02-15", 4.0),
            ("2027-03-01", 3.0),
            ("2027-03-15", 6.0),
            ("2027-03-29", 6.0),
            ("2027-04-12", 4.0),
        ]
    );
    let of = |id: &str| &loads[periods.iter().position(|it| it.id == id).unwrap()];
    assert_eq!(of("sprint:9").done, 2.0);
    let next = of("sprint:7");
    assert_eq!(sorted(&next.no_sprint), [4]);
    assert_eq!(next.no_estimate, [13]);
    assert_eq!(
        sorted(&next.items.iter().map(|it| it.0).collect::<Vec<_>>()),
        [2, 3, 4]
    );
    // The epic only shows what is below it.
    assert!(of("2027-02-15").no_estimate.is_empty());
}

#[test]
fn team_without_people() {
    let site = site(vec![item(
        1,
        STORY,
        all(&[story(40.0), dates("02-01", "02-20")]),
    )]);
    let plan = for_team(vec![scrum(0, 30.0)]);
    let wanted = [("sprint:8", 30.0), ("2027-02-15", 10.0)];
    assert_eq!(planned(&plan, &site, 0), amounts(&wanted));
}

#[test]
fn first_free_place() {
    let two = site((1..=3).map(|id| item(id, STORY, story(4.0))).collect());
    let plan = for_team(vec![scrum(2, 8.0)]);
    assert_eq!(
        places(&plan, &two, &ALL, &[1, 2, 3]),
        ["7 01-17>01-31", "7 01-17>01-31", "8 02-01>02-14"]
    );

    // Sprint 8 has room for 2 more.
    let full = site(vec![
        item(1, STORY, story(10.0)),
        item(2, STORY, all(&[story(6.0), in_sprint(8)])),
        item(3, STORY, story(4.0)),
    ]);
    let when_empty = Allowed {
        sprint: Overwrite::WhenEmpty,
        ..ALL
    };
    assert_eq!(
        places(&plan, &full, &when_empty, &[1, 2, 3]),
        ["- 02-15>03-28", "8 ?>?", "7 01-17>01-31"]
    );

    let epic = site(vec![
        item(1, EPIC, story(45.0)),
        item(2, STORY, all(&[story(1.0), in_sprint(7)])),
    ]);
    let plan = for_team(vec![scrum(5, 30.0)]);
    let after = applied(&plan, &run(&plan, &epic, &when_empty));
    assert_eq!(place(&after, &epic, 1), "8 02-01>02-28");
    let wanted = [("sprint:7", 1.0), ("sprint:8", 30.0), ("2027-02-15", 15.0)];
    assert_eq!(planned(&after, &epic, 0), amounts(&wanted));
}

#[test]
fn after_what_blocks_it() {
    let items = vec![
        item(1, STORY, all(&[story(1.0), parent(20)])),
        item(2, STORY, story(1.0)),
        // Blocks 1, in the plan by its dates only.
        item(3, STORY, all(&[in_space(2), dates("", "02-01")])),
        item(4, STORY, story(1.0)),
        // This one has only a sprint.
        item(5, STORY, all(&[in_space(2), in_sprint(7)])),
        item(6, STORY, story(1.0)),
        item(20, EPIC, json!({})),
        // What blocks an epic holds back its children.
        item(21, EPIC, json!({})),
        item(7, STORY, all(&[story(1.0), parent(21)])),
        // An epic goes with everything below it, also when its own end is before that.
        item(22, EPIC, dates("", "01-12")),
        item(8, STORY, all(&[story(1.0), parent(22)])),
        item(9, STORY, story(1.0)),
        // Its team isn't in the plan.
        item(10, STORY, week_story(1.0)),
        item(11, STORY, story(1.0)),
        item(12, STORY, story(1.0)),
    ];
    let pairs = [(2, 1), (3, 4), (5, 6), (2, 21), (22, 9), (10, 11), (11, 12)];
    let site = site(linked(items, &pairs));
    let mut plan = for_team(vec![scrum(1, 30.0)]);
    plan.sources.pop();
    let result = run(&plan, &site, &ALL);
    assert_eq!(
        why(&result),
        [
            (10, Why::NoTeam),
            (11, Why::WaitsFor(10)),
            (12, Why::WaitsFor(11)),
        ]
    );
    assert_eq!(
        places(&plan, &site, &ALL, &[2, 1, 4, 6, 7, 8, 9]),
        [
            "7 01-17>01-31",
            "8 02-01>02-14",
            "- 02-15>02-28",
            "8 02-01>02-14",
            "8 02-01>02-14",
            "7 01-17>01-31",
            "8 02-01>02-14",
        ]
    );
}

#[test]
fn after_a_shared_day() {
    let items = vec![
        item(1, STORY, story(1.0)),
        item(2, STORY, story(1.0)),
        // It is done, so its end says nothing.
        item(3, STORY, all(&[done("2027-01-05"), dates("", "05-01")])),
        item(4, STORY, story(1.0)),
    ];
    let mut site = site(linked(items, &[(1, 2), (3, 4)]));
    // Sprint 7 ends on this day too.
    save_sprint(&mut site, 8, "future", "01-31", "02-14");
    let plan = for_team(vec![scrum(1, 30.0)]);
    let wanted = ["7 01-17>01-30", "8 01-31>02-14", "7 01-17>01-30"];
    assert_eq!(places(&plan, &site, &ALL, &[1, 2, 4]), wanted);
}

#[test]
fn parents_outside_the_plan() {
    let of = |pairs: &[(u64, u64)], kept: bool| {
        let items = vec![
            item(1, STORY, story(1.0)),
            item(2, EPIC, json!({})),
            item(3, STORY, all(&[story(1.0), parent(2)])),
        ];
        let site = site(linked(items, pairs));
        let mut plan = for_team(vec![scrum(1, 30.0)]);
        plan.leave_out.items.extend((!kept).then_some(2));
        assert_eq!(opened(&plan, &site).items.contains(&2), kept);
        let mut left = why(&run(&plan, &site, &ALL));
        left.retain(|it| it.0 != 2);
        (places(&plan, &site, &ALL, &[1, 3]), left)
    };
    let (first, next) = ("7 01-17>01-31".to_string(), "8 02-01>02-14".to_string());
    for kept in [true, false] {
        // The epic goes first with what is below it.
        assert_eq!(
            of(&[(2, 1)], kept),
            (vec![next.clone(), first.clone()], vec![])
        );
        // What blocks the epic holds back what is below it.
        assert_eq!(
            of(&[(1, 2)], kept),
            (vec![first.clone(), next.clone()], vec![])
        );
        let (_, left) = of(&[(2, 1), (1, 3)], kept);
        assert_eq!(left.iter().map(|it| it.0).collect::<Vec<_>>(), [1, 3]);
        assert!(left.iter().all(|it| matches!(it.1, Why::Circle(_))));
        let (_, left) = of(&[(2, 3)], kept);
        assert_eq!(left, [(3, Why::Circle(vec![2]))]);
    }
}

#[test]
fn finished_work_in_links() {
    let old = |fields: Value| all(&[fields, done("2026-11-01")]);
    let of = |items: Vec<WorkItem>, pairs: &[(u64, u64)], id: u64| {
        let site = site(linked(items, pairs));
        let plan = for_team(vec![scrum(1, 30.0)]);
        places(&plan, &site, &ALL, &[id]).remove(0)
    };
    let first = "7 01-17>01-31";
    // Its sub-task was finished too long ago to be in the plan.
    let items = vec![item(1, STORY, story(1.0)), item(2, SUBTASK, old(parent(1)))];
    assert_eq!(of(items, &[(1, 2)], 1), first);
    let items = vec![
        item(1, STORY, json!({})),
        item(2, STORY, story(1.0)),
        item(3, SUBTASK, old(parent(2))),
    ];
    assert_eq!(of(items, &[(1, 3)], 2), first);
    // Each blocks the other, but one of them is done.
    let items = vec![
        item(1, STORY, all(&[story(1.0), done("2027-01-05")])),
        item(2, STORY, story(1.0)),
    ];
    assert_eq!(of(items, &[(1, 2), (2, 1)], 2), first);
    // The epic is done, so what blocks it doesn't hold back what is left below it.
    let items = vec![
        item(1, STORY, json!({})),
        item(2, EPIC, done("2027-01-05")),
        item(3, STORY, all(&[story(1.0), parent(2)])),
    ];
    assert_eq!(of(items, &[(1, 2)], 3), first);
    // What is left below it does hold back others.
    let items = vec![
        item(1, STORY, story(1.0)),
        item(2, EPIC, done("2027-01-05")),
        item(3, STORY, all(&[story(1.0), parent(2)])),
    ];
    assert_eq!(of(items, &[(2, 1)], 1), "8 02-01>02-14");
}

#[test]
fn stories_partly_outside_the_plan() {
    // Two sub-tasks of a story that someone left out.
    let items = vec![
        item(1, STORY, json!({})),
        item(2, SUBTASK, parent(1)),
        item(3, SUBTASK, parent(1)),
        item(4, STORY, story(1.0)),
    ];
    let left_out = site(linked(items, &[(2, 3), (1, 4)]));
    let mut plan = for_team(vec![scrum(1, 30.0)]);
    plan.leave_out.items = vec![1];
    assert_eq!(places(&plan, &left_out, &ALL, &[4]), ["7 01-17>01-31"]);

    // A sub-task that someone left out moves along with its story.
    let kind = json!({"issuetype": {"id": "12", "name": "x", "subtask": true}});
    let items = vec![
        item(1, STORY, all(&[story(1.0), in_sprint(8)])),
        item(2, SUBTASK, all(&[kind, parent(1), in_sprint(8)])),
        item(3, STORY, story(1.0)),
    ];
    let site = site(linked(items, &[(1, 3)]));
    plan.leave_out.items = vec![2];
    let wanted = ["7 01-17>01-31", "8 02-01>02-14"];
    assert_eq!(places(&plan, &site, &ALL, &[1, 3]), wanted);
}

#[test]
fn estimates_outside_the_plan() {
    // Its stories were finished too long ago to be in the plan, and it doesn't count again.
    let old = all(&[story(5.0), parent(1), done("2026-11-01")]);
    let site = site(vec![
        item(1, EPIC, all(&[story(15.0), dates("01-20", "01-25")])),
        item(2, STORY, old),
        item(3, EPIC, all(&[story(4.0), dates("01-20", "01-25")])),
        item(4, STORY, all(&[parent(3), done("2026-11-01")])),
    ]);
    let plan = for_team(vec![scrum(1, 30.0)]);
    assert_eq!(sorted(&opened(&plan, &site).items), [1, 3]);
    assert_eq!(planned(&plan, &site, 0), amounts(&[("sprint:7", 4.0)]));
}

#[test]
fn sprints_at_the_same_time() {
    let mut site = site(vec![item(1, STORY, story(8.0))]);
    save_sprint(&mut site, 7, "future", "01-17", "02-27");
    save_sprint(&mut site, 8, "future", "01-24", "01-30");
    let plan = for_team(vec![scrum(1, 5.0)]);
    assert_eq!(places(&plan, &site, &ALL, &[1]), ["7 01-17>02-27"]);
}

#[test]
fn not_in_the_past() {
    // Without a board the first sprint would have started on 4 January.
    let site = site(vec![item(1, STORY, story(1.0))]);
    let mut team = scrum(1, 5.0);
    team.source = None;
    let plan = for_team(vec![team]);
    assert_eq!(places(&plan, &site, &ALL, &[1]), ["- 01-18>01-31"]);
}

#[test]
fn in_the_same_sprint() {
    let of = |items: Vec<WorkItem>, pairs: &[(u64, u64)], teams: Vec<PlanTeam>, allowed| {
        let site = site(linked(items, pairs));
        let mut plan = for_team(teams);
        plan.same_period = true;
        let last = site.index.iter().map(|it| it.id).max().unwrap();
        places(&plan, &site, &allowed, &[last]).remove(0)
    };
    let two = |points: f64| vec![item(1, STORY, story(points)), item(2, STORY, story(1.0))];
    let team = || vec![scrum(1, 10.0)];
    assert_eq!(of(two(2.0), &[(1, 2)], team(), ALL), "7 01-17>01-31");
    // The blocker goes on in the next one.
    assert_eq!(of(two(12.0), &[(1, 2)], team(), ALL), "- 02-15>02-28");
    // Without a sprint for the second, the plan would say that it's late.
    assert_eq!(of(two(2.0), &[(1, 2)], team(), NOTHING), "- 02-01>02-14");
    let weeks = vec![
        item(1, STORY, week_story(1.0)),
        item(2, STORY, week_story(1.0)),
    ];
    let by_week = of(weeks, &[(1, 2)], vec![weekly(1, 10.0)], ALL);
    assert_eq!(by_week, "- 01-18>01-24");
    // Projected sprints aren't in Jira.
    let blocked = vec![
        item(1, STORY, dates("", "02-14")),
        item(2, STORY, story(1.0)),
        item(3, STORY, story(1.0)),
    ];
    let projected = of(blocked, &[(1, 2), (2, 3)], team(), ALL);
    assert_eq!(projected, "- 03-01>03-14");
    // A second one is in a later sprint.
    let second = vec![
        item(1, STORY, story(2.0)),
        item(2, STORY, all(&[json!({}), in_sprint(8)])),
        item(3, STORY, story(1.0)),
    ];
    assert_eq!(of(second, &[(1, 3), (2, 3)], team(), ALL), "8 02-01>02-14");
}

#[test]
fn sub_tasks() {
    let hours = |hours: f64| json!({"timeoriginalestimate": hours * 3600.0});
    let team = json!({TEAM: {"id": "week", "name": "Week"}});
    let subtask = |id: u64, fields: Value| {
        let kind = json!({"issuetype": {"id": "12", "name": "x", "subtask": true}});
        item(id, SUBTASK, all(&[kind, fields]))
    };
    let mut by_hours = site(vec![
        item(1, STORY, team.clone()),
        subtask(2, all(&[hours(4.0), parent(1)])),
        subtask(3, all(&[hours(4.0), parent(1), team])),
    ]);
    let mut plan = for_team(vec![weekly(1, 6.0)]);
    plan.estimate = Estimate::Hours;
    let result = run(&plan, &by_hours, &ALL);
    assert!(result.change.steps.iter().all(|step| step.item == 1));
    assert!(result.left.is_empty());
    let after = applied(&plan, &result);
    assert_eq!(place(&after, &by_hours, 1), "- 01-11>01-24");
    let wanted = [("2027-01-11", 6.0), ("2027-01-18", 2.0)];
    assert_eq!(planned(&after, &by_hours, 0), amounts(&wanted));
    by_hours.store.add_plan(&after).unwrap();
    let steps: Vec<usize> = (0..after.scenarios[0].steps.len()).collect();
    let store = &mut by_hours.store;
    store.save_scenario(&after.id, 0, &steps, now()).unwrap();
    assert_eq!(store.edits().unwrap().len(), steps.len());

    // The sub-task shows the sprint of its story.
    let site = site(vec![
        item(1, STORY, all(&[story(2.0), in_sprint(7)])),
        subtask(2, all(&[parent(1), in_sprint(7)])),
    ]);
    for sprints in [true, false] {
        let mut plan = for_team(vec![scrum(1, 10.0)]);
        plan.dates.sprints = sprints;
        assert_eq!(places(&plan, &site, &ALL, &[1]), ["7 01-17>01-31"]);
    }
}

#[test]
fn circles() {
    let stories = |ids: &[u64]| -> Vec<WorkItem> {
        let all = ids.iter().map(|id| item(*id, STORY, story(1.0)));
        all.collect()
    };
    let of = |items: Vec<WorkItem>, pairs: &[(u64, u64)]| {
        // There is always one that has nothing to do with it.
        let items = [items, stories(&[90])].concat();
        let site = site(linked(items, pairs));
        let plan = for_team(vec![scrum(5, 30.0)]);
        let result = run(&plan, &site, &ALL);
        let placed: HashSet<u64> = result.change.steps.iter().map(|it| it.item).collect();
        assert_eq!(placed, HashSet::from([90]));
        why(&result)
    };
    let circle = |ids: &[u64]| Why::Circle(ids.to_vec());
    let two = of(stories(&[1, 2]), &[(1, 2), (2, 1)]);
    assert_eq!(two, [(1, circle(&[2])), (2, circle(&[1]))]);
    let three = of(stories(&[1, 2, 3, 4]), &[(1, 2), (2, 3), (3, 1), (3, 4)]);
    assert_eq!(
        three,
        [
            (1, circle(&[2, 3])),
            (2, circle(&[1, 3])),
            (3, circle(&[1, 2])),
            (4, Why::WaitsFor(3)),
        ]
    );

    let mut own = stories(&[1]);
    own.push(item(2, SUBTASK, parent(1)));
    assert_eq!(of(own.clone(), &[(1, 2)]), [(1, circle(&[2]))]);

    let epic = vec![
        item(1, EPIC, json!({})),
        item(2, STORY, all(&[story(1.0), parent(1)])),
        item(3, STORY, story(1.0)),
    ];
    assert_eq!(
        of(epic, &[(1, 3), (3, 2)]),
        [
            (1, circle(&[2, 3])),
            (2, circle(&[1, 3])),
            (3, circle(&[1, 2])),
        ]
    );

    let mut both = stories(&[1, 2]);
    both.push(item(3, SUBTASK, parent(1)));
    both.push(item(4, SUBTASK, parent(1)));
    both.push(item(5, SUBTASK, parent(2)));
    both.push(item(6, SUBTASK, parent(2)));
    let both = of(both, &[(3, 5), (6, 4)]);
    assert_eq!(both, [(1, circle(&[2])), (2, circle(&[1]))]);
}

#[test]
fn links_in_one_story() {
    let items = vec![
        item(1, STORY, story(1.0)),
        item(2, SUBTASK, parent(1)),
        item(3, SUBTASK, parent(1)),
    ];
    let site = site(linked(items, &[(2, 3), (3, 2), (2, 1)]));
    let plan = for_team(vec![scrum(1, 10.0)]);
    assert_eq!(places(&plan, &site, &ALL, &[1]), ["7 01-17>01-31"]);
}

#[test]
fn leaves_alone() {
    let site = site(vec![
        item(1, STORY, all(&[story(5.0), done("2027-01-05")])),
        item(2, STORY, all(&[story(5.0), in_sprint(6)])),
        item(3, STORY, all(&[story(8.0), in_sprint(7)])),
        item(4, STORY, story(4.0)),
        item(5, EPIC, story(9.0)),
        item(6, STORY, all(&[story(1.0), parent(5)])),
    ]);
    let plan = for_team(vec![scrum(1, 10.0)]);
    let result = run(&plan, &site, &NOTHING);
    assert_eq!(why(&result), [(1, Why::Done), (2, Why::InActiveSprint)]);
    let names: HashSet<String> = result
        .change
        .steps
        .iter()
        .map(|it| name_of(&it.change))
        .collect();
    assert_eq!(names, ["Start date", "Due date"].map(String::from).into());
    let after = applied(&plan, &result);
    assert_eq!(place(&after, &site, 3), "7 ?>?");
    // Only 2 fit next to the third.
    assert_eq!(place(&after, &site, 4), "- 02-01>02-14");
    assert_eq!(place(&after, &site, 6), "- 01-17>01-31");
    assert!(
        !result
            .change
            .steps
            .iter()
            .any(|it| [3, 5].contains(&it.item))
    );
}

#[test]
fn old_sprint_goes() {
    // Sprint 7 starts on a Monday, as the week does.
    let of = |fields: Value, team: PlanTeam, sprints: bool| {
        let mut site = site(vec![item(1, STORY, fields)]);
        save_sprint(&mut site, 7, "future", "01-11", "01-24");
        let mut plan = for_team(vec![team]);
        plan.dates.sprints = sprints;
        let place = places(&plan, &site, &ALL, &[1]).remove(0);
        let after = applied(&plan, &run(&plan, &site, &ALL));
        (place, planned(&after, &site, 0))
    };
    let mut busy = scrum(1, 5.0);
    busy.other = BTreeMap::from([("sprint:7".into(), 0.0), ("sprint:8".into(), 0.0)]);
    for sprints in [true, false] {
        let (place, loads) = of(all(&[story(2.0), in_sprint(7)]), busy.clone(), sprints);
        assert_eq!(place, "- 02-08>02-21");
        assert_eq!(loads, amounts(&[("2027-02-08", 2.0)]));
        let (place, loads) = of(
            all(&[week_story(2.0), in_sprint(7)]),
            weekly(1, 5.0),
            sprints,
        );
        assert_eq!(place, "- 01-11>01-17");
        assert_eq!(loads, amounts(&[("2027-01-11", 2.0)]));
        // A closed one stays where it was.
        let closed = all(&[story(2.0), in_sprint(5)]);
        assert_eq!(of(closed, busy.clone(), sprints).0, "- 02-08>02-21");
    }
}

#[test]
fn chosen_only() {
    let site = site(vec![
        item(1, STORY, all(&[story(8.0), in_sprint(7)])),
        item(2, STORY, story(4.0)),
        item(3, SUBTASK, parent(2)),
        item(4, STORY, story(4.0)),
    ]);
    let plan = for_team(vec![scrum(1, 10.0)]);
    let opened = opened(&plan, &site);
    // A sub-task chooses its story.
    for chosen in [2, 3] {
        let result = schedule(&plan, &opened, Some(&[chosen]), &ALL, &site.names, today());
        assert!(result.change.steps.iter().all(|it| it.item == 2));
        assert!(result.left.is_empty());
        assert_eq!(place(&applied(&plan, &result), &site, 2), "8 02-01>02-14");
    }
}

#[test]
fn without_estimate() {
    let team = json!({TEAM: {"id": "scrum", "name": "Scrum"}});
    let site = site(linked(
        vec![
            item(1, STORY, team.clone()),
            item(2, STORY, all(&[team.clone(), dates("02-01", "02-10")])),
            item(3, STORY, all(&[team, in_sprint(7)])),
            item(4, STORY, story(1.0)),
            item(5, STORY, story(0.0)),
        ],
        &[(2, 4)],
    ));
    let plan = for_team(vec![scrum(1, 10.0)]);
    let result = run(&plan, &site, &ALL);
    assert_eq!(why(&result), [(1, Why::NoEstimate)]);
    assert_eq!(
        places(&plan, &site, &ALL, &[2, 3, 4, 5]),
        ["- 02-01>02-10", "7 ?>?", "- 02-15>02-28", "7 01-17>01-31"]
    );
}

#[test]
fn without_team() {
    let points = json!({POINTS: 1.0, AGILE_POINTS: 1.0});
    let site = site(vec![
        item(1, STORY, points.clone()),
        item(2, STORY, all(&[points, in_space(2)])),
        item(3, STORY, week_story(1.0)),
    ]);
    let mut ours = weekly(1, 10.0);
    (ours.id, ours.source) = ("real".into(), Some(Source::Space("1".into())));
    let plan = for_team(vec![ours.clone()]);
    let left = [(2, Why::NoTeam), (3, Why::NoTeam)];
    let result = run(&plan, &site, &ALL);
    assert_eq!(why(&result), left);
    assert!(result.change.teams.is_empty());
    let found = applied(&plan, &result);
    let team = opened(&found, &site);
    assert_eq!(
        &*team.index.item(1).unwrap().first(TEAM).unwrap().id,
        "real"
    );
    assert_eq!(why(&run(&plan, &site, &NOTHING))[0], (1, Why::NoTeam));

    // Its source doesn't have to be one of the plan.
    let mut other = for_team(vec![ours.clone()]);
    other.sources = vec![Source::Filter("52".into())];
    let mut by_filter = site;
    let filter = Reference {
        kind: RefKind::Filter,
        id: "52".into(),
        name: "52".into(),
        json: json!({"id": "52", "name": "52", "jql": "issuetype = Story"}),
    };
    by_filter.store.save_references(&[filter]).unwrap();
    reload(&mut by_filter);
    let site = by_filter;
    assert_eq!(why(&run(&other, &site, &ALL)), left);

    // One of the plan only isn't a step.
    ours.id = "plan:x".into();
    let plan = for_team(vec![ours]);
    let result = run(&plan, &site, &ALL);
    assert!(result.change.teams == [(1, Some("plan:x".into()))]);
    assert!(
        result
            .change
            .steps
            .iter()
            .all(|it| name_of(&it.change) != "Team")
    );
    assert_eq!(places(&plan, &site, &ALL, &[1]), ["- 01-11>01-17"]);
}

#[test]
fn never_runs_on() {
    let of = |points: f64, capacity: f64| {
        let site = site(vec![item(1, STORY, story(points))]);
        let plan = for_team(vec![scrum(1, capacity)]);
        let result = run(&plan, &site, &ALL);
        (why(&result), result.change.steps.len())
    };
    assert_eq!(of(200.0, 5.0), (vec![], 3));
    assert_eq!(of(10_000.0, 5.0), (vec![(1, Why::TooFar)], 0));
    assert_eq!(of(1.0, 0.0), (vec![(1, Why::NoCapacity)], 0));
    assert_eq!(of(1.0, -5.0), (vec![(1, Why::NoCapacity)], 0));
}

#[test]
fn versions() {
    let version = |ids: &[&str]| {
        let all = ids.iter().map(|id| json!({"id": id, "name": id}));
        json!({"fixVersions": all.collect::<Vec<_>>()})
    };
    // 71 is out on 10 March, 70 on 20 March, and 72 and 73 have no such day.
    let site = site(vec![
        item(1, STORY, story(1.0)),
        item(2, STORY, all(&[story(1.0), version(&["72"])])),
        item(3, STORY, all(&[story(1.0), version(&["71"]), in_space(2)])),
        item(4, STORY, all(&[story(1.0), version(&["71"])])),
    ]);
    let of = |allowed: Overwrite, from: &str| {
        let mut team = weekly(1, 10.0);
        team.id = "scrum".into();
        let until = day(from);
        let weeks = day("01-04").iter_weeks().take_while(|it| *it < until);
        team.other = weeks.map(|it| (it.to_string(), 0.0)).collect();
        let plan = for_team(vec![team]);
        let allowed = Allowed {
            version: allowed,
            ..ALL
        };
        places(&plan, &site, &allowed, &[]);
        let after = opened(&applied(&plan, &run(&plan, &site, &allowed)), &site);
        [1, 2, 3, 4].map(|id| {
            let its = after.index.item(id).unwrap().items("fixVersions");
            let its: Vec<&str> = its.iter().map(|it| &*it.id).collect();
            its.join(",")
        })
    };
    assert_eq!(of(Overwrite::Never, "01-11"), ["", "72", "71", "71"]);
    assert_eq!(of(Overwrite::WhenEmpty, "01-11"), ["71", "72", "71", "71"]);
    assert_eq!(of(Overwrite::WhenEmpty, "03-08"), ["70", "72", "71", "71"]);
    // The other space has nothing later.
    assert_eq!(of(Overwrite::Always, "03-08"), ["70", "72", "71", "70"]);
    assert_eq!(of(Overwrite::Always, "03-22"), ["", "72", "71", "71"]);
}

#[test]
fn same_twice() {
    // The first one pulls the last one forward, and gets a sprint.
    let items = vec![
        item(1, STORY, story(4.0)),
        item(2, STORY, story(8.0)),
        item(3, STORY, story(4.0)),
    ];
    let site = site(linked(items, &[(3, 1)]));
    let plan = for_team(vec![scrum(1, 8.0)]);
    for sprint in [Overwrite::Never, Overwrite::WhenEmpty, Overwrite::Always] {
        let allowed = Allowed { sprint, ..ALL };
        let (one, two) = (run(&plan, &site, &allowed), run(&plan, &site, &allowed));
        assert!(one.change == two.change && one.left == two.left);
        let all = places(&plan, &site, &allowed, &[3, 1, 2]);
        let days: Vec<&str> = all.iter().map(|it| it.split_once(' ').unwrap().1).collect();
        assert_eq!(days, ["01-17>01-31", "02-01>02-14", "02-15>02-28"]);
    }
}

#[test]
fn the_result_is_what_it_says() {
    let items = vec![
        item(1, STORY, all(&[story(24.0), dates("01-02", "01-05")])),
        item(2, STORY, all(&[story(8.0), in_sprint(7)])),
    ];
    let site = site(linked(items, &[(1, 2)]));
    let mut team = scrum(1, 8.0);
    team.other = BTreeMap::from([("sprint:7".into(), 0.0), ("sprint:8".into(), 0.0)]);
    for (sprints, children) in [(true, true), (false, false)] {
        let mut plan = for_team(vec![team.clone()]);
        (plan.dates.sprints, plan.dates.children) = (sprints, children);
        assert_eq!(
            places(&plan, &site, &ALL, &[1, 2]),
            ["- 02-15>03-28", "- 03-29>04-11"]
        );
        let after = applied(&plan, &run(&plan, &site, &ALL));
        let wanted = [
            ("2027-02-15", 8.0),
            ("2027-03-01", 8.0),
            ("2027-03-15", 8.0),
            ("2027-03-29", 8.0),
        ];
        assert_eq!(planned(&after, &site, 0), amounts(&wanted));
        assert!(opened(&after, &site).warnings.is_empty());
    }
}

#[test]
fn left_out_takes_room() {
    // 8 in the active sprint, and the rest in the next one.
    let active = site(vec![
        item(
            1,
            STORY,
            all(&[story(16.0), in_sprint(6), dates("", "01-31")]),
        ),
        item(2, STORY, story(1.0)),
    ]);
    let plan = for_team(vec![scrum(1, 8.0)]);
    assert_eq!(places(&plan, &active, &ALL, &[2]), ["8 02-01>02-14"]);

    let both = |id| item(id, STORY, all(&[story(4.0), in_sprint(7)]));
    let circle = vec![both(1), both(2), item(3, STORY, story(1.0))];
    let circle = site(linked(circle, &[(1, 2), (2, 1)]));
    assert_eq!(places(&plan, &circle, &ALL, &[3]), ["8 02-01>02-14"]);

    // The first one goes before it is known that the second one stays.
    let far = site(vec![
        item(1, STORY, story(1.0)),
        item(2, STORY, all(&[story(9_999.0), in_sprint(7)])),
    ]);
    assert_eq!(why(&run(&plan, &far, &ALL)), [(2, Why::TooFar)]);
    assert_eq!(places(&plan, &far, &ALL, &[1]), ["8 02-01>02-14"]);
}

/// The same numbers every time.
struct Random(u64);

impl Random {
    fn below(&mut self, end: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % end
    }

    fn one<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len() as u64) as usize]
    }
}

/// The work items, plan and permissions of one made-up case.
fn made_up(seed: u64) -> (Vec<WorkItem>, Plan, Allowed) {
    let mut random = Random(seed * 7919 + 104_729);
    let count = 4 + random.below(14);
    let mut kinds: Vec<u64> = Vec::new();
    let mut items = Vec::new();
    for id in 1..=count {
        let kind = random.one(&[EPIC, STORY, STORY, STORY, SUBTASK]);
        let above: Vec<u64> = (1..id)
            .filter(|it| match kinds[*it as usize - 1] {
                EPIC => kind == STORY,
                STORY => kind == SUBTASK,
                _ => false,
            })
            .collect();
        kinds.push(kind);
        let mut fields = vec![json!({RANK: format!("0|{:03}", random.below(500))})];
        if kind == SUBTASK {
            let kind = json!({"id": SUBTASK.to_string(), "name": "x", "subtask": true});
            fields.push(json!({ "issuetype": kind }));
        }
        if !above.is_empty() && random.below(4) > 0 {
            fields.push(parent(random.one(&above)));
        }
        if random.below(6) > 0 {
            fields.push(
                json!({POINTS: random.one(&[0.0, 0.5, 1.0, 2.0, 3.0, 5.0, 8.0, 13.0, 40.0])}),
            );
        }
        if random.below(8) > 0 {
            let team = random.one(&["scrum", "scrum", "week", "other"]);
            fields.push(json!({TEAM: {"id": team, "name": team}}));
        }
        if random.below(3) == 0 {
            let sprint = random.one(&[5, 9, 6, 7, 7, 8]);
            let more = random.one(&[None, Some(5)]).filter(|it| *it != sprint);
            let all = more.into_iter().chain([sprint]);
            let all = all.map(|id: u64| json!({"id": id, "name": "Sprint"}));
            fields.push(json!({SPRINT: all.collect::<Vec<_>>()}));
        }
        if random.below(3) == 0 {
            let days = ["", "01-05", "01-12", "01-25", "02-03", "02-20", "03-09"];
            fields.push(dates(random.one(&days), random.one(&days)));
        }
        if random.below(5) == 0 {
            fields.push(done("2027-01-05"));
        }
        if random.below(4) == 0 {
            let id = random.one(&["70", "71", "72", "73"]);
            fields.push(json!({"fixVersions": [{"id": id, "name": id}]}));
        }
        items.push(item(id, kind, all(&fields)));
    }
    let links = random.below(count);
    let mut pairs: Vec<(u64, u64)> = Vec::new();
    for _ in 0..links {
        let (a, b) = (1 + random.below(count), 1 + random.below(count));
        // Mostly in one direction, or nearly all of it would be circles.
        let pair = if random.below(8) == 0 {
            (a, b)
        } else {
            (a.min(b), a.max(b))
        };
        if a != b && !pairs.contains(&pair) {
            pairs.push(pair);
        }
    }
    let count = random.one(&[0, 1, 2, 5]);
    let mut team = scrum(count, random.one(&[4.0, 8.0, 30.0]));
    if random.below(3) == 0 {
        team.other
            .insert("sprint:8".into(), random.one(&[0.0, 2.0]));
    }
    let mut week = weekly(random.one(&[1, 3]), random.one(&[3.0, 10.0]));
    week.source = random
        .one(&[None, Some(())])
        .map(|()| Source::Space("1".into()));
    let mut plan = for_team(vec![team, week]);
    plan.same_period = random.below(2) == 0;
    for id in 1..=kinds.len() as u64 {
        // Mostly epics, so what is below them stays.
        let one_in = match kinds[id as usize - 1] {
            EPIC => 3,
            SUBTASK => 6,
            _ => 15,
        };
        if random.below(one_in) == 0 {
            plan.leave_out.items.push(id);
        }
    }
    plan.dates.sprints = random.below(2) == 0;
    plan.dates.versions = random.below(3) == 0;
    plan.dates.children = random.below(4) > 0;
    let mut one = || random.one(&[Overwrite::Never, Overwrite::WhenEmpty, Overwrite::Always]);
    let allowed = Allowed {
        sprint: one(),
        team: one(),
        version: one(),
    };
    (linked(items, &pairs), plan, allowed)
}

/// What the schedule placed, by what changed and by asking which open work has its days.
fn check(seed: u64, site: &Site, plan: &Plan, allowed: &Allowed) -> usize {
    let levels = site.names.levels();
    let level = |id: u64| levels[&*site.index.item(id).unwrap().first("issuetype").unwrap().id];
    let before = opened(plan, site);
    let result = run(plan, site, allowed);
    let after = applied(plan, &result);
    let now = opened(&after, site);
    let placed: HashSet<u64> = result.change.steps.iter().map(|it| it.item).collect();
    let left: HashSet<u64> = result.left.iter().map(|it| it.0).collect();
    assert!(placed.is_disjoint(&left), "{seed}");
    assert!(placed.iter().all(|id| level(*id) >= 0), "{seed}");

    for team in &plan.teams {
        let days = ("2026-11-01".parse().unwrap(), "2031-12-31".parse().unwrap());
        let periods = periods(team, plan.estimate, days, &site.names, today());
        let old = loads(team, &periods, &before);
        let new = loads(team, &periods, &now);
        for ((period, old), new) in periods.iter().zip(old).zip(new) {
            let added = |load: &Load, is_in: bool| -> f64 {
                let all = load
                    .items
                    .iter()
                    .filter(|it| placed.contains(&it.0) == is_in);
                all.map(|it| it.1).sum()
            };
            // What stays can be too much already.
            let stays = added(&old, false);
            let (mine, still) = (added(&new, true), added(&new, false));
            assert!((stays - still).abs() < ALMOST, "{seed}: {}", period.id);
            let fits = mine <= ALMOST || mine + stays <= period.capacity + ALMOST;
            assert!(fits, "{seed}: {} has {mine} and {stays}", period.id);
        }
    }

    // Also what isn't in the plan, because its links count too.
    let everything: Vec<u64> = now.index.iter().map(|it| it.id).collect();
    let rules = plan.dates.rules(&site.names);
    let spans = spans(&everything, &rules, &now.index, &site.names, Amsterdam);
    let days = ("2026-11-01".parse().unwrap(), day("12-31"));
    let sprints = periods(&plan.teams[0], plan.estimate, days, &site.names, today());
    let story = |id: u64| {
        let item = now.index.item(id).unwrap();
        item.parent().filter(|_| level(id) < 0).unwrap_or(id)
    };
    let with_below = |id: u64| {
        let mut all = vec![id];
        let mut at = 0;
        while let Some(id) = all.get(at) {
            all.extend(now.index.children(*id));
            at += 1;
        }
        all
    };
    let sprint = |id: u64| sprint_of(now.index.item(id).unwrap(), site);
    let is_done = |id: u64| {
        let status = now.index.item(id).unwrap().first("status").unwrap();
        site.names.is_done(&status.id)
    };
    // It lies in the sprint that both have.
    let shares = |from: u64, id: u64| {
        let its = sprint(id).map(|it| format!("sprint:{it}"));
        let period = sprints.iter().find(|it| Some(&it.id) == its.as_ref());
        let ends = |it: &u64| spans[it].end.map(|it| it.0);
        plan.same_period
            && sprint(from) == sprint(id)
            && period.is_some_and(|it| ends(&from).is_none_or(|end| end <= it.end))
    };
    for item in now.index.iter() {
        for link in item.links().iter().filter(|it| it.outward) {
            let (from, to) = (story(item.id), story(link.other));
            // Finished work waits for nothing and holds nothing back.
            let is_over = is_done(link.other) || is_done(to);
            let is_over = is_over || level(item.id) < 0 && is_done(item.id);
            if from == to || is_over {
                continue;
            }
            for id in with_below(to).into_iter().filter(|id| placed.contains(id)) {
                let same = id == to && shares(from, id);
                for from in with_below(from).into_iter().filter(|id| !is_done(*id)) {
                    let late = is_late(&spans[&from], &spans[&id]);
                    let days = [from, id].map(|id| (&spans[&id], sprint(id)));
                    let why = format!("{seed}: {id} starts before {from} is done: {days:?}");
                    assert!(!late || same, "{why}");
                }
            }
        }
    }
    let outside = |id: &u64| now.warnings.contains(&(*id, Warning::OutsideItsSprint));
    assert!(!placed.iter().any(outside), "{seed}");
    let again = run(&after, site, allowed);
    assert!(
        again.change == PlanChange::default(),
        "{seed}: {}",
        said(&again)
    );
    placed.len()
}

#[test]
fn random_plans() {
    // One site for all of them, because making one takes longer than the rest.
    let threads = 5;
    let part = |part: u64| {
        let mut site = site(Vec::new());
        let (mut placed, mut failed) = (0, Vec::new());
        for seed in (0..500).filter(|seed| seed % threads == part) {
            let (mut items, plan, allowed) = made_up(seed);
            for item in &mut items {
                item.fields = and(item.fields.clone(), in_space(1));
            }
            // Over the ones of a larger case before it, or their sub-tasks and links would count.
            let rest = (items.len() as u64 + 1..18).map(|id| item(id, EPIC, json!({})));
            let rest: Vec<WorkItem> = rest.collect();
            site.store.save_work_items(&rest).unwrap();
            site.store.save_work_items(&items).unwrap();
            let keys: Vec<String> = items.iter().map(|it| it.key.clone()).collect();
            let mut index = Index::default();
            index.reload(&site.store, &keys).unwrap();
            site.index = index;
            let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                check(seed, &site, &plan, &allowed)
            }));
            match checked {
                Ok(count) => placed += count,
                // Its message is above.
                Err(_) => failed.push(seed),
            }
        }
        assert!(failed.is_empty(), "{failed:?}");
        placed
    };
    let placed: usize = std::thread::scope(|scope| {
        let all: Vec<_> = (0..threads)
            .map(|at| scope.spawn(move || part(at)))
            .collect();
        all.into_iter().map(|it| it.join().unwrap()).sum()
    });
    // Otherwise this shows nothing.
    assert!(placed > 900, "{placed}");
}

/// Run with `--release -- --ignored`.
#[test]
#[ignore = "measures time, so it needs a release build"]
fn thousand_in_time() {
    let mut items: Vec<WorkItem> = (1..=1000)
        .map(|id| {
            let above = id - id % 10;
            let fields = match id % 10 {
                0 => json!({}),
                _ if above == 0 => story((id % 8) as f64),
                // What gets no place takes room where it is.
                _ => all(&[
                    story((id % 8) as f64),
                    parent(above),
                    dates("02-01", &format!("03-{:02}", id % 28 + 1)),
                ]),
            };
            item(id, if id % 10 == 0 { EPIC } else { STORY }, fields)
        })
        .collect();
    let pairs: Vec<(u64, u64)> = (1..300).map(|at| (at * 3, at * 3 + 1)).collect();
    items = linked(items, &pairs);
    let site = site(items);
    // In the second one hardly anything fits.
    for capacity in [100.0, 5.0] {
        let plan = for_team(vec![scrum(5, capacity)]);
        let opened = opened(&plan, &site);
        let took = best_of_ten(|| {
            schedule(&plan, &opened, None, &ALL, &site.names, today());
        });
        println!("{took:?}");
        assert!(took.as_millis() < 1000, "{took:?}");
    }
}
