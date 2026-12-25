//! What is in the backlog of a board: its sprints or columns, the epics and versions next to
//! them, and what dropping work items there means.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    board::{
        Answers, Backlog, BoardKind, BoardSettings, BoardView, Draft, Face, FilterOptions, Filters,
        Note, Queries, Reader, Ref, Seen, Sprint,
        face::{Faces, estimate_field},
        filters, is_ranked, items_in, options, or_default, title,
    },
    edits::{Change, Place, Step},
    facts::{Fact, Facts, Index, Named},
    jql::{Bound, Names},
    query::{FieldFilter, Found, Test},
    rank,
    spans::start_field,
};

/// How this person looks at the backlog of a board. The filters are those of the board.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BacklogView {
    #[serde(deserialize_with = "or_default")]
    pub collapsed: Vec<ListKind>,
    #[serde(deserialize_with = "or_default")]
    pub compact: bool,
    #[serde(deserialize_with = "or_default")]
    pub hidden: Vec<RowField>,
    /// Ids of the fields that rows show too, at most [`MOST_FIELDS`](crate::board::MOST_FIELDS).
    #[serde(deserialize_with = "or_default")]
    pub fields: Vec<String>,
    #[serde(deserialize_with = "or_default")]
    pub panel: Option<SidePanel>,
    /// The ones that show their sub-tasks.
    #[serde(deserialize_with = "or_default")]
    pub open_parents: Vec<u64>,
}

/// What a row shows until someone hides it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowField {
    WorkType,
    Key,
    Version,
    Epic,
    Status,
    Priority,
    Assignee,
    Estimate,
    DueDate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SidePanel {
    Epics,
    Versions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ListKind {
    Sprint(u64),
    /// The first column of a kanban board after its backlog.
    Column,
    /// Of a team-managed board without sprints.
    Board,
    Backlog,
}

/// A backlog, ready to draw.
pub struct BacklogPage {
    /// None without a backlog, or when Jira doesn't tell what is in it.
    pub lists: Vec<List>,
    /// The epics that aren't done, and then "No epic".
    pub epics: Vec<Group>,
    /// The unreleased ones, and then "No version".
    pub versions: Vec<Group>,
    pub options: FilterOptions,
    /// The rows and their sub-tasks, without the filters of this person.
    pub items: Vec<u64>,
    pub notes: Vec<Note>,
    /// The queries that Jira has to answer, as in [`Board::asks`](crate::board::Board::asks).
    pub asks: Vec<String>,
    /// Ids of the spaces its work items are in.
    pub spaces: Vec<String>,
    /// The field that the sums are about. Without one they are all 0. Time is in seconds.
    pub estimate: Option<String>,
    /// Whether people decide the order. See [`is_ranked`].
    pub is_ranked: bool,
}

impl BacklogPage {
    /// What there is to choose from in a field, as in
    /// [`Board::options_for`](crate::board::Board::options_for).
    pub fn options_for(
        &self,
        field: &str,
        chosen: Option<&Test>,
        settings: &BoardSettings,
        index: &Index,
        names: &Names,
    ) -> Vec<Found> {
        let sprints = &self.sprints();
        filters::options_for(&self.items, sprints, field, chosen, settings, index, names)
    }

    /// Every field that is filtered on, as [`Filters::fields`] gives them for a board. Here all
    /// open sprints count.
    pub fn filtered(
        &self,
        filters: &Filters,
        settings: &BoardSettings,
        index: &Index,
        names: &Names,
    ) -> Vec<FieldFilter> {
        filters.fields_with(&self.sprints(), settings, index, names)
    }

    fn sprints(&self) -> Vec<u64> {
        let sprints = self.lists.iter().filter_map(|list| match list.kind {
            ListKind::Sprint(id) => Some(id),
            _ => None,
        });
        sprints.collect()
    }
}

pub struct List {
    pub kind: ListKind,
    pub name: String,
    pub rows: Vec<Row>,
    /// The ids of the rows, with those that the filters of this person hide.
    pub all: Vec<u64>,
    /// Rows without the filters of this person.
    pub total: usize,
    pub shown: usize,
    /// How many are in this sprint, but not in the filter of the board.
    pub elsewhere: usize,
    /// In this sprint, but with a status that no column has, so there is no row for them.
    pub unplaced: Vec<u64>,
    /// Of the rows that show.
    pub sums: Sums,
    /// Everyone with work in this sprint, the most first. The filters of this person don't change
    /// it. Empty for a list that isn't a sprint.
    pub people: Vec<Load>,
}

impl List {
    /// Everything in a sprint, also what has no row here.
    pub fn count(&self) -> usize {
        self.total + self.elsewhere + self.unplaced.len()
    }
}

/// Estimates by what kind of status the work is in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sums {
    pub to_do: f64,
    pub in_progress: f64,
    pub done: f64,
    /// How many work items have no estimate.
    pub without: usize,
}

