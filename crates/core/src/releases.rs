//! What is in a version: how far it is, its release notes, and what a kanban board can release.

use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write,
};

use chrono::NaiveDate;

use crate::{
    adf::markdown,
    board::{Board, BoardSettings},
    editor::html,
    facts::{Fact, Facts, Index, Named, date},
    jql::Names,
    site::SiteUrl,
};

const FIX_VERSIONS: &str = "fixVersions";

/// How far a version is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub id: String,
    /// Its work items: to do, in progress and done. Sub-tasks count too.
    pub counts: [usize; 3],
    /// It isn't released, and its release date is over.
    pub overdue: bool,
    /// Until its release date. `None` without one, and once it is released or archived.
    pub days_left: Option<i64>,
}

/// To do, in progress or done, as 0, 1 or 2. A status that Jirst doesn't know is to do.
pub fn part(item: &Facts, names: &Names) -> usize {
    let status = item.first("status");
    match status.and_then(|it| names.status_category(&it.id)) {
        Some("done") => 2,
        Some("indeterminate") => 1,
        _ => 0,
    }
}

fn versions(item: &Facts) -> &[Named] {
    match item.get(FIX_VERSIONS) {
        Some(Fact::Items(all)) => all,
        _ => &[],
    }
}

/// The work items of a version, by key.
pub fn items_in<'a>(index: &'a Index, version: &str) -> Vec<&'a Facts> {
    let all = index.iter().filter(|it| it.has(FIX_VERSIONS, version));
    let mut all: Vec<_> = all.collect();
    all.sort_by_cached_key(|it| by_key(&it.key));
    all
}

/// So that AB-10 comes after AB-9.
fn by_key(key: &str) -> (String, u64) {
    let (space, number) = key.rsplit_once('-').unwrap_or((key, ""));
    (space.into(), number.parse().unwrap_or(u64::MAX))
}

/// Every version of a space, in Jira's order.
pub fn releases(index: &Index, names: &Names, space: &str, today: NaiveDate) -> Vec<Release> {
    let mut counts: HashMap<&str, [usize; 3]> = HashMap::new();
    for item in index.iter() {
        for version in versions(item) {
            counts.entry(&*version.id).or_default()[part(item, names)] += 1;
        }
    }
    let all = names.versions_of(space).map(|(id, json)| {
        let is_over = json["released"] == true || json["archived"] == true;
        let day = json["releaseDate"].as_str().and_then(date);
        let days_left = day.filter(|_| !is_over).map(|it| (it - today).num_days());
        Release {
            id: id.into(),
            counts: counts.get(id).copied().unwrap_or_default(),
            overdue: days_left.is_some_and(|days| days < 0),
            days_left,
        }
    });
    all.collect()
}

/// What a kanban board can release.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Finished {
    /// The unreleased versions of its finished work, in Jira's order.
    pub versions: Vec<String>,
    /// The finished work without a version.
    pub without: Vec<u64>,
}

