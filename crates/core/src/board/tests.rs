use std::{fmt::Write, path::Path};

use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::{
    agents::State,
    details::Shown,
    edits::{Change, Place, StatusRef},
    log::{Entry, Logged},
    model::{RefKind, Reference, WorkItem},
    query::{Choice, FieldFilter, Test},
    store::{DbKey, Store, TIME_ZONE},
    sync::choose_spaces,
};

pub(crate) const TO_DO: u64 = 1;
pub(crate) const DOING: u64 = 2;
pub(crate) const DONE: u64 = 3;
pub(crate) const NOWHERE: u64 = 4;
pub(crate) const EPIC: u64 = 10;
pub(crate) const TASK: u64 = 11;
const BUG: u64 = 12;
pub(crate) const SUBTASK: u64 = 13;
const STORY: u64 = 14;

pub(crate) const RANK: &str = "customfield_1";
pub(crate) const SPRINT: &str = "customfield_2";
const TEAM: &str = "customfield_3";

pub(crate) fn now() -> DateTime<Utc> {
    "2026-12-24T12:00:00Z".parse().unwrap()
}

/// A made-up work item, ranked by its id. `fields` adds to it or replaces.
pub(crate) fn item(id: u64, status: u64, kind: u64, fields: Value) -> WorkItem {
    let mut all = json!({
        "summary": format!("Work item {id}"),
        "status": {"id": status.to_string(), "name": "x"},
        "issuetype": {"id": kind.to_string(), "name": "x"},
        "project": {"id": "1", "key": "AB", "name": "Alpha"},
        "updated": "2026-12-24T10:00:00.000+0000",
        RANK: format!("0|{id:06}"),
    });
    for (field, value) in fields.as_object().unwrap() {
        all[field] = value.clone();
    }
    let space = all["project"]["key"].as_str().unwrap().to_string();
    WorkItem {
        id,
        key: format!("{space}-{id}"),
        space_key: space,
        updated: now(),
        fields: all,
    }
}

pub(crate) fn parent(id: u64) -> Value {
    json!({"parent": {"id": id.to_string(), "key": format!("AB-{id}")}})
}

pub(crate) fn person(id: &str) -> Value {
    json!({"assignee": {"accountId": id, "displayName": format!("Person {id}")}})
}

fn in_sprint(id: u64) -> Value {
    json!({SPRINT: [{"id": id, "name": "Sprint", "state": "active", "boardId": 3}]})
}

pub(crate) fn and(mut a: Value, b: Value) -> Value {
    let more = b.as_object().unwrap().clone();
    a.as_object_mut().unwrap().extend(more);
    a
}

fn store_at(dir: &Path) -> Store {
    let key = DbKey::random().unwrap();
    let mut store = Store::open(&dir.join("copy.db"), &key).unwrap();
    store.set_setting(TIME_ZONE, "Europe/Amsterdam").unwrap();
    let field = |id: &str, name: &str, custom: &str| json!({"id": id, "name": name, "clauseNames": [name], "schema": {"custom": custom}});
    let status = |id: u64, name: &str, category: &str| json!({"id": id.to_string(), "name": name, "statusCategory": {"key": category}});
    let kind = |id: u64, name: &str, level: i64| {
        let subtask = level < 0;
        json!({"id": id.to_string(), "name": name, "subtask": subtask, "hierarchyLevel": level})
    };
    let version = |id: &str, released: bool| json!({"id": id, "name": id, "projectId": 1, "released": released});
    let select = "com.atlassian.jira.plugin.system.customfieldtypes:select";
    for (ref_kind, all) in [
        (
            RefKind::Field,
            vec![
                field("status", "status", ""),
                field("issuetype", "type", ""),
                field("priority", "priority", ""),
                field("assignee", "assignee", ""),
                field("labels", "labels", ""),
                field("fixVersions", "fixVersion", ""),
                field("issuekey", "key", ""),
                field(RANK, "Rank", "com.pyxis.greenhopper.jira:gh-lexo-rank"),
                field(SPRINT, "Sprint", "com.pyxis.greenhopper.jira:gh-sprint"),
                field(TEAM, "Squad", select),
            ],
        ),
        (
            RefKind::Status,
            vec![
                status(TO_DO, "To Do", "new"),
                status(DOING, "In Progress", "indeterminate"),
                status(DONE, "Done", "done"),
                status(NOWHERE, "Parked", "new"),
            ],
        ),
        (
            RefKind::WorkType,
            vec![
                kind(EPIC, "Epic", 1),
                kind(TASK, "Task", 0),
                kind(BUG, "Bug", 0),
                kind(SUBTASK, "Sub-task", -1),
                kind(STORY, "Story", 0),
            ],
        ),
        (
            RefKind::Priority,
            vec![
                json!({"id": "9", "name": "High"}),
                json!({"id": "5", "name": "Low"}),
            ],
        ),
        (
            RefKind::Space,
            vec![
                json!({"id": "1", "key": "AB", "name": "Alpha"}),
                json!({"id": "2", "key": "CD", "name": "Beta"}),
            ],
        ),
        (
            RefKind::Version,
            vec![version("70", true), version("71", false)],
        ),
    ] {
        let all = all.into_iter().map(|json| Reference {
            kind: ref_kind,
            id: json["id"].as_str().unwrap().into(),
            name: json["name"].as_str().unwrap().into(),
            json,
        });
        store
            .replace_references(ref_kind, &all.collect::<Vec<_>>())
            .unwrap();
    }
    store
}

pub(crate) struct Setup {
    pub settings: BoardSettings,
    pub view: BoardView,
    pub answers: Answers,
    pub store: Store,
    pub index: Index,
    pub names: Names,
    _dir: TempDir,
}

/// A kanban board without a backlog, with the columns To Do, In Progress and Done.
pub(crate) fn setup(items: Vec<WorkItem>) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store_at(dir.path());
    store.save_work_items(&items).unwrap();
    let column = |name: &str, status: u64| Column {
        name: name.into(),
        statuses: vec![status.to_string()],
        min: None,
        max: None,
    };
    let settings = BoardSettings {
        id: "3".into(),
        kind: BoardKind::Kanban,
        filter: Some("ORDER BY Rank".into()),
        filter_id: None,
        sub_filter: None,
        columns: vec![
            column("To Do", TO_DO),
            column("In Progress", DOING),
            column("Done", DONE),
        ],
        limits: LimitCounts::None,
        custom_filters: vec![],
        sprints: vec![],
        backlog: Backlog::Statuses(vec![]),
        rank_field: RANK.into(),
        estimate: None,
    };
    Setup {
        settings,
        view: BoardView::default(),
        answers: Answers::default(),
        index: Index::load(&store).unwrap(),
        names: Names::load(&store, "me").unwrap(),
        store,
        _dir: dir,
    }
}

impl Setup {
    fn build(&self) -> Board {
        build(
            &self.settings,
            &self.view,
            &self.index,
            &self.names,
            &self.answers,
            now(),
        )
    }

    /// Such as `1 2(3 4) | 5 |`, with sub-tasks in brackets and lanes on their own line.
    fn cards(&self) -> String {
        show(&self.build())
    }

    pub fn answer(&mut self, jql: &str, ids: &[u64]) {
        let (ids, at) = (ids.to_vec(), now());
        self.answers.0.insert(jql.into(), Answer::Ids { ids, at });
    }

    fn sprints(&mut self, ids: &[u64]) {
        let sprints = ids.iter().map(|id| Sprint {
            id: *id,
            name: format!("Sprint {id}"),
            goal: None,
            end: None,
            active: true,
            start: None,
            board: 3,
            completed: None,
        });
        self.settings.sprints = sprints.collect();
    }

    fn custom_filter(&mut self, id: u64, jql: &str) {
        self.settings.custom_filters.push(CustomFilter {
            id,
            name: format!("Filter {id}"),
            jql: jql.into(),
        });
    }
}

fn show(board: &Board) -> String {
    let mut text = String::new();
    for lane in &board.lanes {
        if !text.is_empty() {
            text += "\n";
        }
        if !lane.title.is_empty() {
            write!(text, "{}: ", lane.title).unwrap();
        }
        let cells = lane.cells.iter().map(|cell| {
            let cards = cell.iter().map(|card| {
                let subtasks: Vec<_> = card.subtasks.iter().map(u64::to_string).collect();
                match subtasks.is_empty() {
                    true => card.id.to_string(),
                    false => format!("{}({})", card.id, subtasks.join(" ")),
                }
            });
            cards.collect::<Vec<_>>().join(" ")
        });
        text += cells.collect::<Vec<_>>().join(" | ").trim();
    }
    text
}

fn needs(jql: &str, part: &str) -> Note {
    Note::NeedsJira {
        jql: jql.into(),
        part: part.into(),
    }
}

#[test]
fn cards_per_column_in_rank_order() {
    let mut s = setup(vec![
        item(1, DOING, TASK, json!({RANK: "0|9"})),
        item(2, DOING, TASK, json!({RANK: "0|1"})),
        item(3, NOWHERE, TASK, json!({})),
        item(4, TO_DO, BUG, json!({})),
        item(5, DONE, TASK, json!({})),
    ]);
    assert_eq!(s.cards(), "4 | 2 1 | 5");
    s.settings.filter = Some("type != Bug ORDER BY key".into());
    assert_eq!(s.cards(), "| 1 2 | 5");
    assert_eq!(s.build().spaces, ["1"]);
}

#[test]
fn kanban_backlog_is_not_on_the_board() {
    let mut s = setup(vec![
        item(1, NOWHERE, TASK, json!({})),
        item(2, TO_DO, TASK, json!({})),
    ]);
    s.settings.backlog = Backlog::Statuses(vec![NOWHERE.to_string()]);
    let board = s.build();
    assert_eq!(show(&board), "2 |  |");
    assert_eq!(board.columns.len(), 3);
}

