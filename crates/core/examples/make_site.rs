//! Fills a folder with a made-up local copy, to measure Jirst with a lot of work items:
//! 10,000 work items with their history, 40 spaces, 200 boards and 2,000 filters. Boards 1 and 2 find all of them,
//! and the others those of one space. Board 1 has 20 closed sprints and an active one. Open it with
//! the same `JIRST_DIR`.
//!
//! Epics and most of their children have a start and due date. So have the sprints, three
//! of which are still to come, and four versions. 300 pairs of work items have a "blocks" link,
//! and the work of the plan below has chains of them. There are 60 notices of
//! every kind over the last two weeks. About 50 work items are for the page "For you": they are
//! assigned to you, and others wrote on them or mention you.
//!
//! The plan "Made-up plan" has the first and fifth space, each with a team. One goes by the sprints
//! of board 1 and the other by those of board 4.
//!
//! The first two spaces have estimates and logged time.
//!
//! Dashboard 1 has twelve gadgets, 2 has every kind, and 3 has what can go wrong.
//!
//! JIRST_DIR=/some/empty/folder cargo run -p jirst-core --example make_site

use std::{collections::BTreeMap, env, error::Error, path::PathBuf, sync::Arc};

use chrono::{DateTime, Duration, Utc};
use jirst_core::{
    board::{Backlog, BoardKind, BoardSettings, Column, LimitCounts, Sprint},
    dashboards::{GadgetKind, KINDS, RawGadget, Setup, Text, stored_setup},
    edits::Person,
    log::{Entry, Fetched, Logged},
    model::{Account, Credentials, RefKind, Reference, Token, WorkItem},
    notices::{Notice, NoticeKind},
    plan::{Plan, PlanTeam, Source, Style},
    reports,
    session::{self, Keychain},
    site::SiteUrl,
    store::{Store, Viewed},
};
use serde_json::{Value, json};

const SPACES: u64 = 40;
const BOARDS: u64 = 200;
const WORK_ITEMS: u64 = 10_000;
const FILTERS: u64 = 2_000;
const LINKS: u64 = 300;
const VERSIONS: u64 = 4;

const AGENTS: [(&str, &str); 2] = [
    ("made-up-agent-0", "Robin"),
    ("made-up-agent-1", "Release notes and changelog writer"),
];
const START: &str = "customfield_10015";
/// The account that is signed in.
const ME: &str = "made-up";

/// Names that real sites have and that break layouts. The first spaces and boards get them.
const HARD_NAMES: [&str; 6] = [
    "Northwind Industries Holdings: Customer Onboarding and Implementation (Europe, Middle East and Africa)",
    "Q",
    "Поддержка клиентов",
    "顧客サポートと導入支援チームのボード",
    "Donaudampfschifffahrtsgesellschaftskapitän",
    "🚀 Growth & <b>Launch</b>",
];

/// Name, category id, category key and category name.
const STATUSES: [(&str, u64, &str, &str); 5] = [
    ("To Do", 2, "new", "To Do"),
    ("In Progress", 4, "indeterminate", "In Progress"),
    ("In Review", 4, "indeterminate", "In Progress"),
    ("Ready for release", 4, "indeterminate", "In Progress"),
    ("Done", 3, "done", "Done"),
];
/// Name and level: 1 for epics, -1 for sub-tasks.
const WORK_TYPES: [(&str, i64); 5] = [
    ("Epic", 1),
    ("Story", 0),
    ("Task", 0),
    ("Bug", 0),
    ("Sub-task", -1),
];
const PRIORITIES: [&str; 5] = ["Highest", "High", "Medium", "Low", "Lowest"];
const PEOPLE: [&str; 12] = [
    "Aleksandra Wiśniewska-Kowalczyk van den Heuvel",
    "Kim",
    "Sam Sample",
    "山田 太郎",
    "Олена Шевченко",
    "Noor de Boer",
    "Priya Raman",
    "Jean-Luc Moreau",
    "Fatima Zahra",
    "Bo Li",
    "Mats Öberg",
    "Chidi Okafor",
];
const LABELS: [&str; 6] = [
    "customer",
    "design",
    "技術的負債",
    "release-blocker",
    "Q1",
    "tiny",
];
/// Id, name in JQL and type of the fields that the work items have.
const FIELDS: [(&str, &str, &str); 21] = [
    ("summary", "summary", "string"),
    ("project", "project", "project"),
    ("status", "status", "status"),
    ("statusCategory", "statusCategory", "statusCategory"),
    ("issuetype", "issuetype", "issuetype"),
    ("priority", "priority", "priority"),
    ("assignee", "assignee", "user"),
    ("labels", "labels", "array"),
    ("parent", "parent", "issuelink"),
    ("created", "created", "datetime"),
    ("updated", "updated", "datetime"),
    ("duedate", "due", "date"),
    ("resolution", "resolution", "resolution"),
    ("resolutiondate", "resolved", "datetime"),
    ("customfield_10019", "Rank", "any"),
    (SPRINT, "Sprint", "array"),
    (POINTS, "Story Points", "number"),
    ("fixVersions", "fixVersion", "array"),
    (START, "Start date", "date"),
    (TEAM, "Team", "team"),
    (SESSIONS, "Agent sessions", "array"),
];
const SPRINT: &str = "customfield_10020";
const POINTS: &str = "customfield_10041";
const TEAM: &str = "customfield_10001";
const SESSIONS: &str = "customfield_10300";
/// The id and name of each team, its space and the board with its sprints.
const TEAMS: [(&str, &str, u64, u64); 2] = [
    // This one first, because board 1 finds the work of both.
    ("made-up-team-2", "顧客サポートと導入支援チーム", 5, 4),
    ("made-up-team-1", "Harbour", 1, 1),
];
/// The fields of [`history`], and the others that sync asks for.
const LOGGED: [&str; 9] = [
    "status",
    "resolution",
    "timeoriginalestimate",
    "timeestimate",
    "timespent",
    "fixVersions",
    "child",
    SPRINT,
    POINTS,
];
/// The last one is active, and they are all of board 1.
const SPRINTS: u64 = 21;
/// After those. No work item is in them yet.
const FUTURE_SPRINTS: u64 = 3;
const SPRINT_DAYS: i64 = 10;
/// Board 4 has these: an active one and the ones after it. No work item is in them yet.
const SECOND_SPRINTS: std::ops::RangeInclusive<u64> = 31..=34;

