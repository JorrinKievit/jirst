//! Reports about action items and decisions.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    sync::Arc,
};

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::json;

use super::{
    About, Around, CORE, Cell, File, Group, Key, Out, ParamKind as Is, Params, Person, Table,
    TableRow,
    conditions::CURRENT_SPACE,
    lists::{COPYING, On, Order, sort, with},
    out::{paragraph, words},
    param,
    params::Labels,
    reuse::{BLOCKS, Taken, take},
};
use crate::{
    adf::{self, Block, Macro},
    search::fold,
    store::StoreError,
    wiki::{
        Life, Of, Task,
        find::Filters,
        links::link_to,
        tasks::{TaskKey, TaskRow},
    },
};

pub(super) const TASKS: &str = "tasks-report-macro";
pub(super) const DECISIONS: &str = "decisionreport";

const COLUMNS: &str = "description,duedate,assignee,location";

pub(super) const FILE: File = File {
    about: &[
        About {
            key: TASKS,
            name: "Task report",
            group: Group::Content,
            params: &[
                param("spaces", "Spaces", Is::SpaceKeys).required(),
                param("pages", "Pages", Is::Pages),
                param("labels", "Labels", Is::Labels),
                param("assignees", "Assigned to", Is::People),
                param("creators", "Created by", Is::People),
                param("createddateFrom", "Created after", Is::Day),
                param(
                    "status",
                    "Task status",
                    Is::Choice(&[("incomplete", "To do"), ("complete", "Done")]),
                )
                .or("incomplete"),
                param(
                    "pageSize",
                    "Number of tasks to display",
                    Is::Choice(&[("10", "10"), ("20", "20"), ("40", "40")]),
                )
                .or("20"),
                param(
                    "columns",
                    "Display columns",
                    Is::Several(&[
                        ("description", "Description"),
                        ("duedate", "Due date"),
                        ("assignee", "Assignee"),
                        ("location", "Task appears on"),
                        ("completedate", "Completed"),
                        ("labels", "Labels"),
                    ]),
                )
                .or(COLUMNS),
                param(
                    "sortBy",
                    "Sort by",
                    Is::Choice(&[
                        ("due date", "Due date"),
                        ("assignee", "Assignee"),
                        ("page title", "Page title"),
                    ]),
                )
                .or("due date"),
                param("reverseSort", "Reverse order", Is::Switch).or("false"),
            ],
            can_insert: true,
        },
        About {
            key: DECISIONS,
            name: "Decision report",
            group: Group::Content,
            params: &[
                param("cql", "Filters", Is::Cql).required(),
                param("max", "Maximum number of pages", Is::Number { most: None })
                    .old(&["maxResults"])
                    .or("20"),
            ],
            can_insert: true,
        },
    ],
    work_out,
};

const FEW: &str = "Only the first pages with a decision are in this report.";

fn work_out(it: &Macro, params: &Params, around: &Around) -> Result<Out, StoreError> {
    match &*it.key {
        // Only Confluence knows the tasks of others. The screen asks for them, see [`task_report`].
        TASKS => Ok(Out::Ask),
        _ if params.chosen("cql").is_some() => decisions(params, around),
        _ => {
            let it = with(it, "cql", &format!("space = {CURRENT_SPACE}"));
            decisions(&Params::new(&it, &FILE.about[1]), around)
        }
    }
}

