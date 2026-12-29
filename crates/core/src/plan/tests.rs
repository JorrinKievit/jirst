mod files;
mod pages;
mod program;
mod saving;
mod schedule;
mod view;

use chrono::NaiveDate;
use chrono_tz::Europe::Amsterdam;

use super::*;
use crate::{
    board::{Backlog, BoardKind, BoardSettings, LimitCounts},
    edits::{LinkEnd, MoveTo, Person, Place, StatusRef, new_key},
    model::Reference,
    query,
    rows::tests::{
        BLOCKS, END, EPIC, FEATURE, POINTS, RANK, RELATES, SPRINT, START, STORY, SUBTASK, Site,
        and, best_of_ten, item, link, parent, status,
    },
};

const TEAM: &str = "customfield_6";
const TARGET: &str = "customfield_7";
const AGILE_POINTS: &str = "customfield_8";

fn now() -> DateTime<Utc> {
    "2027-01-10T12:00:00Z".parse().unwrap()
}

fn day(text: &str) -> NaiveDate {
    format!("2027-{text}").parse().unwrap()
}

fn dates(start: &str, end: &str) -> Value {
    let date = |text: &str| match text {
        "" => Value::Null,
        text => json!(day(text)),
    };
    json!({START: date(start), END: date(end)})
}

/// In the space with this id.
fn in_space(id: u64) -> Value {
    let key = if id == 1 { "AB" } else { "CD" };
    json!({"project": {"id": id.to_string(), "key": key, "name": key}})
}

fn done(on: &str) -> Value {
    let at = format!("{on}T10:00:00.000+0100");
    and(status(2), json!({"statuscategorychangedate": at}))
}

fn in_sprint(id: u64) -> Value {
    json!({SPRINT: [{"id": id, "name": "Sprint", "state": "future", "boardId": 3}]})
}

/// A site with spaces AB (1) and CD (2). Board 20 finds the first and counts `POINTS`, and board 30
/// is of the second, which is team-managed. Board 40 is one that only Jira can answer.
fn site(mut items: Vec<WorkItem>) -> Site {
    for item in &mut items {
        if item.fields["project"].is_null() {
            item.fields = and(item.fields.clone(), in_space(1));
        }
    }
    let mut site = Site::new(items);
    let reference = |kind, id: &str, name: &str, json: Value| Reference {
        kind,
        id: id.into(),
        name: name.into(),
        json: and(json!({"id": id, "name": name}), json),
    };
    let field = |id: &str, name: &str, custom: &str| {
        let json = json!({"clauseNames": [id, name], "schema": {"custom": custom}});
        reference(RefKind::Field, id, name, json)
    };
    let picker = "com.atlassian.jira.plugin.system.customfieldtypes";
    let at = |space: u64| json!({"location": {"projectId": space}});
    let filter = |id: &str, jql: &str| reference(RefKind::Filter, id, id, json!({"jql": jql}));
    let archived = json!({"projectId": 1, "released": true, "archived": true});
    let all = [
        reference(RefKind::Space, "1", "Space AB", json!({"key": "AB"})),
        reference(RefKind::Space, "2", "Space CD", json!({"key": "CD"})),
        reference(RefKind::Board, "20", "Board of AB", at(1)),
        reference(RefKind::Board, "30", "Board of CD", at(2)),
        reference(RefKind::Board, "40", "Hard board", at(2)),
        filter("50", "issuetype = Epic"),
        filter("51", "assignee in membersOf(a)"),
        reference(RefKind::Version, "79", "Old", archived),
        field(START, "Start date", &format!("{picker}:datepicker")),
        field(TARGET, "Other end", &format!("{picker}:datepicker")),
        field(TEAM, "Team", &format!("{picker}:atlassian-team")),
        field(END, "Due date", ""),
        field("issuetype", "Type", ""),
        field("project", "Space", ""),
        field("summary", "Summary", ""),
        field("priority", "Priority", ""),
        field("labels", "Labels", ""),
        field("parent", "Parent", ""),
        field("assignee", "Assignee", ""),
        field(
            AGILE_POINTS,
            "Story point estimate",
            "com.pyxis.greenhopper.jira:jsw-story-points",
        ),
    ];
    site.store.save_references(&all).unwrap();
    for (id, kind, filter, estimate) in [
        ("20", BoardKind::Scrum, "project = AB", Some(POINTS)),
        (
            "30",
            BoardKind::Team {
                sprints: true,
                backlog: true,
            },
            "project = CD",
            None,
        ),
        ("40", BoardKind::Kanban, "assignee in membersOf(a)", None),
    ] {
        let settings = BoardSettings {
            id: id.into(),
            kind,
            filter: Some(filter.into()),
            filter_id: None,
            sub_filter: None,
            columns: Vec::new(),
            limits: LimitCounts::None,
            custom_filters: Vec::new(),
            sprints: Vec::new(),
            backlog: Backlog::None,
            rank_field: RANK.into(),
            estimate: estimate.map(String::from),
        };
        site.store.save_board(&settings, &[]).unwrap();
    }
    reload(&mut site);
    site
}

fn reload(site: &mut Site) {
    site.names = Names::load(&site.store, "me").unwrap();
    site.index = Index::load(&site.store).unwrap();
}

