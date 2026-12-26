use serde_json::{Value as Json, json};

use super::*;
use crate::{
    board::{
        Column, CustomFilter, Filters, Subtasks,
        tests::{
            DOING, DONE, EPIC, NOWHERE, RANK, SPRINT, SUBTASK, Setup, TASK, TO_DO, and, item, now,
            parent, person, setup,
        },
    },
    edits::Place,
    model::{RefKind, Reference, WorkItem},
    query::{Choice, FieldFilter},
};

const POINTS: &str = "customfield_4";
const COLOUR: &str = "customfield_5";
const EPIC_STATUS: &str = "customfield_6";
const START: &str = "customfield_7";

fn sprint(id: u64, state: &str) -> Json {
    json!({"id": id, "name": format!("Sprint {id}"), "state": state, "boardId": 3})
}

/// The sprints of a work item, such as `[(1, "closed"), (2, "active")]`.
fn within(sprints: &[(u64, &str)]) -> Json {
    let sprints = sprints.iter().map(|(id, state)| sprint(*id, state));
    json!({SPRINT: sprints.collect::<Vec<_>>()})
}

fn points(points: f64) -> Json {
    json!({POINTS: points})
}

fn versions(ids: &[&str]) -> Json {
    let version = |id: &&str| json!({"id": id, "name": id, "released": false});
    json!({"fixVersions": ids.iter().map(version).collect::<Vec<_>>()})
}

fn add_references(s: &mut Setup, kind: RefKind, all: &[Json]) {
    let all = all.iter().map(|json| Reference {
        kind,
        id: json["id"].to_string().trim_matches('"').into(),
        name: json["name"].as_str().unwrap().into(),
        json: json.clone(),
    });
    s.store.save_references(&all.collect::<Vec<_>>()).unwrap();
    s.names = Names::load(&s.store, "me").unwrap();
}

/// A scrum board with these sprints, the columns To Do, In Progress and Done, and story points.
fn scrum(items: Vec<WorkItem>, sprints: &[(u64, &str)]) -> Setup {
    let mut s = setup(items);
    let field = |id: &str, name: &str, custom: &str| {
        let custom = format!("com.pyxis.greenhopper.jira:{custom}");
        json!({"id": id, "name": name, "clauseNames": [name], "schema": {"custom": custom}})
    };
    let fields = [
        field(POINTS, "Story point estimate", "jsw-story-points"),
        field(COLOUR, "Issue color", "jsw-issue-color"),
        field(EPIC_STATUS, "Epic Status", "gh-epic-status"),
    ];
    add_references(&mut s, RefKind::Field, &fields);
    let all: Vec<Json> = sprints
        .iter()
        .map(|(id, state)| sprint(*id, state))
        .collect();
    add_references(&mut s, RefKind::Sprint, &all);
    let of = |it: &Json| Sprint::of(&it["id"].to_string(), it["name"].as_str().unwrap(), it);
    s.settings.sprints = all.iter().filter_map(of).collect();
    s.settings.kind = BoardKind::Scrum;
    s.settings.backlog = Backlog::None;
    s.settings.estimate = Some(POINTS.into());
    s
}

/// A kanban board with "Parked" as its backlog.
fn kanban(items: Vec<WorkItem>) -> Setup {
    let mut s = setup(items);
    s.settings.backlog = Backlog::Statuses(vec![NOWHERE.to_string()]);
    s
}

/// A team-managed board without sprints, with these in its backlog.
fn team(items: Vec<WorkItem>, backlog: &[u64]) -> Setup {
    let mut s = setup(items);
    s.settings.kind = BoardKind::Team {
        sprints: false,
        backlog: true,
    };
    s.settings.backlog = Backlog::Items(backlog.into());
    s
}

fn page(s: &Setup) -> BacklogPage {
    build(&s.settings, &s.view, &s.index, &s.names, &s.answers, now())
}

/// Such as `Sprint 1: 1(4) 2 | Backlog: 3`, with sub-tasks in brackets.
fn show(s: &Setup) -> String {
    let row = |row: &Row| {
        let subtasks: Vec<_> = row.subtasks.iter().map(u64::to_string).collect();
        match subtasks.is_empty() {
            true => format!(" {}", row.id),
            false => format!(" {}({})", row.id, subtasks.join(" ")),
        }
    };
    let list = |list: &List| {
        let rows: String = list.rows.iter().map(row).collect();
        format!("{}:{rows}", list.name)
    };
    let lists: Vec<_> = page(s).lists.iter().map(list).collect();
    lists.join(" | ")
}