fn decisions(params: &Params, around: &Around) -> Result<Out, StoreError> {
    let on = On::new(params, around)?;
    let mut found = match on.found()? {
        Ok(found) => found,
        Err(out) => return Ok(out),
    };
    let have = around.store.with_decisions()?;
    found.all.retain(|it| have.contains(&it.id));
    sort(&mut found.all, Order::Title, false);
    let most = params.number("max").unwrap_or(20);
    let is_few = found.all.len() > most;
    found.all.truncate(most);
    if around.taken.len() == 1 {
        around.left.set(BLOCKS);
    }
    let mut rows = Vec::new();
    for content in found.all {
        let Some(text) = around.store.text(content.id)? else {
            continue;
        };
        let address = on.address(content);
        let list = json!({"type": "decisionList", "content": adf::decisions(&text.doc)});
        let what = Taken::Cell(content.id);
        let blocks = take(content, &address, &[list], what, around)?;
        let key = Key::Words(fold(&words(&blocks)));
        rows.push(TableRow {
            id: content.id,
            address,
            cells: vec![
                Cell::Title(content.title.clone()),
                Cell::Value { blocks, key },
            ],
        });
    }
    let is_whole = on.is_whole() && around.store.knows_all_links()?;
    Ok(Out::Table(Table {
        name: "Decision report".into(),
        columns: vec!["Title".into(), "Decisions".into()],
        rows,
        page: 30,
        more: false,
        files: None,
        search: Filters::default(),
        gaps: match is_whole {
            false => Some(COPYING),
            true => is_few.then_some(FEW),
        },
        empty: "No page here has a decision that fits this report.",
    }))
}

#[derive(Clone, Copy, PartialEq)]
enum Column {
    Description,
    Due,
    Assignee,
    Location,
    Completed,
    Labels,
}

impl Column {
    fn read(name: &str) -> Option<Column> {
        Some(match name.trim() {
            "description" => Column::Description,
            "duedate" => Column::Due,
            "assignee" => Column::Assignee,
            "location" => Column::Location,
            "completedate" => Column::Completed,
            "labels" => Column::Labels,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Column::Description => "Description",
            Column::Due => "Due date",
            Column::Assignee => "Assignee",
            Column::Location => "Task appears on",
            Column::Completed => "Completed",
            Column::Labels => "Labels",
        }
    }
}

/// What a task report is about.
pub struct TaskReport {
    /// What to ask Confluence for.
    pub of: Vec<Of>,
    labels: Labels,
    /// Account ids. Empty for everyone.
    assigned: Vec<String>,
    by: Vec<String>,
    since: Option<NaiveDate>,
    is_done: bool,
    columns: Vec<Column>,
    sort: String,
    reverse: bool,
    page: usize,
}

/// What the screen knows of action items, besides the copy.
#[derive(Clone, Default)]
pub struct TaskNews {
    /// What Confluence said.
    pub answers: HashMap<Of, Arc<Vec<Task>>>,
    /// The ticks that waited before. One that waits no longer has arrived, and an answer can be from
    /// before that.
    pub waited: HashMap<TaskKey, bool>,
    /// Those that someone ticked here. They stay, so that another press takes it back.
    pub kept: HashSet<u64>,
}

/// A task report as a table.
pub struct TaskTable {
    pub of: Vec<Of>,
    pub table: Table,
    /// The ticks that wait to go to Confluence. `None` for one that Confluence refused.
    pub waits: HashMap<TaskKey, Option<bool>>,
}

fn list(text: Option<&str>) -> Vec<String> {
    let parts = text.unwrap_or_default().split(',').map(str::trim);
    let parts = parts.filter(|it| !it.is_empty());
    parts.map(String::from).collect()
}

/// `31-12-2026`.
pub(super) fn day(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text.trim(), "%d-%m-%Y").ok()
}