#[test]
fn column_without_statuses_stays() {
    let mut s = setup(vec![item(1, DONE, TASK, json!({}))]);
    s.settings.columns[1].statuses.clear();
    let board = s.build();
    let names: Vec<_> = board.columns.iter().map(|it| &*it.name).collect();
    assert_eq!(names, ["To Do", "In Progress", "Done"]);
    assert_eq!(show(&board), "|  | 1");
}

#[test]
fn sub_filter_hides_released_work() {
    let version = |id: &str| json!({"fixVersions": [{"id": id, "name": id, "released": false}]});
    let mut s = setup(vec![
        item(1, DONE, TASK, version("70")),
        item(2, DONE, TASK, version("71")),
        item(3, DONE, TASK, json!({})),
    ]);
    s.settings.sub_filter =
        Some("fixVersion in unreleasedVersions() OR fixVersion is EMPTY".into());
    assert_eq!(s.cards(), "|  | 2 3");
}

#[test]
fn scrum_shows_active_sprints_only() {
    let mut s = setup(vec![
        item(1, TO_DO, TASK, in_sprint(6)),
        item(2, TO_DO, TASK, in_sprint(7)),
        item(3, TO_DO, TASK, in_sprint(8)),
        item(4, TO_DO, TASK, json!({})),
        // Jira doesn't always say on the sub-task which sprint it is in.
        item(5, DOING, SUBTASK, parent(1)),
        item(6, DOING, SUBTASK, parent(4)),
    ]);
    for kind in [
        BoardKind::Scrum,
        BoardKind::Team {
            sprints: true,
            backlog: true,
        },
    ] {
        s.settings.kind = kind;
        s.settings.backlog = Backlog::None;
        s.sprints(&[6, 7]);
        assert_eq!(s.cards(), "1(5) 2 |  |".trim());
        s.view.filters.sprints = vec![7];
        assert_eq!(s.cards(), "2 |  |");
        // That sprint is completed.
        s.sprints(&[6]);
        assert_eq!(s.cards(), "1(5) |  |");
        s.sprints(&[]);
        assert_eq!(s.cards(), "");
        assert!(s.build().lanes.is_empty());
        s.view.filters.sprints.clear();
    }
}

#[test]
fn team_backlog_is_not_on_the_board() {
    let mut s = setup(vec![
        item(1, TO_DO, TASK, json!({})),
        item(2, TO_DO, TASK, json!({})),
        item(3, DOING, SUBTASK, parent(2)),
    ]);
    s.settings.kind = BoardKind::Team {
        sprints: false,
        backlog: true,
    };
    s.settings.backlog = Backlog::Items(vec![2]);
    assert_eq!(s.cards(), "1 |  |");
    assert!(s.build().notes.is_empty());
    s.settings.backlog = Backlog::Unknown;
    assert_eq!(s.cards(), "1 2(3) |  |");
    assert!(s.build().notes == [Note::BacklogUnknown]);
}

#[test]
fn epics() {
    let mut s = setup(vec![
        item(1, TO_DO, EPIC, json!({})),
        item(2, TO_DO, TASK, json!({})),
        item(3, NOWHERE, EPIC, json!({})),
    ]);
    let left_out = Note::EpicsLeftOut { count: 1 };
    for (backlog, epics, cards, note) in [
        (Backlog::Statuses(vec![]), None, "1 2 |  |", false),
        (Backlog::Statuses(vec![]), Some(false), "2 |  |", false),
        (Backlog::Statuses(vec!["4".into()]), None, "2 |  |", true),
        (
            Backlog::Statuses(vec!["4".into()]),
            Some(true),
            "1 2 |  |",
            false,
        ),
    ] {
        s.settings.backlog = backlog;
        s.view.epics = epics;
        let board = s.build();
        assert_eq!(show(&board), cards);
        assert_eq!(board.notes.contains(&left_out), note);
    }
    let team = |sprints| BoardKind::Team {
        sprints,
        backlog: false,
    };
    let mut s = setup(vec![
        item(1, TO_DO, EPIC, in_sprint(6)),
        item(2, TO_DO, TASK, in_sprint(6)),
    ]);
    s.sprints(&[6]);
    s.settings.backlog = Backlog::None;
    for kind in [BoardKind::Scrum, team(true), team(false)] {
        s.settings.kind = kind;
        let board = s.build();
        assert_eq!(show(&board), "2 |  |", "{kind:?}");
        assert!(board.notes.is_empty());
    }
}

#[test]
fn finished_work_is_hidden_after_14_days() {
    let changed = |time: &str| json!({"updated": time});
    let mut s = setup(vec![
        item(1, DONE, TASK, changed("2026-12-10T12:00:00.000+0000")),
        item(2, DONE, TASK, changed("2026-12-10T11:59:59.000+0000")),
        item(3, TO_DO, TASK, changed("2020-01-01T00:00:00.000+0000")),
    ]);
    assert_eq!(s.cards(), "3 |  | 1");
    assert_eq!(s.build().hidden_done, 1);
    s.view.hide_done_after = HideDone::After(1);
    assert_eq!(s.build().hidden_done, 2);
    s.view.hide_done_after = HideDone::Never;
    assert_eq!(s.cards(), "3 |  | 1 2");

    let old = json!({"updated": "2020-01-01T00:00:00.000+0000"});
    let mut s = setup(vec![item(1, DONE, TASK, and(in_sprint(6), old))]);
    s.settings.kind = BoardKind::Scrum;
    s.sprints(&[6]);
    assert_eq!(s.cards(), "|  | 1");
    assert_eq!(s.build().hidden_done, 0);
}

#[test]
fn finished_subtasks_stay_with_their_parent() {
    let old = json!({"updated": "2020-01-01T00:00:00.000+0000"});
    let mut s = setup(vec![
        item(1, DOING, TASK, json!({})),
        item(2, DONE, SUBTASK, and(parent(1), old.clone())),
        item(3, DONE, TASK, old.clone()),
        item(4, DONE, SUBTASK, and(parent(3), old.clone())),
        item(5, DOING, SUBTASK, parent(3)),
    ]);
    assert_eq!(s.cards(), "| 1(2) 5 |");
    assert_eq!(s.build().hidden_done, 1);
    s.view.subtasks = Some(Subtasks::AsCards);
    assert_eq!(s.cards(), "| 1 5 |");
    assert_eq!(s.build().hidden_done, 3);
}

#[test]
fn limits() {
    let mut s = setup(vec![
        item(1, TO_DO, TASK, json!({})),
        item(2, TO_DO, TASK, json!({})),
        item(3, TO_DO, SUBTASK, parent(1)),
        item(4, DOING, TASK, json!({})),
    ]);
    let limits = |s: &Setup| {
        let columns = s.build().columns;
        columns
            .iter()
            .map(|it| (it.counted, it.limit))
            .collect::<Vec<_>>()
    };
    s.settings.columns[0].max = Some(2);
    s.settings.columns[1].min = Some(2);
    assert_eq!(limits(&s)[0], (3, Limit::Fine));
    s.settings.limits = LimitCounts::All;
    assert_eq!(limits(&s)[..2], [(3, Limit::Over), (1, Limit::Under)]);
    s.settings.limits = LimitCounts::WithoutSubtasks;
    assert_eq!(limits(&s)[..2], [(2, Limit::Fine), (1, Limit::Under)]);

    s.settings.limits = LimitCounts::All;
    s.view.filters.text = "ab-2".into();
    let column = &s.build().columns[0];
    assert_eq!((column.total, column.shown), (2, 1));
    assert_eq!((column.counted, column.limit), (3, Limit::Over));
}

#[test]
fn subtasks_go_in_their_parent() {
    let items = vec![
        item(1, TO_DO, TASK, json!({RANK: "0|9"})),
        item(2, DONE, SUBTASK, parent(1)),
        item(3, NOWHERE, SUBTASK, parent(1)),
        item(4, NOWHERE, TASK, json!({})),
        item(5, DOING, SUBTASK, parent(4)),
        item(6, DOING, SUBTASK, parent(99)),
    ];
    let mut s = setup(items.clone());
    assert_eq!(s.cards(), "1(2 3) | 5 6 |");
    s.view.subtasks = Some(Subtasks::AsCards);
    assert_eq!(s.cards(), "1 | 5 6 | 2");

    let mut items = items;
    let beta = json!({"project": {"id": "2", "key": "CD", "name": "Beta"}});
    items.push(item(7, TO_DO, TASK, beta));
    let mut s = setup(items);
    s.settings.filter = Some("ORDER BY key".into());
    let board = s.build();
    assert_eq!(show(&board), "1 7 | 5 6 | 2");
    assert_eq!(board.spaces, ["1", "2"]);
    let card = &board.lanes[0].cells[2][0];
    assert_eq!(card.parent_key.as_deref(), Some("AB-1"));
    s.view.subtasks = Some(Subtasks::InParent);
    assert_eq!(s.cards(), "1(2 3) 7 | 5 6 |");
}