pub struct Load {
    /// `None` is "Unassigned", which comes last.
    pub person: Option<Named>,
    pub items: usize,
    pub estimate: f64,
}

pub struct Row {
    pub id: u64,
    pub subtasks: Vec<u64>,
    pub face: Face,
}

/// An epic or a version, with everything in it that the filter of the board finds.
pub struct Group {
    /// `None` is "No epic" or "No version".
    pub id: Option<String>,
    pub name: String,
    /// As Jira calls it, such as `dark_blue`.
    pub colour: Option<String>,
    /// The id of the space it is in. `None` when it has no id either.
    pub space: Option<String>,
    pub start: Option<NaiveDate>,
    /// When it is due, or released.
    pub end: Option<NaiveDate>,
    /// To do, in progress and done. Sub-tasks don't count.
    pub counts: [usize; 3],
    pub sums: Sums,
}

/// Whether there is a backlog to show, or one that Jira doesn't share.
pub fn has_backlog(settings: &BoardSettings) -> bool {
    match (settings.kind, &settings.backlog) {
        (BoardKind::Scrum, _) => true,
        (BoardKind::Team { backlog, .. }, _) => backlog,
        (BoardKind::Kanban, Backlog::Statuses(statuses)) => !statuses.is_empty(),
        (BoardKind::Kanban, _) => false,
    }
}