/// Of both spaces.
fn plan() -> Plan {
    Plan {
        name: "Q1 launch".into(),
        sources: vec![Source::Space("1".into()), Source::Space("2".into())],
        ..Plan::default()
    }
}

fn with_steps(steps: Vec<Step>) -> Plan {
    let mut plan = plan();
    for step in steps {
        plan.scenarios[0].add(step).unwrap();
    }
    plan
}

fn try_open(plan: &Plan, site: &Site) -> Result<Opened, PlanError> {
    open(
        plan,
        &site.store,
        &site.index,
        &site.names,
        now(),
        Amsterdam,
    )
}

fn opened(plan: &Plan, site: &Site) -> Opened {
    try_open(plan, site).unwrap()
}

fn sorted(ids: &[u64]) -> Vec<u64> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids
}

fn step(item: u64, change: Change) -> Step {
    Step {
        item,
        change,
        after: Vec::new(),
    }
}

fn field(name: &str, from: Value, to: Value) -> Change {
    Change::Field {
        field: name.into(),
        name: name.into(),
        from,
        to,
    }
}

fn due(from: Option<&str>, to: Option<&str>) -> Change {
    field(END, json!(from.map(day)), json!(to.map(day)))
}

fn below(id: u64) -> Value {
    let key = match is_new(id) {
        true => new_key(id),
        false => format!("AB-{id}"),
    };
    json!({"id": id.to_string(), "key": key})
}

fn put_under(from: Option<u64>, to: Option<u64>) -> Change {
    field("parent", json!(from.map(below)), json!(to.map(below)))
}

fn status_ref(id: &str) -> StatusRef {
    let name = ["To Do", "Done", "Doing"][id.parse::<usize>().unwrap() - 1];
    let category = ["new", "done", "indeterminate"][id.parse::<usize>().unwrap() - 1];
    let json = json!({"id": id, "name": name, "statusCategory": {"key": category}});
    StatusRef::of(&json).unwrap()
}

fn go(from: &str, to: &str) -> Change {
    Change::Status {
        from: status_ref(from),
        to: status_ref(to),
        transition: "11".into(),
        form: None,
    }
}

fn person(id: &str) -> Option<Person> {
    Some(Person {
        id: id.into(),
        name: id.into(),
        email: None,
    })
}

fn labels(add: &[&str], remove: &[&str]) -> Change {
    let all = |all: &[&str]| all.iter().map(|it| json!(it)).collect();
    Change::Items {
        field: "labels".into(),
        name: "Labels".into(),
        add: all(add),
        remove: all(remove),
    }
}

fn kind_of_link() -> Value {
    json!({"id": BLOCKS, "name": "Blocks", "inward": "is blocked by", "outward": "blocks"})
}

fn end_of_link(id: u64) -> LinkEnd {
    let shown = below(id);
    LinkEnd { id, shown }
}

fn blocks(other: u64) -> Change {
    Change::Link {
        kind: kind_of_link(),
        outward: true,
        other: end_of_link(other),
    }
}

fn unblock(id: &str, other: u64) -> Change {
    Change::Unlink {
        id: id.into(),
        outward: true,
        kind: kind_of_link(),
        other: end_of_link(other),
    }
}

fn rank(place: Place, shown: &str) -> Change {
    Change::Rank {
        field: RANK.into(),
        place,
        shown: shown.into(),
    }
}

fn new_item(kind: u64, summary: &str, parent: Option<u64>) -> NewItem {
    let mut fields = json!({ "summary": summary });
    if let Some(parent) = parent {
        fields["parent"] = below(parent);
    }
    NewItem {
        space: in_space(1)["project"].clone(),
        work_type: json!({"id": kind.to_string(), "name": "Epic", "subtask": kind == SUBTASK}),
        fields: fields.as_object().unwrap().clone(),
        status: status_ref("1"),
        chosen: false,
    }
}

fn create(id: u64, summary: &str, parent: Option<u64>) -> Step {
    let kind = if parent.is_some() { STORY } else { EPIC };
    step(id, Change::Create(new_item(kind, summary, parent)))
}

/// The items and kinds of the steps, such as `1 Field`.
fn show(scenario: &Scenario) -> Vec<String> {
    let steps = scenario.steps.iter();
    steps
        .map(|it| {
            let id = if is_new(it.item) {
                "new".into()
            } else {
                it.item.to_string()
            };
            format!("{id} {:?}", it.change)
        })
        .collect()
}

#[test]
fn work_of_three_sources() {
    let site = site(vec![
        item(1, EPIC, in_space(2)),
        item(2, STORY, parent(1)),
        item(3, SUBTASK, parent(2)),
        item(4, EPIC, json!({})),
        item(5, STORY, in_space(2)),
        item(6, FEATURE, in_space(2)),
        item(7, EPIC, and(in_space(2), parent(6))),
        // Its parent isn't above it.
        item(8, STORY, and(parent(5), json!({}))),
    ]);
    let of = |sources: &[Source]| Plan {
        sources: sources.to_vec(),
        ..plan()
    };
    let board = Source::Board("20".into());
    let space = Source::Space("2".into());
    let filter = Source::Filter("50".into());
    let all = opened(&of(&[board.clone(), space, filter.clone()]), &site);
    assert_eq!(all.items.len(), 8);
    assert_eq!(sorted(&all.items), [1, 2, 3, 4, 5, 6, 7, 8]);
    assert!(all.outside.is_empty() && all.waits.is_empty() && all.gone.is_empty());

    let one = opened(&of(&[board]), &site);
    assert_eq!(sorted(&one.items), [1, 2, 3, 4, 8]);
    assert_eq!(one.outside, HashMap::from([(1, Outside::NoSource)]));
    let two = opened(&of(&[filter]), &site);
    assert_eq!(sorted(&two.items), [1, 4, 6, 7]);
    assert_eq!(two.outside, HashMap::from([(6, Outside::NoSource)]));
}