#[test]
fn filters_combine() {
    let kim = |labels: Value| and(person("kim"), json!({"labels": labels}));
    let mut s = setup(vec![
        item(1, TO_DO, TASK, and(kim(json!(["a", "b"])), parent(8))),
        item(2, TO_DO, BUG, kim(json!(["b"]))),
        item(3, TO_DO, TASK, person("sam")),
        item(4, TO_DO, BUG, json!({"summary": "Ünïque words"})),
        item(5, TO_DO, SUBTASK, parent(1)),
        item(8, NOWHERE, EPIC, json!({})),
    ]);
    s.view.subtasks = Some(Subtasks::AsCards);
    let some = |all: &[&str]| -> Vec<Option<String>> {
        let one = |text: &&str| (!text.is_empty()).then(|| text.to_string());
        all.iter().map(one).collect()
    };
    let none = Filters::default();
    for (filters, cards) in [
        (none.clone(), "1 5 2 3 4"),
        (
            Filters {
                assignees: some(&["kim", "sam"]),
                ..none.clone()
            },
            "1 2 3",
        ),
        (
            Filters {
                assignees: some(&[""]),
                ..none.clone()
            },
            "5 4",
        ),
        (
            Filters {
                assignees: some(&["kim", ""]),
                work_types: vec!["Bug".into()],
                ..none.clone()
            },
            "2 4",
        ),
        (
            Filters {
                labels: some(&["a", ""]),
                ..none.clone()
            },
            "1 5 3 4",
        ),
        (
            Filters {
                parents: some(&["8"]),
                ..none.clone()
            },
            "1 5",
        ),
        (
            Filters {
                parents: some(&[""]),
                ..none.clone()
            },
            "2 3 4",
        ),
        (
            Filters {
                text: " üNÏQUE ".into(),
                ..none.clone()
            },
            "4",
        ),
        (
            Filters {
                text: "aB-3".into(),
                ..none.clone()
            },
            "3",
        ),
        (
            Filters {
                custom: vec![1],
                ..none.clone()
            },
            "2 4",
        ),
        (
            Filters {
                custom: vec![1, 2, 99],
                ..none.clone()
            },
            "2",
        ),
    ] {
        s.settings.custom_filters.clear();
        s.custom_filter(1, "type = Bug");
        s.custom_filter(2, "assignee = kim OR assignee = \"Person kim\"");
        s.view.filters = filters;
        assert_eq!(s.cards(), format!("{cards} |  |"));
    }
}

#[test]
fn subtask_that_matches_keeps_its_parent() {
    let mut s = setup(vec![
        item(1, TO_DO, TASK, person("sam")),
        item(2, DOING, SUBTASK, and(parent(1), person("kim"))),
        item(3, DOING, SUBTASK, parent(1)),
        item(4, TO_DO, TASK, json!({})),
    ]);
    s.view.filters.assignees = vec![Some("kim".into())];
    assert_eq!(s.cards(), "1(2) |  |");
    s.view.filters.assignees = vec![Some("sam".into())];
    assert_eq!(s.cards(), "1(2 3) |  |");
}

#[test]
fn options_come_from_the_board() {
    let mut s = setup(vec![
        item(1, TO_DO, TASK, and(person("b"), parent(8))),
        item(2, TO_DO, SUBTASK, and(parent(1), json!({"labels": ["x"]}))),
        item(3, NOWHERE, BUG, and(person("c"), json!({"labels": ["y"]}))),
        item(8, NOWHERE, EPIC, json!({})),
    ]);
    // Filters don't make the list shorter.
    s.view.filters.text = "nothing has this".into();
    let list = |all: &[Option<Named>]| {
        let all = all.iter().map(|one| match one {
            Some(one) => format!("{}={}", one.id, one.name),
            None => "none".into(),
        });
        all.collect::<Vec<_>>().join(", ")
    };
    let types = |options: &FilterOptions| {
        let names = options.work_types.iter().map(|it| it.name.to_string());
        names.collect::<Vec<_>>().join(", ")
    };
    let options = s.build().options;
    assert_eq!(list(&options.assignees), "b=Person b, none");
    assert_eq!(list(&options.parents), "8=Work item 8");
    assert_eq!(list(&options.labels), "x=x, none");
    assert_eq!(types(&options), "Sub-task, Task");

    s.view.filters.assignees = vec![Some("c".into()), Some("gone".into())];
    s.view.filters.parents = vec![None];
    s.view.filters.labels = vec![Some("y".into())];
    s.view.filters.work_types = vec!["Bug".into()];
    let options = s.build().options;
    assert_eq!(
        list(&options.assignees),
        "gone=gone, b=Person b, c=Person c, none"
    );
    assert_eq!(list(&options.parents), "8=Work item 8, none");
    assert_eq!(list(&options.labels), "x=x, y=y, none");
    assert_eq!(types(&options), "Bug, Sub-task, Task");
}

#[test]
fn people_have_their_work_whatever_the_filters() {
    let mut s = setup(vec![
        item(1, TO_DO, TASK, person("b")),
        item(2, DOING, SUBTASK, and(parent(1), person("a"))),
        item(3, DONE, TASK, person("b")),
        item(4, TO_DO, TASK, json!({})),
        item(5, NOWHERE, TASK, person("c")),
    ]);
    s.view.filters.assignees = vec![Some("gone".into())];
    let people = |s: &Setup| {
        let people = s.build().people.into_iter();
        let people = people.map(|it| {
            let who = it.who.map_or("nobody".into(), |who| who.name.to_string());
            format!("{who} {} {} {}", it.to_do, it.in_progress, it.done)
        });
        people.collect::<Vec<_>>()
    };
    let expected = ["Person a 0 1 0", "Person b 1 0 1", "nobody 1 0 0"];
    assert_eq!(people(&s), expected);
    // A story that is the title of a lane is still theirs.
    s.view.swimlanes = Swimlanes::Stories;
    assert_eq!(people(&s), expected);
}

#[test]
fn query_needs_jira() {
    let mut s = setup((1..=3).map(|id| item(id, TO_DO, TASK, json!({}))).collect());
    let local = s.settings.filter.clone();
    for (filter, part) in [("summary ~ x", "summary"), ("this is no JQL", "")] {
        s.settings.filter = Some(filter.into());
        let board = s.build();
        assert!(board.notes == [needs("", part)]);
        assert_eq!((show(&board).as_str(), board.asks), ("", vec!["".into()]));
        assert_eq!(board.columns.len(), 3);
    }
    // In Jira's order.
    s.answer("", &[3, 1]);
    let board = s.build();
    assert_eq!(show(&board), "3 1 |  |");
    let answered = |part: &str| Note::AnsweredByJira {
        part: part.into(),
        at: now(),
    };
    assert!(board.notes == [answered("")]);

    s.settings.filter = local;
    s.settings.sub_filter = Some("summary ~ sub".into());
    s.custom_filter(1, "summary ~ custom");
    s.custom_filter(2, "summary ~ off");
    s.view.filters.custom = vec![1];
    s.view.swimlanes = Swimlanes::Queries;
    s.view.queries = vec![NamedQuery {
        name: "Mine".into(),
        jql: "summary ~ lane".into(),
    }];
    let board = s.build();
    let jqls = ["summary ~ sub", "summary ~ custom", "summary ~ lane"];
    assert_eq!(show(&board), "Everything else: 1 2 3 |  |");
    assert!(board.notes == jqls.map(|jql| needs(jql, "summary")));
    assert_eq!(board.asks, jqls);

    s.answer(jqls[0], &[1, 2]);
    s.answer(jqls[1], &[2, 1, 3]);
    s.answer(jqls[2], &[2]);
    let board = s.build();
    assert_eq!(show(&board), "Mine: 2 |  |\nEverything else: 1 |  |");
    assert_eq!(board.asks, jqls);
    assert!(board.notes == [answered("summary")]);

    // One line for both, with the time of the oldest.
    let at = now() - Duration::minutes(5);
    let old = Answer::Ids { ids: vec![2], at };
    s.answers.0.insert(jqls[1].into(), old);
    let part = "summary".to_string();
    assert!(s.build().notes == [Note::AnsweredByJira { part, at }]);
}

#[test]
fn empty_lane_query_takes_nothing() {
    let mut s = setup(vec![item(1, TO_DO, TASK, json!({}))]);
    s.view.swimlanes = Swimlanes::Queries;
    s.view.queries = ["", "type = Task"]
        .map(|jql| NamedQuery {
            name: format!("Lane {jql}"),
            jql: jql.into(),
        })
        .into();
    assert_eq!(s.cards(), "Lane type = Task: 1 |  |");
    // Without a name, the query says what the lane is about.
    s.view.queries[1].name = " ".into();
    assert_eq!(s.cards(), "type = Task: 1 |  |");
}

#[test]
fn asks_come_once() {
    let mut s = setup(vec![item(1, TO_DO, TASK, json!({}))]);
    s.custom_filter(1, "summary ~ x");
    s.custom_filter(2, "summary ~ x");
    s.custom_filter(3, "type = Task");
    s.view.filters.custom = vec![1, 2, 3];
    let board = s.build();
    assert_eq!(board.asks, ["summary ~ x"]);
    assert!(board.notes == [needs("summary ~ x", "summary")]);
}

#[test]
fn query_that_jira_refuses() {
    let mut s = setup(vec![
        item(1, TO_DO, TASK, json!({})),
        item(2, TO_DO, BUG, json!({})),
    ]);
    s.custom_filter(1, "foo = 1");
    s.custom_filter(2, "type = Bug");
    s.view.filters.custom = vec![1, 2];
    let message = || "Field 'foo' does not exist".to_string();
    let refused = || Answer::Refused { message: message() };
    s.answers.0.insert("foo = 1".into(), refused());
    let board = s.build();
    assert_eq!(show(&board), "2 |  |");
    let note = |jql: &str| Note::Refused {
        jql: jql.into(),
        message: message(),
    };
    assert!(board.notes == [note("foo = 1")]);

    s.view.filters.custom.clear();
    s.settings.filter = Some("foo = 1".into());
    s.answers.0.insert("".into(), refused());
    let board = s.build();
    assert_eq!(show(&board), "");
    assert!(board.notes == [note("")]);
}

#[test]
fn spaces_that_arent_copied() {
    let mut s = setup(vec![item(1, TO_DO, TASK, json!({}))]);
    s.settings.filter = None;
    s.custom_filter(1, "summary ~ x");
    s.view.filters.custom = vec![1];
    s.answer("", &[1, 98, 99]);
    s.answer("summary ~ x", &[1, 99]);
    let count = Note::NotCopied { count: 2 };
    let board = s.build();
    assert_eq!(show(&board), "1 |  |");
    assert!(board.notes.contains(&count));
    assert!(!board.notes.contains(&Note::OnlyCopiedSpaces));

    choose_spaces(&mut s.store, &["AB".into()]).unwrap();
    s.names = Names::load(&s.store, "me").unwrap();
    s.settings.filter = Some("ORDER BY Rank".into());
    s.view.filters.custom.clear();
    assert!(s.build().notes == [Note::OnlyCopiedSpaces]);
}