fn drop_on(s: &Setup, items: &[u64], list: ListKind, spot: Spot) -> Dropped {
    let page = page(s);
    drop(&page, &s.settings, &s.index, &s.names, items, &list, spot)
}

/// Such as `1 to 5` for a sprint, `1 on` for a board, and `1 before 2` for a place.
fn steps(dropped: &Dropped) -> Vec<String> {
    let steps = dropped
        .steps
        .iter()
        .map(|Step { item, change, .. }| match change {
            Change::Field { field, to, .. } if field == SPRINT => match to["id"].as_u64() {
                Some(to) => format!("{item} to {to}"),
                None => format!("{item} to the backlog"),
            },
            Change::OnBoard { on: true, .. } => format!("{item} on"),
            Change::OnBoard { on: false, .. } => format!("{item} off"),
            Change::Rank { place, .. } => match place {
                Place::Before(id) => format!("{item} before {id}"),
                Place::After(id) => format!("{item} after {id}"),
            },
            other => format!("{other:?}"),
        });
    steps.collect()
}

#[test]
fn scrum_lists() {
    let s = scrum(
        vec![
            item(1, TO_DO, TASK, within(&[(6, "future")])),
            item(2, DONE, TASK, within(&[(5, "active")])),
            item(3, TO_DO, TASK, json!({RANK: "0|9"})),
            item(4, DOING, TASK, json!({})),
            item(5, DONE, TASK, json!({})),
            item(6, TO_DO, TASK, within(&[(4, "future")])),
        ],
        &[(6, "future"), (4, "future"), (5, "active")],
    );
    assert_eq!(
        show(&s),
        "Sprint 5: 2 | Sprint 6: 1 | Sprint 4: 6 | Backlog: 4 3"
    );
    assert_eq!(page(&s).spaces, ["1"]);
}

#[test]
fn rules_of_the_help_page() {
    let mut s = scrum(
        vec![
            item(1, TO_DO, TASK, json!({})),
            item(2, TO_DO, SUBTASK, parent(1)),
            item(3, TO_DO, EPIC, json!({})),
            item(4, NOWHERE, TASK, json!({})),
            item(5, DONE, TASK, json!({})),
            item(6, TO_DO, TASK, within(&[(1, "closed"), (2, "closed")])),
            item(7, TO_DO, TASK, within(&[(1, "closed"), (3, "active")])),
            item(8, NOWHERE, TASK, within(&[(3, "active")])),
            // Its parent isn't here.
            item(9, TO_DO, SUBTASK, parent(5)),
        ],
        &[(3, "active")],
    );
    assert_eq!(show(&s), "Sprint 3: 7 | Backlog: 1(2) 6");
    // The last column that has statuses is the one before it.
    s.settings.columns[2].statuses.clear();
    assert_eq!(show(&s), "Sprint 3: 7 | Backlog: 1(2) 6");
    s.settings.columns.insert(
        1,
        Column {
            name: "Waiting".into(),
            statuses: vec![NOWHERE.to_string()],
            min: None,
            max: None,
        },
    );
    assert_eq!(show(&s), "Sprint 3: 7 8 | Backlog: 1(2) 4 6");
}

#[test]
fn kanban_lists() {
    let mut s = kanban(vec![
        item(1, NOWHERE, TASK, json!({})),
        item(2, NOWHERE, SUBTASK, parent(1)),
        item(3, TO_DO, SUBTASK, parent(1)),
        item(4, TO_DO, TASK, json!({})),
        item(5, DOING, TASK, json!({})),
        item(6, NOWHERE, SUBTASK, parent(5)),
        item(7, DOING, SUBTASK, parent(1)),
        item(8, NOWHERE, EPIC, json!({})),
    ]);
    assert_eq!(show(&s), "To Do: 3 4 | Backlog: 1(2) 6");
    // The setting of the board that makes epics cards.
    s.view.epics = Some(true);
    assert_eq!(show(&s), "To Do: 3 4 | Backlog: 1(2) 6 8");
}

#[test]
fn kanban_without_backlog() {
    let mut s = setup(vec![item(1, TO_DO, TASK, json!({}))]);
    assert!(!has_backlog(&s.settings) && page(&s).lists.is_empty());
    s.settings.backlog = Backlog::None;
    assert!(!has_backlog(&s.settings));
    let has = |kind| {
        let mut settings = kanban(vec![]).settings;
        settings.kind = kind;
        has_backlog(&settings)
    };
    assert!(has(BoardKind::Kanban) && has(BoardKind::Scrum));
    for backlog in [true, false] {
        let sprints = backlog;
        assert_eq!(has(BoardKind::Team { sprints, backlog }), backlog);
    }
}