/// Works out what is in a backlog. Only looks at what it is given, and never asks Jira.
pub fn build(
    settings: &BoardSettings,
    view: &BoardView,
    index: &Index,
    names: &Names,
    answers: &Answers,
    now: DateTime<Utc>,
) -> BacklogPage {
    // Without what only cards have, so Jira isn't asked for the queries of swimlanes and colours.
    let view = BoardView {
        filters: view.filters.clone(),
        hide_done_after: view.hide_done_after,
        epics: view.epics,
        fields: view.backlog.fields.clone(),
        estimate: !view.backlog.hidden.contains(&RowField::Estimate),
        links: false,
        covers: false,
        development: false,
        ..BoardView::default()
    };
    let mut queries = Queries::new(index, names, answers, now);
    let is_ranked = is_ranked(settings, answers, index, names, now);
    let found = queries.filter(settings, is_ranked);
    let mut reader = Reader::new(settings, &view, index, names, &mut queries, false);
    let all = found.iter().flatten();
    let seen: Vec<Seen> = all.filter_map(|item| reader.read(item)).collect();
    let (epics_in_lists, spaces) = (reader.epics, reader.spaces);

    let estimates = Estimates {
        field: estimate_field(settings, names),
        names,
    };
    let sprints = OpenSprints::new(names);
    let mut lists = lists(settings, names, &seen, &sprints, &view.filters.sprints);
    if let Some(found) = &found {
        count_elsewhere(&mut lists, found, index, names, &sprints);
    }
    let unplaced = seen.iter().filter(|it| it.column.is_none());
    for it in unplaced.filter(|it| !is_no_row(it.item, names)) {
        let sprint = sprints.of(it.item).map(ListKind::Sprint);
        if let Some(list) = lists.iter_mut().find(|list| Some(list.kind) == sprint) {
            list.unplaced.push(it.item.id);
        }
    }
    let is_group = |it: &&Seen| it.is_epic && !epics_in_lists;
    let epics = epics(seen.iter().filter(is_group), settings, index, names);
    let work = seen.iter().filter(|it| !it.subtask && !is_group(it));
    let (epics, versions) = groups(work, epics, &spaces, &estimates);

    let places = Places::new(settings, &sprints, epics_in_lists);
    let mut rows = rows(seen, &places, &lists);
    let options = options(&rows, &view.filters, index);
    let items = items_in(&rows);
    count_people(&mut lists, &rows, &estimates);
    for row in &rows {
        lists[row.column].total += 1;
        lists[row.column].all.push(row.card.item.id);
    }
    rows.retain_mut(Draft::is_let_through);
    let faces = Faces::new(settings, &view, index, names, now);
    for Draft {
        card,
        column,
        subtasks,
    } in rows
    {
        let list = &mut lists[column];
        list.shown += 1;
        estimates.add(&mut list.sums, card.item);
        list.rows.push(Row {
            id: card.item.id,
            subtasks: subtasks.iter().map(|it| it.item.id).collect(),
            face: faces.of(card.item, None),
        });
    }
    let mut spaces: Vec<String> = spaces.iter().map(|id| id.to_string()).collect();
    spaces.sort();
    let (notes, asks) = queries.finish(settings, 0);
    BacklogPage {
        lists,
        epics,
        versions,
        options,
        items,
        notes,
        asks,
        spaces,
        estimate: estimates.field.map(String::from),
        is_ranked,
    }
}

/// The lists from top to bottom, still empty.
fn lists(
    settings: &BoardSettings,
    names: &Names,
    seen: &[Seen],
    sprints: &OpenSprints,
    chosen: &[u64],
) -> Vec<List> {
    let list = |kind, name: &str| List {
        kind,
        name: name.into(),
        rows: Vec::new(),
        all: Vec::new(),
        total: 0,
        shown: 0,
        elsewhere: 0,
        unplaced: Vec::new(),
        sums: Sums::default(),
        people: Vec::new(),
    };
    if !has_backlog(settings) || settings.backlog == Backlog::Unknown {
        return Vec::new();
    }
    let mut lists = Vec::new();
    match settings.kind {
        kind if kind.has_sprints() => {
            // Someone can have closed one since the settings came in, or made one and put work in
            // it. Work items tell sooner.
            let known = settings.sprints.iter();
            let known = known.filter(|it| names.is_closed(&it.id.to_string()) != Some(true));
            let mut open: Vec<Sprint> = known.cloned().collect();
            let work = seen.iter();
            let work = work.filter(|it| !it.subtask && !it.is_epic && it.column.is_some());
            let work = work.filter_map(|it| sprints.of(it.item));
            // One that is filtered on stays, or nobody could see that filter.
            let chosen = chosen.iter().copied();
            for id in work.chain(chosen.filter(|id| sprints.is_open(*id))) {
                if !open.iter().any(|sprint| sprint.id == id) {
                    open.extend(names.sprint(&id.to_string()));
                }
            }
            open.sort_by_key(|sprint| !sprint.active);
            let sprint = |it: &Sprint| list(ListKind::Sprint(it.id), &it.name);
            lists.extend(open.iter().map(sprint));
        }
        BoardKind::Kanban => {
            let column = settings.columns.first();
            lists.extend(column.map(|column| list(ListKind::Column, &column.name)));
        }
        _ => lists.push(list(ListKind::Board, "Board")),
    }
    lists.push(list(ListKind::Backlog, "Backlog"));
    lists
}