fn status(at: usize) -> Value {
    let (name, category, key, category_name) = STATUSES[at];
    json!({"id": (at + 1).to_string(), "name": name, "untranslatedName": name,
        "statusCategory": {"id": category, "key": key, "name": category_name}})
}

fn work_type(at: usize) -> Value {
    let (name, level) = WORK_TYPES[at];
    json!({"id": (at + 1).to_string(), "name": name, "untranslatedName": name,
        "hierarchyLevel": level, "subtask": level < 0})
}

fn priority(at: usize) -> Value {
    json!({"id": (at + 1).to_string(), "name": PRIORITIES[at]})
}

fn time(time: DateTime<Utc>) -> String {
    time.format("%Y-%m-%dT%H:%M:%S%.3f+0000").to_string()
}

fn day(time: DateTime<Utc>) -> String {
    time.format("%Y-%m-%d").to_string()
}

/// When a sprint starts. The active one is halfway.
fn sprint_start(id: u64, now: DateTime<Utc>) -> DateTime<Utc> {
    now - Duration::days((SPRINTS as i64 - id as i64) * SPRINT_DAYS + SPRINT_DAYS / 2)
}

fn sprint(id: u64, now: DateTime<Utc>) -> Value {
    if SECOND_SPRINTS.contains(&id) {
        // As the ones of board 1 from the active one.
        let first = *SECOND_SPRINTS.start();
        let mut json = sprint(SPRINTS + id - first, now);
        json["id"] = json!(id);
        json["name"] = json!(format!("Second {}", id - first + 1));
        json["boardId"] = json!(4);
        json["originBoardId"] = json!(4);
        return json;
    }
    let start = sprint_start(id, now);
    let end = start + Duration::days(SPRINT_DAYS);
    let mut json = json!({"id": id, "name": format!("Sprint {id}"), "boardId": 1,
        "originBoardId": 1, "state": "active", "startDate": start.to_rfc3339(),
        "endDate": end.to_rfc3339()});
    if id > SPRINTS {
        json["state"] = json!("future");
    }
    if id < SPRINTS {
        json["state"] = json!("closed");
        json["completeDate"] = json!(end.to_rfc3339());
    }
    json
}