#[test]
fn team_without_sprints() {
    let mut s = team(
        vec![
            item(1, TO_DO, TASK, json!({})),
            item(2, TO_DO, TASK, json!({})),
            item(3, DOING, SUBTASK, parent(2)),
            item(4, DONE, TASK, json!({})),
            item(
                5,
                DONE,
                TASK,
                json!({"updated": "2026-11-01T10:00:00.000+0000"}),
            ),
            item(6, TO_DO, EPIC, json!({})),
        ],
        &[2],
    );
    assert_eq!(show(&s), "Board: 1 4 | Backlog: 2(3)");
    s.settings.backlog = Backlog::Unknown;
    let page = page(&s);
    assert!(has_backlog(&s.settings) && page.lists.is_empty());
    assert!(page.notes.contains(&Note::BacklogUnknown));
}

#[test]
fn filters_work_the_same() {
    let mut s = scrum(
        vec![
            item(1, TO_DO, TASK, and(person("kim"), versions(&["71"]))),
            item(2, TO_DO, TASK, person("sam")),
            item(3, TO_DO, SUBTASK, and(parent(2), person("kim"))),
            item(4, TO_DO, SUBTASK, and(parent(2), person("sam"))),
            item(5, TO_DO, TASK, versions(&["70", "71"])),
        ],
        &[],
    );
    let filter = |s: &mut Setup, filters: Filters| {
        s.view.filters = filters;
        let page = page(s);
        let backlog = &page.lists[0];
        (show(s), backlog.shown, backlog.total)
    };
    let kim = Filters {
        assignees: vec![Some("kim".into())],
        ..Filters::default()
    };
    assert_eq!(filter(&mut s, kim), ("Backlog: 1 2(3)".into(), 2, 3));
    // A version is one of the other fields.
    let version = |id: Option<&str>| {
        let choice = id.map(|id| Choice {
            name: id.into(),
            ids: vec![id.into()],
        });
        let (field, test) = ("fixVersions".into(), Test::Any(vec![choice]));
        Filters {
            more: vec![FieldFilter { field, test }],
            ..Filters::default()
        }
    };
    let by_version = filter(&mut s, version(Some("71")));
    assert_eq!(by_version, ("Backlog: 1 5".into(), 2, 3));
    let without = filter(&mut s, version(None));
    assert_eq!(without, ("Backlog: 2(3 4)".into(), 1, 3));
    let options = page(&s).options_for("fixVersions", None, &s.settings, &s.index, &s.names);
    let options = options.iter().map(|it| {
        let name = it.choice.as_ref().map_or("Empty", |it| &it.name);
        (name.to_string(), it.count)
    });
    let all = [("70", 1), ("71", 2), ("Empty", 3)];
    let all = all.map(|(name, count)| (name.to_string(), count));
    assert_eq!(options.collect::<Vec<_>>(), all);

    s.settings.custom_filters = vec![CustomFilter {
        id: 8,
        name: "Hard".into(),
        jql: "text ~ boat".into(),
    }];
    let hard = Filters {
        custom: vec![8],
        ..Filters::default()
    };
    s.answer("text ~ boat", &[2]);
    assert_eq!(filter(&mut s, hard).1, 1);
    assert_eq!(page(&s).asks, ["text ~ boat"]);
}

#[test]
fn work_without_a_column_counts() {
    let active = [(5, "active")];
    let s = scrum(
        vec![
            item(1, DONE, TASK, within(&active)),
            item(2, NOWHERE, TASK, within(&active)),
            item(3, NOWHERE, EPIC, within(&active)),
        ],
        &active,
    );
    let list = &page(&s).lists[0];
    assert_eq!((list.total, list.count()), (1, 2));
    let found = crate::sprints::completing(list, &[DONE.to_string()], &s.index, &s.names);
    assert_eq!((found.done, found.open), (1, vec![2]));
}