/// The sprints that aren't closed, by id. Made once, because looking in Jira's JSON for every work
/// item is slow.
struct OpenSprints<'a> {
    field: Option<&'a str>,
    ids: HashMap<String, u64>,
}

impl OpenSprints<'_> {
    fn new(names: &Names) -> OpenSprints<'_> {
        let all = names.sprints().into_iter();
        let open = all.filter(|(_, is_closed)| !is_closed);
        OpenSprints {
            field: names.sprint_field(),
            ids: open.map(|(it, _)| (it.id.to_string(), it.id)).collect(),
        }
    }

    fn is_open(&self, id: u64) -> bool {
        self.ids.contains_key(&id.to_string())
    }

    /// The one that a work item is in now.
    fn of(&self, item: &Facts) -> Option<u64> {
        let mut sprints = item.items(self.field?).iter().rev();
        sprints.find_map(|sprint| self.ids.get(&*sprint.id).copied())
    }
}

/// Whether it can't be a row of a scrum board: a sub-task or an epic.
fn is_no_row(item: &Facts, names: &Names) -> bool {
    let kind = item.first("issuetype");
    let kind = kind.and_then(|kind| names.work_type(&kind.id));
    kind.is_some_and(|kind| kind.is_subtask || kind.is_epic)
}

fn count_elsewhere(
    lists: &mut [List],
    found: &[&Facts],
    index: &Index,
    names: &Names,
    open: &OpenSprints,
) {
    let sprints = lists.iter().enumerate();
    let sprints = sprints.filter_map(|(at, list)| match list.kind {
        ListKind::Sprint(id) => Some((id, at)),
        _ => None,
    });
    let sprints: HashMap<u64, usize> = sprints.collect();
    if sprints.is_empty() {
        return;
    }
    let found: HashSet<u64> = found.iter().map(|item| item.id).collect();
    for item in index.iter().filter(|item| !found.contains(&item.id)) {
        if let Some(sprint) = open.of(item)
            && let Some(at) = sprints.get(&sprint)
            && !is_no_row(item, names)
        {
            lists[*at].elsewhere += 1;
        }
    }
}

/// Which list a work item is in, by the rules in Jira's help.
struct Places<'a> {
    settings: &'a BoardSettings,
    sprints: &'a OpenSprints<'a>,
    /// Work in it is finished, so it isn't in the backlog of a board with sprints.
    last_column: Option<usize>,
    /// The statuses of a kanban backlog.
    statuses: HashSet<&'a str>,
    items: HashSet<u64>,
    epics: bool,
}

