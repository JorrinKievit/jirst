use std::collections::{BTreeMap, HashSet};

use super::*;
use crate::{
    query::{Basic, Choice, FieldFilter, Test},
    rows::{More, Row, RowsView, rows_with},
};

fn team(id: &str) -> Value {
    json!({TEAM: {"id": id, "name": format!("Team {id}")}})
}

fn plan_team(id: &str, name: &str) -> PlanTeam {
    PlanTeam {
        id: id.into(),
        name: name.into(),
        people: Vec::new(),
        style: Style::Weeks,
        source: None,
        weeks: 2,
        capacity: 30.,
        other: BTreeMap::new(),
    }
}

/// The names of the groups with the work items below them.
fn grouped(field: &str, groups: &[(&str, &[&str])], plan: &Plan, site: &Site) -> Vec<String> {
    let opened = opened(plan, site);
    let named = groups.iter().map(|(name, of)| {
        let of = of.iter().map(ToString::to_string).collect();
        (name.to_string(), of)
    });
    let lanes = lanes(field, &named.collect(), &opened, plan, &site.names);
    let view = RowsView {
        group: Some(field.into()),
        ..RowsView::default()
    };
    let more = More {
        lanes: lanes.as_ref(),
        also: None,
    };
    let (items, index) = (&opened.items, &opened.index);
    let rows = rows_with(items, None, &view, true, more, index, &site.names);
    let rows = rows.rows.iter().filter_map(|row| match row {
        Row::Group { name, count, .. } => Some(format!("{name} ({count})")),
        Row::Item { id, .. } => Some(id.to_string()),
        Row::Rest { .. } => None,
    });
    rows.collect()
}

#[test]
fn a_lane_per_team_of_a_sprint() {
    let site = site(vec![
        item(1, STORY, and(in_sprint(7), team("a"))),
        item(2, STORY, and(in_sprint(7), team("b"))),
        item(3, STORY, in_sprint(7)),
        item(4, STORY, and(in_sprint(8), team("a"))),
        // It goes with its story.
        item(5, SUBTASK, parent(2)),
        item(6, STORY, json!({})),
    ]);
    let mut plan = plan();
    plan.teams = vec![plan_team("b", "Bees")];
    assert_eq!(
        grouped(SPRINT, &[], &plan, &site),
        [
            "Sprint 7, Bees (2)",
            "2",
            "5",
            "Sprint 7, Team a (1)",
            "1",
            "Sprint 7, no team (1)",
            "3",
            "Sprint 8 (1)",
            "4",
            "None (1)",
            "6"
        ]
    );
}

#[test]
fn teams_of_the_plan_too() {
    let items = vec![item(1, STORY, team("a")), item(2, STORY, team("a"))];
    let site = site(items);
    let mut plan = plan();
    plan.teams = vec![plan_team("plan:x", "Crew")];
    plan.scenarios[0].teams.insert(2, "plan:x".into());
    let shown = grouped(super::super::TEAM, &[], &plan, &site);
    assert_eq!(shown, ["Crew (1)", "2", "Team a (1)", "1"]);
}

#[test]
fn versions_by_their_day_and_named_groups() {
    let version = |id: &str| json!({"fixVersions": [{"id": id, "name": id}]});
    let labels = |all: &[&str]| json!({"labels": all});
    let site = site(vec![
        item(1, STORY, and(version("70"), labels(&["ui", "web"]))),
        item(2, STORY, and(version("71"), labels(&["api"]))),
        item(3, STORY, and(version("72"), labels(&["web", "api"]))),
    ]);
    let shown = grouped("fixVersions", &[], &plan(), &site);
    assert_eq!(shown, ["71 (1)", "2", "70 (1)", "1", "72 (1)", "3"]);
    // Twice in one group is once.
    let groups: &[(&str, &[&str])] = &[("Front", &["labels:ui", "labels:web"])];
    let shown = grouped("labels", groups, &plan(), &site);
    assert_eq!(shown, ["Front (2)", "1", "3", "api (2)", "2", "3"]);
    // A component with the same name is something else.
    let opened = opened(&plan(), &site);
    let groups = BTreeMap::from([("Front".to_string(), vec!["components:ui".into()])]);
    assert!(lanes("labels", &groups, &opened, &plan(), &site.names).is_none());
}