#[test]
fn source_that_waits() {
    let mut site = site(vec![item(1, STORY, json!({})), item(2, STORY, in_space(2))]);
    let waits = [Source::Filter("51".into()), Source::Board("40".into())];
    let gone = [Source::Board("99".into()), Source::Filter("99".into())];
    let mut plan = plan();
    plan.sources = [&[Source::Space("1".into())][..], &waits, &gone].concat();
    let found = opened(&plan, &site);
    assert_eq!(found.items, [1]);
    assert_eq!((found.waits, found.gone), (waits.to_vec(), gone.to_vec()));

    // What Jira said before counts.
    let results = query::Results {
        ids: vec![2, 77],
        by: query::AnsweredBy::Jira {
            part: String::new(),
            at: now(),
        },
        missing: 1,
        complete: true,
        failed: false,
        only_copied_spaces: false,
    };
    site.store
        .save_answer("assignee in membersOf(a)", &results)
        .unwrap();
    let found = opened(&plan, &site);
    assert_eq!(sorted(&found.items), [1, 2]);
    assert_eq!(found.waits, waits[1..]);

    // Also those that only say which work is of a team.
    plan.sources.truncate(1);
    let team = |source: &Source| PlanTeam {
        id: "a".into(),
        name: "a".into(),
        people: Vec::new(),
        style: Style::Sprints,
        source: Some(source.clone()),
        weeks: 2,
        capacity: 30.,
        other: Default::default(),
    };
    plan.teams = vec![team(&waits[1]), team(&waits[1]), team(&gone[0])];
    let found = opened(&plan, &site);
    assert_eq!(
        (found.waits, found.gone),
        (waits[1..].to_vec(), gone[..1].to_vec())
    );
}

#[test]
fn leave_out() {
    let version = |ids: &[&str]| {
        let all = ids.iter().map(|id| json!({"id": id, "name": id}));
        json!({"fixVersions": all.collect::<Vec<_>>()})
    };
    let site = site(vec![
        item(1, EPIC, done("2026-11-01")),
        item(2, STORY, parent(1)),
        item(3, STORY, done("2026-12-12")),
        item(4, STORY, done("2026-12-10")),
        item(5, STORY, version(&["79"])),
        item(6, STORY, version(&["79", "70"])),
        item(7, STORY, version(&["71"])),
        item(8, STORY, status(3)),
        item(9, SUBTASK, parent(2)),
        item(10, STORY, json!({})),
        // Finished long ago, and nothing below it is in the plan.
        item(11, EPIC, done("2026-11-01")),
        item(12, STORY, and(parent(11), done("2026-11-01"))),
    ]);
    let mut plan = plan();
    // 30 days before now is 11 December.
    assert_eq!(
        sorted(&opened(&plan, &site).items),
        [1, 2, 3, 6, 7, 8, 9, 10]
    );
    plan.leave_out = LeaveOut {
        work_types: vec![SUBTASK.to_string()],
        statuses: vec!["3".into()],
        versions: vec!["71".into()],
        items: vec![10],
        done_after: Some(30),
    };
    let found = opened(&plan, &site);
    assert_eq!(sorted(&found.items), [1, 2, 3, 6]);
    let why = |key: &str| why_not(&plan, &found, key, &site.index, &site.names, now());
    assert_eq!(why("AB-2"), None);
    // Only there for the story below it.
    assert_eq!(why("AB-1"), Some(Outside::Rule("Done work")));
    assert_eq!(why("AB-4"), Some(Outside::Rule("Done work")));
    assert_eq!(why("AB-5"), Some(Outside::Rule("Release")));
    assert_eq!(why("AB-7"), Some(Outside::Rule("Release")));
    assert_eq!(why("AB-8"), Some(Outside::Rule("Status")));
    assert_eq!(why("AB-9"), Some(Outside::Rule("Work type")));
    assert_eq!(why("AB-10"), Some(Outside::ByHand));
    assert_eq!(why("AB-99"), None);
    // The rules go by the status without the plan.
    let mut moved = plan.clone();
    moved.scenarios[0].add(step(8, go("3", "1"))).unwrap();
    let found = opened(&moved, &site);
    let why = why_not(&moved, &found, "AB-8", &site.index, &site.names, now());
    assert_eq!(why, Some(Outside::Rule("Status")));

    plan.leave_out = LeaveOut {
        done_after: None,
        items: vec![1],
        ..LeaveOut::default()
    };
    plan.sources.remove(1);
    // Someone took the epic out, so it doesn't come back for its story.
    assert_eq!(
        sorted(&opened(&plan, &site).items),
        [2, 3, 4, 6, 7, 8, 9, 10, 11, 12]
    );
    plan.sources = vec![Source::Space("2".into())];
    let found = opened(&plan, &site);
    let why = why_not(&plan, &found, "AB-2", &site.index, &site.names, now());
    assert_eq!(why, Some(Outside::NoSource));
}