impl<'a> Places<'a> {
    fn new(settings: &'a BoardSettings, sprints: &'a OpenSprints<'a>, epics: bool) -> Places<'a> {
        let mut columns = settings.columns.iter();
        Places {
            settings,
            sprints,
            last_column: columns.rposition(|column| !column.statuses.is_empty()),
            statuses: match &settings.backlog {
                Backlog::Statuses(statuses) => statuses.iter().map(String::as_str).collect(),
                _ => HashSet::new(),
            },
            items: match &settings.backlog {
                Backlog::Items(ids) => ids.iter().copied().collect(),
                _ => HashSet::new(),
            },
            epics,
        }
    }

    /// Sub-tasks have a place of their own only on a kanban board.
    fn of(&self, seen: &Seen) -> Option<ListKind> {
        if seen.is_epic && !self.epics {
            return None;
        }
        if self.settings.kind == BoardKind::Kanban {
            let status = seen.item.first("status");
            return match status.is_some_and(|it| self.statuses.contains(&*it.id)) {
                true => Some(ListKind::Backlog),
                false => (seen.column == Some(0) && !seen.old).then_some(ListKind::Column),
            };
        }
        if seen.subtask {
            return None;
        }
        if self.settings.kind.has_sprints() {
            seen.column?;
            let sprint = self.sprints.of(seen.item);
            return match sprint {
                Some(id) => Some(ListKind::Sprint(id)),
                None => (seen.column != self.last_column).then_some(ListKind::Backlog),
            };
        }
        match self.items.contains(&seen.item.id) {
            true => Some(ListKind::Backlog),
            false => (seen.column.is_some() && !seen.old).then_some(ListKind::Board),
        }
    }
}

/// The rows of all lists, with the place of their list as column. A sub-task goes with its parent,
/// and on a kanban board only when both are in the same list.
fn rows<'a>(seen: Vec<Seen<'a>>, places: &Places, lists: &[List]) -> Vec<Draft<'a>> {
    let at: HashMap<ListKind, usize> = lists
        .iter()
        .enumerate()
        .map(|(at, it)| (it.kind, at))
        .collect();
    let place = |it: &Seen| at.get(&places.of(it)?).copied();
    let own: Vec<Option<usize>> = seen.iter().map(place).collect();
    // Only those with sub-tasks matter.
    let wanted = seen.iter().filter(|it| it.subtask);
    let wanted: HashSet<u64> = wanted.filter_map(Seen::parent_id).collect();
    let parents = seen.iter().zip(&own);
    let parents = parents.filter(|(it, _)| !it.subtask && wanted.contains(&it.item.id));
    let parents: HashMap<u64, usize> = parents
        .filter_map(|(it, own)| Some((it.item.id, (*own)?)))
        .collect();
    let is_kanban = places.settings.kind == BoardKind::Kanban;
    let mut rows = Vec::with_capacity(seen.len());
    let mut subtasks: HashMap<u64, Vec<Seen>> = HashMap::new();
    for (it, own) in seen.into_iter().zip(own) {
        if it.subtask
            && let Some(parent) = it.parent_id()
            && let Some(list) = parents.get(&parent)
            && (!is_kanban || own == Some(*list))
        {
            subtasks.entry(parent).or_default().push(it);
        } else if let Some(column) = own {
            rows.push(Draft {
                card: it,
                column,
                subtasks: Vec::new(),
            });
        }
    }
    let parents = rows.iter_mut();
    for row in parents.filter(|row| wanted.contains(&row.card.item.id)) {
        row.subtasks = subtasks.remove(&row.card.item.id).unwrap_or_default();
    }
    rows
}

struct Estimates<'a> {
    field: Option<&'a str>,
    names: &'a Names,
}

impl Estimates<'_> {
    fn of(&self, item: &Facts) -> Option<f64> {
        match item.get(self.field?)? {
            Fact::Number(number) => Some(*number),
            _ => None,
        }
    }

    /// 0 for to do, 1 for in progress and 2 for done.
    fn category(&self, item: &Facts) -> usize {
        let status = item.first("status");
        match status.and_then(|status| self.names.status_category(&status.id)) {
            Some("done") => 2,
            Some("indeterminate") => 1,
            _ => 0,
        }
    }

    fn add(&self, sums: &mut Sums, item: &Facts) {
        self.put(sums, self.category(item), self.of(item));
    }

    fn put(&self, sums: &mut Sums, category: usize, estimate: Option<f64>) {
        let Some(estimate) = estimate else {
            sums.without += usize::from(self.field.is_some());
            return;
        };
        *match category {
            0 => &mut sums.to_do,
            1 => &mut sums.in_progress,
            _ => &mut sums.done,
        } += estimate;
    }
}