#[test]
fn sums() {
    let active = [(1, "active")];
    let mut s = scrum(
        vec![
            item(1, TO_DO, TASK, and(within(&active), points(3.0))),
            item(2, DOING, TASK, and(within(&active), points(0.5))),
            item(3, DONE, TASK, and(within(&active), points(8.0))),
            item(4, DONE, TASK, within(&active)),
            item(
                5,
                TO_DO,
                TASK,
                and(
                    within(&active),
                    and(points(13.0), json!({"labels": ["other"]})),
                ),
            ),
            item(
                6,
                TO_DO,
                EPIC,
                and(within(&active), json!({"labels": ["other"]})),
            ),
        ],
        &active,
    );
    s.settings.filter = Some("labels is EMPTY ORDER BY Rank".into());
    let sums = |s: &Setup| page(s).lists[0].sums;
    let all = Sums {
        to_do: 3.0,
        in_progress: 0.5,
        done: 8.0,
        without: 1,
    };
    assert_eq!(sums(&s), all);
    let list = &page(&s).lists[0];
    assert_eq!((list.total, list.elsewhere), (4, 1));
    // Only of what shows.
    s.view.filters.text = "item 3".into();
    let only = Sums {
        done: 8.0,
        ..Sums::default()
    };
    assert_eq!(sums(&s), only);
    s.view.filters.text.clear();

    let face = |s: &Setup| page(s).lists[0].rows[0].face.estimate.clone();
    assert_eq!(face(&s).as_deref(), Some("3"));
    s.view.backlog.hidden = vec![RowField::Estimate];
    assert_eq!((face(&s), sums(&s)), (None, all));

    s.settings.estimate = None;
    assert_eq!((sums(&s), page(&s).estimate), (Sums::default(), None));
    // A team-managed board doesn't tell which field it uses.
    s.settings.kind = BoardKind::Team {
        sprints: true,
        backlog: true,
    };
    assert_eq!(
        (sums(&s), page(&s).estimate.as_deref()),
        (all, Some(POINTS))
    );

    let time = and(within(&active), json!({"timeoriginalestimate": 5400}));
    let mut s = scrum(vec![item(1, TO_DO, TASK, time)], &active);
    s.settings.estimate = Some("timeoriginalestimate".into());
    assert_eq!(page(&s).lists[0].sums.to_do, 5400.0);
}

#[test]
fn people_in_a_sprint() {
    let active = [(1, "active")];
    let work = |id, who: Option<&str>, estimate| {
        let who = who.map_or(json!({}), person);
        item(
            id,
            TO_DO,
            TASK,
            and(and(within(&active), who), points(estimate)),
        )
    };
    let mut s = scrum(
        vec![
            work(1, None, 20.0),
            work(2, Some("sam"), 1.0),
            work(3, Some("sam"), 1.0),
            work(4, Some("kim"), 5.0),
            work(5, Some("ada"), 2.0),
            item(6, TO_DO, TASK, person("bob")),
        ],
        &active,
    );
    s.view.filters.text = "item 4".into();
    let page = page(&s);
    let people = page.lists[0].people.iter().map(|it| {
        let person = it.person.as_ref().map(|it| it.id.to_string());
        (person.unwrap_or_default(), it.items, it.estimate)
    });
    let all = [
        ("kim", 1, 5.0),
        ("sam", 2, 2.0),
        ("ada", 1, 2.0),
        ("", 1, 20.0),
    ];
    let all = all.map(|(who, items, estimate)| (who.to_string(), items, estimate));
    assert_eq!(people.collect::<Vec<_>>(), all);
    assert!(page.lists[1].people.is_empty());
}