#[test]
fn too_many() {
    let items = (1..=10_001).map(|id| item(id, STORY, json!({})));
    let site = site(items.collect());
    let mut plan = plan();
    let result = try_open(&plan, &site);
    assert!(matches!(result, Err(PlanError::TooMany { items: 10_001 })));
    plan.leave_out.items.push(5);
    assert_eq!(opened(&plan, &site).items.len(), 10_000);
}

#[test]
fn steps_over_the_index() {
    let site = site(vec![
        item(1, EPIC, json!({})),
        item(2, STORY, and(parent(1), json!({"labels": ["a", "b"]}))),
        item(
            3,
            SUBTASK,
            and(
                parent(2),
                json!({"issuetype": {"id": "12", "name": "x", "subtask": true}}),
            ),
        ),
        item(
            4,
            STORY,
            json!({"issuelinks": [link("900", BLOCKS, true, 5)]}),
        ),
        item(
            5,
            STORY,
            json!({"issuelinks": [link("900", BLOCKS, false, 4)]}),
        ),
    ]);
    let before: Vec<Facts> = (1..=5)
        .map(|id| site.index.item(id).unwrap().clone())
        .collect();
    let (epic, story) = (new_id(), new_id());
    let sprint = json!({"id": 7, "name": "Sprint 7", "state": "future", "boardId": 3});
    let points = Change::Estimate {
        board: "20".into(),
        field: POINTS.into(),
        from: None,
        to: Some(5.0),
    };
    let to = person("kim");
    let plan = with_steps(vec![
        create(epic, "New epic", None),
        create(story, "New story", Some(epic)),
        step(2, go("1", "3")),
        step(2, Change::Assignee { from: None, to }),
        step(2, due(None, Some("02-01"))),
        step(2, labels(&["c"], &["a"])),
        step(2, points),
        step(2, rank(Place::After(5), "0|zz")),
        step(2, field(SPRINT, Value::Null, sprint)),
        step(2, put_under(Some(1), Some(epic))),
        step(2, blocks(5)),
        step(4, unblock("wrong", 5)),
        step(story, due(None, Some("03-01"))),
    ]);
    let found = opened(&plan, &site);
    assert_eq!(found.items.len(), 7);
    let index = &found.index;
    let two = index.item(2).unwrap();
    assert_eq!(&*two.first("status").unwrap().id, "3");
    assert_eq!(&*two.first("assignee").unwrap().id, "kim");
    assert!(two.get(END) == Some(&Fact::Date(day("02-01"))));
    let its: Vec<&str> = two.items("labels").iter().map(|it| &*it.id).collect();
    assert_eq!(its, ["b", "c"]);
    assert!(two.get(POINTS) == Some(&Fact::Number(5.0)));
    assert!(two.get(RANK) == Some(&Fact::Text("0|zz".into())));
    assert_eq!(&*two.first(SPRINT).unwrap().id, "7");
    // A sub-task follows the sprint of its parent.
    assert_eq!(&*index.item(3).unwrap().first(SPRINT).unwrap().id, "7");
    assert_eq!(index.children(1), [0; 0]);
    assert_eq!(sorted(index.children(epic)), sorted(&[2, story]));
    let linked = |id: u64| -> Vec<(u64, bool)> {
        let links = index.item(id).unwrap().links().iter();
        links.map(|it| (it.other, it.outward)).collect()
    };
    assert_eq!(
        (linked(2), linked(5), linked(4)),
        (vec![(5, true)], vec![(2, false)], vec![])
    );
    let [first, second] = [epic, story].map(|id| index.item(id).unwrap());
    assert!(first.get("summary") == Some(&Fact::Text("New epic".into())));
    let rank = |item: &Facts| match item.get(RANK) {
        Some(Fact::Text(rank)) => rank.to_string(),
        _ => String::new(),
    };
    assert!("0|000005" < &*rank(first) && rank(first) < rank(second));
    assert_eq!(found.estimates[&2].own, Some(5.0));

    // Cells and the card.
    let shown = found.item(&site.store, 2).unwrap().unwrap();
    assert_eq!(shown.fields["parent"]["id"], epic.to_string());
    let new = found.item(&site.store, story).unwrap().unwrap();
    assert_eq!(new.fields[END], "2027-03-01");
    assert_eq!(found.item(&site.store, 1).unwrap().unwrap().key, "AB-1");
    assert!(found.item(&site.store, 77).unwrap().is_none());

    // Nobody else sees any of it.
    for old in &before {
        assert!(site.index.item(old.id) == Some(old));
    }
    assert!(site.index.item(epic).is_none());
    assert!(site.store.edits().unwrap().is_empty());
    let unchanged = Index::load(&site.store).unwrap();
    assert!(unchanged.item(2) == Some(&before[1]) && unchanged.iter().count() == 5);
}