#[test]
fn hidden_values() {
    let mut s = setup(vec![item(1, TO_DO, TASK, json!({}))]);
    s.settings.filter = Some("status != Done ORDER BY Rank".into());
    assert!(s.build().notes.is_empty());
    s.settings.sub_filter = Some("Squad is EMPTY OR NOT (Squad = x AND type = Bug)".into());
    s.custom_filter(1, "Sprint is EMPTY");
    let hidden = |field: &str| Note::HiddenValues {
        field: field.into(),
    };
    assert!(s.build().notes == [hidden("Squad")]);
    s.view.filters.custom = vec![1];
    assert!(s.build().notes == [hidden("Sprint"), hidden("Squad")]);
}

#[test]
fn unreadable_filter() {
    let mut s = setup(vec![
        item(1, TO_DO, TASK, json!({})),
        item(2, TO_DO, TASK, json!({})),
    ]);
    s.settings.filter = None;
    let board = s.build();
    assert!(board.notes == [needs("", "")]);
    assert_eq!(board.asks, [""]);
    s.answer("", &[2]);
    assert_eq!(s.cards(), "2 |  |");
}

#[test]
fn swimlanes() {
    let priority = |id: &str| json!({"priority": {"id": id, "name": id}});
    let beta = json!({"project": {"id": "2", "key": "CD", "name": "Beta"}});
    let mut s = setup(vec![
        item(1, TO_DO, TASK, and(person("b"), parent(21))),
        item(2, DOING, TASK, and(person("a"), priority("5"))),
        item(3, TO_DO, BUG, and(parent(20), priority("9"))),
        item(4, DOING, SUBTASK, and(parent(3), person("a"))),
        item(5, DONE, BUG, and(beta, person("b"))),
        item(6, DONE, SUBTASK, parent(1)),
        item(20, NOWHERE, EPIC, json!({RANK: "0|9"})),
        item(21, NOWHERE, EPIC, json!({RANK: "0|1"})),
    ]);
    s.view.queries = [("Bugs", "type = Bug"), ("b", "assignee = \"Person b\"")]
        .map(|(name, jql)| NamedQuery {
            name: name.into(),
            jql: jql.into(),
        })
        .into();
    s.view.subtasks = Some(Subtasks::InParent);
    for (swimlanes, lanes) in [
        (Swimlanes::None, "1(6) 3(4) | 2 | 5"),
        (
            Swimlanes::Assignee,
            "Person a: | 2 |\nPerson b: 1(6) |  | 5\nUnassigned: 3(4) |  |",
        ),
        (
            Swimlanes::Epic,
            "Work item 21: 1(6) |  |\nWork item 20: 3(4) |  |\nWork items without parent: | 2 | 5",
        ),
        // The stories are titles here, so the sub-tasks are the cards.
        (
            Swimlanes::Stories,
            "Work item 1: |  | 6\nWork item 3: | 4 |\nOther work items: | 2 | 5",
        ),
        (
            Swimlanes::Priority,
            "9: 3(4) |  |\n5: | 2 |\nNo priority: 1(6) |  | 5",
        ),
        (
            Swimlanes::Queries,
            "Bugs: 3(4) |  | 5\nb: 1(6) |  |\nEverything else: | 2 |",
        ),
        (Swimlanes::Space, "Alpha: 1(6) 3(4) | 2 |\nBeta: |  | 5"),
    ] {
        s.view.swimlanes = swimlanes;
        assert_eq!(s.cards(), lanes, "{swimlanes:?}");
    }
    s.view.swimlanes = Swimlanes::Epic;
    let board = s.build();
    let heads = board.lanes.iter().map(|it| (&*it.id, it.item, it.count));
    let expected = [("21", Some(21), 1), ("20", Some(20), 1), ("", None, 2)];
    assert_eq!(heads.collect::<Vec<_>>(), expected);

    // A story that matches keeps its sub-tasks, and another sub-task has to match itself.
    s.view.swimlanes = Swimlanes::Stories;
    s.view.filters.assignees = vec![Some("b".into())];
    assert_eq!(s.cards(), "Work item 1: |  | 6\nOther work items: |  | 5");
    s.view.filters.assignees = vec![Some("a".into())];
    assert_eq!(s.cards(), "Work item 3: | 4 |\nOther work items: | 2 |");
}

#[test]
fn swimlanes_by_any_field() {
    let labels = |all: &[&str]| json!({"labels": all});
    let mut s = setup(vec![
        item(1, TO_DO, TASK, labels(&["b"])),
        item(2, DOING, TASK, labels(&["b", "a"])),
        item(3, TO_DO, TASK, json!({})),
        // The order in which they were chosen says nothing.
        item(4, DONE, TASK, labels(&["a", "b"])),
        item(5, TO_DO, TASK, labels(&["a"])),
        item(6, TO_DO, TASK, json!({"duedate": "2026-03-10"})),
        item(7, TO_DO, TASK, json!({"duedate": "2026-03-09"})),
    ]);
    s.view.swimlanes = Swimlanes::Field;
    s.view.group_field = "labels".into();
    let name = s.names.field_name("labels").to_string();
    let expected = format!("a: 5 |  |\na, b: | 2 | 4\nb: 1 |  |\nNo {name}: 3 6 7 |  |");
    assert_eq!(s.cards(), expected);
    s.view.group_field = "duedate".into();
    let board = s.build();
    let titles: Vec<&str> = board.lanes.iter().map(|it| &*it.title).collect();
    assert_eq!(titles[..2], ["2026-03-09", "2026-03-10"]);
    assert_eq!(board.lanes[2].count, 5);
}

#[test]
fn damaged_view_gives_the_default() {
    let mut s = setup(vec![]);
    assert!(s.store.board_view("3").unwrap() == BoardView::default());
    let mut view = BoardView {
        swimlanes: Swimlanes::Epic,
        ..BoardView::default()
    };
    view.filters.labels = vec![None, Some("a".into())];
    s.store.set_board_view("3", &view).unwrap();
    assert!(s.store.board_view("3").unwrap() == view);
    assert!(s.store.board_view("4").unwrap() == BoardView::default());
    for damaged in ["{", "[]", r#"{"swimlanes": "Unheard of"}"#] {
        s.store.set_setting("app.board.3", damaged).unwrap();
        assert!(s.store.board_view("3").unwrap() == BoardView::default());
    }
}

/// The colour of each card, by id.
fn colours(board: &Board) -> BTreeMap<u64, CardColour> {
    let cards = board.lanes.iter().flat_map(|lane| lane.cells.concat());
    cards.filter_map(|it| Some((it.id, it.colour?))).collect()
}

#[test]
fn default_colours() {
    let priority = |id: &str| json!({"priority": {"id": id, "name": id}});
    let mut s = setup(vec![
        item(1, TO_DO, TASK, and(person("a"), priority("1"))),
        item(2, TO_DO, SUBTASK, and(person("b"), priority("2"))),
        item(3, TO_DO, BUG, and(person("a"), priority("3"))),
        item(4, TO_DO, STORY, priority("4")),
        item(5, TO_DO, TASK, json!({})),
    ]);
    // As Jira gives them on a new site, with a second red, and one that isn't a colour.
    let all = ["#d04437", "#f15C75", "#999999", "red-ish"];
    let all = all.iter().enumerate().map(|(at, colour)| Reference {
        kind: RefKind::Priority,
        id: (at + 1).to_string(),
        name: "x".into(),
        json: json!({"statusColor": colour}),
    });
    let all: Vec<_> = all.collect();
    s.store.replace_references(RefKind::Priority, &all).unwrap();
    s.names = Names::load(&s.store, "me").unwrap();
    assert!(colours(&s.build()).is_empty());

    use CardColour::*;
    s.view.colours.by = ColourBy::WorkType;
    let expected = [(1, Blue), (2, LightBlue), (3, Red), (4, Purple), (5, Blue)];
    assert_eq!(colours(&s.build()), expected.into());
    // The site is in Dutch. The names that people see change, and the colours don't.
    let taak = json!({"id": TASK.to_string(), "name": "Taak", "untranslatedName": "Task"});
    let taak = Reference {
        kind: RefKind::WorkType,
        id: TASK.to_string(),
        name: "Taak".into(),
        json: taak,
    };
    s.store.save_references(&[taak]).unwrap();
    s.names = Names::load(&s.store, "me").unwrap();
    assert_eq!(colours(&s.build()), expected.into());
    let changed = [("Taak".to_string(), Teal)];
    s.view.colours.work_types = changed.into();
    let expected = [(1, Teal), (2, LightBlue), (3, Red), (4, Purple), (5, Teal)];
    assert_eq!(colours(&s.build()), expected.into());

    s.view.colours.by = ColourBy::Priority;
    let expected = [(1, Red), (2, Orange), (3, Purple), (4, Grey), (5, Grey)];
    assert_eq!(colours(&s.build()), expected.into());
    s.view.colours.priorities = [("3".to_string(), Green)].into();
    assert_eq!(colours(&s.build())[&3], Green);

    s.view.colours.by = ColourBy::Assignee;
    let by_person = colours(&s.build());
    assert_eq!(by_person[&1], by_person[&3]);
    assert_eq!((by_person[&4], by_person[&5]), (Grey, Grey));
    // Written down, because another start or a new version must give the same.
    assert_eq!((by_person[&1], by_person[&2]), (Teal, Blue));
    s.view.colours.assignees = [("a".to_string(), Yellow)].into();
    assert_eq!(colours(&s.build())[&1], Yellow);
}