/// The report, or what to show in its place. `None` for another macro.
pub fn task_report(
    it: &Macro,
    around: &Around,
) -> Result<Option<Result<TaskReport, Out>>, StoreError> {
    if it.key != TASKS || it.app != CORE {
        return Ok(None);
    }
    let params = Params::new(it, &FILE.about[0]);
    let labels = Labels::any_of(params.get("labels"));
    let since = params.chosen("createddateFrom");
    let after = since.and_then(day);
    if let (Some(since), None) = (since, after) {
        let why = format!("“{since}” isn't a day for this report. It has to be like 31-12-2026.");
        return Ok(Some(Err(Out::Problem(why))));
    }
    let assigned = list(params.chosen("assignees"));
    let (keys, pages) = (list(params.chosen("spaces")), list(params.chosen("pages")));
    let mut of: Vec<Of> = Vec::new();
    if keys.is_empty() && pages.is_empty() {
        // The whole site. That can be too much to ask for, but not of one person.
        if assigned.is_empty() {
            return Ok(Some(Err(Out::Ask)));
        }
        of.extend(assigned.iter().cloned().map(Of::Person));
    }
    if labels.strange {
        return Ok(Some(Err(Out::Ask)));
    }
    let spaces = around.store.spaces()?;
    let here = around.here()?.map(|it| it.space);
    for key in keys {
        let known = spaces.iter().find(|it| it.key.eq_ignore_ascii_case(&key));
        let id = match key == CURRENT_SPACE {
            true => here,
            false => known.map(|it| it.id),
        };
        of.extend(id.map(Of::Space));
    }
    of.extend(pages.iter().filter_map(|it| it.parse().ok()).map(Of::Page));
    let mut seen = HashSet::new();
    of.retain(|it| seen.insert(it.clone()));
    let columns =
        |text: &str| -> Vec<Column> { text.split(',').filter_map(Column::read).collect() };
    let mut shown = columns(params.get("columns"));
    if shown.is_empty() {
        shown = columns(COLUMNS);
    }
    Ok(Some(Ok(TaskReport {
        of,
        labels,
        assigned,
        by: list(params.chosen("creators")),
        since: after,
        is_done: params.get("status") == "complete",
        columns: shown,
        sort: params.get("sortBy").into(),
        reverse: params.is_on("reverseSort"),
        page: params.number("pageSize").unwrap_or(20),
    })))
}

/// The other order when it goes down. What has nothing comes last both ways.
fn order<T: Ord>(one: Option<T>, other: Option<T>, is_down: bool) -> Ordering {
    match (one, other) {
        (Some(one), Some(other)) if is_down => other.cmp(&one),
        (Some(one), Some(other)) => one.cmp(&other),
        (one, other) => one.is_none().cmp(&other.is_none()),
    }
}

impl TaskReport {
    /// What Confluence didn't answer yet comes from the copy, which has only the tasks that this
    /// person has or gave.
    pub fn table(self, news: &TaskNews, around: &Around) -> Result<TaskTable, StoreError> {
        let store = around.store;
        let ticks = store.ticks()?;
        let mut rows: Vec<TaskRow> = Vec::new();
        let mut seen = HashSet::new();
        for of in &self.of {
            let fits = |it: &&Task| {
                let is_one = |all: &[String], id: &Option<String>| {
                    all.is_empty() || id.as_ref().is_some_and(|id| all.contains(id))
                };
                let day = it.at.with_timezone(&around.now.zone).date_naive();
                is_one(&self.assigned, &it.assigned)
                    && is_one(&self.by, &it.by)
                    && self.since.is_none_or(|since| day >= since)
            };
            let mut found: Vec<Task> = match news.answers.get(of) {
                Some(all) => all.iter().filter(fits).cloned().collect(),
                None => store.tasks()?.into_iter().filter(|it| fits(&it)).collect(),
            };
            for it in &mut found {
                let done = match ticks.get(&it.key()) {
                    Some(tick) => (!tick.is_stopped).then_some(tick.done),
                    None => news.waited.get(&it.key()).copied(),
                };
                if let Some(done) = done {
                    it.set_done(done, around.now.at);
                }
            }
            found.retain(|it| it.done == self.is_done || news.kept.contains(&it.id));
            found.retain(|it| seen.insert(it.id));
            let is_asked = news.answers.contains_key(of);
            let found = store.task_rows(found)?.into_iter();
            for it in found {
                match is_asked || it.is_of(of) {
                    true => rows.push(it),
                    // It can be in what the next one is about.
                    false => _ = seen.remove(&it.task.id),
                }
            }
        }
        let mut is_whole = store.is_copied()?;
        rows.retain(|it| {
            let Some(on) = &it.on else {
                is_whole &= self.labels.is_empty();
                return self.labels.is_empty();
            };
            let fits = self.labels.fit(on);
            is_whole &= fits.is_some();
            on.status != Life::Trashed && fits == Some(true)
        });
        let title = |it: &TaskRow| it.on.as_ref().map(|it| fold(&it.title));
        let name = |it: &TaskRow| it.assigned.as_ref().map(|it| fold(it));
        rows.sort_by(|a, b| {
            let first = match &*self.sort {
                "assignee" => order(name(a), name(b), self.reverse),
                "page title" => order(title(a), title(b), self.reverse),
                _ => order(a.day, b.day, self.reverse),
            };
            let new_first = b.task.at.cmp(&a.task.at);
            first.then(new_first).then(a.task.id.cmp(&b.task.id))
        });
        if around.taken.len() == 1 {
            around.left.set(BLOCKS);
        }
        let mut keys = HashMap::new();
        for it in store.spaces()? {
            keys.insert(it.id, it.key);
        }
        let rows = rows.into_iter().map(|it| self.row(it, &keys, around));
        let rows = rows.collect::<Result<Vec<_>, StoreError>>()?;
        let waits = ticks
            .into_iter()
            .map(|(key, it)| (key, (!it.is_stopped).then_some(it.done)));
        Ok(TaskTable {
            waits: waits.collect(),
            table: Table {
                name: "Task report".into(),
                columns: self.columns.iter().map(|it| it.name().into()).collect(),
                rows,
                page: self.page,
                more: false,
                files: None,
                search: Filters::default(),
                gaps: (!is_whole).then_some(COPYING),
                empty: match (self.of.is_empty(), self.is_done) {
                    (true, _) => {
                        "Nothing that this report is about is here. It can be gone, or you may not \
                         see it."
                    }
                    (_, true) => "No action item that fits this report is done.",
                    (_, false) => "No action item that fits this report is open.",
                },
            },
            of: self.of,
        })
    }