#[test]
fn epics_and_versions() {
    let epic = |id, status, fields| item(id, status, EPIC, fields);
    let done = json!({EPIC_STATUS: {"id": "1", "value": "Done"}});
    let colour = json!({
        COLOUR: "dark_blue", "summary": "Harbour", RANK: "0|9",
        START: "2026-01-05", "duedate": "2026-03-01",
    });
    let items = || {
        vec![
            epic(1, TO_DO, colour.clone()),
            epic(2, TO_DO, json!({})),
            epic(3, TO_DO, done.clone()),
            // In a company-managed space its own status doesn't count.
            epic(4, DONE, json!({RANK: "0|8"})),
            item(
                5,
                TO_DO,
                TASK,
                and(parent(1), and(points(3.0), versions(&["71", "72"]))),
            ),
            item(6, DONE, TASK, and(parent(1), points(5.0))),
            item(7, DOING, SUBTASK, parent(5)),
            item(8, DOING, TASK, versions(&["70"])),
            item(9, DOING, TASK, parent(3)),
        ]
    };
    let mut s = scrum(items(), &[]);
    let start = json!({
        "id": START, "name": "Start date", "clauseNames": ["Start date"],
        "schema": {"type": "date", "custom": "com.atlassian.jira.plugin.system.customfieldtypes:datepicker"},
    });
    add_references(&mut s, RefKind::Field, &[start]);
    let version = |id: &str, space: u64, more: Json| {
        let version = json!({"id": id, "name": id, "projectId": space, "released": false});
        and(version, more)
    };
    let all = [
        version("70", 1, json!({"released": true})),
        version("72", 1, json!({"releaseDate": "2026-02-01"})),
        version("71", 1, json!({})),
        version("73", 1, json!({"archived": true})),
        version("74", 2, json!({})),
    ];
    s.store.replace_references(RefKind::Version, &[]).unwrap();
    add_references(&mut s, RefKind::Version, &all);
    // Filters don't change the counts.
    s.view.filters.text = "nothing has this".into();
    let shown = |groups: &[Group]| -> Vec<(String, [usize; 3])> {
        groups
            .iter()
            .map(|it| (it.name.clone(), it.counts))
            .collect()
    };
    let named = |all: &[(&str, [usize; 3])]| -> Vec<(String, [usize; 3])> {
        all.iter()
            .map(|(name, counts)| (name.to_string(), *counts))
            .collect()
    };
    let one = page(&s);
    let epics = [
        ("Work item 2", [0, 0, 0]),
        ("Work item 4", [0, 0, 0]),
        ("Harbour", [1, 0, 1]),
        ("No epic", [0, 1, 0]),
    ];
    assert_eq!(shown(&one.epics), named(&epics));
    // Reports have the done ones too, and those that only have work on the board.
    let here = |items: &[u64]| -> Vec<_> {
        let all = epics_of(&s.settings, items, &s.index, &s.names).into_iter();
        all.map(|it| (it.id, it.is_done)).collect()
    };
    let all = [(2, false), (4, false), (1, false), (3, true)];
    assert_eq!(here(&[1, 2, 3, 4, 5, 6, 7, 8, 9]), all);
    assert_eq!(here(&[5, 7, 8, 9]), [(1, false), (3, true)]);
    let harbour = &one.epics[2];
    assert_eq!(harbour.colour.as_deref(), Some("dark_blue"));
    let day = |text: &str| text.parse().ok();
    assert_eq!(
        (harbour.space.as_deref(), harbour.start, harbour.end),
        (Some("1"), day("2026-01-05"), day("2026-03-01"))
    );
    let coming = &one.versions[0];
    assert_eq!(
        (coming.space.as_deref(), coming.start, coming.end),
        (Some("1"), None, day("2026-02-01"))
    );
    assert_eq!((harbour.sums.to_do, harbour.sums.done), (3.0, 5.0));
    assert_eq!(
        (harbour.id.as_deref(), &one.epics[3].id),
        (Some("1"), &None)
    );
    let all = [
        ("72", [1, 0, 0]),
        ("71", [1, 0, 0]),
        ("No version", [0, 1, 1]),
    ];
    assert_eq!(shown(&one.versions), named(&all));

    // In a team-managed one it does, because there is nothing else.
    let space = json!({"id": "1", "key": "AB", "name": "Alpha", "simplified": true});
    add_references(&mut s, RefKind::Space, &[space]);
    let names: Vec<_> = page(&s).epics.into_iter().map(|it| it.name).collect();
    assert_eq!(names, ["Work item 2", "Work item 3", "Harbour", "No epic"]);
}