fn count_people(lists: &mut [List], rows: &[Draft], estimates: &Estimates) {
    let mut loads: HashMap<(usize, Option<&str>), Load> = HashMap::new();
    for Draft { card, column, .. } in rows {
        if !matches!(lists[*column].kind, ListKind::Sprint(_)) {
            continue;
        }
        let who = card.assignee;
        let load = loads.entry((*column, who.map(|who| who.id)));
        let load = load.or_insert_with(|| Load {
            person: who.map(|Ref { id, name }| Named {
                id: id.into(),
                name: name.into(),
            }),
            items: 0,
            estimate: 0.0,
        });
        load.items += 1;
        load.estimate += estimates.of(card.item).unwrap_or_default();
    }
    for ((list, _), load) in loads {
        lists[list].people.push(load);
    }
    for list in lists {
        list.people.sort_by(|a, b| {
            let name = |load: &Load| {
                let person = load.person.as_ref();
                person.map(|it| (it.name.to_lowercase(), it.id.clone()))
            };
            let last = a.person.is_none().cmp(&b.person.is_none());
            last.then(b.estimate.total_cmp(&a.estimate))
                .then(b.items.cmp(&a.items))
                .then_with(|| name(a).cmp(&name(b)))
        });
    }
}

fn group(id: Option<&str>, name: &str) -> Group {
    Group {
        id: id.map(String::from),
        name: name.into(),
        colour: None,
        space: None,
        start: None,
        end: None,
        counts: [0; 3],
        sums: Sums::default(),
    }
}

/// Whether someone marked it as done.
fn is_epic_done(epic: &Facts, names: &Names) -> bool {
    let space = epic.first("project");
    if space.is_some_and(|space| names.is_team_managed(&space.id)) {
        let status = epic.first("status");
        return status.is_some_and(|status| names.is_done(&status.id));
    }
    // In a company-managed space only "Epic Status" says so. It has this word on every site.
    let status = names.field_of_type("gh-epic-status");
    let status = status.and_then(|field| epic.first(field));
    status.is_some_and(|status| &*status.name == "Done")
}

/// An epic that a report can be about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EpicOfBoard {
    pub id: u64,
    pub key: String,
    pub name: String,
    pub is_done: bool,
}

/// The epics on a board and those of the work on it, by rank. The ones that aren't done are first.
pub fn epics_of(
    settings: &BoardSettings,
    items: &[u64],
    index: &Index,
    names: &Names,
) -> Vec<EpicOfBoard> {
    let here = items.iter().filter_map(|id| index.item(*id));
    let mut ids: Vec<u64> = here
        .flat_map(|it| [Some(it.id), it.parent()])
        .flatten()
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let is_epic = |it: &&Facts| {
        let kind = it.first("issuetype");
        let kind = kind.and_then(|kind| names.work_type(&kind.id));
        kind.is_some_and(|kind| kind.is_epic)
    };
    let epics = ids.iter().filter_map(|id| index.item(*id));
    let mut epics: Vec<&Facts> = epics.filter(is_epic).collect();
    Bound::by_rank(&settings.rank_field, names).sort(&mut epics, index);
    let epics = epics.into_iter().map(|epic| {
        let id = epic.id.to_string();
        let about = Ref {
            id: &id,
            name: &epic.key,
        };
        EpicOfBoard {
            id: epic.id,
            key: epic.key.to_string(),
            name: title(about, index).into(),
            is_done: is_epic_done(epic, names),
        }
    });
    let mut epics: Vec<_> = epics.collect();
    epics.sort_by_key(|epic| epic.is_done);
    epics
}

/// The epics that aren't done, by rank.
fn epics<'a>(
    seen: impl Iterator<Item = &'a Seen<'a>>,
    settings: &BoardSettings,
    index: &Index,
    names: &Names,
) -> Vec<Group> {
    let colour = names.colour_field();
    let epics = seen.map(|it| it.item);
    let mut epics: Vec<&Facts> = epics.filter(|it| !is_epic_done(it, names)).collect();
    Bound::by_rank(&settings.rank_field, names).sort(&mut epics, index);
    let start = start_field(&names.fields());
    let epics = epics.into_iter().map(|epic| {
        let id = epic.id.to_string();
        let about = Ref {
            id: &id,
            name: &epic.key,
        };
        let colour = colour.and_then(|field| epic.get(field));
        let space = epic.first("project");
        Group {
            colour: match colour {
                Some(Fact::Text(colour)) => Some(colour.to_string()),
                _ => None,
            },
            space: space.map(|space| space.id.to_string()),
            start: start.as_deref().and_then(|field| day(epic, field)),
            end: day(epic, "duedate"),
            ..group(Some(&id), title(about, index))
        }
    });
    epics.collect()
}