/// 5 to 15 changes that end in this status: work that goes into sprints and out of them, is done,
/// reopened and estimated again. Also gives its sprints and points of now.
fn history(
    id: u64,
    (created, updated): (DateTime<Utc>, DateTime<Utc>),
    status: usize,
    now: DateTime<Utc>,
) -> (Vec<Entry>, Vec<u64>, u64) {
    let mix = id * 7919 % 10_007;
    let count = 5 + mix % 11;
    let (mut sprints, mut points, mut was): (Vec<u64>, u64, usize) = (Vec::new(), 0, 0);
    let mut entries = Vec::new();
    for n in 0..count {
        let at = created + (updated - created) / count as i32 * (n as i32 + 1);
        let person = ((mix + n) % 5) as usize;
        let mut add = |field: Logged, from: Option<String>, to: Option<String>| {
            entries.push(Entry {
                id: id * 100 + n,
                at,
                by: Some(Arc::new(Person {
                    id: format!("made-up-{person}"),
                    name: PEOPLE[person].into(),
                    email: None,
                })),
                field,
                from,
                to,
            });
        };
        let list = |sprints: &[u64]| {
            let all: Vec<String> = sprints.iter().map(u64::to_string).collect();
            (!all.is_empty()).then(|| all.join(", "))
        };
        let number = |points: u64| (points > 0).then(|| points.to_string());
        match n % 5 {
            _ if n == count - 1 || matches!(n % 5, 2 | 3) => {
                // Halfway it is done, and then reopened.
                let to = match n {
                    _ if n == count - 1 => status,
                    3 => STATUSES.len() - 1,
                    _ => 1 + (mix + n) as usize % 3,
                };
                if to != was {
                    let id = |at: usize| Some((at + 1).to_string());
                    let done = |at: usize| (at == STATUSES.len() - 1).then(|| "1".to_string());
                    add(Logged::Status, id(was), id(to));
                    if done(was) != done(to) {
                        add(Logged::Resolution, done(was), done(to));
                    }
                    was = to;
                }
            }
            0 | 4 => {
                let before = list(&sprints);
                let is_closed = |id: &u64| at > sprint_start(id + 1, now);
                let was_open = sprints.last().is_some_and(|id| !is_closed(id));
                sprints.retain(is_closed);
                // One in three goes back to the backlog.
                if !(was_open && (mix + n).is_multiple_of(3)) {
                    let running = (1..=SPRINTS).find(|id| !is_closed(id));
                    let next = running.unwrap_or(SPRINTS) + (mix + n) % 2;
                    sprints.push(next.min(SPRINTS));
                    sprints.dedup();
                }
                let after = list(&sprints);
                if before != after {
                    add(Logged::Sprint, before, after);
                }
            }
            _ => {
                let more = [1, 2, 3, 5, 8, 13][(mix + n) as usize % 6];
                if more != points {
                    let field = Logged::Estimate(POINTS.into());
                    add(field, number(points), number(more));
                    points = more;
                }
            }
        }
    }
    (entries, sprints, points)
}

/// The first is out already. They all belong to the first space.
fn version(id: u64, now: DateTime<Utc>) -> Value {
    let release = now + Duration::days(id as i64 * 30 - 45);
    json!({"id": id.to_string(), "name": format!("1.{id}"), "projectId": 1, "archived": false,
        "released": id == 1, "startDate": day(release - Duration::days(30)),
        "releaseDate": day(release)})
}