#[test]
fn only_these_kinds() {
    let kim = person("kim").unwrap();
    let text = json!({"type": "doc", "content": []});
    let mut scenario = Scenario::default();
    let refused = [
        Change::Delete {
            subtasks: Vec::new(),
        },
        Change::Archive,
        Change::Restore,
        Change::Move(MoveTo {
            space: in_space(2)["project"].clone(),
            work_type: json!({"id": "11"}),
            parent: None,
            statuses: Vec::new(),
            fields: Default::default(),
            task: None,
        }),
        Change::Action {
            transition: "1".into(),
            name: "x".into(),
            form: None,
        },
        Change::AddComment {
            body: text.clone(),
            to_customer: false,
            reply_to: None,
        },
        Change::EditComment {
            id: "1".into(),
            from: text.clone(),
            to: text.clone(),
            to_customer: false,
        },
        Change::DeleteComment {
            id: "1".into(),
            from: text,
        },
        Change::OnBoard {
            board: "20".into(),
            on: true,
        },
        Change::Epic {
            colour: None,
            done: Some(true),
        },
        Change::WebLink {
            id: None,
            url: "https://example.com".into(),
            title: "x".into(),
        },
        Change::RemoveWebLink {
            id: 1,
            url: "https://example.com".into(),
            title: "x".into(),
        },
        Change::Watch {
            person: kim.clone(),
            on: true,
        },
        Change::Vote { on: true },
        Change::Share {
            to: vec![kim],
            note: String::new(),
        },
        Change::AddFile {
            name: "x".into(),
            size: 1,
            from: crate::edits::FileFrom::Disk {
                path: "/tmp/x".into(),
                modified: now(),
            },
            mark: None,
        },
        Change::RemoveFile {
            id: "1".into(),
            name: "x".into(),
        },
    ];
    for change in refused {
        let kind = format!("{change:?}");
        let result = scenario.add(step(1, change));
        assert!(matches!(result, Err(PlanError::NotInAPlan)), "{kind}");
    }
    // One that Jira has, and twice the same.
    let id = new_id();
    scenario.add(create(id, "x", None)).unwrap();
    assert!(scenario.add(create(id, "y", None)).is_err());
    assert!(scenario.add(create(5, "x", None)).is_err());
    assert_eq!(scenario.steps.len(), 1);
}

#[test]
fn one_step_per_field() {
    let mut scenario = Scenario::default();
    let mut add = |change| {
        scenario.add(step(1, change)).unwrap();
        let steps = scenario.steps.iter();
        steps.map(|it| it.change.words()).collect::<Vec<_>>()
    };
    add(due(Some("01-01"), Some("01-02")));
    let words = add(due(Some("01-02"), Some("01-03")));
    assert_eq!(words, ["duedate: 1 Jan 2027 to 3 Jan 2027"]);
    assert!(add(due(Some("01-03"), Some("01-01"))).is_empty());
    assert!(add(due(Some("01-01"), Some("01-01"))).is_empty());

    // The way back also counts when someone starts from the value in Jira.
    add(due(Some("01-01"), Some("01-02")));
    assert_eq!(add(due(Some("01-02"), Some("01-02"))).len(), 1);
    assert!(add(due(Some("01-01"), Some("01-01"))).is_empty());

    add(go("1", "3"));
    assert_eq!(add(go("3", "2")), ["Status: To Do to Done"]);
    assert!(add(go("2", "1")).is_empty());

    // The same person, whoever wrote it.
    add(field(
        "assignee",
        Value::Null,
        person("kim").unwrap().json(),
    ));
    let from = person("kim");
    assert!(add(Change::Assignee { from, to: None }).is_empty());

    add(labels(&["a"], &["b"]));
    assert_eq!(add(labels(&["c"], &[])), ["Labels: add a, c; remove b"]);
    assert!(add(labels(&["b"], &["a", "c"])).is_empty());

    add(blocks(2));
    assert_eq!(add(blocks(2)).len(), 1);
    assert!(add(unblock("edit--1", 2)).is_empty());
    add(unblock("900", 2));
    assert!(add(blocks(2)).is_empty());
    // Seen from the other side it's the same link.
    add(blocks(2));
    let back = Change::Unlink {
        id: "x".into(),
        outward: false,
        kind: kind_of_link(),
        other: end_of_link(1),
    };
    scenario.add(step(2, back)).unwrap();
    assert!(scenario.steps.is_empty());

    scenario.add(step(1, rank(Place::After(2), "0|b"))).unwrap();
    scenario.add(step(1, rank(Place::After(3), "0|c"))).unwrap();
    assert_eq!(show(&scenario), ["1 Rank"]);
    // The place of 4 goes by the one that 1 has here.
    scenario.add(step(4, rank(Place::After(1), "0|d"))).unwrap();
    scenario.add(step(1, rank(Place::After(5), "0|e"))).unwrap();
    assert_eq!(show(&scenario), ["1 Rank", "4 Rank", "1 Rank"]);
}

#[test]
fn names_a_later_new_one() {
    let (id, mut scenario) = (new_id(), Scenario::default());
    scenario.add(step(1, put_under(None, Some(5)))).unwrap();
    scenario.add(step(2, go("1", "2"))).unwrap();
    scenario.add(create(id, "Epic", None)).unwrap();
    scenario.steps[1].after = vec![0];
    scenario.add(step(1, put_under(Some(5), Some(id)))).unwrap();
    assert_eq!(show(&scenario), ["2 Status", "new Create", "1 Field"]);
    assert_eq!(scenario.steps[0].after, [0; 0]);
}

