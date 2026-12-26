//! Made-up work items with a past, for the tests of the reports.

use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::{
    board::{BoardKind, Column, LimitCounts, Sprint},
    facts::time,
    log::{Entry, Fetched},
    model::{RefKind, Reference, WorkItem},
    store::{DbKey, Store, WEEK_START},
};

pub(crate) const TODO: &str = "1";
pub(crate) const DONE: &str = "2";
pub(crate) const CHOICE: &str = "customfield_1";
pub(crate) const PERSON: &str = "customfield_2";
pub(crate) const DATE: &str = "customfield_3";
pub(crate) const SPRINT: &str = "customfield_4";
/// Labels too. The large site has 3,000 different ones.
pub(crate) const TAGS: &str = "customfield_5";
pub(crate) const POINTS: &str = "customfield_6";
pub(crate) const FLAG: &str = "customfield_7";
const SUBTASK: &str = "12";

/// Such as `12-24T10:30`, in 2026 unless it says another year. In UTC.
pub(crate) fn at(text: &str) -> DateTime<Utc> {
    let year = if text.len() > 11 { "" } else { "2026-" };
    let minutes = if text.contains(':') { "" } else { ":00" };
    format!("{year}{text}{minutes}:00Z").parse().unwrap()
}

pub(crate) fn date(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

pub(crate) struct Made {
    pub store: Store,
    pub index: Index,
    pub names: Names,
    pub days: Days,
    pub settings: BoardSettings,
    pub items: Vec<u64>,
    pub past: Past,
    pub now: DateTime<Utc>,
    _dir: TempDir,
}

/// The statuses it went through, such as `1@12-01T09 3@12-02T10`: the first is the one it was
/// created in. It is resolved while it is in "Done".
///
/// Others are `sprint=21,22@12-02T10`, `points=5@`, `left=`, `spent=` and `original=` in hours,
/// `version=72@` and `children=2,3@`. Without a value it is empty from then on, and one from when it
/// was created has no entry.
fn made(id: u64, moves: &str, more: &Value) -> (WorkItem, Vec<Entry>) {
    let mut moves: Vec<(&str, &str, DateTime<Utc>)> = moves
        .split(' ')
        .map(|it| it.split_once('@').unwrap())
        .map(|(what, time)| {
            let (field, value) = what.split_once('=').unwrap_or(("status", what));
            (field, value, at(time))
        })
        .collect();
    let created = moves[0].2;
    moves.sort_by_key(|it| it.2);
    let write = |at: DateTime<Utc>| at.format("%Y-%m-%dT%H:%M:%S%.3f+0000").to_string();
    let is_done = |status: &str| status == DONE;
    let mut entries = Vec::new();
    let mut now: HashMap<&str, &str> = HashMap::new();
    for (&(field, to, at), n) in moves.iter().zip(0..) {
        let from = now.insert(field, to).unwrap_or_default();
        if at == created {
            continue;
        }
        let filled = |text: &str| (!text.is_empty()).then(|| text.to_string());
        let mut add = |field, from, to| {
            entries.push(Entry {
                id: id * 100 + n,
                at,
                by: None,
                field,
                from,
                to,
            });
        };
        let seconds = |hours: &str| {
            let hours: Option<f64> = hours.parse().ok();
            hours.map(|hours| (hours * 3600.).to_string())
        };
        let ids = |list: &str| list.split(',').filter_map(filled).collect::<Vec<_>>();
        match field {
            "status" => {
                add(Logged::Status, filled(from), filled(to));
                if is_done(from) != is_done(to) {
                    let resolution = |status| is_done(status).then(|| "7".to_string());
                    add(Logged::Resolution, resolution(from), resolution(to));
                }
            }
            "sprint" => add(Logged::Sprint, filled(from), filled(to)),
            "points" => add(Logged::Estimate(POINTS.into()), filled(from), filled(to)),
            "left" => add(Logged::TimeLeft, seconds(from), seconds(to)),
            "spent" => add(Logged::TimeSpent, seconds(from), seconds(to)),
            "original" => add(Logged::OriginalTime, seconds(from), seconds(to)),
            "version" | "children" => {
                let field = match field {
                    "version" => Logged::FixVersions,
                    _ => Logged::Child,
                };
                let (from, to) = (ids(from), ids(to));
                for id in from.iter().filter(|id| !to.contains(id)) {
                    add(field.clone(), Some(id.clone()), None);
                }
                for id in to.iter().filter(|id| !from.contains(id)) {
                    add(field.clone(), None, Some(id.clone()));
                }
            }
            other => panic!("{other}"),
        }
    }
    let updated = moves[moves.len() - 1].2;
    let status = now["status"];
    let mut fields = json!({
        "summary": "x", "status": {"id": status, "name": "Old name"},
        "issuetype": {"id": "10", "name": "x"}, "project": {"id": "1", "key": "AB", "name": "AB"},
        "created": write(created), "updated": write(updated),
    });
    if is_done(status) {
        fields["resolution"] = json!({"id": "7", "name": "Fixed"});
        fields["resolutiondate"] = json!(write(updated));
    }
    for (field, value) in now.into_iter().filter(|(_, value)| !value.is_empty()) {
        let number = || value.parse::<f64>().unwrap();
        let named = || value.split(',').map(|id| json!({"id": id, "name": "x"}));
        match field {
            "sprint" => fields[SPRINT] = named().collect(),
            "version" => fields["fixVersions"] = named().collect(),
            "points" => fields[POINTS] = json!(number()),
            "left" => fields["timeestimate"] = json!(number() * 3600.),
            "spent" => fields["timespent"] = json!(number() * 3600.),
            "original" => fields["timeoriginalestimate"] = json!(number() * 3600.),
            _ => {}
        }
    }
    let more = more.as_object().unwrap().clone();
    fields.as_object_mut().unwrap().extend(more);
    let item = WorkItem {
        id,
        key: format!("AB-{id}"),
        space_key: "AB".into(),
        updated: time(fields["updated"].as_str().unwrap()).unwrap(),
        fields,
    };
    (item, entries)
}

/// A child of this epic.
pub(crate) fn child(of: u64) -> Value {
    json!({"parent": {"id": of.to_string(), "key": format!("AB-{of}")}})
}

/// A closed sprint, or an active one without `completed`.
pub(crate) fn a_sprint(id: u64, start: &str, end: &str, completed: Option<&str>) -> Sprint {
    Sprint {
        id,
        name: format!("Sprint {id}"),
        goal: None,
        end: Some(at(end)),
        active: completed.is_none(),
        start: Some(at(start)),
        board: 3,
        completed: completed.map(at),
    }
}

pub(crate) fn subtask(of: u64) -> Value {
    json!({"issuetype": {"id": SUBTASK, "name": "x"},
        "parent": {"id": of.to_string(), "key": format!("AB-{of}")}})
}

impl Made {
    /// Work items 1, 2 and so on. Now is 24 December at noon, and the account is in Amsterdam.
    pub fn new(items: &[(&str, Value)]) -> Made {
        Made::with(items, &[])
    }

    /// The history of the ones in `without` isn't here.
    pub fn with(items: &[(&str, Value)], without: &[u64]) -> Made {
        let dir = tempfile::tempdir().unwrap();
        let key = DbKey::random().unwrap();
        let mut store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
        store.set_setting(WEEK_START, "Mon").unwrap();
        let system = "com.atlassian.jira.plugin.system.customfieldtypes";
        let field = |id: &str, custom: &str| {
            let name = match id.strip_prefix("customfield_") {
                Some(number) => format!("cf[{number}]"),
                None => id.into(),
            };
            json!({"id": id, "name": id, "clauseNames": [name], "schema": {"custom": custom}})
        };
        let status = |id: &str, name: &str, key: &str| json!({"id": id, "name": name, "statusCategory": {"key": key}});
        let version = |id: &str, name: &str, space: u64, day: &str, released: bool| {
            json!({"id": id, "name": name, "projectId": space, "releaseDate": day,
                "released": released})
        };
        let mut fields: Vec<Value> = [
            "status",
            "assignee",
            "reporter",
            "creator",
            "labels",
            "priority",
            "resolution",
            "created",
            "summary",
        ]
        .map(|id| field(id, ""))
        .into();
        for (id, name) in [
            ("issuetype", "type"),
            ("fixVersions", "fixVersion"),
            ("components", "component"),
            ("project", "project"),
        ] {
            let mut json = field(id, "");
            json["clauseNames"] = json!([name]);
            fields.push(json);
        }
        fields.push(field(CHOICE, &format!("{system}:select")));
        fields.push(field(PERSON, &format!("{system}:userpicker")));
        fields.push(field(DATE, &format!("{system}:datepicker")));
        fields.push(field(TAGS, &format!("{system}:labels")));
        fields.push(field(SPRINT, "com.pyxis.greenhopper.jira:gh-sprint"));
        fields.push(field(POINTS, &format!("{system}:float")));
        let mut flag = field(FLAG, &format!("{system}:multicheckboxes"));
        flag["untranslatedName"] = json!("Flagged");
        fields.push(flag);
        let lists = [
            (RefKind::Field, fields),
            (
                RefKind::Status,
                vec![
                    status(TODO, "To Do", "new"),
                    status("3", "Doing", "indeterminate"),
                    status("4", "Review", "indeterminate"),
                    status(DONE, "Done", "done"),
                    status("5", "Done", "done"),
                    status("6", "Ideas", "new"),
                ],
            ),
            (
                RefKind::WorkType,
                vec![
                    json!({"id": "10", "name": "Story", "subtask": false}),
                    json!({"id": SUBTASK, "name": "Sub-task", "subtask": true}),
                ],
            ),
            (
                RefKind::Priority,
                vec![
                    json!({"id": "3", "name": "High"}),
                    json!({"id": "4", "name": "Low"}),
                ],
            ),
            (
                RefKind::LinkType,
                vec![
                    json!({"id": "1", "name": "Blocks"}),
                    json!({"id": "2", "name": "Relates"}),
                ],
            ),
            (
                RefKind::Space,
                vec![
                    json!({"id": "1", "key": "AB", "name": "AB"}),
                    json!({"id": "2", "key": "CD", "name": "CD"}),
                ],
            ),
            (
                RefKind::Version,
                vec![
                    version("70", "1.0", 1, "2026-12-10", true),
                    version("71", "1.0", 2, "2026-12-11", true),
                    version("72", "2.0", 1, "2026-12-12", false),
                    version("73", "0.9", 1, "2025-12-12", true),
                    json!({"id": "74", "name": "3.0", "projectId": 1, "released": false,
                        "startDate": "2026-12-14"}),
                ],
            ),
            (
                RefKind::Sprint,
                vec![
                    json!({"id": "20", "name": "Sprint 20", "state": "closed"}),
                    json!({"id": "21", "name": "Sprint 21", "state": "active"}),
                ],
            ),
        ];
        for (kind, all) in lists {
            let all = all.into_iter().map(|json| Reference {
                kind,
                id: json["id"].as_str().unwrap().into(),
                name: json["name"].as_str().unwrap().into(),
                json,
            });
            store
                .replace_references(kind, &all.collect::<Vec<_>>())
                .unwrap();
        }

        let each = items.iter().zip(1..);
        let each = each.map(|((moves, more), id)| made(id, moves, more));
        let (made, entries): (Vec<_>, Vec<_>) = each.unzip();
        store.save_work_items(&made).unwrap();
        let logs = made.iter().zip(entries);
        let logs = logs.map(|(item, entries)| (item.id, item.updated, entries));
        let logs: Vec<Fetched> = logs.filter(|it| !without.contains(&it.0)).collect();
        let logged = [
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
        let logged = logged.map(String::from);
        store.save_log(&logs, &logged).unwrap();

        let column = |name: &str, statuses: &[&str]| Column {
            name: name.into(),
            statuses: statuses.iter().map(|id| id.to_string()).collect(),
            min: None,
            max: None,
        };
        let index = Index::load(&store).unwrap();
        let items: Vec<u64> = made.iter().map(|item| item.id).collect();
        Made {
            names: Names::load(&store, "me").unwrap(),
            past: Past::load(&store, &index, &items).unwrap(),
            index,
            items,
            days: Days {
                zone: chrono_tz::Europe::Amsterdam,
                off: vec![],
            },
            settings: BoardSettings {
                id: "3".into(),
                kind: BoardKind::Kanban,
                filter: None,
                filter_id: None,
                sub_filter: None,
                columns: vec![
                    column("To Do", &[TODO]),
                    column("In Progress", &["3", "4"]),
                    column("Done", &[DONE]),
                ],
                limits: LimitCounts::None,
                custom_filters: vec![],
                sprints: vec![],
                backlog: Backlog::None,
                rank_field: String::new(),
                estimate: None,
            },
            now: at("12-24T12"),
            store,
            _dir: dir,
        }
    }

    pub fn about(&self) -> About<'_> {
        About {
            settings: &self.settings,
            items: &self.items,
            past: &self.past,
            index: &self.index,
            names: &self.names,
            days: &self.days,
            now: self.now,
        }
    }

    pub fn lookup(&self) -> Lookup<'_> {
        self.about().lookup()
    }

    /// What a query finds, the lowest id first.
    pub fn find(&self, jql: &str) -> Vec<u64> {
        let query = crate::jql::parse(jql).unwrap_or_else(|_| panic!("{jql}"));
        let found = crate::query::run(&query, &self.names, &self.index, self.now);
        let mut ids = found.unwrap_or_else(|it| panic!("{jql}: {}", it.part)).ids;
        ids.sort();
        ids
    }

    /// 10,000 work items with ten moves each, over 80 days. Each goes into one of 12 sprints of a
    /// week, gets points twice, and one in ten is in version 72. The first is an epic with 500
    /// children.
    pub fn large() -> Made {
        let all: Vec<(String, Value)> = (1..=10_000u64)
            .map(|id| {
                let mix = id * 7919 % 10_007;
                let start = at("06-01T09") + TimeDelta::minutes(mix as i64 * 6);
                let moves = (0..11u64).map(|n| {
                    let status = ["1", "3", "4", "2"][((n + n / 4 + id * (n / 10)) % 4) as usize];
                    let at = start + TimeDelta::hours(n as i64 * 90);
                    format!("{status}@{}", at.format("%m-%dT%H:%M"))
                });
                let labels: Vec<_> = (0..mix % 4).map(|at| format!("label {at}")).collect();
                let person = format!("p{}", mix % 12);
                let fields = json!({"labels": labels, "timeestimate": mix, TAGS: [format!("tag {}", id % 3_000)],
                    "assignee": {"accountId": person, "displayName": person}});
                let mut fields = fields;
                if (2..=501).contains(&id) {
                    fields["parent"] = child(1)["parent"].clone();
                }
                let mut moves: Vec<String> = moves.collect();
                let later = |hours: i64| (start + TimeDelta::hours(hours)).format("%m-%dT%H:%M");
                moves.push(format!("points={}@{}", mix % 9, later(1)));
                moves.push(format!("sprint={}@{}", 1 + mix % 12, later(2)));
                moves.push(format!("points={}@{}", 1 + mix % 8, later(200)));
                if mix % 10 == 0 {
                    moves.push(format!("version=72@{}", later(3)));
                }
                (moves.join(" "), fields)
            })
            .collect();
        let all: Vec<(&str, Value)> = all.iter().map(|(a, b)| (&**a, b.clone())).collect();
        Made::new(&all)
    }
}

/// Such as `12-01:5`, for numbers per day in Amsterdam.
pub(crate) fn per_day<T: std::fmt::Display>(
    all: impl IntoIterator<Item = (DateTime<Utc>, T)>,
) -> String {
    let zone = chrono_tz::Europe::Amsterdam;
    let each = all.into_iter().map(|(at, value)| {
        let day = at.with_timezone(&zone).format("%m-%d");
        format!("{day}:{value}")
    });
    each.collect::<Vec<_>>().join(" ")
}