#[test]
fn every_filter() {
    let site = site(vec![
        item(1, EPIC, dates("01-01", "02-01")),
        item(
            2,
            STORY,
            and(parent(1), and(dates("01-05", "01-08"), team("a"))),
        ),
        item(
            3,
            STORY,
            and(
                and(dates("01-06", "01-20"), in_sprint(7)),
                json!({"issuelinks": [link("9", BLOCKS, false, 2)], "summary": "Heat pump",
                    "fixVersions": [{"id": "70", "name": "70"}]}),
            ),
        ),
        item(4, STORY, json!({"priority": {"id": "9", "name": "High"}})),
    ]);
    let plan = plan();
    let opened = opened(&plan, &site);
    let look = |filter: PlanFilter, basic: Basic| {
        let is_wrong = |id| id == 4;
        let left = narrow(
            (&filter, &basic),
            &opened,
            &opened.dependencies,
            &plan,
            &site.names,
            is_wrong,
            now(),
        );
        left.unwrap().map(|left| {
            let mut left: Vec<u64> = left.into_iter().collect();
            left.sort_unstable();
            left
        })
    };
    let by = |filter: PlanFilter| look(filter, Basic::default()).unwrap();
    let text = |text: &str| Basic {
        text: text.into(),
        ..Basic::default()
    };
    let none = PlanFilter::default;
    assert_eq!(look(none(), Basic::default()), None);
    assert_eq!(
        by(PlanFilter {
            levels: vec![1],
            ..none()
        }),
        [1]
    );
    assert_eq!(
        by(PlanFilter {
            versions: vec!["70".into()],
            ..none()
        }),
        [3]
    );
    assert_eq!(
        by(PlanFilter {
            teams: vec!["a".into()],
            ..none()
        }),
        [2]
    );
    assert_eq!(
        by(PlanFilter {
            teams: vec![String::new()],
            ..none()
        }),
        [1, 3, 4]
    );
    let on = |it| PlanFilter {
        dependencies: Some(it),
        ..none()
    };
    assert_eq!(by(on(ByDependency::Any)), [2, 3]);
    assert_eq!(by(on(ByDependency::Late)), [2, 3]);
    assert_eq!(by(on(ByDependency::Of(4))), [4]);
    assert_eq!(
        by(PlanFilter {
            warnings: true,
            ..none()
        }),
        [4]
    );
    assert_eq!(
        by(PlanFilter {
            future_sprints: true,
            ..none()
        }),
        [3]
    );
    let only = PlanFilter {
        only: vec![4, 2],
        ..none()
    };
    assert_eq!(by(only), [2, 4]);
    let days = Some((day("01-09"), day("01-12")));
    assert_eq!(
        by(PlanFilter {
            dates: days,
            ..none()
        }),
        [1, 3]
    );
    assert_eq!(look(none(), text("PUMP heat")).unwrap(), [3]);
    assert_eq!(look(none(), text("ab-2")).unwrap(), [2]);
    // Together with a field.
    let high = Choice {
        name: "High".into(),
        ids: vec!["9".into()],
    };
    let high = Basic {
        fields: vec![FieldFilter {
            field: "priority".into(),
            test: Test::Any(vec![Some(high)]),
        }],
        ..Basic::default()
    };
    assert_eq!(look(none(), high.clone()).unwrap(), [4]);
    let both = look(
        PlanFilter {
            levels: vec![1],
            ..none()
        },
        high,
    );
    assert!(both.unwrap().is_empty());
}

#[test]
fn the_whole_hierarchy() {
    let site = site(vec![
        item(1, EPIC, json!({})),
        item(2, STORY, parent(1)),
        item(3, STORY, parent(1)),
        item(4, SUBTASK, parent(3)),
        item(5, STORY, json!({})),
    ]);
    let opened = opened(&plan(), &site);
    let matches = HashSet::from([1, 2]);
    let also = whole(&matches, &opened.index);
    assert_eq!(also, HashSet::from([3, 4]));
    let shown = |also: Option<&HashSet<u64>>| {
        let more = More { lanes: None, also };
        let view = RowsView::default();
        let (items, index) = (&opened.items, &opened.index);
        let rows = rows_with(items, Some(&matches), &view, true, more, index, &site.names);
        // Only what matches counts.
        assert_eq!(rows.total, 2);
        let rows = rows.rows.into_iter().filter_map(|row| match row {
            Row::Item { id, muted, .. } => Some((id, muted)),
            _ => None,
        });
        rows.collect::<Vec<_>>()
    };
    assert_eq!(shown(None), [(1, false), (2, false)]);
    let all = [(1, false), (2, false), (3, true), (4, true)];
    assert_eq!(shown(Some(&also)), all);
}