#[test]
fn first_matching_query_gives_the_colour() {
    let mut s = setup(vec![
        item(1, TO_DO, BUG, person("x")),
        item(2, TO_DO, TASK, person("x")),
        item(3, TO_DO, TASK, json!({})),
    ]);
    let query = |jql: &str, colour| ColourQuery {
        jql: jql.into(),
        colour,
    };
    s.view.colours.by = ColourBy::Queries;
    s.view.colours.queries = vec![
        // Not filled in yet, and it would take every card.
        query(" ", CardColour::Teal),
        query("type = Bug", CardColour::Red),
        query("assignee = x", CardColour::Green),
    ];
    let expected = [
        (1, CardColour::Red),
        (2, CardColour::Green),
        (3, CardColour::Grey),
    ];
    assert_eq!(colours(&s.build()), expected.into());

    // One for Jira. The next ones don't wait for it.
    let jql = "summary ~ item";
    s.view
        .colours
        .queries
        .insert(0, query(jql, CardColour::Purple));
    let board = s.build();
    assert_eq!(colours(&board), expected.into());
    assert_eq!(board.asks, [jql]);
    s.answer(jql, &[2]);
    assert_eq!(colours(&s.build())[&2], CardColour::Purple);
    // It isn't asked for while colours follow something else.
    s.view.colours.by = ColourBy::Off;
    assert!(s.build().asks.is_empty());
}

#[test]
fn old_view_still_loads() {
    let mut s = setup(vec![]);
    for old in [
        r#"{"swimlanes": "Epic"}"#,
        r#"{"swimlanes": "Epic", "colours": {"by": "Priority"}}"#,
        r#"{"swimlanes": "Epic", "colours": {"by": "Priority", "new": 1}, "newer": []}"#,
    ] {
        s.store.set_setting("app.board.3", old).unwrap();
        let view = s.store.board_view("3").unwrap();
        assert!(view.swimlanes == Swimlanes::Epic);
        let coloured = old.contains("Priority");
        assert_eq!(view.colours.by == ColourBy::Priority, coloured);
        assert!(view.hide_done_after == HideDone::After(14));
    }
    // What can't be read, such as the colours of the first version, doesn't take the rest along.
    let old =
        r#"{"swimlanes": "Moon", "colours": "Off", "epics": true, "collapsed_columns": ["Done"]}"#;
    s.store.set_setting("app.board.3", old).unwrap();
    let view = s.store.board_view("3").unwrap();
    assert_eq!(view.collapsed_columns, ["Done"]);
    assert_eq!(view.epics, Some(true));
    assert!(view.swimlanes == Swimlanes::None && view.colours == Colours::default());
    let old = r#"{"colours": {"by": "Queries", "assignees": {"a": "Pink"}, "work_types": {"Bug": "Teal"}}}"#;
    s.store.set_setting("app.board.3", old).unwrap();
    let view = s.store.board_view("3").unwrap();
    assert!(view.colours.by == ColourBy::Queries && view.colours.work_types.len() == 1);
}

#[test]
fn highest_priority() {
    let s = setup(vec![]);
    assert_eq!(s.names.highest_priority(), Some("High"));
}

#[test]
fn view_from_before_faces() {
    let mut s = setup(vec![]);
    let old = r#"{"swimlanes": "Epic", "days": "often", "links": "some", "covers": false, "collapsed_columns": ["Done"]}"#;
    s.store.set_setting("app.board.3", old).unwrap();
    let view = s.store.board_view("3").unwrap();
    assert!(view.swimlanes == Swimlanes::Epic && view.collapsed_columns == ["Done"]);
    assert!(view.fields.is_empty() && view.days.is_none());
    assert!(view.estimate && view.links && !view.covers && view.development);
    assert!(view.hidden.is_empty() && !view.unassigned_first);
}

#[test]
fn unassigned_first() {
    let mut s = setup(vec![
        item(1, TO_DO, TASK, person("a")),
        item(2, TO_DO, TASK, json!({})),
    ]);
    s.view.unassigned_first = true;
    s.view.swimlanes = Swimlanes::Assignee;
    assert_eq!(s.cards(), "Unassigned: 2 |  |\nPerson a: 1 |  |");
    // Only of the people.
    s.view.swimlanes = Swimlanes::Epic;
    s.view.queries.clear();
    assert_eq!(s.cards(), "Work items without parent: 1 2 |  |");
    s.view.swimlanes = Swimlanes::Queries;
    s.view.queries = vec![NamedQuery {
        name: "a".into(),
        jql: "assignee = \"Person a\"".into(),
    }];
    assert_eq!(s.cards(), "a: 1 |  |\nEverything else: 2 |  |");
}

#[test]
fn hidden_on_cards() {
    let mut s = setup(vec![item(1, TO_DO, TASK, json!({}))]);
    s.view.hidden = vec![CardField::Key];
    let face = face(&s, 1);
    assert!(!face.shows(CardField::Key) && face.shows(CardField::Assignee));
}

/// The face of the card of this work item.
fn face(s: &Setup, id: u64) -> Face {
    let board = s.build();
    let mut cards = board
        .lanes
        .iter()
        .flat_map(|lane| lane.cells.iter().flatten());
    cards.find(|card| card.id == id).unwrap().face.clone()
}

/// Adds these to the fields of the site.
fn add_fields(s: &mut Setup, more: Vec<Value>) {
    let mut all = s.store.references_in_order(RefKind::Field).unwrap();
    all.extend(more.into_iter().map(|json| Reference {
        kind: RefKind::Field,
        id: json["id"].as_str().unwrap().into(),
        name: json["name"].as_str().unwrap().into(),
        json,
    }));
    s.store.replace_references(RefKind::Field, &all).unwrap();
    s.names = Names::load(&s.store, "me").unwrap();
}

fn save_changes(s: &mut Setup, id: u64, changes: &[(&str, u64, u64)]) {
    let changes = changes.iter().zip(1..).map(|((at, from, to), id)| Entry {
        id,
        at: at.parse().unwrap(),
        by: None,
        field: Logged::Status,
        from: Some(from.to_string()),
        to: Some(to.to_string()),
    });
    let updated = s.store.updated(&[id]).unwrap()[0].1;
    let all = [(id, updated, changes.collect())];
    s.store.save_log(&all, &["status".into()]).unwrap();
    s.index = Index::load(&s.store).unwrap();
}

const LONG_AGO: &str = "2026-12-01T12:00:00.000+0000";

#[test]
fn days_need_an_answer() {
    let created = json!({"created": LONG_AGO});
    let mut s = setup(vec![item(1, DOING, TASK, created)]);
    assert_eq!(face(&s, 1).days, None);
    save_changes(&mut s, 1, &[]);
    assert_eq!(face(&s, 1).days, Some(23));
    s.view.days = Some(false);
    assert_eq!(face(&s, 1).days, None);
    // Off on a board with sprints, until someone wants them.
    s.view.days = None;
    s.settings.kind = BoardKind::Team {
        sprints: false,
        backlog: false,
    };
    assert_eq!(face(&s, 1).days, Some(23));
}

#[test]
fn old_changes_give_no_days() {
    let created = json!({"created": LONG_AGO});
    for changes in [&[][..], &[("2026-12-04T12:00:00Z", DONE, DOING)]] {
        let mut s = setup(vec![item(1, DOING, TASK, created.clone())]);
        save_changes(&mut s, 1, changes);
        assert!(face(&s, 1).days.is_some());
        // Someone moves it, and Jira hasn't told yet when.
        let moved = |time: &str| {
            let mut moved = item(1, DONE, TASK, created.clone());
            moved.updated = time.parse().unwrap();
            moved
        };
        let later = moved("2026-12-24T13:00:00Z");
        s.store.save_work_items(&[later]).unwrap();
        s.index.reload(&s.store, &["AB-1".into()]).unwrap();
        assert_eq!(face(&s, 1).days, None);
        // Also when they are read all at once.
        s.index = Index::load(&s.store).unwrap();
        assert_eq!(face(&s, 1).days, None);
        save_changes(&mut s, 1, &[("2026-12-22T12:00:00Z", DOING, DONE)]);
        assert_eq!(face(&s, 1).days, Some(2));
    }
}

#[test]
fn changed_workflow_asks_again() {
    let created = json!({"created": LONG_AGO});
    let mut s = setup(vec![item(1, DOING, TASK, created.clone())]);
    save_changes(&mut s, 1, &[]);
    let missing = |s: &Setup| s.store.history_missing(&["status".into()], 9).unwrap();
    assert!(missing(&s).is_empty());
    // Another status, and the same time of the last update.
    let moved = item(1, DONE, TASK, created);
    s.store.save_work_items(&[moved]).unwrap();
    assert_eq!(missing(&s), [1]);
    save_changes(&mut s, 1, &[]);
    assert!(face(&s, 1).days.is_some());
    assert!(missing(&s).is_empty());
}

#[test]
fn moved_here_just_now() {
    let created = json!({"created": LONG_AGO});
    let status = |id: u64| {
        let json = json!({"id": id.to_string(), "name": "x"});
        crate::edits::StatusRef::of(&json).unwrap()
    };
    let items = [1, 2].map(|id| item(id, DOING, TASK, created.clone()));
    let mut s = setup(items.into());
    save_changes(&mut s, 1, &[]);
    save_changes(&mut s, 2, &[("2026-12-04T12:00:00Z", DONE, DOING)]);
    for id in [1, 2] {
        let change = crate::edits::Change::Status {
            from: status(DOING),
            to: status(DONE),
            transition: "5".into(),
            form: None,
        };
        s.store.add_edit(id, change, now()).unwrap();
    }
    let keys = ["AB-1".to_string(), "AB-2".into()];
    s.index.reload(&s.store, &keys).unwrap();
    assert_eq!(s.cards(), "|  | 1 2");
    assert_eq!(face(&s, 1).days, Some(0));
    // It was there before.
    assert_eq!(face(&s, 2).days, Some(3));
    // The same after a restart.
    s.index = Index::load(&s.store).unwrap();
    assert_eq!(face(&s, 1).days, Some(0));

    // Jira has it, and the edit isn't gone yet.
    save_changes(&mut s, 1, &[("2026-12-24T11:00:00Z", DOING, DONE)]);
    assert_eq!(s.index.status_changes(1).unwrap().len(), 1);
}

