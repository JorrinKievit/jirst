//! The numbers, tiles, versions and calendar of a plan.

use super::*;
use crate::{
    month::{CalendarView, Entry, OfPlan, contents_of_plan},
    timeline::Dependency,
};

fn links(all: &[(u64, bool, u64)]) -> Value {
    let all = all.iter().map(|(id, outward, other)| {
        let id = id.to_string();
        link(&id, BLOCKS, *outward, *other)
    });
    json!({"issuelinks": all.collect::<Vec<_>>()})
}

fn team(id: &str) -> Value {
    json!({TEAM: {"id": id, "name": id}})
}

fn on(id: u64, kind: u64, all: &[Value]) -> WorkItem {
    item(id, kind, all.iter().cloned().fold(json!({}), and))
}

fn today() -> NaiveDate {
    day("01-10")
}

fn inside(opened: &Opened) -> &[Dependency] {
    &opened.dependencies.inside
}

/// Each tile as `item column.row`.
fn places(tiles: &[Tile]) -> Vec<String> {
    let mut all: Vec<_> = tiles.iter().collect();
    all.sort_by_key(|it| it.item);
    let all = all.into_iter();
    all.map(|it| format!("{} {}.{}", it.item, it.column, it.row))
        .collect()
}

#[test]
fn overview_counts() {
    let who = json!({"assignee": {"accountId": "kim", "displayName": "Kim"}});
    let priority = |id: &str| json!({"priority": {"id": id, "name": "x"}});
    let site = site(vec![
        // The children are done, on their way and to do. The last of them has no dates.
        on(1, EPIC, &[who.clone(), dates("01-01", "03-01")]),
        on(
            2,
            STORY,
            &[
                who.clone(),
                parent(1),
                status(2),
                dates("01-02", "01-05"),
                team("a"),
            ],
        ),
        on(
            3,
            STORY,
            &[parent(1), status(3), dates("01-02", "01-09"), team("a")],
        ),
        on(4, SUBTASK, &[who.clone(), parent(3)]),
        // Out of the period.
        on(5, STORY, &[dates("03-02", "03-05")]),
        // 6 blocks 7 blocks 8. What is done blocks nothing.
        on(
            6,
            STORY,
            &[
                who.clone(),
                dates("01-12", "01-13"),
                links(&[(100, true, 7)]),
                priority("9"),
            ],
        ),
        on(
            7,
            STORY,
            &[
                who.clone(),
                dates("01-14", "01-15"),
                links(&[(100, false, 6), (101, true, 8)]),
                priority("5"),
            ],
        ),
        on(
            8,
            STORY,
            &[
                who.clone(),
                dates("01-16", "01-17"),
                links(&[(101, false, 7), (102, false, 2)]),
            ],
        ),
    ]);
    let period = day("01-01")..=day("02-07");
    let opened = opened(&plan(), &site);
    let found = overview(&plan(), &opened, &period, &site.names, today());
    let [nobody, high, late, blocked] = &found.cards;
    assert_eq!(nobody, &[3]);
    assert_eq!(high, &[6]);
    assert_eq!(late, &[3]);
    assert_eq!(blocked, &[7, 8]);
    assert_eq!(found.statuses, [vec![1, 6, 7, 8], vec![3], vec![2]]);
    let [top] = &found.tops[..] else { panic!() };
    assert_eq!((top.item, top.level), (1, 1));
    assert_eq!(top.below, [vec![4], vec![3], vec![2]]);
    let blockers = found.blockers.iter();
    let blockers: Vec<_> = blockers
        .map(|it| (it.item, it.holds, sorted(&it.held)))
        .collect();
    let expected = [(6, Holds::Chain, vec![7, 8]), (7, Holds::Chain, vec![8])];
    assert_eq!(blockers, expected);
    let teams = found.teams.iter();
    let teams: Vec<_> = teams.map(|it| (&*it.team, it.level, &it.parts)).collect();
    assert_eq!(teams, [("a", 0, &[vec![], vec![3], vec![2]])]);
}