/// The same work item every time, except that the times count back from now.
fn work_item(id: u64, now: DateTime<Utc>) -> (WorkItem, Vec<Entry>) {
    // Each space gets its work items in groups of 10: an epic, 4 children of it, a sub-task
    // of the last child, and 4 without a parent.
    let (space, row) = ((id - 1) % SPACES + 1, (id - 1) / SPACES);
    let (parent, kind) = match row % 10 {
        0 => (None, 0),
        n @ 1..=4 => (Some(id - n * SPACES), 1 + (id % 3) as usize),
        5 => (Some(id - SPACES), 4),
        _ => (None, 1 + (id % 3) as usize),
    };
    let space_key = format!("S{space}");
    // Jumps around, so neighbours differ.
    let mix = id * 7919 % 10_007;
    let updated = now - Duration::minutes(id as i64 * 9);
    let created = updated - Duration::days(20 + (mix % 180) as i64);
    let at = (mix % 5) as usize;
    let (entries, sprints, points) = history(id, (created, updated), at, now);
    let text = format!("Made-up text of work item {id}. ").repeat(40);
    let mut fields = json!({
        "summary": format!("Made-up work item {id}"),
        "project": {"id": space.to_string(), "key": space_key, "name": name("Space", space)},
        "status": status(at),
        "issuetype": work_type(kind),
        "priority": priority((mix / 5 % 5) as usize),
        "labels": LABELS.iter().cycle().skip(at).take((mix % 4) as usize).collect::<Vec<_>>(),
        "customfield_10019": format!("0|i{mix:05}:"),
        "created": time(created),
        "updated": time(updated),
        "description": {"type": "doc", "version": 1, "content": [
            {"type": "paragraph", "content": [{"type": "text", "text": text}]}
        ]},
    });
    // One in 10 has no team.
    let team = TEAMS.iter().find(|(.., its, _)| *its == space);
    if let Some((id, name, ..)) = team.filter(|_| !mix.is_multiple_of(10)) {
        fields[TEAM] = json!({"id": id, "name": name});
    }
    // One in 13 has no assignee.
    let person = (mix % 13) as usize;
    if let Some(name) = PEOPLE.get(person) {
        fields["assignee"] = json!({"accountId": format!("made-up-{person}"), "displayName": name});
    }
    if let Some(parent) = parent {
        let key = format!("{space_key}-{parent}");
        fields["parent"] = json!({"id": parent.to_string(), "key": key});
    }
    if mix.is_multiple_of(3) {
        let due = now + Duration::days((mix % 60) as i64 - 30);
        fields["duedate"] = json!(due.format("%Y-%m-%d").to_string());
    }
    if !sprints.is_empty() {
        let sprints = sprints.iter().map(|id| sprint(*id, now));
        fields[SPRINT] = json!(sprints.collect::<Vec<_>>());
    }
    if points > 0 {
        fields[POINTS] = json!(points);
    }
    // Of three children in a row, two have both dates and one has none, unless it's due anyway.
    if kind == 0 || (parent.is_some() && !id.is_multiple_of(3)) {
        let start = now + Duration::days((mix % 90) as i64 - 45);
        let length = if kind == 0 { 42 } else { 3 + (mix % 9) as i64 };
        fields[START] = json!(day(start));
        fields["duedate"] = json!(day(start + Duration::days(length)));
    }
    // The first two spaces estimate and log time.
    if space <= 2 && !id.is_multiple_of(4) {
        let hours = 1 + mix % 24;
        let logged = mix / 3 % (hours + 4);
        fields["timeoriginalestimate"] = json!(hours * 3600);
        fields["timeestimate"] = json!(hours.saturating_sub(logged) * 3600);
        fields["timespent"] = json!(logged * 3600);
    }
    if space == 1 && mix.is_multiple_of(2) {
        fields["fixVersions"] = json!([version(mix / 2 % VERSIONS + 1, now)]);
    }
    // Both ends have the link, as in Jira. The first ten get others below.
    let blocks = |end: &str, link: u64, other: u64| {
        let key = format!("S{}-{other}", (other - 1) % SPACES + 1);
        json!([{"id": link.to_string(), end: {"id": other.to_string(), "key": key, "fields": {}},
            "type": {"id": "1", "name": "Blocks", "inward": "is blocked by", "outward": "blocks"}}])
    };
    // Between two neighbours in the same space.
    match id.checked_sub(11).map(|at| (at / SPACES, at % SPACES)) {
        Some((row, at)) if row / 2 * SPACES + at < LINKS => {
            let link = row / 2 * SPACES + at + 1;
            fields["issuelinks"] = match row % 2 {
                0 => blocks("outwardIssue", link, id + SPACES),
                _ => blocks("inwardIssue", link, id - SPACES),
            };
        }
        _ => {}
    }
    // In the spaces of the plan each one blocks the next, in chains of five.
    let row = id / SPACES;
    if [1, 5].contains(&space) && row > 0 {
        let link = 10_000 + id;
        let mut all = Vec::new();
        if row % 5 != 4 && id + SPACES <= WORK_ITEMS {
            all.extend(
                blocks("outwardIssue", link, id + SPACES)
                    .as_array()
                    .cloned(),
            );
        }
        if row > 1 && !row.is_multiple_of(5) {
            all.extend(
                blocks("inwardIssue", link - SPACES, id - SPACES)
                    .as_array()
                    .cloned(),
            );
        }
        fields["issuelinks"] = all.into_iter().flatten().collect();
    }
    if id <= 10 {
        add_a_lot(&mut fields, id, now);
    } else if id.is_multiple_of(37) && id < 2_000 {
        ask_me(&mut fields, id, now);
    }
    if id.is_multiple_of(7) && id < 3_000 {
        add_agents(&mut fields, id, now);
    }
    if at == STATUSES.len() - 1 {
        fields["resolution"] = json!({"id": "1", "name": "Done"});
        fields["resolutiondate"] = json!(time(updated));
    }
    let item = WorkItem {
        id,
        key: format!("{space_key}-{id}"),
        space_key,
        updated,
        fields,
    };
    (item, entries)
}

/// Someone wrote on it. Two in three are assigned to the one who is signed in, and one in three
/// mentions them.
fn ask_me(fields: &mut Value, id: u64, now: DateTime<Utc>) {
    let me = json!({"accountId": ME, "displayName": PEOPLE[0]});
    let at = id / 37;
    let who = (at % 11 + 1) as usize;
    let by = json!({"accountId": format!("made-up-{who}"), "displayName": PEOPLE[who]});
    let words = match at % 4 {
        0 => "Done.".to_string(),
        1 => "Can you have a look at this before Friday? The customer asked again. ".repeat(4),
        2 => "このレイアウトで問題ないか確認をお願いします。".into(),
        _ => "The numbers in the second tab don't add up. Which one is right?".into(),
    };
    let mut content = vec![json!({"type": "text", "text": words + " "})];
    if at.is_multiple_of(3) {
        content.push(json!({"type": "mention", "attrs": {"id": ME, "text": "@Aleksandra"}}));
    } else {
        fields["assignee"] = me.clone();
    }
    let body = json!({"type": "doc", "version": 1,
        "content": [{"type": "paragraph", "content": content}]});
    let said = time(now - Duration::minutes((at * at * 11) as i64));
    fields["comment"] = json!({"comments": [{"id": (id * 1000).to_string(), "author": by,
        "updateAuthor": by, "created": said, "updated": said, "body": body}]});
    if at.is_multiple_of(2) {
        fields["creator"] = me;
    }
}