fn day(item: &Facts, field: &str) -> Option<NaiveDate> {
    match item.get(field)? {
        Fact::Date(day) => Some(*day),
        _ => None,
    }
}

/// Counts the work of each epic and each unreleased version of these spaces.
fn groups<'a>(
    work: impl Iterator<Item = &'a Seen<'a>>,
    mut epics: Vec<Group>,
    spaces: &HashSet<&str>,
    estimates: &Estimates,
) -> (Vec<Group>, Vec<Group>) {
    let versions = estimates.names.unreleased();
    let versions = versions.filter(|(_, _, space, _)| spaces.contains(&**space));
    let day = |json: &Value| json.as_str()?.parse().ok();
    let versions = versions.map(|(id, name, space, json)| Group {
        space: Some(space),
        start: day(&json["startDate"]),
        end: day(&json["releaseDate"]),
        ..group(Some(id), name)
    });
    let mut versions: Vec<Group> = versions.collect();
    epics.push(group(None, "No epic"));
    versions.push(group(None, "No version"));
    // The one without an id is the last.
    let places = |groups: &[Group]| -> HashMap<String, usize> {
        let ids = groups.iter().enumerate();
        ids.filter_map(|(at, group)| Some((group.id.clone()?, at)))
            .collect()
    };
    let (epic_at, version_at) = (places(&epics), places(&versions));
    let (no_epic, no_version) = (epics.len() - 1, versions.len() - 1);
    for it in work {
        let (category, estimate) = (estimates.category(it.item), estimates.of(it.item));
        let count = |group: &mut Group| {
            group.counts[category] += 1;
            estimates.put(&mut group.sums, category, estimate);
        };
        let at = match it.epic {
            Some(epic) => epic_at.get(epic.id).copied(),
            None => Some(no_epic),
        };
        if let Some(at) = at {
            count(&mut epics[at]);
        }
        let its = it.item.items("fixVersions");
        if its.is_empty() {
            count(&mut versions[no_version]);
        }
        for at in its.iter().filter_map(|it| version_at.get(&*it.id)) {
            count(&mut versions[*at]);
        }
    }
    (epics, versions)
}

/// Where in a list something is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Top,
    Bottom,
    Before(u64),
    After(u64),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dropped {
    pub steps: Vec<Step>,
    /// Work items that need another status, with those of the column, the first choice first. They
    /// come apart, because a status can ask for a form.
    pub to_status: Vec<(u64, Vec<String>)>,
    /// Those that get a rank, in this order, and where. The steps say it too, but not every work
    /// item in `to_status` can go there, and then the others need new ranks.
    pub ranked: Vec<u64>,
    pub place: Option<Place>,
}