#[test]
fn late_blockers_come_first() {
    let blocks = |id, other| links(&[(id, true, other)]);
    let blocked = |id, other| links(&[(id, false, other)]);
    let site = site(vec![
        on(1, STORY, &[dates("01-20", "01-21"), blocks(100, 2)]),
        on(2, STORY, &[dates("01-22", "01-23"), blocked(100, 1)]),
        // It starts on the day the other ends.
        on(3, STORY, &[dates("01-20", "01-22"), blocks(101, 4)]),
        on(4, STORY, &[dates("01-22", "01-23"), blocked(101, 3)]),
        // It should have been done.
        on(5, STORY, &[dates("01-02", "01-03"), blocks(102, 6)]),
        on(6, STORY, &[dates("01-22", "01-23"), blocked(102, 5)]),
    ]);
    let opened = opened(&plan(), &site);
    let period = day("01-01")..=day("02-07");
    let found = overview(&plan(), &opened, &period, &site.names, today());
    let holds: Vec<_> = found
        .blockers
        .iter()
        .map(|it| (it.item, it.holds))
        .collect();
    let expected = [(3, Holds::Late), (5, Holds::Late), (1, Holds::Later)];
    assert_eq!(holds, expected);
}

#[test]
fn capacity_in_the_period() {
    let work = and(json!({POINTS: 5}), team("a"));
    let site = site(vec![on(1, STORY, &[work, dates("01-11", "01-12")])]);
    let weekly = PlanTeam {
        id: "a".into(),
        name: "A".into(),
        people: Vec::new(),
        style: Style::Weeks,
        source: None,
        weeks: 1,
        capacity: 8.0,
        other: BTreeMap::new(),
    };
    let plan = Plan {
        teams: vec![weekly],
        ..plan()
    };
    let opened = opened(&plan, &site);
    let period = day("01-11")..=day("01-24");
    let found = overview(&plan, &opened, &period, &site.names, today());
    let weeks = found.capacity[0].iter();
    let weeks: Vec<_> = weeks.map(|(it, load)| (it.start, load.planned)).collect();
    assert_eq!(weeks, [(day("01-11"), 5.0), (day("01-18"), 0.0)]);

    // "From", "Until" and both without an end stay near today, for both kinds of teams.
    let mut plan = plan;
    let sprints = PlanTeam {
        id: "b".into(),
        style: Style::Sprints,
        ..plan.teams[0].clone()
    };
    plan.teams.push(sprints);
    let (first, last) = (NaiveDate::MIN, NaiveDate::MAX);
    let far = day("01-10") - chrono::Days::new(4000);
    for (period, weeks) in [
        (first..=day("01-24"), 55),
        (day("01-11")..=last, 53),
        (first..=last, 106),
        (first..=far, 53),
    ] {
        let found = overview(&plan, &opened, &period, &site.names, today());
        let all = found.capacity[0].len();
        assert!(all.abs_diff(weeks) < 3, "{all} weeks in {period:?}");
        assert!(found.capacity[1].len() < 60);
        assert_eq!(found.capacity[1].is_empty(), *period.end() < today());
    }
}

/// An epic and a story of one team don't count together.
#[test]
fn teams_by_level() {
    let site = site(vec![
        on(1, EPIC, &[dates("01-01", "03-01"), team("a")]),
        on(2, STORY, &[parent(1), dates("01-02", "01-05"), team("a")]),
        on(3, STORY, &[status(3), dates("01-02", "01-05"), team("b")]),
    ]);
    let period = day("01-01")..=day("02-07");
    let opened = opened(&plan(), &site);
    let found = overview(&plan(), &opened, &period, &site.names, today());
    let teams = found.teams.iter();
    let teams: Vec<_> = teams
        .map(|it| (it.level, &*it.team, it.parts.iter().flatten().count()))
        .collect();
    assert_eq!(teams, [(1, "a", 1), (0, "a", 1), (0, "b", 1)]);
}

