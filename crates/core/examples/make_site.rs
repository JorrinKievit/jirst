//! Fills a folder with a made-up local copy, to measure Jirst with a lot of work items:
//! 10,000 work items, 40 spaces and 200 boards. Board 1 finds all of them, and the others those of
//! one space. Open it with the same `JIRST_DIR`.
//!
//! JIRST_DIR=/some/empty/folder cargo run -p jirst-core --example make_site

use std::{env, error::Error, path::PathBuf};

use chrono::{DateTime, Duration, Utc};
use jirst_core::{
    board::{Backlog, BoardKind, BoardSettings, Column, LimitCounts},
    model::{Account, Credentials, RefKind, Reference, Token, WorkItem},
    session::{self, Keychain},
    site::SiteUrl,
    store::Store,
};
use serde_json::{Value, json};

const SPACES: u64 = 40;
const BOARDS: u64 = 200;
const WORK_ITEMS: u64 = 10_000;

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
const FIELDS: [(&str, &str, &str); 14] = [
    ("summary", "summary", "string"),
    ("project", "project", "project"),
    ("status", "status", "status"),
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
];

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

/// The same work item every time, except that the times count back from now.
fn work_item(id: u64, now: DateTime<Utc>) -> WorkItem {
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
    let created = updated - Duration::days((mix % 200) as i64);
    let time = |time: DateTime<Utc>| time.format("%Y-%m-%dT%H:%M:%S%.3f+0000").to_string();
    let at = (mix % 5) as usize;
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
    if id <= 10 {
        add_a_lot(&mut fields, id, now);
    }
    if at == STATUSES.len() - 1 {
        fields["resolution"] = json!({"id": "1", "name": "Done"});
        fields["resolutiondate"] = json!(time(updated));
    }
    WorkItem {
        id,
        key: format!("{space_key}-{id}"),
        space_key,
        updated,
        fields,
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
    let time = |time: DateTime<Utc>| time.format("%Y-%m-%dT%H:%M:%S%.3f+0000").to_string();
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
fn board_settings(id: u64) -> BoardSettings {
    let columns = STATUSES
        .iter()
        .zip(1u32..)
        .map(|((status, ..), at)| Column {
            name: match at {
                1 => name("To do", id),
                _ => status.to_string(),
            },
            statuses: vec![at.to_string()],
            min: (at == 4).then_some(900),
            max: (at == 2).then_some(4),
        });
    BoardSettings {
        id: id.to_string(),
        kind: BoardKind::Kanban,
        filter: Some(match id {
            1 => "ORDER BY Rank ASC".into(),
            _ => format!("project = S{} ORDER BY Rank ASC", id % (SPACES - 1) + 1),
        }),
        sub_filter: None,
        columns: columns.collect(),
        limits: LimitCounts::All,
        custom_filters: Vec::new(),
        active_sprints: Vec::new(),
        backlog: Backlog::Statuses(Vec::new()),
        rank_field: "customfield_10019".into(),
        estimate: None,
    }
}

fn name(kind: &str, id: u64) -> String {
    let hard = HARD_NAMES.get(id as usize - 1);
    hard.map_or_else(|| format!("{kind} {id}"), |name| name.to_string())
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
        account_id: "made-up".into(),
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

    let everything = json!({"id": "1", "name": "Everything", "jql": "ORDER BY Rank ASC"});
    let fields = FIELDS.map(|(id, name, kind)| {
        let custom = match name {
            "Rank" => "com.pyxis.greenhopper.jira:gh-lexo-rank",
            _ => "",
        };
        json!({"id": id, "name": name, "clauseNames": [name],
            "schema": {"type": kind, "custom": custom}})
    });
    let lists: [(RefKind, Vec<Value>); 5] = [
        (RefKind::Filter, vec![everything]),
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
        store.save_board(&board_settings(id), &[])?;
    }
    // What sync writes down after the first copy. Without it every board says it's incomplete.
    store.set_setting("sync.first_copy_done", "yes")?;

    let now = Utc::now();
    let items = (1..=WORK_ITEMS).map(|id| work_item(id, now));
    store.save_work_items(&items.collect::<Vec<_>>())?;
    println!("{WORK_ITEMS} work items, {SPACES} spaces and {BOARDS} boards are ready");
    Ok(())
}