#[test]
fn fields_on_a_card() {
    let system = "com.atlassian.jira.plugin.system.customfieldtypes";
    let field = |id: &str, kind: &str, items: &str, custom: &str| {
        json!({"id": id, "name": format!("Name of {id}"), "clauseNames": [id],
            "schema": {"type": kind, "items": items, "custom": format!("{system}:{custom}")}})
    };
    let kim = json!({"accountId": "kim", "displayName": "Kim"});
    let option = json!({"id": "5", "value": "Green", "child": {"id": "6", "value": "Dark"}});
    let values = json!({
        "f1": "Some text", "f2": 2.5, "f3": "2026-12-24", "f4": kim, "f5": [kim],
        "f6": [{"id": "1", "name": "1.0"}, {"id": "2", "name": "2.0"}], "f7": option,
        "f8": "https://example.com", "f9": "x".repeat(300), "f10": "2026-12-24",
        "f11": {"type": "doc", "version": 1, "content": [{"type": "paragraph"}]},
        "timeestimate": 9 * 3600, "parent": {"id": "2", "key": "AB-2"}, "labels": ["a"],
    });
    let mut s = setup(vec![
        item(1, TO_DO, TASK, values),
        item(2, TO_DO, TASK, json!({})),
    ]);
    add_fields(
        &mut s,
        vec![
            field("f1", "string", "", "textfield"),
            field("f2", "number", "", "float"),
            field("f3", "date", "", "datepicker"),
            field("f4", "user", "", "userpicker"),
            field("f5", "array", "user", "multiuserpicker"),
            field("f6", "array", "version", "multiversion"),
            field("f7", "option-with-child", "", "cascadingselect"),
            field("f8", "string", "", "url"),
            field("f9", "string", "", "textarea"),
            field("f10", "string", "", "textfield"),
            field("f11", "string", "", "textarea"),
        ],
    );
    let mut shown = |id: &str| {
        s.view.fields = vec![id.into()];
        face(&s, 1).fields.pop().map(|(_, value)| value)
    };
    let text = |text: &str| Some(Shown::Text(text.into()));
    let kim = || crate::edits::Person {
        id: "kim".into(),
        name: "Kim".into(),
        email: None,
    };
    let date = "2026-12-24".parse().unwrap();
    assert!(shown("f1") == text("Some text"));
    assert!(shown("f2") == Some(Shown::Number(2.5)));
    assert!(shown("f3") == Some(Shown::Date(date)));
    assert!(shown("f4") == Some(Shown::Person(kim())));
    assert!(shown("f5") == Some(Shown::People(vec![kim()])));
    assert!(shown("f6") == Some(Shown::Tags(vec!["1.0".into(), "2.0".into()])));
    assert!(shown("f7") == text("Green - Dark"));
    assert!(shown("f8") == Some(Shown::Link("https://example.com".into())));
    assert!(shown("f9") == text(&"x".repeat(300)));
    assert!(shown("f10") == text("2026-12-24"));
    assert!(shown("timeestimate") == text("1d 1h"));
    let parent = Shown::WorkItem {
        key: "AB-2".into(),
        summary: "Work item 2".into(),
    };
    assert!(shown("parent") == Some(parent));
    assert!(shown("f11").is_none() && shown("gone").is_none());

    let all = ["f11", "f2", "f1", "f3"];
    s.view.fields = all.map(String::from).into();
    let face = face(&s, 1);
    let names: Vec<_> = face.fields.iter().map(|(name, _)| &**name).collect();
    assert_eq!(
        names,
        ["Name of f2", "Name of f1"],
        "at most three are chosen"
    );

    // What there is to choose from: only what some card has, and not what they all show.
    let all = fields_to_show([1, 2].into_iter(), &s.index, &s.names);
    let ids: Vec<&str> = all.iter().map(|it| &*it.id).collect();
    for id in ["f1", "f2", "f8", "f9", "labels"] {
        assert!(ids.contains(&id), "{id}");
    }
    for id in ["f11", "summary", "priority", "parent", "issuetype"] {
        assert!(!ids.contains(&id), "{id}");
    }
    let of_second = fields_to_show([2].into_iter(), &s.index, &s.names);
    assert!(of_second.iter().all(|it| !it.id.starts_with('f')));
}

#[test]
fn estimate_links_cover_and_development() {
    let story = "com.pyxis.greenhopper.jira:jsw-story-points";
    let development = "com.atlassian.jira.plugins.x:devsummarycf";
    let link = json!({"id": "1", "type": {"id": "7"}, "inwardIssue": {"id": "50"}});
    let mut s = setup(vec![item(
        1,
        TO_DO,
        TASK,
        json!({"points": 3.0, "own": 0.5, "timeoriginalestimate": 5400, "issuelinks": [link],
            "dev": "{branch={count=2, dataType=branch}}"}),
    )]);
    add_fields(
        &mut s,
        vec![
            json!({"id": "points", "name": "Points", "schema": {"custom": story}}),
            json!({"id": "dev", "name": "development", "schema": {"custom": development}}),
        ],
    );
    let estimate = |s: &Setup| face(s, 1).estimate.map(|it| it.to_string());
    assert_eq!(estimate(&s), None);
    for (field, text) in [
        ("own", "0.5"),
        ("points", "3"),
        ("timeoriginalestimate", "1h 30m"),
    ] {
        s.settings.estimate = Some(field.into());
        assert_eq!(estimate(&s).as_deref(), Some(text));
    }
    s.settings.estimate = None;
    s.settings.kind = BoardKind::Team {
        sprints: false,
        backlog: false,
    };
    assert_eq!(estimate(&s).as_deref(), Some("3"));

    let cover = Cover::Colour(CardColour::Teal);
    s.store.set_cover(1, Some(&cover)).unwrap();
    s.index.reload(&s.store, &["AB-1".into()]).unwrap();
    let all = face(&s, 1);
    assert_eq!((all.links, all.cover), (1, Some(cover)));
    assert_eq!(all.development.unwrap().branches, 2);
    s.index = Index::load(&s.store).unwrap();
    assert!(face(&s, 1).cover.is_some());
    let view = &mut s.view;
    (view.estimate, view.links) = (false, false);
    (view.covers, view.development) = (false, false);
    assert!(face(&s, 1) == Face::default());
    s.view = BoardView::default();
    s.store.set_cover(1, None).unwrap();
    s.index.reload(&s.store, &["AB-1".into()]).unwrap();
    assert!(face(&s, 1).cover.is_none());
}

#[test]
fn a_card_has_its_agent() {
    let custom = "com.atlassian.jira.plugin.system.customfieldtypes:agent-sessions";
    let session = |state: &str| {
        json!([{"sessionId": "s", "agentAccountId": "robin", "state": state,
            "startTime": "2026-12-01T10:00:00Z", "lastStateChangeAt": "2026-12-01T10:00:00Z"}])
    };
    let mut s = setup(vec![
        item(1, TO_DO, TASK, json!({"agents": session("INPUT_REQUIRED")})),
        item(2, DONE, TASK, json!({"agents": session("INPUT_REQUIRED")})),
        item(3, TO_DO, TASK, json!({"agents": session("COMPLETED")})),
    ]);
    let field = json!({"id": "agents", "name": "Agentsessies",
        "schema": {"type": "array", "items": "x", "custom": custom}});
    add_fields(&mut s, vec![field]);
    let agent = face(&s, 1).agent.unwrap();
    assert_eq!((&*agent.agent, agent.state), ("robin", State::NeedsInput));
    assert!(face(&s, 2).agent.is_none());
    assert!(face(&s, 3).agent.is_none());
    // It has a place of its own, so nobody has to choose it.
    let shown = super::face::fields_to_show([1].into_iter(), &s.index, &s.names);
    assert!(shown.iter().all(|it| &*it.id != "agents"));
}

#[test]
fn flag_field() {
    let boxes = "com.atlassian.jira.plugin.system.customfieldtypes:multicheckboxes";
    let field = |id: &str, name: &str, english: &str| {
        json!({"id": id, "name": name, "untranslatedName": english, "clauseNames": [name],
            "schema": {"type": "array", "items": "option", "custom": boxes}})
    };
    let on = json!([{"id": "1", "value": "Impediment"}]);
    let mut s = setup(vec![
        item(1, TO_DO, TASK, json!({ "f1": on })),
        item(2, TO_DO, TASK, json!({ "f2": on })),
    ]);
    assert!(s.names.flag_field().is_none() && !face(&s, 2).flagged);
    add_fields(
        &mut s,
        vec![
            field("f1", "Flagged", "Other"),
            field("f2", "Gemarkeerd", "Flagged"),
        ],
    );
    assert_eq!(s.names.flag_field(), Some("f2"));
    assert_eq!((face(&s, 1).flagged, face(&s, 2).flagged), (false, true));
}