#[test]
fn capacity_of_a_sprint() {
    let work = |points: i64| json!({POINTS: points});
    let site = site(vec![
        on(1, STORY, &[in_sprint(7), work(5), team("a")]),
        on(2, STORY, &[in_sprint(7), work(3), team("b")]),
    ]);
    let board = |id: &str, style: Style| PlanTeam {
        id: id.into(),
        name: id.into(),
        people: Vec::new(),
        style,
        source: Some(Source::Board("3".into())),
        weeks: 2,
        capacity: 4.0,
        other: BTreeMap::new(),
    };
    let plan = Plan {
        teams: vec![board("a", Style::Sprints), board("b", Style::Weeks)],
        ..plan()
    };
    let opened = opened(&plan, &site);
    let load = |team: &PlanTeam, sprint: u64| {
        let found = sprint_load(sprint, team, plan.estimate, &opened, &site.names, today());
        found.map(|(period, load)| (period.capacity, load.planned))
    };
    assert_eq!(load(&plan.teams[0], 7), Some((4.0, 5.0)));
    // A team that plans in weeks has no sprints.
    assert_eq!(load(&plan.teams[1], 7), None);
    assert_eq!(load(&plan.teams[0], 99), None);
}

#[test]
fn tiles_in_order() {
    // 1 blocks 2 and 3, both block 4, and 5, 6 and 7 are a circle that blocks 8.
    let pairs = [
        (1, 2),
        (1, 3),
        (2, 4),
        (3, 4),
        (5, 6),
        (6, 7),
        (7, 5),
        (6, 8),
    ];
    let items = (1..=8).map(|id| {
        let its = pairs.iter().zip(100..).filter_map(|((from, to), link)| {
            let is_from = *from == id;
            let other = if is_from { *to } else { *from };
            (is_from || *to == id).then_some((link, is_from, other))
        });
        on(id, STORY, &[links(&its.collect::<Vec<_>>())])
    });
    let site = site(items.collect());
    let opened = opened(&plan(), &site);
    let (found, lifted) = tiles(inside(&opened), 0, None, &opened, &site.names);
    let of = |id: u64| found.iter().find(|it| it.item == id).unwrap();
    for (from, to) in pairs.iter().filter(|it| **it != (7, 5)) {
        assert!(of(*from).column < of(*to).column, "{from} {to}");
    }
    let expected = [
        "1 0.0", "2 1.0", "3 1.1", "4 2.0", "5 0.2", "6 1.2", "7 2.2", "8 2.3",
    ];
    assert_eq!(places(&found), expected);
    let places: HashSet<_> = found.iter().map(|it| (it.column, it.row)).collect();
    assert_eq!(places.len(), found.len());
    assert_eq!(lifted.len(), pairs.len());
    assert!(!lifted[0].is_sum());
}

#[test]
fn tiles_per_group() {
    let site = site(vec![
        on(
            1,
            STORY,
            &[team("a"), links(&[(100, true, 2), (101, true, 3)])],
        ),
        on(2, STORY, &[links(&[(100, false, 1)])]),
        on(3, STORY, &[team("b"), links(&[(101, false, 1)])]),
    ]);
    let mut plan = plan();
    plan.scenarios[0].teams.insert(2, "plan:x".into());
    let opened = opened(&plan, &site);
    let by = Some(GroupBy::Team);
    let (found, _) = tiles(inside(&opened), 0, by, &opened, &site.names);
    let groups = found
        .iter()
        .map(|it| (it.group.as_deref().unwrap(), it.row));
    let groups: Vec<_> = groups.collect();
    assert_eq!(groups, [("a", 0), ("plan:x", 1), ("b", 2)]);
}

#[test]
fn lifted_to_epics() {
    // Two links between the stories of epics 1 and 2, one inside epic 1, and one to a story
    // without an epic.
    let site = site(vec![
        on(1, EPIC, &[]),
        on(2, EPIC, &[]),
        on(
            3,
            STORY,
            &[
                parent(1),
                dates("01-01", "01-05"),
                links(&[(100, true, 5), (102, true, 4)]),
            ],
        ),
        on(
            4,
            STORY,
            &[parent(1), links(&[(101, true, 6), (102, false, 3)])],
        ),
        on(
            5,
            STORY,
            &[
                parent(2),
                dates("01-04", "01-06"),
                links(&[(100, false, 3)]),
            ],
        ),
        on(
            6,
            STORY,
            &[parent(2), links(&[(101, false, 4), (103, true, 7)])],
        ),
        on(7, STORY, &[links(&[(103, false, 6)])]),
    ]);
    let opened = opened(&plan(), &site);
    let (found, lifted) = tiles(inside(&opened), 1, None, &opened, &site.names);
    assert_eq!(places(&found), ["1 0.0", "2 1.0", "7 2.0"]);
    let show = |it: &Lifted| (it.from, it.to, it.links.len(), it.late, it.is_sum());
    let lifted: Vec<_> = lifted.iter().map(show).collect();
    assert_eq!(lifted, [(1, 2, 2, true, true), (2, 7, 1, false, true)]);
}