/// What dropping these work items here means, as steps for
/// [`add_chain`](crate::store::Store::add_chain). They keep the order in which the page has them.
/// Sub-tasks follow their parent, so on their own they can only get another status.
pub fn drop(
    page: &BacklogPage,
    settings: &BoardSettings,
    index: &Index,
    names: &Names,
    items: &[u64],
    list: &ListKind,
    spot: Spot,
) -> Dropped {
    let mut dropped = Dropped::default();
    let Some(list) = page.lists.iter().find(|it| it.kind == *list) else {
        return dropped;
    };
    let rows = page.lists.iter().flat_map(|list| &list.rows);
    let ids = rows.flat_map(|row| [row.id].into_iter().chain(row.subtasks.iter().copied()));
    let order: HashMap<u64, usize> = ids.enumerate().map(|(at, id)| (id, at)).collect();
    let mut items: Vec<&Facts> = items.iter().filter_map(|id| index.item(*id)).collect();
    items.sort_by_key(|item| order.get(&item.id).copied().unwrap_or(usize::MAX));
    items.dedup_by_key(|item| item.id);

    let is_subtask = |item: &Facts| {
        let kind = item.first("issuetype");
        let kind = kind.and_then(|kind| names.work_type(&kind.id));
        kind.is_some_and(|kind| kind.is_subtask)
    };
    let open = OpenSprints::new(names);
    let step = |item: u64, change| Step {
        item,
        change,
        after: Vec::new(),
    };
    for item in &items {
        match list.kind {
            _ if settings.kind == BoardKind::Kanban => {
                let statuses = match (list.kind, &settings.backlog) {
                    (ListKind::Backlog, Backlog::Statuses(statuses)) => statuses,
                    _ => match settings.columns.first() {
                        Some(column) => &column.statuses,
                        None => continue,
                    },
                };
                // Nothing can go to a column without statuses.
                if statuses.is_empty() {
                    return Dropped::default();
                }
                let status = item.first("status");
                if !status.is_some_and(|now| statuses.iter().any(|it| **it == *now.id)) {
                    dropped.to_status.push((item.id, statuses.clone()));
                }
            }
            _ if is_subtask(item) => {}
            ListKind::Sprint(_) | ListKind::Backlog if settings.kind.has_sprints() => {
                let Some(field) = names.sprint_field() else {
                    continue;
                };
                let json = |id: Option<u64>| {
                    let known = |id: u64| {
                        let here = settings.sprints.iter().find(|it| it.id == id).cloned();
                        here.or_else(|| names.sprint(&id.to_string()))
                    };
                    let sprint = id.and_then(known);
                    sprint.map_or(Value::Null, |it| it.in_work_item())
                };
                let to = match list.kind {
                    ListKind::Sprint(id) => Some(id),
                    _ => None,
                };
                let from = open.of(item);
                if from != to {
                    let change = Change::Field {
                        field: field.into(),
                        name: names.field_name(field).into(),
                        from: json(from),
                        to: json(to),
                    };
                    dropped.steps.push(step(item.id, change));
                }
            }
            _ => {
                let on = list.kind == ListKind::Board;
                let is_on =
                    !matches!(&settings.backlog, Backlog::Items(ids) if ids.contains(&item.id));
                if on != is_on {
                    let board = settings.id.clone();
                    dropped
                        .steps
                        .push(step(item.id, Change::OnBoard { board, on }));
                }
            }
        }
    }

    let ranked: Vec<u64> = items
        .iter()
        .filter(|it| !is_subtask(it))
        .map(|it| it.id)
        .collect();
    if !page.is_ranked || ranked.is_empty() {
        return dropped;
    }
    // Also past the rows that a filter hides.
    let ids = &list.all;
    let find = |id| ids.iter().position(|it| *it == id);
    let at = match spot {
        Spot::Top => Some(0),
        Spot::Bottom => Some(ids.len()),
        Spot::Before(id) => find(id),
        Spot::After(id) => find(id).map(|at| at + 1),
    };
    // The rank of a sub-task says nothing about the place of other rows.
    let counts = |id| index.item(id).is_some_and(|item| !is_subtask(item));
    let moving = ranked.iter().copied().collect();
    let place = at.and_then(|at| rank::place(ids, at, &moving, counts));
    let changes =
        place.and_then(|place| rank::changes(&settings.rank_field, &ranked, place, index));
    (dropped.ranked, dropped.place) = (ranked, place);
    let changes = changes.into_iter().flatten();
    dropped
        .steps
        .extend(changes.map(|(item, change)| step(item, change)));
    dropped
}

#[cfg(test)]
mod tests;