#[test]
fn old_settings_still_load() {
    let mut s = setup(vec![
        item(1, TO_DO, TASK, in_sprint(6)),
        item(2, TO_DO, TASK, in_sprint(7)),
    ]);
    s.settings.kind = BoardKind::Scrum;
    s.sprints(&[6]);
    let mut old = serde_json::to_value(&s.settings).unwrap();
    let mut sprints = old["sprints"].take();
    old.as_object_mut().unwrap().remove("sprints");
    let sprint = sprints[0].as_object_mut().unwrap();
    for new in ["active", "start", "board"] {
        sprint.remove(new).unwrap();
    }
    old["active_sprints"] = sprints;
    s.settings = serde_json::from_value(old).unwrap();
    assert_eq!(s.settings.active_sprints().count(), 1);
    assert_eq!(s.cards(), "1 |  |");
    // A future one isn't on the board.
    s.sprints(&[6, 7]);
    s.settings.sprints[1].active = false;
    assert_eq!(s.cards(), "1 |  |");
}

#[test]
fn last_column_with_statuses() {
    let mut s = setup(vec![]);
    let last = |s: &Setup| s.settings.last_column().map(|it| it.name.clone());
    assert_eq!(last(&s).as_deref(), Some("Done"));
    s.settings.columns[2].statuses.clear();
    assert_eq!(last(&s).as_deref(), Some("In Progress"));
    s.settings.columns.clear();
    assert_eq!(last(&s), None);
}

/// Run with `--release -- --ignored`. The cards show everything they can.
#[test]
#[ignore = "measures time, so it needs a release build"]
fn big_board_in_time() {
    let items = (1..=10_000).map(|id| {
        let mix = id * 7919 % 10_007;
        let mut fields = person(&(mix % 12).to_string());
        for custom in 10..25 {
            fields[format!("customfield_{custom}")] = json!({"id": "1", "value": "x"});
        }
        fields[RANK] = json!(format!("0|{mix:06}"));
        fields["labels"] = json!(["one", "two"]);
        fields["created"] = json!(LONG_AGO);
        let link = json!({"id": "1", "type": {"id": "7"}, "inwardIssue": {"id": "50"}});
        fields["issuelinks"] = json!([link, link]);
        item(id, mix % 3 + 1, [TASK, BUG][id as usize % 2], fields)
    });
    let mut s = setup(items.collect());
    s.view.fields = ["labels", "customfield_10", "created"]
        .map(String::from)
        .into();
    s.settings.estimate = Some("customfield_11".into());
    let ids: Vec<u64> = (1..=10_000).collect();
    let change = |id, day, from: u64, to: u64| Entry {
        id,
        at: now() - Duration::days(day),
        by: None,
        field: Logged::Status,
        from: Some(from.to_string()),
        to: Some(to.to_string()),
    };
    let changes = |id: u64| {
        vec![
            change(1, 9, 1, 2),
            change(2, 6, 2, 3),
            change(3, 4, 3, 1),
            change(4, 2, 1, id * 7919 % 10_007 % 3 + 1),
        ]
    };
    let all = ids.iter().map(|id| (*id, now(), changes(*id)));
    let all: Vec<_> = all.collect();
    s.store.save_log(&all, &["status".into()]).unwrap();
    // In one go, because every change of its own waits for the disk.
    let covers = ids.iter().map(|id| {
        let cover = Cover::Colour(CardColour::ALL[*id as usize % 9]);
        let json = serde_json::to_string(&cover).unwrap();
        (format!("app.cover.{id}"), json)
    });
    let covers: Vec<_> = covers.collect();
    let covers: Vec<_> = covers
        .iter()
        .map(|(name, json)| (&**name, &**json))
        .collect();
    s.store.save_page(&[], &covers).unwrap();
    s.index = Index::load(&s.store).unwrap();
    let first = face(&s, 1);
    assert!(first.fields.len() == 3 && first.days.is_some() && first.cover.is_some());
    s.view.swimlanes = Swimlanes::Assignee;
    s.custom_filter(1, "type = Bug OR labels = one");
    s.custom_filter(2, "assignee is not EMPTY");
    s.view.filters.custom = vec![1, 2];
    let everything = s.view.clone();
    let mut nothing = everything.clone();
    nothing.fields.clear();
    nothing.days = Some(false);
    (nothing.estimate, nothing.links, nothing.covers) = (false, false, false);
    // The fastest one says most about the code, because other programs only make it slower.
    let mut fastest = [std::time::Duration::MAX; 2];
    for _ in 0..100 {
        for (view, fastest) in [&everything, &nothing].into_iter().zip(&mut fastest) {
            s.view = view.clone();
            let start = std::time::Instant::now();
            let board = s.build();
            *fastest = start.elapsed().min(*fastest);
            assert_eq!(board.lanes.len(), 12);
            let shown = board.columns.iter().map(|it| it.shown);
            assert_eq!(shown.sum::<usize>(), 10_000);
        }
    }
    let [everything, nothing] = fastest;
    println!("built in {everything:?}, and in {nothing:?} with nothing extra on the cards");
    // Cards show a lot more than when this was 20. The screen has 100 ms for all of it.
    assert!(everything.as_millis() < 40, "{everything:?}");
}

#[test]
fn priority_levels() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store_at(dir.path());
    let icon = |name: &str| format!("https://example.atlassian.net/images/icons/priorities/{name}");
    let mut levels = |all: &[(&str, &str)]| -> Vec<usize> {
        let all = all.iter().map(|(id, icon)| Reference {
            kind: RefKind::Priority,
            id: id.to_string(),
            name: "x".into(),
            json: json!({"iconUrl": icon}),
        });
        let all: Vec<_> = all.collect();
        store.replace_references(RefKind::Priority, &all).unwrap();
        let names = Names::load(&store, "me").unwrap();
        let levels = all.iter().map(|it| names.priority_level(&it.id).unwrap());
        levels.collect()
    };
    // Jira's icons, whatever the place in the list.
    let jira = [
        ("5", &*icon("lowest.svg")),
        ("1", &icon("highest_new.svg")),
        ("3", &icon("medium.png")),
        ("7", &icon("critical.svg")),
    ];
    assert_eq!(levels(&jira), [4, 0, 2, 1]);
    // Their own icons.
    assert_eq!(levels(&[("1", ""), ("2", ""), ("3", "")]), [0, 2, 4]);
    assert_eq!(levels(&[("1", "")]), [2]);
}

#[test]
fn ranked_boards() {
    let by_priority = |id: &str| json!({"priority": {"id": id, "name": "x"}});
    let mut s = setup(vec![
        item(1, TO_DO, TASK, by_priority("5")),
        item(2, TO_DO, TASK, by_priority("9")),
        item(3, TO_DO, TASK, by_priority("5")),
        item(4, TO_DO, SUBTASK, parent(1)),
    ]);
    let ranked = |s: &mut Setup, filter: Option<&str>| {
        s.settings.filter = filter.map(String::from);
        s.build().is_ranked
    };
    assert!(ranked(&mut s, Some("ORDER BY Rank")));
    assert!(ranked(&mut s, Some("ORDER BY Rank ASC, key")));
    assert!(!ranked(&mut s, Some("ORDER BY priority, Rank")));
    assert!(!ranked(&mut s, Some("ORDER BY Rank DESC")));
    assert!(!ranked(&mut s, Some("project = AB")));
    // Only Jira can answer the first part, and Jirst can still read the order.
    let asks = "assignee in membersOf(x) ORDER BY";
    assert!(ranked(&mut s, Some(&format!("{asks} Rank"))));
    assert!(!ranked(&mut s, Some(&format!("{asks} priority"))));
    // A filter that Jira doesn't show us. The sub-task goes with its parent.
    assert!(!ranked(&mut s, None));
    s.answer("", &[1, 4, 2, 3]);
    assert!(ranked(&mut s, None));
    s.answer("", &[2, 1, 4, 3]);
    assert!(!ranked(&mut s, None));
}

#[test]
fn moved_since_jira_answered() {
    let mut s = setup((1..=3).map(|id| item(id, TO_DO, TASK, json!({}))).collect());
    s.settings.filter = None;
    s.answer("", &[1, 2, 3]);
    let change = Change::Rank {
        field: RANK.into(),
        place: Place::Before(1),
        shown: "0|000000".into(),
    };
    let later = now() + Duration::seconds(5);
    s.store.add_edit(3, change, later).unwrap();
    s.index.reload(&s.store, &["AB-3".into()]).unwrap();
    assert!(s.build().is_ranked);
    assert_eq!(s.cards(), "3 1 2 |  |");
}

fn transition(id: &str, to: u64, has_form: bool) -> Transition {
    let to = json!({"id": to.to_string(), "name": "x"});
    Transition {
        id: id.into(),
        name: "x".into(),
        to: StatusRef::of(&to).unwrap(),
        has_form,
        looped: false,
    }
}

#[test]
fn targets_per_status() {
    let column = Column {
        name: "Busy".into(),
        statuses: [TO_DO, DOING, DONE].map(|id| id.to_string()).to_vec(),
        min: None,
        max: None,
    };
    let mut looped = transition("4", DONE, false);
    looped.looped = true;
    let all = [
        transition("1", DOING, true),
        transition("2", DOING, false),
        transition("3", TO_DO, false),
        looped,
    ];
    let found = |all: Option<&[Transition]>| -> Vec<Target> {
        let found = targets(&column, all, &TO_DO.to_string());
        assert_eq!(found[1].0, DOING.to_string());
        found.into_iter().map(|(_, target)| target).collect()
    };
    let to = Target::Status {
        transition: all[1].clone(),
    };
    assert_eq!(found(Some(&all)), [Target::Here, to, Target::NotAllowed]);
    let unknown = [Target::Here, Target::Unknown, Target::Unknown];
    assert_eq!(found(None), unknown);
}

#[test]
fn finished_card_stays() {
    let long_ago = json!({"updated": "2026-11-20T10:00:00.000+0000"});
    let mut s = setup(vec![item(1, TO_DO, TASK, long_ago)]);
    let status = |id: u64| {
        let json = json!({"id": id.to_string(), "name": "x"});
        StatusRef::of(&json).unwrap()
    };
    let change = Change::Status {
        from: status(TO_DO),
        to: status(DONE),
        transition: "1".into(),
        form: None,
    };
    let later = now() + Duration::seconds(5);
    s.store.add_edit(1, change, later).unwrap();
    s.index.reload(&s.store, &["AB-1".into()]).unwrap();
    assert_eq!(s.cards(), "|  | 1");
}