#[test]
fn versions_of_all_spaces() {
    let version = |id: &str, space: u64, more: Value| {
        let json = json!({"id": id, "name": id, "projectId": space});
        Reference {
            kind: RefKind::Version,
            id: id.into(),
            name: id.into(),
            json: and(json, more),
        }
    };
    let fixed = |id: &str| json!({"fixVersions": [{"id": id, "name": id}]});
    let mut site = site(vec![
        on(1, STORY, &[fixed("91"), status(2), dates("", "02-20")]),
        on(2, STORY, &[fixed("91"), dates("", "02-20")]),
        on(3, STORY, &[fixed("91"), dates("", "02-10")]),
        on(4, STORY, &[fixed("92"), in_space(2)]),
    ]);
    let to = json!({"startDate": "2027-01-20", "releaseDate": "2027-02-10"});
    let of_other = json!({"startDate": "2027-01-05", "releaseDate": "2027-01-09"});
    let all = [version("91", 1, to), version("92", 2, of_other)];
    site.store.save_references(&all).unwrap();
    reload(&mut site);
    let mut plan = plan();
    let find = |plan: &Plan| {
        let opened = opened(plan, &site);
        let spaces = spaces(plan, &opened, &site.names);
        assert_eq!(spaces, ["1", "2"]);
        let mut all = versions(plan, &opened, &spaces, &site.names, today());
        all.retain(|it| ["91", "92"].contains(&&*it.id));
        all
    };
    let found = find(&plan);
    assert_eq!(found[0].counts, [2, 0, 1]);
    assert_eq!(found[0].too_late, [2]);
    assert!(!found[0].is_overdue && found[1].is_overdue);

    let both = CrossRelease {
        name: "Spring".into(),
        versions: vec!["91".into(), "92".into()],
    };
    let expected = (Some(day("01-05")), Some(day("02-10")));
    assert_eq!(both.dates(&site.names), expected);

    // Its work leaves the plan, and the version stays in the list to put it back.
    plan.leave_out.versions.push("92".into());
    assert!(!opened(&plan, &site).items.contains(&4));
    assert!(find(&plan)[1].is_left_out);
    plan.leave_out.versions.clear();
    assert!(opened(&plan, &site).items.contains(&4));
}

#[test]
fn calendar_of_a_plan() {
    let site = site(vec![
        on(1, EPIC, &[]),
        on(2, STORY, &[parent(1), dates("01-05", "01-06")]),
        on(3, STORY, &[in_sprint(7)]),
        on(4, STORY, &[]),
    ]);
    let mut plan = plan();
    plan.dates.sprints = true;
    let opened = opened(&plan, &site);
    assert!(opened.spans[&1].end.is_some());
    let rules = plan.dates.rules(&site.names);
    let of = OfPlan {
        items: &opened.items,
        rules: &rules,
        spans: &opened.spans,
        sprints: &HashSet::from([7]),
        spaces: &[],
    };
    let show =
        |view: &CalendarView| contents_of_plan(&of, view, &opened.index, &site.names, |_| true);
    let found = show(&CalendarView::default());
    let entries: Vec<_> = found.entries.iter().map(|it| it.0.clone()).collect();
    assert_eq!(entries, [Entry::Item(2), Entry::Item(3)]);
    assert_eq!(found.unscheduled, [1, 4]);
    assert_eq!(found.start_field.as_deref(), Some(START));
    let with_sprints = CalendarView {
        sprints: true,
        ..CalendarView::default()
    };
    assert_eq!(show(&with_sprints).entries[0].0, Entry::Sprint(7));
}

/// A field with a time gets midnight there, because Jira doesn't take only a day for it.
#[test]
fn day_in_a_field() {
    let site = site(Vec::new());
    let value = |field| crate::timeline::day_in(field, day("01-14"), &site.names);
    assert_eq!(value("duedate"), json!("2027-01-14"));
    let time = value("created");
    let time = time.as_str().unwrap();
    assert!(time.contains('T'));
}