/// Agents that work, wait, failed or finished on it, and one in three is assigned to one.
fn add_agents(fields: &mut Value, id: u64, now: DateTime<Utc>) {
    let at = id / 7;
    let session = |nth: u64| {
        let state = ["WORKING", "INPUT_REQUIRED", "FAILED", "COMPLETED"][((at + nth) % 4) as usize];
        let start = [
            "ISSUE_ASSIGNMENT",
            "ISSUE_WORKFLOW_ASSIGNMENT",
            "ISSUE_COMMENT_MENTION",
        ][(nth % 3) as usize];
        let changed = now - Duration::minutes((1 + at % 50 + nth * 700) as i64);
        json!({"sessionId": format!("made-up-{id}-{nth}"), "state": state, "invocationType": start,
            "agentAccountId": format!("made-up-agent-{}", (at + nth) % 2),
            "authorAccountId": if at.is_multiple_of(3) { "made-up-2" } else { ME },
            "startTime": time(changed - Duration::minutes(4)), "lastStateChangeAt": time(changed)})
    };
    fields[SESSIONS] = (0..=at % 5).map(session).collect();
    if at.is_multiple_of(3) {
        let (id, name) = AGENTS[(at % 2) as usize];
        fields["assignee"] = json!({"accountId": id, "displayName": name});
    }
}

/// For the first work items: a long description, 300 comments, attachments and links. None of the
/// files exist.
fn add_a_lot(fields: &mut Value, id: u64, now: DateTime<Utc>) {
    let text =
        |text: String| json!({"type": "paragraph", "content": [{"type": "text", "text": text}]});
    let parts = (1..=60).flat_map(|part| {
        let title = json!([{"type": "text", "text": format!("Part {part}")}]);
        let heading = json!({"type": "heading", "attrs": {"level": 2}, "content": title});
        [
            heading,
            text(format!("What part {part} of work item {id} says. ").repeat(12)),
        ]
    });
    fields["description"] =
        json!({"type": "doc", "version": 1, "content": parts.collect::<Vec<_>>()});
    let comments = (0..300).map(|at| {
        let person = at % PEOPLE.len();
        let created = time(now - Duration::hours(300 - at as i64));
        let body = text(format!("Comment {at} about work item {id}. ").repeat(1 + at % 9));
        json!({"id": (id * 1000 + at as u64).to_string(),
            "author": {"accountId": format!("made-up-{person}"), "displayName": PEOPLE[person]},
            "created": created, "updated": created,
            "body": {"type": "doc", "version": 1, "content": [body]}})
    });
    fields["comment"] = json!({"comments": comments.collect::<Vec<_>>()});
    let names = [
        "Offer.pdf",
        "Photo of the harbour.png",
        "setup.exe",
        "名前.docx",
    ];
    let files = (0..30u64).map(|at| {
        json!({"id": (id * 100 + at).to_string(), "filename": names[at as usize % names.len()],
            "mimeType": "application/octet-stream", "size": 1_000 * (at + 1).pow(3),
            "created": time(now - Duration::days(at as i64))})
    });
    fields["attachment"] = json!(files.collect::<Vec<_>>());
    let blocks = json!({"inward": "is blocked by", "outward": "blocks"});
    let links = (1..=6).map(|at| {
        let other = id + at;
        let key = format!("S{}-{other}", (other - 1) % SPACES + 1);
        let end = if at % 2 == 0 {
            "inwardIssue"
        } else {
            "outwardIssue"
        };
        json!({"type": blocks, end: {"id": other.to_string(), "key": key, "fields": {}}})
    });
    fields["issuelinks"] = json!(links.collect::<Vec<_>>());
}