#[test]
fn dates_in_order() {
    let all = and(
        in_sprint(7),
        json!({"fixVersions": [{"id": "70", "name": "70"}]}),
    );
    let site = site(vec![
        item(1, EPIC, all),
        item(2, STORY, and(parent(1), dates("02-01", "02-20"))),
        item(3, STORY, and(in_sprint(7), dates("02-03", ""))),
    ]);
    let mut plan = plan();
    let mut show = |sprints, versions, children, id: u64| {
        (plan.dates.sprints, plan.dates.versions) = (sprints, versions);
        plan.dates.children = children;
        let span = opened(&plan, &site).spans[&id].clone();
        let side = |side: Option<(NaiveDate, From)>| {
            side.map_or("-".into(), |(day, from)| {
                format!("{} {from:?}", day.format("%m-%d"))
            })
        };
        format!("{} > {}", side(span.start), side(span.end))
    };
    assert_eq!(show(false, false, false, 1), "- > -");
    assert_eq!(
        show(false, false, true, 1),
        "02-01 Children > 02-20 Children"
    );
    assert_eq!(show(false, true, true, 1), "03-01 Version > 03-20 Version");
    assert_eq!(show(true, true, true, 1), "01-17 Sprint > 01-31 Sprint");
    assert_eq!(show(true, true, true, 3), "02-03 Own > 01-31 Sprint");
    assert_eq!(show(false, false, true, 3), "02-03 Own > -");
}

#[test]
fn estimates_of_children() {
    let points = |points: f64| json!({ POINTS: points });
    let hours = |hours: f64| json!({"timeoriginalestimate": hours * 3600.0});
    let both = |parts: f64| and(points(parts), hours(parts));
    let mut site = site(vec![
        item(1, EPIC, json!({})),
        item(2, STORY, and(parent(1), both(1.25))),
        item(3, STORY, parent(1)),
        item(4, SUBTASK, and(parent(3), both(2.5))),
        item(5, SUBTASK, and(parent(2), both(8.0))),
        item(
            6,
            STORY,
            and(and(parent(1), both(50.0)), done("2027-01-05")),
        ),
        item(7, EPIC, both(0.0)),
        item(8, STORY, and(parent(7), both(3.0))),
        item(9, EPIC, json!({})),
    ]);
    let mut plan = plan();
    let of = |plan: &Plan, site: &Site, id: u64| {
        let found = opened(plan, site).estimates[&id];
        (found.own, found.children)
    };
    assert_eq!(of(&plan, &site, 1), (None, Some(3.8)));
    assert_eq!(of(&plan, &site, 2), (Some(1.3), Some(8.0)));
    assert_eq!(of(&plan, &site, 3), (None, Some(2.5)));
    // No points is an estimate too.
    assert_eq!(of(&plan, &site, 7), (Some(0.0), Some(3.0)));
    assert_eq!(of(&plan, &site, 9), (None, None));
    plan.estimate = Estimate::Hours;
    assert_eq!(of(&plan, &site, 1), (None, Some(3.75)));
    // Jira can't take an estimate of time away, only make it nothing.
    assert_eq!(of(&plan, &site, 7), (None, Some(3.0)));
    plan.estimate = Estimate::Days;
    assert_eq!(of(&plan, &site, 3), (None, Some(0.31)));
    let time = json!({"hours_per_day": 5.0, "days_per_week": 5.0, "unit": "Minute"});
    site.store
        .set_setting("site.work_time", &time.to_string())
        .unwrap();
    reload(&mut site);
    assert_eq!(of(&plan, &site, 3), (None, Some(0.5)));
}

#[test]
fn field_for_points() {
    let points = json!({POINTS: 3.0, AGILE_POINTS: 8.0});
    let mut site = site(vec![
        item(1, STORY, points.clone()),
        item(2, STORY, and(in_space(2), points)),
    ]);
    let found = opened(&plan(), &site);
    assert_eq!(
        (found.estimates[&1].own, found.estimates[&2].own),
        (Some(3.0), Some(8.0))
    );
    let points = |board: &str, field: &str| PointsIn {
        board: board.into(),
        field: field.into(),
    };
    assert_eq!(*found.points[&1], points("20", POINTS));
    assert_eq!(*found.points[&2], points("30", AGILE_POINTS));

    // The board of the space counts time now, so nothing in it has points.
    let mut settings = site.store.board_settings("20").unwrap().unwrap();
    settings.estimate = Some("timeoriginalestimate".into());
    site.store.save_board(&settings, &[]).unwrap();
    let found = opened(&plan(), &site);
    assert!(!found.points.contains_key(&1) && found.estimates[&1].own.is_none());
    // The board that finds it goes before the one of its space.
    let mut board = site.store.board_settings("40").unwrap().unwrap();
    (board.filter, board.estimate) = (Some("project = AB".into()), Some(POINTS.into()));
    site.store.save_board(&board, &[]).unwrap();
    let mut plan = plan();
    plan.sources.push(Source::Board("40".into()));
    assert_eq!(*opened(&plan, &site).points[&1], points("40", POINTS));
}