    fn row(
        &self,
        row: TaskRow,
        keys: &HashMap<u64, String>,
        around: &Around,
    ) -> Result<TableRow, StoreError> {
        let (mut address, mut blocks) = (String::new(), vec![paragraph(&row.words)]);
        if let Some(on) = &row.on {
            let key = keys.get(&on.space).map_or("", String::as_str);
            let url = link_to(around.site, key, on, None, None);
            address = url.map(String::from).unwrap_or_default();
            let nodes = adf::content(&row.task.doc);
            blocks = take(on, &address, nodes, Taken::Cell(on.id), around)?;
        }
        let row = Arc::new(row);
        let cells = self.columns.iter().map(|it| match it {
            Column::Description => Cell::Task {
                row: row.clone(),
                blocks: blocks.clone(),
            },
            Column::Due => Cell::Due(row.clone()),
            Column::Assignee => Cell::Person(row.task.assigned.clone().map(|id| Person {
                id,
                name: row.assigned.clone(),
            })),
            Column::Location => Cell::Title(match &row.on {
                Some(on) => on.title.clone(),
                None => "A page that Jirst doesn't have yet".into(),
            }),
            Column::Completed => Cell::When(row.task.done_at),
            Column::Labels => {
                let labels = row.on.as_ref().and_then(|it| it.extras.as_ref());
                let labels = labels.map(|it| it.labels.join(", ")).unwrap_or_default();
                let labels = (!labels.is_empty()).then(|| paragraph(&labels));
                Cell::Text(labels.into_iter().collect::<Vec<Block>>())
            }
        });
        Ok(TableRow {
            id: row.task.page,
            address,
            cells: cells.collect(),
        })
    }
}

impl TaskNews {
    /// A round of [`TaskReport::table`] is over, and these wait now. What arrived since goes into
    /// the answers. `true` when something did: then Confluence has to say how it is.
    pub fn settle(&mut self, waits: HashMap<TaskKey, Option<bool>>, now: DateTime<Utc>) -> bool {
        let mut gone = std::mem::take(&mut self.waited);
        gone.retain(|key, _| !waits.contains_key(key));
        let waits = waits.into_iter();
        self.waited = waits.filter_map(|(key, done)| Some((key, done?))).collect();
        for all in self.answers.values_mut().filter(|_| !gone.is_empty()) {
            for task in Arc::make_mut(all) {
                if let Some(done) = gone.get(&task.key()) {
                    task.set_done(*done, now);
                }
            }
        }
        !gone.is_empty()
    }
}