/// A column per status. The first has one of the hard names, and some are over their limit.
fn board_settings(id: u64, now: DateTime<Utc>) -> BoardSettings {
    let columns = STATUSES
        .iter()
        .zip(1u32..)
        // Board 2 has a kanban backlog with the first status, so no column for it.
        .skip(usize::from(id == 2))
        .map(|((status, ..), at)| Column {
            name: match at {
                1 => name("To do", id),
                _ => status.to_string(),
            },
            statuses: vec![at.to_string()],
            min: (at == 4).then_some(900),
            max: (at == 2).then_some(4),
        });
    let active = match id {
        1 => Some((SPRINTS, format!("Sprint {SPRINTS}"))),
        4 => Some((*SECOND_SPRINTS.start(), "Second 1".into())),
        _ => None,
    };
    let sprint = |(sprint, name)| Sprint {
        id: sprint,
        name,
        goal: None,
        start: Some(sprint_start(SPRINTS, now)),
        end: Some(sprint_start(SPRINTS + 1, now)),
        active: true,
        board: id,
        completed: None,
    };
    BoardSettings {
        id: id.to_string(),
        kind: match id {
            1 | 4 => BoardKind::Scrum,
            _ => BoardKind::Kanban,
        },
        filter: Some(match id {
            1 | 2 => "ORDER BY Rank ASC".into(),
            _ => format!("project = S{} ORDER BY Rank ASC", id % (SPACES - 1) + 1),
        }),
        filter_id: None,
        sub_filter: None,
        columns: columns.collect(),
        limits: LimitCounts::All,
        custom_filters: Vec::new(),
        sprints: active.map(sprint).into_iter().collect(),
        backlog: match id {
            1 | 4 => Backlog::None,
            2 => Backlog::Statuses(vec!["1".into()]),
            _ => Backlog::Statuses(Vec::new()),
        },
        rank_field: "customfield_10019".into(),
        estimate: (id == 1 || id == 4).then(|| POINTS.into()),
    }
}

fn name(kind: &str, id: u64) -> String {
    let hard = HARD_NAMES.get(id as usize - 1);
    hard.map_or_else(|| format!("{kind} {id}"), |name| name.to_string())
}

/// Of two spaces, with a team for each.
fn plan() -> Plan {
    let team = |(id, name, _, board): (&str, &str, u64, u64)| PlanTeam {
        id: id.into(),
        name: name.into(),
        people: (0..4)
            .map(|at| Person {
                id: format!("made-up-{at}"),
                name: PEOPLE[at].into(),
                email: None,
            })
            .collect(),
        style: Style::Sprints,
        source: Some(Source::Board(board.to_string())),
        weeks: 2,
        capacity: 30.0,
        other: BTreeMap::new(),
    };
    Plan {
        name: "Made-up plan".into(),
        sources: TEAMS
            .iter()
            .map(|(.., space, _)| Source::Space(space.to_string()))
            .collect(),
        teams: TEAMS.map(team).into(),
        ..Plan::default()
    }
}

/// Of every kind, by several people, over two weeks. The newer half isn't read yet.
fn notices(now: DateTime<Utc>) -> Vec<Notice> {
    let text = "Can you have a look at this before Friday? The customer asked again. ";
    let one = |at: u64| {
        let comment = (at * 1000).to_string();
        let (kind, words, direct) = match at % 8 {
            0 => (NoticeKind::Assigned, "assigned this to you".into(), true),
            1 => {
                let comment = Some(comment);
                (NoticeKind::Mentioned { comment }, text.repeat(3), true)
            }
            2 => (NoticeKind::Commented { comment }, text.into(), true),
            3 => (
                NoticeKind::Status,
                "changed the status to Done".into(),
                false,
            ),
            4 => {
                let words = "changed priority to High and due date to 3 Jan";
                (NoticeKind::Changed, words.into(), false)
            }
            5 => (NoticeKind::Attached, "attached Offer.pdf".into(), false),
            6 if at % 16 == 6 => {
                let session = format!("made-up-{at}");
                let words = if at == 6 { "finished" } else { "needs input" };
                (NoticeKind::Agent { session }, words.into(), true)
            }
            6 => (NoticeKind::Unassigned, "assigned this to Kim".into(), false),
            _ => {
                let words = "You were mentioned in the description";
                (NoticeKind::Mentioned { comment: None }, words.into(), true)
            }
        };
        let person = (at % 5) as usize;
        let by = Person {
            id: format!("made-up-{person}"),
            name: PEOPLE[person].into(),
            email: None,
        };
        Notice {
            id: format!("made-up:{at}"),
            // Some work items have several.
            item: at * at % 23 + 1,
            by: (kind != NoticeKind::Mentioned { comment: None }).then_some(by),
            kind,
            at: now - Duration::minutes(5 + at as i64 * 335),
            words,
            direct,
            read: at >= 30,
        }
    };
    (0..60).map(one).collect()
}

/// A setup that is enough for every kind, about this filter.
fn setup_for(kind: &GadgetKind, filter: &str) -> Setup {
    Setup {
        source: Some(reports::Source::Filter(filter.into())),
        board: Some("1".into()),
        spaces: vec!["1".into()],
        field: (kind.id != "labels-gadget").then(|| "status".into()),
        second_field: Some("priority".into()),
        text: Some(Text::Html(
            "<h2>Welcome</h2><p>This dashboard is <b>made up</b>.</p>".into(),
        )),
        ..Setup::default()
    }
}