#[test]
fn drop_in_a_sprint() {
    let s = scrum(
        vec![
            item(1, TO_DO, TASK, within(&[(4, "closed"), (5, "active")])),
            item(2, TO_DO, TASK, within(&[(5, "active")])),
            item(3, TO_DO, TASK, json!({})),
            item(4, TO_DO, TASK, json!({})),
            item(5, TO_DO, SUBTASK, parent(4)),
            item(6, TO_DO, TASK, json!({})),
        ],
        &[(5, "active"), (6, "future")],
    );
    let sprint = ListKind::Sprint(5);
    // In the order of the page, whatever the order in which they were chosen. The sub-task follows.
    let dropped = drop_on(&s, &[5, 4, 2, 3, 4], sprint, Spot::Top);
    let all = ["3 to 5", "4 to 5", "2 before 1", "3 after 2", "4 after 3"];
    assert_eq!(steps(&dropped), all);
    assert!(dropped.to_status.is_empty());
    let Change::Field { name, from, to, .. } = &dropped.steps[0].change else {
        panic!("{dropped:?}");
    };
    let active = json!({"id": 5, "name": "Sprint 5", "state": "active", "boardId": 3});
    assert_eq!((&**name, from, to), ("Sprint", &Json::Null, &active));
    let shown = |dropped: &Dropped| -> Vec<String> {
        let ranks = dropped.steps.iter().filter_map(|step| match &step.change {
            Change::Rank { shown, .. } => Some(shown.clone()),
            _ => None,
        });
        ranks.collect()
    };
    let ranks = shown(&dropped);
    assert!(ranks.is_sorted() && *ranks[2] < *"0|000001", "{ranks:?}");

    let on = |items: &[u64], list, spot| steps(&drop_on(&s, items, list, spot));
    // Back, with only the open sprint.
    let back = drop_on(&s, &[1], ListKind::Backlog, Spot::After(3));
    assert_eq!(steps(&back), ["1 to the backlog", "1 before 4"]);
    assert!(matches!(&back.steps[0].change, Change::Field { from, .. } if from["id"] == 5));
    // An empty sprint has no places.
    assert_eq!(on(&[1], ListKind::Sprint(6), Spot::Bottom), ["1 to 6"]);
    assert_eq!(on(&[3], sprint, Spot::Bottom), ["3 to 5", "3 after 2"]);
    // The same place, and next to itself.
    assert!(on(&[1], sprint, Spot::Top).is_empty());
    assert!(on(&[1], sprint, Spot::Before(2)).is_empty());
    assert!(on(&[3, 4], ListKind::Backlog, Spot::After(4)).is_empty());
    assert!(on(&[5], sprint, Spot::Top).is_empty());
    // A place that isn't there any more, and a sprint that is gone.
    assert_eq!(on(&[3], sprint, Spot::Before(77)), ["3 to 5"]);
    assert!(on(&[3], ListKind::Sprint(77), Spot::Top).is_empty());
    assert!(on(&[77], sprint, Spot::Top).is_empty());
}

#[test]
fn drop_on_kanban() {
    let mut s = kanban(vec![
        item(1, NOWHERE, TASK, json!({})),
        item(2, NOWHERE, SUBTASK, parent(1)),
        item(3, TO_DO, TASK, json!({})),
        item(4, NOWHERE, TASK, within(&[(5, "active")])),
    ]);
    s.settings.columns[0].statuses.push("77".into());
    let dropped = drop_on(&s, &[1, 2, 4], ListKind::Column, Spot::Bottom);
    assert_eq!(steps(&dropped), ["1 after 3", "4 after 1"]);
    let column = vec![TO_DO.to_string(), "77".into()];
    let to = [1, 2, 4].map(|id| (id, column.clone()));
    assert_eq!(dropped.to_status, to);
    let dropped = drop_on(&s, &[3, 4], ListKind::Backlog, Spot::Top);
    assert_eq!(steps(&dropped), ["3 before 1", "4 after 3"]);
    assert_eq!(dropped.to_status, [(3, vec![NOWHERE.to_string()])]);
}

#[test]
fn drop_on_a_team_board() {
    let s = team(
        vec![
            item(1, TO_DO, TASK, json!({})),
            item(2, TO_DO, TASK, json!({})),
            item(3, TO_DO, SUBTASK, parent(2)),
            item(4, TO_DO, TASK, json!({})),
        ],
        &[2, 4],
    );
    let on = |items: &[u64], list, spot| steps(&drop_on(&s, items, list, spot));
    let board = on(&[2, 3, 4], ListKind::Board, Spot::Top);
    assert_eq!(board, ["2 on", "4 on", "2 before 1", "4 after 2"]);
    assert_eq!(
        on(&[1], ListKind::Backlog, Spot::Bottom),
        ["1 off", "1 after 4"]
    );
    assert_eq!(on(&[4], ListKind::Backlog, Spot::Top), ["4 before 2"]);
}

#[test]
fn not_ranked() {
    let mut s = scrum(
        vec![
            item(1, TO_DO, TASK, within(&[(5, "active")])),
            item(2, TO_DO, TASK, json!({})),
        ],
        &[(5, "active")],
    );
    s.settings.filter = Some("ORDER BY key".into());
    let sprint = ListKind::Sprint(5);
    assert_eq!(steps(&drop_on(&s, &[2], sprint, Spot::Top)), ["2 to 5"]);
    assert_eq!(steps(&drop_on(&s, &[1], sprint, Spot::Bottom)), [""; 0]);
}