#[test]
fn every_warning() {
    let team = |id: &str| json!({TEAM: {"id": id, "name": id}});
    let with = |parts: &[Value]| parts.iter().cloned().fold(json!({}), and);
    let links = |all: Vec<Value>| json!({"issuelinks": all});
    let site = site(vec![
        item(1, EPIC, dates("02-01", "02-20")),
        item(2, STORY, with(&[parent(1), dates("01-31", "02-10")])),
        item(3, STORY, with(&[parent(1), dates("02-10", "02-21")])),
        item(4, STORY, with(&[parent(1), dates("02-01", "02-20")])),
        item(5, STORY, dates("01-02", "01-09")),
        item(6, STORY, dates("01-02", "01-10")),
        item(
            7,
            STORY,
            with(&[dates("01-02", "01-09"), done("2027-01-09")]),
        ),
        item(8, EPIC, json!({})),
        item(9, STORY, with(&[parent(8), dates("01-02", "01-08")])),
        // The sprint is from 17 to 31 January.
        item(10, STORY, with(&[in_sprint(7), dates("01-16", "02-01")])),
        item(11, STORY, with(&[in_sprint(7), dates("01-31", "02-05")])),
        item(12, STORY, with(&[in_sprint(7), team("week")])),
        item(13, STORY, with(&[in_sprint(7), team("scrum")])),
        // Only a closed sprint.
        item(
            14,
            STORY,
            with(&[in_sprint(5), team("week"), dates("03-01", "")]),
        ),
        item(
            15,
            STORY,
            with(&[
                dates("03-01", "03-05"),
                links(vec![link("1", BLOCKS, true, 16)]),
            ]),
        ),
        item(
            16,
            STORY,
            with(&[
                dates("03-05", "03-09"),
                links(vec![link("2", BLOCKS, true, 17)]),
            ]),
        ),
        item(17, STORY, dates("03-10", "03-12")),
        item(18, STORY, json!({})),
        item(
            19,
            STORY,
            with(&[dates("03-01", "03-05"), json!({TARGET: "2027-03-06"})]),
        ),
    ]);
    let mut plan = plan();
    let team = |id: &str, style| PlanTeam {
        id: id.into(),
        name: id.into(),
        people: Vec::new(),
        style,
        source: None,
        weeks: 2,
        capacity: 30.0,
        other: BTreeMap::new(),
    };
    plan.teams = vec![team("week", Style::Weeks), team("scrum", Style::Sprints)];
    let mut found = opened(&plan, &site).warnings;
    found.sort_by_key(|it| it.0);
    assert_eq!(
        found,
        [
            (2, Warning::StartsBeforeParent),
            (3, Warning::EndsAfterParent),
            (5, Warning::PastItsEnd),
            (8, Warning::PastTheEndOfItsChildren),
            (9, Warning::PastItsEnd),
            (10, Warning::OutsideItsSprint),
            (12, Warning::KanbanInSprint),
            (16, Warning::Dependency(15)),
        ]
    );
    // A team of the plan only counts too.
    plan.scenarios[0].teams.insert(13, "week".into());
    let found = opened(&plan, &site).warnings;
    assert!(found.contains(&(13, Warning::KanbanInSprint)));

    plan.dates.end = TARGET.into();
    let found = opened(&plan, &site).warnings;
    assert!(found.contains(&(19, Warning::EndsAfterDueDate)));
    assert!(!found.iter().any(|(id, _)| *id == 4 || *id == 18));
}

#[test]
fn same_period_in_the_plan() {
    let two = |fields: Value| and(in_sprint(7), and(dates("01-18", "01-20"), fields));
    let links = |outward, other| json!({"issuelinks": [link("1", BLOCKS, outward, other)]});
    let site = site(vec![
        item(1, STORY, two(links(true, 2))),
        item(2, STORY, two(links(false, 1))),
    ]);
    let mut plan = plan();
    let found = opened(&plan, &site);
    assert!(found.dependencies.inside[0].late);
    assert_eq!(found.warnings, [(2, Warning::Dependency(1))]);
    plan.same_period = true;
    let found = opened(&plan, &site);
    assert!(!found.dependencies.inside[0].late);
    assert!(found.warnings.is_empty());
}

#[test]
fn blockers_outside() {
    let links = |all: Vec<Value>| json!({"issuelinks": all});
    let site = site(vec![
        item(
            1,
            STORY,
            and(
                dates("02-10", ""),
                links(vec![
                    link("1", BLOCKS, false, 2),
                    link("2", BLOCKS, false, 77),
                    link("3", RELATES, false, 4),
                ]),
            ),
        ),
        // It has the dates of its child.
        item(2, EPIC, in_space(2)),
        item(
            3,
            STORY,
            and(and(in_space(2), parent(2)), dates("02-01", "02-10")),
        ),
        item(4, STORY, in_space(2)),
        item(5, EPIC, dates("", "")),
        // Below something in the plan, and not in it itself.
        item(
            6,
            STORY,
            and(
                and(in_space(2), parent(5)),
                and(
                    dates("05-01", "05-02"),
                    links(vec![link("4", BLOCKS, true, 1)]),
                ),
            ),
        ),
    ]);
    let mut plan = plan();
    plan.sources.pop();
    let found = opened(&plan, &site);
    assert_eq!(sorted(&found.items), [1, 5]);
    let outside = &found.dependencies.outside;
    let from: Vec<(u64, bool)> = outside.iter().map(|it| (it.from, it.late)).collect();
    assert_eq!(from, [(2, true), (77, false)]);
    assert_eq!(found.spans[&2].end, Some((day("02-10"), From::Children)));
    assert!(!found.spans.contains_key(&3));
    assert_eq!(found.warnings, [(1, Warning::Dependency(2))]);
    assert_eq!(found.spans[&5], Span::default());
}