/// In two columns, from left to right.
fn gadget(id: u64, address: &str, title: &str, setup: Option<&Setup>) -> RawGadget {
    let at = id % 100;
    let colours = [
        "blue", "red", "yellow", "green", "cyan", "purple", "gray", "white",
    ];
    RawGadget {
        json: json!({"id": id, "uri": format!("rest/gadgets/1.0/g/{address}/gadgets/x.xml"),
            "title": title, "color": colours[at as usize % 8],
            "position": {"row": at / 2, "column": at % 2}}),
        ours: setup.map(|setup| stored_setup(setup, None)),
        jiras: None,
        failed: false,
    }
}

fn add_dashboards(store: &mut Store) -> Result<(), Box<dyn Error>> {
    let names = ["Team", "Every gadget", "What can go wrong"];
    let all = names.iter().zip(1..).map(|(name, id)| {
        let me = json!({"accountId": "made-up", "displayName": "Aleksandra"});
        let json = json!({"id": id.to_string(), "name": name, "description": "", "owner": me,
            "isFavourite": id == 1, "isWritable": true, "systemDashboard": false,
            "self": format!("https://jirst-made-up-site.atlassian.net/rest/api/3/dashboard/{id}"),
            "view": format!("/jira/dashboards/{id}"), "editPermissions": [],
            "sharePermissions": [{"type": "loggedin"}]});
        Reference {
            kind: RefKind::Dashboard,
            id: id.to_string(),
            name: name.to_string(),
            json,
        }
    });
    store.replace_references(RefKind::Dashboard, &all.collect::<Vec<_>>())?;
    let every = |dashboard: u64, kinds: &[&GadgetKind]| {
        let each = kinds.iter().zip(dashboard * 100..).map(|(kind, id)| {
            let address = format!("{}:{}", kind.plugin, kind.id);
            gadget(id, &address, kind.name, Some(&setup_for(kind, "1")))
        });
        each.collect::<Vec<_>>()
    };
    let twelve = [
        "assigned-to-me-gadget",
        "pie-chart-gadget",
        "filter-results-gadget",
        "created-vs-resolved-issues-chart-gadget",
        "greenhopper-gadget-sprint-health",
        "greenhopper-gadget-sprint-burndown",
        "two-dimensional-stats-gadget",
        "stats-gadget",
        "activitystream-gadget",
        "issuescalendar-gadget",
        "introduction-dashboard-item",
        "bubble-chart-dashboard-item",
    ];
    let twelve = twelve.map(|id| KINDS.iter().find(|kind| kind.id == id));
    let twelve: Vec<_> = twelve.into_iter().flatten().collect();
    store.save_gadgets("1", &every(1, &twelve))?;
    store.save_gadgets("2", &every(2, &KINDS.iter().collect::<Vec<_>>()))?;
    let pie = KINDS.iter().find(|kind| kind.id == "pie-chart-gadget");
    let pie = pie.ok_or("no pie chart")?;
    let address = format!("{}:{}", pie.plugin, pie.id);
    let wrong = [
        gadget(
            300,
            "com.example.addon:roadmap",
            "Roadmap of an add-on",
            None,
        ),
        gadget(301, &address, "Not set up", None),
        gadget(302, &address, "Not shared", Some(&setup_for(pie, "999"))),
    ];
    store.save_gadgets("3", &wrong)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    // Asked for by name, so this never touches the folder of a real sign-in.
    let dir = PathBuf::from(env::var_os("JIRST_DIR").ok_or("set JIRST_DIR to an empty folder")?);
    if dir.join("session.json").exists() {
        return Err("this folder already holds a sign-in".into());
    }
    let credentials = Credentials {
        site: SiteUrl::parse("jirst-made-up-site")?,
        email: "sam@example.com".into(),
        token: Token::new("made-up"),
    };
    let account = Account {
        account_id: ME.into(),
        display_name: "Aleksandra Wiśniewska-Kowalczyk van den Heuvel".into(),
    };
    let session = session::remember(&dir, &Keychain, credentials, account)?;
    let mut store = Store::open(&session.db_path, &session.db_key)?;

    let reference = |kind, id: u64, name: String, json: Value| Reference {
        kind,
        id: id.to_string(),
        name,
        json,
    };
    let spaces = (1..=SPACES).map(|id| {
        let json =
            json!({"id": id.to_string(), "key": format!("S{id}"), "projectTypeKey": "software"});
        reference(RefKind::Space, id, name("Space", id), json)
    });
    store.replace_references(RefKind::Space, &spaces.collect::<Vec<_>>())?;
    let boards = (1..=BOARDS).map(|id| {
        // The last space has no boards, and board 3 opens in the browser.
        let kind = if id == 3 { "business" } else { "software" };
        let location = json!({"projectId": id % (SPACES - 1) + 1, "projectTypeKey": kind});
        let json = json!({"id": id, "type": "kanban", "location": location});
        reference(RefKind::Board, id, name("Board", id), json)
    });
    store.replace_references(RefKind::Board, &boards.collect::<Vec<_>>())?;

    let everything =
        json!({"id": "1", "name": "Everything", "jql": "ORDER BY Rank ASC", "favourite": true});
    let fields = FIELDS.map(|(id, name, kind)| {
        let custom = match name {
            "Rank" => "com.pyxis.greenhopper.jira:gh-lexo-rank",
            "Sprint" => "com.pyxis.greenhopper.jira:gh-sprint",
            "Story Points" => "com.atlassian.jira.plugin.system.customfieldtypes:float",
            "Team" => "com.atlassian.jira.plugin.system.customfieldtypes:atlassian-team",
            "Start date" => "com.atlassian.jira.plugin.system.customfieldtypes:datepicker",
            "Agent sessions" => "com.atlassian.jira.plugins.agents:agent-sessions",
            _ => "",
        };
        json!({"id": id, "name": name, "clauseNames": [name],
            "schema": {"type": kind, "custom": custom}})
    });
    let now = Utc::now();
    let lists: [(RefKind, Vec<Value>); 7] = [
        (
            RefKind::Version,
            (1..=VERSIONS).map(|id| version(id, now)).collect(),
        ),
        (
            RefKind::Filter,
            std::iter::once(everything)
                .chain((2..=FILTERS).map(|id| {
                    json!({"id": id.to_string(), "name": format!("Filter {id}"),
                        "jql": format!("project = S{} ORDER BY Rank ASC", id % SPACES + 1)})
                }))
                .collect(),
        ),
        (
            RefKind::LinkType,
            vec![
                json!({"id": "1", "name": "Blocks", "inward": "is blocked by",
                "outward": "blocks"}),
            ],
        ),
        (RefKind::Field, fields.to_vec()),
        (RefKind::Status, (0..STATUSES.len()).map(status).collect()),
        (
            RefKind::WorkType,
            (0..WORK_TYPES.len()).map(work_type).collect(),
        ),
        (
            RefKind::Priority,
            (0..PRIORITIES.len()).map(priority).collect(),
        ),
    ];
    for (kind, all) in lists {
        let all = all.into_iter().map(|json| Reference {
            kind,
            id: json["id"].as_str().unwrap_or_default().into(),
            name: json["name"].as_str().unwrap_or_default().into(),
            json,
        });
        store.replace_references(kind, &all.collect::<Vec<_>>())?;
    }

    for id in 1..=BOARDS {
        store.save_board(&board_settings(id, now), &[])?;
    }
    let sprint = |id: u64| {
        let json = sprint(id, now);
        reference(RefKind::Sprint, id, format!("Sprint {id}"), json)
    };
    let open = (SPRINTS..=SPRINTS + FUTURE_SPRINTS).chain(SECOND_SPRINTS);
    let open = open.map(sprint);
    store.save_references(&open.collect::<Vec<_>>())?;
    store.save_closed_sprints("1", &(1..SPRINTS).map(sprint).collect::<Vec<_>>())?;
    add_dashboards(&mut store)?;
    // What sync writes down after the first copy. Without it every board says it's incomplete.
    store.set_setting("sync.first_copy_done", "yes")?;

    // The comments that wait for an answer depend on it.
    store.set_setting("me.id", ME)?;
    let agents = AGENTS.map(|(id, name)| (id.to_string(), json!({"name": name, "asked": now})));
    let agents = Value::Object(agents.into_iter().collect());
    store.set_setting(jirst_core::agents::sync::AGENTS, &agents.to_string())?;
    let items = (1..=WORK_ITEMS).map(|id| work_item(id, now));
    let (items, entries): (Vec<_>, Vec<_>) = items.unzip();
    store.save_work_items(&items)?;
    let histories = items.iter().zip(entries);
    let histories: Vec<Fetched> = histories
        .map(|(item, entries)| (item.id, item.updated, entries))
        .collect();
    let changes: usize = histories.iter().map(|(.., entries)| entries.len()).sum();
    store.save_log(&histories, &LOGGED.map(String::from))?;
    for (at, id) in [1, 40, 2, 3, 5].into_iter().enumerate() {
        let ago = Duration::hours(at as i64 * 20);
        store.view(&Viewed::Board(id.to_string()), now - ago)?;
        store.view(&Viewed::Item(id * 37), now - ago)?;
    }
    store.add_plan(&plan())?;
    store.add_notices(&notices(now))?;
    println!(
        "{WORK_ITEMS} work items with {changes} changes, {SPACES} spaces and {BOARDS} boards are ready"
    );
    Ok(())
}