#[test]
fn closed_sprint_goes() {
    let mut s = scrum(
        vec![
            item(1, TO_DO, TASK, within(&[(5, "active")])),
            item(2, DONE, TASK, within(&[(5, "active")])),
        ],
        &[(5, "active")],
    );
    assert_eq!(show(&s), "Sprint 5: 1 2 | Backlog:");
    // The settings of the board can be older than the list of sprints.
    add_references(&mut s, RefKind::Sprint, &[sprint(5, "closed")]);
    assert_eq!(show(&s), "Backlog: 1");
    s.settings.sprints.clear();
    assert_eq!(show(&s), "Backlog: 1");
}

#[test]
fn empty_sprint_shows() {
    let s = scrum(vec![], &[(5, "future")]);
    assert_eq!(show(&s), "Sprint 5: | Backlog:");
}

#[test]
fn no_answer_yet() {
    let mut s = scrum(
        vec![item(1, TO_DO, TASK, within(&[(5, "active")]))],
        &[(5, "active")],
    );
    s.settings.filter = None;
    let before = page(&s);
    assert_eq!(
        (show(&s), before.asks),
        ("Sprint 5: | Backlog:".into(), vec![String::new()])
    );
    // Nobody knows yet what is in the filter.
    assert_eq!(before.lists[0].elsewhere, 0);
    s.answer("", &[1]);
    assert_eq!(show(&s), "Sprint 5: 1 | Backlog:");
}

#[test]
fn only_what_a_backlog_needs() {
    let mut s = scrum(
        vec![item(
            1,
            TO_DO,
            TASK,
            json!({"labels": ["one"], "duedate": "2026-12-26"}),
        )],
        &[],
    );
    s.view.subtasks = Some(Subtasks::AsCards);
    s.view.fields = vec!["labels".into()];
    s.view.backlog.fields = vec!["duedate".into()];
    s.view.colours.by = crate::board::ColourBy::Queries;
    s.view.colours.queries = vec![crate::board::ColourQuery {
        jql: "text ~ boat".into(),
        colour: crate::board::CardColour::Red,
    }];
    let page = page(&s);
    assert!(page.asks.is_empty() && page.is_ranked);
    let face = &page.lists[0].rows[0].face;
    assert_eq!((face.fields.len(), face.days), (1, None));
    assert_eq!(&*face.fields[0].0, "duedate");
}

#[test]
fn old_view_still_loads() {
    let old = json!({"filters": {"text": "a", "sprints": [3]}, "days": true});
    let view: BoardView = serde_json::from_value(old).unwrap();
    assert!(view.filters.text == "a" && view.filters.sprints == [3]);
    assert!(view.backlog == BacklogView::default());
    // One of a newer Jirst loses only what this one can't read.
    let odd = json!({"filters": {"text": "a"}, "backlog": {"panel": "Teams", "compact": true}});
    let view: BoardView = serde_json::from_value(odd).unwrap();
    assert!(view.filters.text == "a" && view.backlog.panel.is_none() && view.backlog.compact);

    let ours = BacklogView {
        collapsed: vec![ListKind::Sprint(5), ListKind::Backlog],
        compact: true,
        hidden: vec![RowField::DueDate],
        fields: vec!["labels".into()],
        panel: Some(SidePanel::Epics),
        open_parents: vec![3],
    };
    let json = serde_json::to_value(&ours).unwrap();
    assert!(serde_json::from_value::<BacklogView>(json).unwrap() == ours);
}

/// Run with `--release -- --ignored`.
#[test]
#[ignore = "measures time, so it needs a release build"]
fn ten_thousand_in_time() {
    let items = (1..=10_000).map(|id| {
        let mix = id * 7919 % 10_007;
        let mut fields = and(person(&(mix % 12).to_string()), points((mix % 8) as f64));
        for custom in 10..25 {
            fields[format!("customfield_{custom}")] = json!({"id": "1", "value": "x"});
        }
        fields[RANK] = json!(format!("0|{mix:06}"));
        fields["labels"] = json!(["one", "two"]);
        if mix % 3 == 0 {
            fields = and(fields, within(&[(1, "closed"), (mix % 4 + 2, "future")]));
        }
        if id > 100 {
            fields = and(fields, parent(mix % 100 + 1));
        }
        let kind = if id <= 100 { EPIC } else { TASK };
        item(id, mix % 3 + 1, kind, and(fields, versions(&["71"])))
    });
    let sprints = [(2, "active"), (3, "future"), (4, "future"), (5, "future")];
    let mut s = scrum(items.collect(), &sprints);
    s.view.backlog.fields = vec!["labels".into(), "customfield_10".into()];
    // The fastest, because other work on this computer only makes it slower.
    let times = (0..100).map(|_| {
        let start = std::time::Instant::now();
        let page = page(&s);
        let time = start.elapsed();
        assert!(page.lists.iter().map(|list| list.shown).sum::<usize>() > 6_000);
        time
    });
    let fastest = times.min().unwrap();
    println!("a backlog of 10,000: {fastest:?}");
    // It works out more than a board does, and the screen has 100 ms for all of it.
    assert!(fastest.as_millis() < 40, "{fastest:?}");
}