#[test]
fn parents_in_a_circle() {
    let points = |points: f64| json!({ POINTS: points });
    let site = site(vec![
        item(1, EPIC, points(1.0)),
        item(2, EPIC, points(2.0)),
        item(3, STORY, and(parent(1), points(4.0))),
    ]);
    let mut plan = with_steps(vec![step(1, put_under(None, Some(2)))]);
    let scenario = &mut plan.scenarios[0];
    let back = step(2, put_under(None, Some(1)));
    assert!(matches!(scenario.add(back.clone()), Err(PlanError::Circle)));
    let itself = step(2, put_under(None, Some(2)));
    assert!(matches!(scenario.add(itself), Err(PlanError::Circle)));
    assert_eq!(scenario.steps.len(), 1);
    scenario.steps.push(back);
    let found = opened(&plan, &site);
    assert_eq!(found.items.len(), 3);
    assert_eq!(found.spans.len(), 3);
    assert_eq!(found.estimates[&1].own, Some(1.0));
}

#[test]
fn remove_keeps_after() {
    let after = |mut step: Step, after: &[usize]| {
        step.after = after.to_vec();
        step
    };
    let mut scenario = Scenario {
        steps: vec![
            step(1, go("1", "2")),
            step(2, go("1", "2")),
            after(step(3, go("1", "2")), &[0, 1]),
            after(step(4, go("1", "2")), &[2]),
        ],
        ..Scenario::default()
    };
    scenario.remove(&[1]);
    let left: Vec<_> = scenario
        .steps
        .iter()
        .map(|it| (it.item, it.after.clone()))
        .collect();
    assert_eq!(left, [(1, vec![]), (3, vec![0]), (4, vec![1])]);

    let [epic, story, other] = [new_id(), new_id(), new_id()];
    let mut scenario = Scenario::default();
    for step in [
        create(epic, "Epic", None),
        create(story, "Story", Some(epic)),
        create(other, "Other", Some(epic)),
        step(story, due(None, Some("01-20"))),
        step(1, put_under(None, Some(epic))),
        step(1, due(None, Some("01-20"))),
        step(2, blocks(story)),
        // This one got another parent since.
        step(other, put_under(Some(epic), Some(9))),
    ] {
        scenario.add(step).unwrap();
    }
    scenario.teams = BTreeMap::from([(story, "a".into()), (1, "a".into())]);
    assert_eq!(
        scenario.goes_with(&[2]).into_iter().collect::<Vec<_>>(),
        [2, 7]
    );
    scenario.remove(&[0]);
    assert_eq!(show(&scenario), ["new Create", "1 Field", "new Field"]);
    assert_eq!(scenario.teams.len(), 1);
    let left = serde_json::to_string(&scenario).unwrap();
    assert!(!left.contains(&epic.to_string()) && !left.contains(&story.to_string()));
    scenario.remove(&[]);
    assert_eq!(scenario.steps.len(), 3);

    // Made below another one, and moved to the epic that goes.
    let mut scenario = Scenario::default();
    scenario.add(create(epic, "Epic", None)).unwrap();
    scenario.add(create(story, "Story", Some(9))).unwrap();
    scenario
        .add(step(story, put_under(Some(9), Some(epic))))
        .unwrap();
    scenario.remove(&[0]);
    assert_eq!(show(&scenario), ["new Create"]);
    assert_eq!(scenario.steps[0].change.parent(), Some(Some(9)));
}

/// Run with `--release -- --ignored`.
#[test]
#[ignore = "measures time, so it needs a release build"]
fn opens_in_time() {
    let mut site = site(Vec::new());
    let large = Site::large();
    let items: Vec<WorkItem> = large
        .store
        .work_items()
        .unwrap()
        .into_iter()
        .map(|mut it| {
            it.fields = and(it.fields, and(in_space(1), json!({POINTS: 3.0})));
            it
        })
        .collect();
    site.store.save_work_items(&items).unwrap();
    reload(&mut site);
    let mut plan = plan();
    plan.leave_out.done_after = None;
    let steps = (1..=500).map(|at| step(at * 20 - 1, due(None, Some("02-25"))));
    plan.scenarios[0].steps = steps.collect();
    let took = best_of_ten(|| assert_eq!(opened(&plan, &site).items.len(), 10_000));
    println!("opened in {took:?}");
    // Someone saved a lot, and Jira refused all of it.
    for at in 1..=300 {
        let change = due(None, Some("02-26"));
        site.store.add_edit(at * 20 - 1, change, now()).unwrap();
    }
    let refused = r#"UPDATE edit SET state = '{"Refused":{"reason":"no"}}'"#;
    site.store.db.execute(refused, []).unwrap();
    reload(&mut site);
    let refused = best_of_ten(|| assert_eq!(opened(&plan, &site).items.len(), 10_000));
    println!("opened in {refused:?} with refused edits");
    let review = best_of_ten(|| drop(review(plan.scenario(), &site.store).unwrap()));
    println!("reviewed in {review:?}");
    assert!(took.as_millis() < 100, "{took:?}");
    // The app does both each time it reads a plan.
    let both = refused + review;
    assert!(both.as_millis() < 150, "{both:?}");
}