#[test]
fn progress_of_everything_below() {
    let points = |points: f64| json!({ POINTS: points });
    let site = site(vec![
        item(1, FEATURE, json!({})),
        // Its own doesn't count, because its stories have some.
        item(2, EPIC, and(parent(1), points(50.))),
        item(
            3,
            STORY,
            and(and(parent(2), points(5.)), done("2027-01-08")),
        ),
        item(4, STORY, and(parent(2), points(3.))),
        // Its sub-tasks count for it, and one is done.
        item(5, STORY, parent(2)),
        item(
            6,
            SUBTASK,
            and(and(parent(5), points(1.)), done("2027-01-08")),
        ),
        item(7, SUBTASK, and(parent(5), points(1.))),
        item(8, STORY, parent(2)),
        item(9, SUBTASK, parent(8)),
        item(10, SUBTASK, parent(8)),
        // Nothing below it, so its own counts.
        item(11, EPIC, and(parent(1), points(8.))),
        item(12, EPIC, parent(1)),
    ]);
    let progress = progress(&opened(&plan(), &site));
    let expected = Progress {
        done: 2,
        all: 8,
        estimate_done: 6.,
        estimate: 10.,
        without: 1,
    };
    assert_eq!(progress[&2], expected);
    let expected = Progress {
        done: 2,
        all: 11,
        estimate_done: 6.,
        estimate: 18.,
        without: 2,
    };
    assert_eq!(progress[&1], expected);
    assert!(!progress.contains_key(&3));
}

#[test]
fn dates_of_several() {
    let site = site(vec![
        item(1, EPIC, dates("01-01", "02-01")),
        item(2, STORY, and(parent(1), dates("01-05", "01-08"))),
        item(3, STORY, and(parent(1), dates("01-07", "01-20"))),
        item(4, EPIC, dates("01-03", "")),
    ]);
    let plan = plan();
    let opened = opened(&plan, &site);
    let rules = plan.dates.rules(&site.names);
    let set = |start, end| {
        let new = set_dates(&[1, 4], (start, end), &opened, &rules, &site.names);
        let steps = new.steps.into_iter().map(|step| match step.change {
            Change::Field { field, to, .. } => (step.item, field, to),
            _ => panic!("only fields"),
        });
        (steps.collect::<Vec<_>>(), new.empty)
    };
    assert_eq!(set(DateTo::Keep, DateTo::Keep), (Vec::new(), 0));
    let field = |id: u64, field: &str, to: Value| (id, field.to_string(), to);
    let (steps, empty) = set(DateTo::Children, DateTo::Children);
    let from_children = [
        field(1, START, json!(day("01-05"))),
        field(1, END, json!(day("01-20"))),
    ];
    assert_eq!((&*steps, empty), (&from_children[..], 1));
    let (steps, _) = set(DateTo::Clear, DateTo::Day(day("02-01")));
    let mixed = [
        field(1, START, Value::Null),
        field(4, START, Value::Null),
        field(4, END, json!(day("02-01"))),
    ];
    assert_eq!(steps, mixed);
    // 1 has a day of its own to take, so it doesn't stay as it is.
    let (_, empty) = set(DateTo::Day(day("01-01")), DateTo::Children);
    assert_eq!(empty, 0);
    let backwards = |start, end| {
        let new = set_dates(&[1, 4], (start, end), &opened, &rules, &site.names);
        new.backwards
    };
    // 1 ends on 1 February, and 4 has no end.
    assert_eq!(backwards(DateTo::Day(day("02-02")), DateTo::Keep), [1]);
    // Without an end of its own, 1 ends with its children on 20 January.
    assert_eq!(backwards(DateTo::Day(day("01-25")), DateTo::Clear), [1]);
    assert!(backwards(DateTo::Day(day("01-10")), DateTo::Clear).is_empty());
    assert_eq!(backwards(DateTo::Keep, DateTo::Day(day("01-02"))), [4]);
}

#[test]
fn views_go_with_the_plan() {
    let mut site = site(Vec::new());
    let plan = plan();
    site.store.add_plan(&plan).unwrap();
    let name = format!("app.views.plan.{}", plan.id);
    site.store.set_setting(&name, "[]").unwrap();
    site.store.delete_plan(&plan.id).unwrap();
    assert_eq!(site.store.setting(&name).unwrap(), None);
}