#[test]
fn found_before_anything_is_left_out() {
    let sub = and(parent(2), json!({}));
    let mut s = setup(vec![
        item(3, NOWHERE, TASK, json!({})),
        item(
            2,
            DONE,
            TASK,
            json!({"updated": "2020-01-01T10:00:00.000+0000"}),
        ),
        item(5, TO_DO, SUBTASK, sub),
        item(1, TO_DO, EPIC, json!({})),
        item(4, TO_DO, BUG, json!({"labels": ["x"]})),
    ]);
    s.settings.sub_filter = Some("labels = x".into());
    s.settings.backlog = Backlog::Statuses(vec![NOWHERE.to_string()]);
    let ids = |s: &Setup| items_of(&s.settings, &s.index, &s.names, &s.answers, now());
    assert_eq!(ids(&s).unwrap(), [1, 2, 5, 3, 4]);
    s.settings.filter = Some("key >= AB-3 ORDER BY key DESC".into());
    assert_eq!(ids(&s).unwrap(), [5, 4, 3]);

    s.settings.filter = Some("assignee in membersOf(x) ORDER BY key".into());
    assert_eq!(ids(&s).unwrap_err().part, "membersOf()");
    s.answer("", &[4, 77, 2]);
    assert_eq!(ids(&s).unwrap(), [4, 2, 77]);
}

fn pick(name: &str, ids: &[&str]) -> Option<Choice> {
    let ids = ids.iter().map(|id| id.to_string()).collect();
    Some(Choice {
        name: name.into(),
        ids,
    })
}

fn on(field: &str, test: Test) -> FieldFilter {
    let field = field.into();
    FieldFilter { field, test }
}

#[test]
fn more_fields_on_a_board() {
    let squad = |id: &str| json!({TEAM: {"id": id, "value": format!("Squad {id}")}});
    let mut s = setup(vec![
        item(1, TO_DO, TASK, and(squad("1"), person("kim"))),
        item(2, TO_DO, TASK, and(squad("2"), person("sam"))),
        item(3, DOING, TASK, squad("1")),
        item(4, DOING, SUBTASK, and(parent(1), person("sam"))),
        item(
            5,
            DONE,
            TASK,
            and(parent(8), json!({"duedate": "2026-12-26"})),
        ),
        item(6, DONE, SUBTASK, parent(5)),
        item(8, NOWHERE, EPIC, json!({})),
    ]);
    s.view.subtasks = Some(Subtasks::AsCards);
    assert_eq!(s.cards(), "1 2 | 4 3 | 5 6");
    let squad = |id| Test::Any(vec![pick("x", &[id])]);
    s.view.filters.more = vec![on(TEAM, squad("1"))];
    let board = s.build();
    assert_eq!(show(&board), "1 | 3 |");
    let counts = board.columns.iter().map(|it| (it.shown, it.total));
    assert_eq!(counts.collect::<Vec<_>>(), [(1, 2), (1, 2), (0, 2)]);
    // Together with the others.
    s.view.filters.assignees = vec![Some("kim".into())];
    assert_eq!(s.cards(), "1 |  |");

    let mut only = |test: FieldFilter| {
        s.view.filters = Filters::default();
        s.view.filters.more = vec![test];
        s.cards()
    };
    let not = |ids: &[&str]| Test::NoneOf(vec![pick("x", ids)]);
    // As in JQL, "is not" leaves out what is empty.
    assert_eq!(only(on("assignee", not(&["kim"]))), "2 | 4 |");
    // A sub-task is in the epic of its parent.
    assert_eq!(only(on("parent", Test::NoneOf(vec![None]))), "|  | 5 6");
    assert_eq!(only(on("statusCategory", squad("4"))), "| 4 3 |");
    // 24 December 2026 is a Thursday.
    assert_eq!(only(on("duedate", Test::ThisWeek)), "|  | 5");

    // One from before this list, and one with something in it that this version doesn't know.
    let old = json!({"filters": {"text": "a"}});
    let odd = json!({"filters": {"text": "a", "more": [{"field": "x", "test": "Odd"}]}});
    for json in [old, odd] {
        let view: BoardView = serde_json::from_value(json).unwrap();
        assert!(view.filters.text == "a" && view.filters.more.is_empty());
    }
}

#[test]
fn jira_looks_in_long_texts() {
    let mut s = setup(vec![
        item(1, TO_DO, TASK, json!({})),
        item(2, TO_DO, TASK, json!({})),
    ]);
    let field = json!({"id": "description", "name": "Description", "clauseNames": ["description"]});
    s.store
        .save_references(&[Reference {
            kind: RefKind::Field,
            id: "description".into(),
            name: "Description".into(),
            json: field,
        }])
        .unwrap();
    s.names = Names::load(&s.store, "me").unwrap();
    s.view.filters.more = vec![on("description", Test::Contains("late boat".into()))];
    let jql = "description ~ \"late boat\"";
    assert_eq!(s.build().asks, [jql]);
    assert_eq!(s.cards(), "1 2 |  |");
    s.answer(jql, &[2]);
    assert_eq!(s.cards(), "2 |  |");
}

#[test]
fn options_for_any_field() {
    let squad = |id: &str| json!({TEAM: {"id": id, "value": format!("Squad {id}")}});
    let mut s = setup(vec![
        item(
            1,
            TO_DO,
            TASK,
            and(squad("2"), json!({"labels": ["b", "a"]})),
        ),
        item(2, DOING, TASK, and(squad("1"), json!({"labels": ["a"]}))),
        item(3, DOING, TASK, and(squad("1"), parent(8))),
        item(4, DONE, SUBTASK, parent(3)),
        item(5, NOWHERE, TASK, squad("3")),
        item(8, NOWHERE, EPIC, json!({"summary": "Harbour"})),
    ]);
    // Filters don't make the lists shorter.
    s.view.filters.text = "nothing has this".into();
    let list = |s: &Setup, field: &str, chosen: Option<&Test>| {
        let all = s
            .build()
            .options_for(field, chosen, &s.settings, &s.index, &s.names);
        let all = all.iter().map(|it| {
            let name = it.choice.as_ref().map_or("Empty", |it| &it.name);
            format!("{name} {}", it.count)
        });
        all.collect::<Vec<_>>().join(", ")
    };
    assert_eq!(list(&s, TEAM, None), "Squad 1 2, Squad 2 1, Empty 1");
    assert_eq!(list(&s, "status", None), "To Do 1, In Progress 2, Done 1");
    assert_eq!(list(&s, "labels", None), "a 2, b 1, Empty 2");
    assert_eq!(list(&s, "parent", None), "Harbour 2, Empty 2");
    // What is chosen stays, or nobody could take it away.
    let gone = Test::NoneOf(vec![pick("Squad 9", &["9"]), pick("x", &["1"])]);
    let all = "Squad 1 2, Squad 2 1, Squad 9 0, Empty 1";
    assert_eq!(list(&s, TEAM, Some(&gone)), all);

    // Cards in a sprint can have been in others.
    let sprint = |id: u64| json!({"id": id, "name": format!("Sprint {id}"), "state": "active", "boardId": 3});
    let mut s = setup(vec![item(
        1,
        TO_DO,
        TASK,
        json!({SPRINT: [sprint(6), sprint(7)]}),
    )]);
    s.settings.kind = BoardKind::Scrum;
    s.sprints(&[7]);
    assert_eq!(list(&s, SPRINT, None), "Sprint 7 1");
}

#[test]
fn one_list_of_filters() {
    let s = setup(vec![item(1, TO_DO, TASK, and(person("kim"), parent(8)))]);
    let mut filters = Filters::default();
    let mut set = |field: &str, test: Test| filters.set(on(field, test), &s.settings, &s.names);
    let kim = || vec![pick("Person kim", &["kim"]), None];
    let task = || vec![pick("Task", &["11"])];
    set("assignee", Test::Any(kim()));
    set("issuetype", Test::Any(task()));
    set(TEAM, Test::Any(vec![None]));
    set("labels", Test::NoneOf(vec![pick("a", &["a"])]));
    assert!(filters.assignees == [Some("kim".into()), None] && filters.work_types == ["Task"]);
    assert!(filters.more.len() == 2 && filters.labels.is_empty());
    let all = [
        on("assignee", Test::Any(kim())),
        on("issuetype", Test::Any(task())),
        on(TEAM, Test::Any(vec![None])),
        on("labels", Test::NoneOf(vec![pick("a", &["a"])])),
    ];
    assert!(filters.fields(&s.settings, &s.index, &s.names) == all);

    // Each field has one filter, and an empty one is none.
    let mut set = |field: &str, test: Test| filters.set(on(field, test), &s.settings, &s.names);
    set("assignee", Test::NoneOf(kim()));
    set("labels", Test::Any(vec![pick("a", &["a"])]));
    set(TEAM, Test::Any(vec![]));
    set("issuetype", Test::NoneOf(vec![]));
    assert!(filters.assignees.is_empty() && filters.labels == [Some("a".into())]);
    assert!(filters.more == [on("assignee", Test::NoneOf(kim()))]);
    set_and_clear(&mut filters, &s);
    assert!(filters == Filters::default());
}

fn set_and_clear(filters: &mut Filters, s: &Setup) {
    let me = Test::Any(vec![pick("Current user", &["currentUser()"])]);
    filters.set(on("assignee", me), &s.settings, &s.names);
    assert!(filters.assignees == [Some("me".into())] && filters.more.is_empty());
    for field in ["assignee", "labels"] {
        filters.set(on(field, Test::Any(vec![])), &s.settings, &s.names);
    }
}