/// Looks at the last column. `board` has to be without the filters of this person, because
/// colleagues see the same work leave. Only work of this space counts, as a version is of one.
pub fn finished(
    board: &Board,
    settings: &BoardSettings,
    index: &Index,
    names: &Names,
    space: &str,
) -> Finished {
    let Some(last) = settings.last_column() else {
        return Finished::default();
    };
    let at = settings.columns.iter().rposition(|it| it.name == last.name);
    let cells = board.lanes.iter().filter_map(|lane| lane.cells.get(at?));
    let cards = cells.flatten();
    let ids = cards.flat_map(|card| [card.id].into_iter().chain(card.subtasks.iter().copied()));
    let is_finished = |it: &&Facts| {
        let status = it.first("status").map(|it| &*it.id);
        let is_here = it.first("project").is_some_and(|it| *it.id == *space);
        is_here && last.statuses.iter().any(|it| Some(&**it) == status)
    };
    let items = ids.filter_map(|id| index.item(id)).filter(is_finished);
    let items: BTreeMap<u64, &Facts> = items.map(|it| (it.id, it)).collect();
    let is_in = |id: &str| items.values().any(|it| it.has(FIX_VERSIONS, id));
    let open = names.versions_of(space);
    let open = open.filter(|(_, it)| it["released"] != true && it["archived"] != true);
    let without = items.values().filter(|it| versions(it).is_empty());
    Finished {
        versions: open
            .filter(|(id, _)| is_in(id))
            .map(|(id, _)| id.into())
            .collect(),
        without: without.map(|it| it.id).collect(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotesFormat {
    Markdown,
    Html,
}

/// The finished work of a version by work type, in the order of Jira's list of those.
pub fn notes(
    index: &Index,
    names: &Names,
    site: &SiteUrl,
    (version, title): (&str, &str),
    format: NotesFormat,
) -> String {
    let done = items_in(index, version);
    let done = done.into_iter().filter(|it| part(it, names) == 2);
    let mut groups: Vec<(&str, Vec<&Facts>)> =
        names.work_types().map(|it| (it.name, Vec::new())).collect();
    for item in done {
        let kind = item.first("issuetype");
        // By name, because every team-managed space has its own "Story".
        let known = kind
            .and_then(|it| names.work_type(&it.id))
            .map(|it| it.name);
        let name = known.or(kind.map(|it| &*it.name)).unwrap_or("Other");
        match groups.iter_mut().find(|(it, _)| *it == name) {
            Some((_, items)) => items.push(item),
            None => groups.push((name, vec![item])),
        }
    }
    groups.retain(|(_, items)| !items.is_empty());
    let escaped = |text: &str, in_link: bool| match format {
        NotesFormat::Html => html::escape(text),
        NotesFormat::Markdown => {
            let mut out = String::new();
            markdown::escape(text, in_link, !in_link, &mut out);
            out
        }
    };
    let mut out = String::new();
    let title = escaped(title, false);
    // Writing to a `String` can't fail.
    let _ = match format {
        NotesFormat::Markdown => writeln!(out, "# {title}"),
        NotesFormat::Html => writeln!(out, "<h1>{title}</h1>"),
    };
    if groups.is_empty() {
        out.push_str(match format {
            NotesFormat::Markdown => "\nNo finished work items.\n",
            NotesFormat::Html => "<p>No finished work items.</p>\n",
        });
    }
    for (name, items) in groups {
        let name = escaped(name, false);
        let _ = match format {
            NotesFormat::Markdown => writeln!(out, "\n## {name}\n"),
            NotesFormat::Html => writeln!(out, "<h2>{name}</h2>\n<ul>"),
        };
        for item in items {
            let (key, url) = (
                escaped(&item.key, true),
                format!("{site}/browse/{}", item.key),
            );
            let summary = match item.get("summary") {
                Some(Fact::Text(text) | Fact::Long(text)) => escaped(text, false),
                _ => String::new(),
            };
            let _ = match format {
                NotesFormat::Markdown => writeln!(out, "- [{key}]({url}) {summary}"),
                NotesFormat::Html => {
                    let url = html::escape(&url);
                    writeln!(out, "<li><a href=\"{url}\">{key}</a> {summary}</li>")
                }
            };
        }
        if format == NotesFormat::Html {
            out.push_str("</ul>\n");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Utc};
    use serde_json::{Value, json};
    use tempfile::TempDir;

    use super::*;
    use crate::{
        board::{Answers, Backlog, BoardKind, BoardView, Column, LimitCounts, build},
        model::{RefKind, Reference, WorkItem},
        store::{DbKey, Store},
    };

    struct Site {
        index: Index,
        names: Names,
        _dir: TempDir,
    }

    /// Status 1 is to do, 2 in progress and 3 done.
    fn item(id: u64, status: u64, kind: &str, fixed: &[&str], summary: &str) -> WorkItem {
        let fixed: Vec<Value> = fixed
            .iter()
            .map(|id| json!({"id": id, "name": id}))
            .collect();
        WorkItem {
            id,
            key: format!("AB-{id}"),
            space_key: "AB".into(),
            updated: DateTime::UNIX_EPOCH,
            fields: json!({
                "summary": summary,
                "status": {"id": status.to_string(), "name": "x"},
                "issuetype": {"id": kind, "name": "Old name"},
                "project": {"id": "1", "key": "AB", "name": "Alpha"},
                "fixVersions": fixed,
            }),
        }
    }

    fn site(items: &[WorkItem]) -> Site {
        let dir = tempfile::tempdir().unwrap();
        let key = DbKey::random().unwrap();
        let mut store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
        let status =
            |id: &str, key: &str| json!({"id": id, "name": id, "statusCategory": {"key": key}});
        let version = |id: &str, space: u64, more: Value| {
            let mut json = json!({"id": id, "name": id, "projectId": space, "released": false,
                "archived": false});
            let more = more.as_object().unwrap().clone();
            json.as_object_mut().unwrap().extend(more);
            json
        };
        let field = |id: &str| json!({"id": id, "name": id, "clauseNames": [id]});
        for (kind, all) in [
            (RefKind::Field, vec![field("status"), field("fixVersions")]),
            (
                RefKind::Status,
                vec![
                    status("1", "new"),
                    status("2", "indeterminate"),
                    status("3", "done"),
                ],
            ),
            (
                RefKind::WorkType,
                vec![
                    json!({"id": "11", "name": "Story", "hierarchyLevel": 0}),
                    json!({"id": "12", "name": "Bug & fix", "hierarchyLevel": 0}),
                    json!({"id": "21", "name": "Story", "hierarchyLevel": 0}),
                ],
            ),
            (
                RefKind::Version,
                vec![
                    version("2.1", 1, json!({"releaseDate": "2026-12-20"})),
                    version(
                        "2.0",
                        1,
                        json!({"releaseDate": "2026-12-01", "released": true}),
                    ),
                    version("2.2", 1, json!({"releaseDate": "2026-12-27"})),
                    version("9", 2, json!({})),
                ],
            ),
        ] {
            let all = all.into_iter().map(|json| Reference {
                kind,
                id: json["id"].as_str().unwrap().into(),
                name: json["name"].as_str().unwrap().into(),
                json,
            });
            let all: Vec<_> = all.collect();
            store.replace_references(kind, &all).unwrap();
        }
        store.save_work_items(items).unwrap();
        Site {
            index: Index::load(&store).unwrap(),
            names: Names::load(&store, "me").unwrap(),
            _dir: dir,
        }
    }

    #[test]
    fn progress_and_dates() {
        let s = site(&[
            item(1, 1, "11", &["2.1"], ""),
            item(2, 2, "11", &["2.1", "2.0"], ""),
            item(3, 3, "11", &["2.1"], ""),
            item(4, 3, "11", &["2.1"], ""),
            item(5, 7, "11", &["2.2"], ""),
            item(6, 3, "11", &[], ""),
        ]);
        let today = "2026-12-25".parse().unwrap();
        let of = |id: &str, counts, overdue, days_left| Release {
            id: id.into(),
            counts,
            overdue,
            days_left,
        };
        let expected = [
            of("2.1", [1, 1, 2], true, Some(-5)),
            // A date in the past is no problem once it is out.
            of("2.0", [0, 1, 0], false, None),
            of("2.2", [1, 0, 0], false, Some(2)),
        ];
        assert_eq!(releases(&s.index, &s.names, "1", today), expected);
        let last_day = releases(&s.index, &s.names, "1", "2026-12-20".parse().unwrap());
        assert_eq!(
            (last_day[0].overdue, last_day[0].days_left),
            (false, Some(0))
        );
    }

    #[test]
    fn notes_of_finished_work() {
        let s = site(&[
            item(10, 3, "11", &["2.1"], "Ends with [this](x)"),
            item(9, 3, "21", &["2.1"], "A *star* & <b>"),
            item(3, 3, "12", &["2.1"], "Crash"),
            item(4, 2, "12", &["2.1"], "Not finished"),
            item(5, 3, "12", &["2.0"], "Of another version"),
        ]);
        let site = SiteUrl::parse("example").unwrap();
        let notes =
            |version, format| notes(&s.index, &s.names, &site, (version, "Alpha 2.1"), format);
        let browse = "https://example.atlassian.net/browse";
        let expected = format!(
            "# Alpha 2.1\n\n## Story\n\n\
             - [AB-9]({browse}/AB-9) A \\*star\\* & \\<b>\n\
             - [AB-10]({browse}/AB-10) Ends with [this\\](x)\n\n\
             ## Bug & fix\n\n- [AB-3]({browse}/AB-3) Crash\n"
        );
        assert_eq!(notes("2.1", NotesFormat::Markdown), expected);
        let expected = format!(
            "<h1>Alpha 2.1</h1>\n<h2>Story</h2>\n<ul>\n\
             <li><a href=\"{browse}/AB-9\">AB-9</a> A *star* &amp; &lt;b&gt;</li>\n\
             <li><a href=\"{browse}/AB-10\">AB-10</a> Ends with [this](x)</li>\n</ul>\n\
             <h2>Bug &amp; fix</h2>\n<ul>\n\
             <li><a href=\"{browse}/AB-3\">AB-3</a> Crash</li>\n</ul>\n"
        );
        assert_eq!(notes("2.1", NotesFormat::Html), expected);
        let empty = notes("2.2", NotesFormat::Markdown);
        assert!(empty.ends_with("\nNo finished work items.\n"));
    }

    #[test]
    fn what_a_kanban_board_can_release() {
        let mut elsewhere = item(7, 3, "11", &[], "");
        elsewhere.fields["project"] = json!({"id": "2", "key": "CD", "name": "Beta"});
        let s = site(&[
            item(1, 3, "11", &["2.2"], ""),
            item(2, 3, "11", &[], ""),
            item(3, 2, "11", &[], ""),
            // Its version is out already.
            item(4, 3, "11", &["2.0"], ""),
            item(5, 2, "11", &["2.1"], ""),
            item(6, 3, "11", &["2.2", "2.1"], ""),
            elsewhere,
        ]);
        let column = |name: &str, statuses: &[&str]| Column {
            name: name.into(),
            statuses: statuses.iter().map(ToString::to_string).collect(),
            min: None,
            max: None,
        };
        let settings = BoardSettings {
            id: "3".into(),
            kind: BoardKind::Kanban,
            filter: Some(String::new()),
            filter_id: None,
            sub_filter: None,
            columns: vec![
                column("Open", &["1", "2"]),
                column("Done", &["3"]),
                column("Empty", &[]),
            ],
            limits: LimitCounts::None,
            custom_filters: vec![],
            sprints: vec![],
            backlog: Backlog::None,
            rank_field: "rank".into(),
            estimate: None,
        };
        let now: DateTime<Utc> = "2026-12-25T12:00:00Z".parse().unwrap();
        let (view, answers) = (BoardView::default(), Answers::default());
        let board = build(&settings, &view, &s.index, &s.names, &answers, now);
        let expected = Finished {
            versions: vec!["2.1".into(), "2.2".into()],
            without: vec![2],
        };
        let found = finished(&board, &settings, &s.index, &s.names, "1");
        assert_eq!(found, expected);
    }
}