#[test]
fn sprint_that_only_work_items_know() {
    // A colleague made it after the settings of the board came in.
    let mut s = scrum(
        vec![
            item(1, TO_DO, TASK, within(&[(7, "future")])),
            item(2, TO_DO, TASK, within(&[(8, "active")])),
            item(3, TO_DO, TASK, json!({})),
        ],
        &[(5, "active"), (7, "future"), (8, "active")],
    );
    s.settings.sprints.retain(|sprint| sprint.id == 5);
    assert_eq!(
        show(&s),
        "Sprint 5: | Sprint 8: 2 | Sprint 7: 1 | Backlog: 3"
    );
    let dropped = drop_on(&s, &[3], ListKind::Sprint(7), Spot::Bottom);
    assert_eq!(steps(&dropped), ["3 to 7", "3 after 1"]);

    // Without work in it that shows, it has no list, unless someone filters on it.
    s.store
        .save_work_items(&[
            item(1, TO_DO, TASK, json!({})),
            item(2, NOWHERE, TASK, within(&[(8, "active")])),
        ])
        .unwrap();
    s.index = Index::load(&s.store).unwrap();
    assert_eq!(show(&s), "Sprint 5: | Backlog: 1 3");
    s.view.filters.sprints = vec![7];
    assert_eq!(show(&s), "Sprint 5: | Sprint 7: | Backlog:");
    let filtered = page(&s).filtered(&s.view.filters, &s.settings, &s.index, &s.names);
    assert_eq!(filtered.len(), 1);
}

#[test]
fn drop_while_filtering() {
    let mut s = scrum(
        vec![
            item(1, TO_DO, TASK, json!({})),
            item(2, TO_DO, TASK, person("kim")),
            item(3, TO_DO, TASK, json!({})),
            item(4, TO_DO, TASK, within(&[(5, "active")])),
        ],
        &[(5, "active")],
    );
    s.view.filters.assignees = vec![Some("kim".into())];
    assert_eq!(show(&s), "Sprint 5: | Backlog: 2");
    let on = |list, spot| steps(&drop_on(&s, &[2], list, spot));
    assert_eq!(on(ListKind::Backlog, Spot::Top), ["2 before 1"]);
    assert_eq!(on(ListKind::Backlog, Spot::Bottom), ["2 after 3"]);
    assert_eq!(on(ListKind::Sprint(5), Spot::Top), ["2 to 5", "2 before 4"]);
}

#[test]
fn filter_on_a_future_sprint() {
    let mut s = scrum(
        vec![
            item(1, TO_DO, TASK, within(&[(4, "closed"), (6, "future")])),
            item(2, TO_DO, TASK, json!({})),
        ],
        &[(4, "closed"), (5, "active"), (6, "future")],
    );
    s.settings.sprints.retain(|sprint| sprint.id != 4);
    let one = page(&s);
    let options = one.options_for(SPRINT, None, &s.settings, &s.index, &s.names);
    let options = options
        .iter()
        .map(|it| it.choice.as_ref().map(|it| it.name.clone()));
    assert_eq!(options.collect::<Vec<_>>(), [Some("Sprint 6".to_string())]);
    s.view.filters.sprints = vec![6];
    assert_eq!(show(&s), "Sprint 5: | Sprint 6: 1 | Backlog:");
    let filters = &s.view.filters;
    assert_eq!(
        one.filtered(filters, &s.settings, &s.index, &s.names).len(),
        1
    );
    // The board has only active ones.
    assert!(filters.fields(&s.settings, &s.index, &s.names).is_empty());
}

#[test]
fn column_without_statuses() {
    let mut s = kanban(vec![item(1, NOWHERE, TASK, json!({}))]);
    s.settings.columns[0].statuses.clear();
    let dropped = drop_on(&s, &[1], ListKind::Column, Spot::Top);
    assert_eq!(dropped, Dropped::default());
}
