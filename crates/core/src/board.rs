//! What is on a board: its settings, how someone looks at it, and the columns, swimlanes and
//! cards that follow from those and the local copy.

pub(crate) mod face;
pub(crate) mod filters;
pub(crate) mod refresh;
pub(crate) mod time_in_column;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    ask::SprintChoice,
    backlog::BacklogView,
    edits::Transition,
    facts::{Basics, Fact, Facts, Index, Named, time},
    jql::{Bound, Names, NotLocal, WorkType, parse, write},
    query::{Basic, Control, FieldFilter, Test},
    rows,
};

use face::Faces;
pub use face::{Cover, Face, MOST_FIELDS, fields_to_show};
pub use time_in_column::{StatusChange, days_in_column, dots};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BoardKind {
    Kanban,
    Scrum,
    /// Of a team-managed space, which can turn these on and off.
    Team {
        sprints: bool,
        backlog: bool,
    },
}

impl BoardKind {
    pub fn has_sprints(self) -> bool {
        matches!(
            self,
            BoardKind::Scrum | BoardKind::Team { sprints: true, .. }
        )
    }
}

/// What the limits of the columns count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LimitCounts {
    None,
    All,
    WithoutSubtasks,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    /// Their ids.
    pub statuses: Vec<String>,
    pub min: Option<u32>,
    pub max: Option<u32>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomFilter {
    pub id: u64,
    pub name: String,
    pub jql: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sprint {
    pub id: u64,
    pub name: String,
    pub goal: Option<String>,
    pub end: Option<DateTime<Utc>>,
    /// Otherwise it is a future one. An older Jirst kept only the active ones, without this.
    #[serde(default = "yes")]
    pub active: bool,
    #[serde(default)]
    pub start: Option<DateTime<Utc>>,
    /// The id of the board it was made on, which can be another one. 0 when Jira doesn't tell.
    #[serde(default)]
    pub board: u64,
    /// When someone closed it.
    #[serde(default)]
    pub completed: Option<DateTime<Utc>>,
}

impl Sprint {
    /// `json` is from the list of a board or from a work item.
    pub(crate) fn of(id: &str, name: &str, json: &Value) -> Option<Sprint> {
        let at = |name: &str| time(json[name].as_str()?);
        let board = json["originBoardId"].as_u64();
        Some(Sprint {
            id: id.parse().ok()?,
            name: name.into(),
            goal: json["goal"]
                .as_str()
                .filter(|goal| !goal.trim().is_empty())
                .map(String::from),
            end: at("endDate"),
            active: json["state"] == "active",
            start: at("startDate"),
            board: board.or(json["boardId"].as_u64()).unwrap_or_default(),
            completed: at("completeDate"),
        })
    }

    /// As a work item has it, for a [`Change::Field`](crate::edits::Change::Field).
    pub(crate) fn in_work_item(&self) -> Value {
        let choice = SprintChoice {
            id: self.id,
            name: self.name.clone(),
            active: self.active,
            board: String::new(),
            board_id: self.board,
        };
        choice.json()
    }
}

fn yes() -> bool {
    true
}

/// What isn't on the board yet, on boards without sprints.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Backlog {
    None,
    /// Of a kanban board. Without statuses, its backlog is off.
    Statuses(Vec<String>),
    Items(Vec<u64>),
    /// There is one, and Jira doesn't tell what is in it.
    Unknown,
}

/// What Jira has stored about a board. Everyone gets the same.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardSettings {
    pub id: String,
    pub kind: BoardKind,
    /// The query of its filter. `None` when Jira doesn't show us that.
    pub filter: Option<String>,
    /// Its id, which a copy from before this has after the next refresh.
    #[serde(default)]
    pub filter_id: Option<String>,
    pub sub_filter: Option<String>,
    /// Without the backlog of a kanban board.
    pub columns: Vec<Column>,
    pub limits: LimitCounts,
    pub custom_filters: Vec<CustomFilter>,
    /// The active and future ones, in Jira's order.
    #[serde(alias = "active_sprints")]
    pub sprints: Vec<Sprint>,
    pub backlog: Backlog,
    pub rank_field: String,
    /// The field with the estimate that this board counts. A team-managed board doesn't tell.
    pub estimate: Option<String>,
}

impl BoardSettings {
    pub fn active_sprints(&self) -> impl Iterator<Item = &Sprint> {
        self.sprints.iter().filter(|sprint| sprint.active)
    }

    /// The last one that has statuses. Work in it is finished, as in Jira's own reports.
    pub fn last_column(&self) -> Option<&Column> {
        let mut columns = self.columns.iter();
        columns.rfind(|column| !column.statuses.is_empty())
    }
}

/// So a view of another version of Jirst loses only what this one can't read.
pub(crate) fn or_default<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
    from: D,
) -> Result<T, D::Error> {
    let value = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

/// The same for something that is on until someone turns it off.
fn or_yes<'de, D: Deserializer<'de>>(from: D) -> Result<bool, D::Error> {
    let value = serde_json::Value::deserialize(from)?;
    Ok(value.as_bool().unwrap_or(true))
}

/// How this person looks at this board. Jira doesn't share its own version of this.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardView {
    #[serde(deserialize_with = "or_default")]
    pub filters: Filters,
    #[serde(deserialize_with = "or_default")]
    pub swimlanes: Swimlanes,
    /// Whether "Unassigned" comes above the people, with a swimlane per assignee.
    #[serde(deserialize_with = "or_default")]
    pub unassigned_first: bool,
    /// For [`Swimlanes::Queries`].
    #[serde(deserialize_with = "or_default")]
    pub queries: Vec<NamedQuery>,
    /// The id of any other field, for [`Swimlanes::Field`].
    #[serde(deserialize_with = "or_default")]
    pub group_field: String,
    #[serde(deserialize_with = "or_default")]
    pub colours: Colours,
    #[serde(deserialize_with = "or_default")]
    pub hide_done_after: HideDone,
    /// `None` leaves it to the board: in their parent when it has one space.
    #[serde(deserialize_with = "or_default")]
    pub subtasks: Option<Subtasks>,
    /// Whether epics are cards on a kanban board. `None` guesses.
    #[serde(deserialize_with = "or_default")]
    pub epics: Option<bool>,
    #[serde(deserialize_with = "or_default")]
    pub collapsed_columns: Vec<String>,
    #[serde(deserialize_with = "or_default")]
    pub collapsed_lanes: Vec<String>,
    /// What every card has, except what someone turned off.
    #[serde(deserialize_with = "or_default")]
    pub hidden: Vec<CardField>,
    /// Ids of the fields that cards show, at most [`MOST_FIELDS`].
    #[serde(deserialize_with = "or_default")]
    pub fields: Vec<String>,
    /// Whether cards show how long they are in their column. `None` leaves it to the board: on
    /// without sprints.
    #[serde(deserialize_with = "or_default")]
    pub days: Option<bool>,
    #[serde(deserialize_with = "or_yes")]
    pub estimate: bool,
    #[serde(deserialize_with = "or_yes")]
    pub links: bool,
    #[serde(deserialize_with = "or_yes")]
    pub covers: bool,
    #[serde(deserialize_with = "or_yes")]
    pub development: bool,
    #[serde(deserialize_with = "or_default")]
    pub backlog: BacklogView,
}

/// What a card has shows, until someone turns it off.
impl Default for BoardView {
    fn default() -> BoardView {
        BoardView {
            filters: Filters::default(),
            swimlanes: Swimlanes::default(),
            unassigned_first: false,
            queries: Vec::new(),
            group_field: String::new(),
            colours: Colours::default(),
            hide_done_after: HideDone::default(),
            subtasks: None,
            epics: None,
            collapsed_columns: Vec::new(),
            collapsed_lanes: Vec::new(),
            hidden: Vec::new(),
            fields: Vec::new(),
            days: None,
            estimate: true,
            links: true,
            covers: true,
            development: true,
            backlog: BacklogView::default(),
        }
    }
}

impl BoardView {
    /// Where sub-tasks go on a board with work items of this many spaces.
    pub fn subtasks_on(&self, spaces: usize) -> Subtasks {
        self.subtasks.unwrap_or(match spaces {
            0 | 1 => Subtasks::InParent,
            _ => Subtasks::AsCards,
        })
    }
}

/// Any value within a field, and all fields together. Empty ones don't filter.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filters {
    pub text: String,
    /// Account ids. `None` is "Unassigned".
    pub assignees: Vec<Option<String>>,
    /// Ids of work items. `None` is "No parent". A sub-task counts for the parent of its parent.
    pub parents: Vec<Option<String>>,
    /// `None` is "No label".
    pub labels: Vec<Option<String>>,
    /// Names, because every team-managed space has its own "Task".
    pub work_types: Vec<String>,
    /// Ids. One that isn't active any more doesn't count.
    pub sprints: Vec<u64>,
    /// Ids of custom filters. A card has to match them all.
    pub custom: Vec<u64>,
    /// Other fields, and what the lists above can't say, such as "is not". Never an empty test,
    /// and never a field that has something in its own list. See [`Filters::set`].
    #[serde(deserialize_with = "or_default")]
    pub more: Vec<FieldFilter>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Swimlanes {
    #[default]
    None,
    Assignee,
    Epic,
    Stories,
    Priority,
    Queries,
    Space,
    /// By [`BoardView::group_field`].
    Field,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedQuery {
    pub name: String,
    pub jql: String,
}

/// What a card shows until someone hides it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CardField {
    WorkType,
    Key,
    Parent,
    Priority,
    Assignee,
}

/// When finished work leaves a board without sprints.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HideDone {
    /// This many days after its last change.
    After(u16),
    Never,
}

impl Default for HideDone {
    fn default() -> HideDone {
        HideDone::After(14)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Subtasks {
    InParent,
    AsCards,
}

/// What the colour of a card says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColourBy {
    #[default]
    Off,
    WorkType,
    Priority,
    Assignee,
    Queries,
}

/// The colours of the cards. Keeps what was chosen for each way, as Jira does. The maps hold
/// only what differs from [`Colours::of_work_type`] and the others.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Colours {
    #[serde(deserialize_with = "or_default")]
    pub by: ColourBy,
    /// By name, as in [`Filters::work_types`].
    #[serde(deserialize_with = "or_default")]
    pub work_types: BTreeMap<String, CardColour>,
    /// By id.
    #[serde(deserialize_with = "or_default")]
    pub priorities: BTreeMap<String, CardColour>,
    /// By account id.
    #[serde(deserialize_with = "or_default")]
    pub assignees: BTreeMap<String, CardColour>,
    /// The first that matches gives the colour.
    #[serde(deserialize_with = "or_default")]
    pub queries: Vec<ColourQuery>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColourQuery {
    pub jql: String,
    pub colour: CardColour,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CardColour {
    Red,
    Orange,
    Yellow,
    Green,
    Teal,
    Blue,
    LightBlue,
    Purple,
    Grey,
}

impl CardColour {
    pub const ALL: [CardColour; 9] = [
        CardColour::Red,
        CardColour::Orange,
        CardColour::Yellow,
        CardColour::Green,
        CardColour::Teal,
        CardColour::Blue,
        CardColour::LightBlue,
        CardColour::Purple,
        CardColour::Grey,
    ];

    /// About how it looks, to find the one nearest to a colour of Jira.
    fn rgb(self) -> [i32; 3] {
        match self {
            CardColour::Red => [0xd0, 0x44, 0x37],
            CardColour::Orange => [0xf7, 0x92, 0x32],
            CardColour::Yellow => [0xf6, 0xc3, 0x42],
            CardColour::Green => [0x4b, 0xa8, 0x5c],
            CardColour::Teal => [0x2a, 0xa5, 0xa0],
            CardColour::Blue => [0x2f, 0x6f, 0xd0],
            CardColour::LightBlue => [0x7a, 0xb8, 0xf0],
            CardColour::Purple => [0x8a, 0x55, 0xc8],
            CardColour::Grey => [0x88, 0x88, 0x88],
        }
    }

    /// The one of these that is nearest to a colour such as `#d04437`.
    fn nearest(hex: &str, all: &[CardColour]) -> Option<CardColour> {
        let hex = hex.strip_prefix('#').filter(|hex| hex.len() == 6)?;
        let hex = i32::from_str_radix(hex, 16).ok()?;
        let distance = |colour: &CardColour| -> i32 {
            let theirs = [hex >> 16, hex >> 8 & 0xff, hex & 0xff];
            let parts = theirs.into_iter().zip(colour.rgb());
            parts.map(|(one, other)| (one - other).pow(2)).sum()
        };
        all.iter().copied().min_by_key(distance)
    }

    /// One that is always the same for this text, on every computer and in every version.
    /// Never grey, which is for the rest.
    fn steady(text: &str) -> CardColour {
        let mix = |hash: u32, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        let hash = text.bytes().fold(0x811c_9dc5, mix);
        // The last bytes barely reach the high bits, and the modulo sees only the low ones.
        let hash = hash ^ hash >> 15;
        CardColour::ALL[hash as usize % (CardColour::ALL.len() - 1)]
    }
}

impl Colours {
    /// Those of Jira's own types are as in Jira, whatever language the site is in.
    pub fn of_work_type(&self, id: &str, name: &str, names: &Names) -> CardColour {
        if let Some(changed) = self.work_types.get(name) {
            return *changed;
        }
        let kind = names.work_type(id);
        if kind.is_some_and(|kind| kind.is_subtask) {
            return CardColour::LightBlue;
        }
        match kind.map(|kind| kind.jql_name.to_lowercase()).as_deref() {
            Some("task") => CardColour::Blue,
            Some("bug") => CardColour::Red,
            Some("story") => CardColour::Purple,
            // Jira picks any. Without this it is the blue of tasks.
            Some("epic") => CardColour::Orange,
            _ => CardColour::steady(name),
        }
    }

    pub fn of_priority(&self, id: &str, names: &Names) -> CardColour {
        if let Some(changed) = self.priorities.get(id) {
            return *changed;
        }
        // Jira's own are two reds and two greys, which look the same here. So each gets the
        // nearest one that a higher priority doesn't have, and grey stays for the rest.
        let [all @ .., _] = CardColour::ALL;
        let mut free = all.to_vec();
        for (other, _) in names.priorities() {
            let colour = names.priority_colour(other);
            let colour = colour.and_then(|hex| CardColour::nearest(hex, &free));
            if other == id {
                return colour.unwrap_or(CardColour::Grey);
            }
            free.retain(|it| Some(*it) != colour);
        }
        CardColour::Grey
    }

    pub fn of_assignee(&self, id: &str) -> CardColour {
        let changed = self.assignees.get(id).copied();
        changed.unwrap_or_else(|| CardColour::steady(id))
    }
}

/// What Jira said about a query that Jirst can't answer.
#[derive(Clone, PartialEq, Eq)]
pub enum Answer {
    Ids {
        /// In Jira's order, each one once.
        ids: Vec<u64>,
        at: DateTime<Utc>,
    },
    /// Jira's own words, for the screen only.
    Refused { message: String },
}

/// Jira's answers for one board, by query. The board's own filter is the query "".
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Answers(HashMap<String, Answer>);

impl Answers {
    pub fn get(&self, jql: &str) -> Option<&Answer> {
        self.0.get(jql)
    }

    /// The queries that Jira answered.
    pub fn queries(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }
}

impl FromIterator<(String, Answer)> for Answers {
    fn from_iter<I: IntoIterator<Item = (String, Answer)>>(all: I) -> Answers {
        Answers(all.into_iter().collect())
    }
}

/// A board, ready to draw.
pub struct Board {
    pub columns: Vec<ColumnHead>,
    /// Without the empty ones, so a board without cards has none.
    pub lanes: Vec<Lane>,
    pub options: FilterOptions,
    /// Everyone with work on it, by name. The filters of this person don't change it.
    pub people: Vec<Workload>,
    /// The cards and their sub-tasks, without the filters of this person.
    pub items: Vec<u64>,
    pub notes: Vec<Note>,
    /// How many cards aren't here because they were finished a while ago.
    pub hidden_done: usize,
    /// The queries that Jira has to answer, also when it did before. "" is the board's own filter.
    pub asks: Vec<String>,
    /// Ids of the spaces its work items are in.
    pub spaces: Vec<String>,
    /// Whether people decide the order of its cards. See [`is_ranked`].
    pub is_ranked: bool,
}

pub struct ColumnHead {
    pub name: String,
    /// Cards without the filters of this person.
    pub total: usize,
    /// Cards with them.
    pub shown: usize,
    /// What the limit looks at. Filters don't change it.
    pub counted: usize,
    pub limit: Limit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    Fine,
    Over,
    Under,
}

pub struct Lane {
    /// Stays the same while it is about the same thing. "" is the lane for the rest.
    pub id: String,
    /// Empty without swimlanes.
    pub title: String,
    /// The work item that the lane is about.
    pub item: Option<u64>,
    pub count: usize,
    /// One per column.
    pub cells: Vec<Vec<Card>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: u64,
    /// The ones to show in this card.
    pub subtasks: Vec<u64>,
    pub parent_key: Option<Arc<str>>,
    pub colour: Option<CardColour>,
    pub face: Face,
}

/// What there is to filter on, by name. `None` stands for an empty field and comes last.
#[derive(Default)]
pub struct FilterOptions {
    pub assignees: Vec<Option<Named>>,
    pub parents: Vec<Option<Named>>,
    pub labels: Vec<Option<Named>>,
    /// The id is of one of the types with this name. [`Filters`] takes the name.
    pub work_types: Vec<Named>,
    /// Ids of the cards themselves, for what they can show.
    pub cards: Vec<u64>,
}

/// How many work items someone has on a board, by what kind of status they are in. Sub-tasks count
/// too.
pub struct Workload {
    /// `None` is "Unassigned", which comes last.
    pub who: Option<Named>,
    pub to_do: usize,
    pub in_progress: usize,
    pub done: usize,
}

/// Something about the board that isn't as in Jira, or not yet.
#[derive(Clone, PartialEq, Eq)]
pub enum Note {
    /// The part is empty when it is about the whole query.
    AnsweredByJira {
        part: String,
        at: DateTime<Utc>,
    },
    BacklogUnknown,
    /// Jira hasn't answered this query yet. "" is the board's own filter.
    NeedsJira {
        jql: String,
        part: String,
    },
    Refused {
        jql: String,
        message: String,
    },
    /// We guessed that these aren't on the board.
    EpicsLeftOut {
        count: usize,
    },
    OnlyCopiedSpaces,
    /// Jira found these, and they aren't in the local copy.
    NotCopied {
        count: usize,
    },
    /// A query looks at this custom field, and Jira can find values in it that it doesn't show.
    HiddenValues {
        field: String,
    },
}

/// The work items that a query finds.
pub(crate) enum Found<'a> {
    Here(Bound),
    AtJira(&'a [u64], HashSet<u64>),
}

impl Found<'_> {
    fn has(&self, item: &Facts) -> bool {
        match self {
            Found::Here(bound) => bound.matches(item),
            Found::AtJira(_, ids) => ids.contains(&item.id),
        }
    }
}

/// Answers the queries of a board, and keeps what there is to say about that.
pub(crate) struct Queries<'a> {
    index: &'a Index,
    names: &'a Names,
    answers: &'a Answers,
    now: DateTime<Utc>,
    notes: Vec<Note>,
    asks: Vec<String>,
    not_copied: HashSet<u64>,
    custom_fields: HashSet<Arc<str>>,
}

impl<'a> Queries<'a> {
    pub fn new(
        index: &'a Index,
        names: &'a Names,
        answers: &'a Answers,
        now: DateTime<Utc>,
    ) -> Queries<'a> {
        Queries {
            index,
            names,
            answers,
            now,
            notes: Vec::new(),
            asks: Vec::new(),
            not_copied: HashSet::new(),
            custom_fields: HashSet::new(),
        }
    }

    /// What the filter of the board finds, in its order. `None` while there is no answer.
    pub fn filter(&mut self, settings: &BoardSettings, is_ranked: bool) -> Option<Vec<&'a Facts>> {
        let index = self.index;
        Some(match self.run("", settings.filter.as_deref())? {
            Found::Here(bound) => {
                let mut found = index.iter().filter(|item| bound.matches(item)).collect();
                bound.sort(&mut found, index);
                found
            }
            Found::AtJira(ids, _) => {
                let mut found = ids.iter().filter_map(|id| index.item(*id)).collect();
                if is_ranked {
                    // Someone can have moved cards since Jira answered.
                    Bound::by_rank(&settings.rank_field, self.names).sort(&mut found, index);
                }
                found
            }
        })
    }

    /// Everything there is to say, and the queries for Jira.
    pub fn finish(
        self,
        settings: &BoardSettings,
        epics_left_out: usize,
    ) -> (Vec<Note>, Vec<String>) {
        let names = self.names;
        let mut notes = self.notes;
        if settings.backlog == Backlog::Unknown {
            notes.push(Note::BacklogUnknown);
        }
        if epics_left_out > 0 {
            let count = epics_left_out;
            notes.push(Note::EpicsLeftOut { count });
        }
        if names.only_some_spaces() {
            notes.push(Note::OnlyCopiedSpaces);
        }
        if !self.not_copied.is_empty() {
            let count = self.not_copied.len();
            notes.push(Note::NotCopied { count });
        }
        let fields = self.custom_fields.iter().map(|id| names.field_name(id));
        let mut fields: Vec<String> = fields.map(String::from).collect();
        fields.sort();
        notes.extend(fields.into_iter().map(|field| Note::HiddenValues { field }));
        (notes, self.asks)
    }

    /// `None` while there is no answer. `ask` is what Jira's answer is stored under.
    fn run(&mut self, ask: &str, jql: Option<&str>) -> Option<Found<'a>> {
        let bound = jql.and_then(|jql| parse(jql).ok());
        let bound = bound.map(|query| query.bind(self.names, self.index, self.now));
        let part = match bound {
            Some(Ok(bound)) => {
                self.custom_fields.extend(bound.custom_fields());
                return Some(Found::Here(bound));
            }
            Some(Err(error)) => error.part,
            None => String::new(),
        };
        if !self.asks.iter().any(|known| known == ask) {
            self.asks.push(ask.into());
        }
        let jql = ask.to_string();
        let (note, found) = match self.answers.get(ask) {
            None => (Note::NeedsJira { jql, part }, None),
            Some(Answer::Refused { message }) => {
                let message = message.clone();
                (Note::Refused { jql, message }, None)
            }
            Some(Answer::Ids { ids, at }) => {
                let missing = ids.iter().filter(|id| self.index.item(**id).is_none());
                self.not_copied.extend(missing);
                let found = Found::AtJira(ids, ids.iter().copied().collect());
                (Note::AnsweredByJira { part, at: *at }, Some(found))
            }
        };
        // Two queries can have the same part. The oldest answer says how old the board can be.
        if let Note::AnsweredByJira { part, at } = &note {
            for known in &mut self.notes {
                if let Note::AnsweredByJira {
                    part: same,
                    at: oldest,
                } = known
                    && same == part
                {
                    *oldest = *at.min(oldest);
                    return found;
                }
            }
        }
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
        found
    }
}

/// Something with an id, such as a person or a priority.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ref<'a> {
    pub id: &'a str,
    pub name: &'a str,
}

impl<'a> From<&'a Named> for Ref<'a> {
    fn from(named: &'a Named) -> Ref<'a> {
        Ref {
            id: &named.id,
            name: &named.name,
        }
    }
}

/// All that a board needs to know about a work item. Reading each one once is several times
/// faster than looking things up at every step.
pub(crate) struct Seen<'a> {
    pub item: &'a Facts,
    pub subtask: bool,
    pub is_epic: bool,
    /// Its id, or "" without one.
    status: &'a str,
    pub column: Option<usize>,
    /// Finished so long ago that it doesn't show.
    pub old: bool,
    parent: Option<Ref<'a>>,
    /// The parent that filters and swimlanes go by. For a sub-task that is the epic of its story.
    pub epic: Option<Ref<'a>>,
    work_type: Option<Ref<'a>>,
    pub assignee: Option<Ref<'a>>,
    labels: &'a [Named],
    /// Whether the filters of this person let it through.
    accepted: bool,
    /// What its lane is about. `None` is the rest.
    lane: Option<Ref<'a>>,
    colour: Option<CardColour>,
}

impl Seen<'_> {
    pub fn parent_id(&self) -> Option<u64> {
        self.parent?.id.parse().ok()
    }
}

pub(crate) struct Draft<'a> {
    pub card: Seen<'a>,
    pub column: usize,
    pub subtasks: Vec<Seen<'a>>,
}

impl Draft<'_> {
    /// Someone who finds a card wants all of it, and otherwise only what matches.
    pub fn is_let_through(&mut self) -> bool {
        self.card.accepted || {
            self.subtasks.retain(|subtask| subtask.accepted);
            !self.subtasks.is_empty()
        }
    }
}

/// Whether the cards are in the order that people give them, and not in one of the filter.
///
/// Jira doesn't always show us the filter. Then its answer tells: whether the work items that
/// nobody changed since are in the order of their ranks.
pub fn is_ranked(
    settings: &BoardSettings,
    answers: &Answers,
    index: &Index,
    names: &Names,
    now: DateTime<Utc>,
) -> bool {
    if let Some(query) = settings.filter.as_deref().and_then(|jql| parse(jql).ok()) {
        if let Ok(bound) = query.bind(names, index, now) {
            return bound.is_by_rank();
        }
        if !query.order.is_empty() {
            return query.is_by_rank(names);
        }
    }
    let Some(Answer::Ids { ids, at }) = answers.get("") else {
        return false;
    };
    let items = ids.iter().filter_map(|id| index.item(*id));
    let same = |item: &&Facts| item.basics().updated.is_some_and(|updated| updated < *at);
    let found: Vec<&Facts> = items.filter(same).collect();
    let mut ranked = found.clone();
    Bound::by_rank(&settings.rank_field, names).sort(&mut ranked, index);
    let order = |items: &[&Facts]| -> Vec<u64> { items.iter().map(|it| it.id).collect() };
    // One card is in every order.
    found.len() > 1 && order(&found) == order(&ranked)
}

/// Where a card in the hand can go.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// It has this status already.
    Here,
    Status {
        transition: Transition,
    },
    NotAllowed,
    /// Jirst has to ask Jira.
    Unknown,
}

/// What dropping a card on a column can do, per status of that column. `transitions` are those
/// that Jira has for the card, and `now_in` is the status it shows.
pub fn targets(
    column: &Column,
    transitions: Option<&[Transition]>,
    now_in: &str,
) -> Vec<(String, Target)> {
    let target = |status: &str| {
        if status == now_in {
            return Target::Here;
        }
        let Some(all) = transitions else {
            return Target::Unknown;
        };
        let there = all.iter().filter(|it| !it.looped && it.to.id == status);
        match there.min_by_key(|it| it.has_form) {
            Some(it) => Target::Status {
                transition: it.clone(),
            },
            None => Target::NotAllowed,
        }
    };
    let statuses = column.statuses.iter();
    statuses.map(|it| (it.clone(), target(it))).collect()
}

/// What the board's filter finds, before the sub-filter, the backlog and hiding, in its own order.
/// The ones that aren't in the local copy come last.
/// `Err` when Jira has to answer first, or refused to: then its reason is in `answers`, under "".
pub fn items_of(
    settings: &BoardSettings,
    index: &Index,
    names: &Names,
    answers: &Answers,
    now: DateTime<Utc>,
) -> Result<Vec<u64>, NotLocal> {
    let is_ranked = is_ranked(settings, answers, index, names, now);
    let mut queries = Queries::new(index, names, answers, now);
    if let Some(found) = queries.filter(settings, is_ranked) {
        let mut not_copied: Vec<u64> = queries.not_copied.into_iter().collect();
        not_copied.sort_unstable();
        let found = found.iter().map(|item| item.id);
        return Ok(found.chain(not_copied).collect());
    }
    let part = queries.notes.into_iter().find_map(|note| match note {
        Note::NeedsJira { part, .. } => Some(part),
        _ => None,
    });
    Err(NotLocal {
        part: part.unwrap_or_default(),
    })
}

/// What is left of a list of work items. See [`refine`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Refined {
    pub items: Vec<u64>,
    /// The queries that Jira has to answer, also when it did before.
    pub asks: Vec<String>,
    /// The ones without an answer. They narrow nothing.
    pub unanswered: Vec<String>,
}

/// The ones of `items` that all of `filters` find, without those in a swimlane that is off. A work
/// item is in the first of `lanes` that finds it, or else in the lane for the rest, which is "".
/// Keeps a work item that isn't in the local copy unless Jira left it out, so a report can say that it
/// misses some.
pub fn refine(
    items: &[u64],
    filters: &[&str],
    (lanes, off): (&[&str], &[String]),
    index: &Index,
    names: &Names,
    answers: &Answers,
    now: DateTime<Utc>,
) -> Refined {
    let mut runner = Queries::new(index, names, answers, now);
    let mut unanswered = Vec::new();
    let mut run = |jql: &str| {
        let found = runner.run(jql, Some(jql));
        if found.is_none() {
            unanswered.push(jql.to_string());
        }
        found
    };
    let filters: Vec<_> = filters.iter().filter_map(|jql| run(jql)).collect();
    let is_off = |lane: &str| off.iter().any(|it| it == lane);
    // Without one that is off, the lanes say nothing.
    let lanes = match is_off("") || lanes.iter().any(|lane| is_off(lane)) {
        true => lanes,
        false => &[],
    };
    let mut has_rest = !is_off("");
    let mut answered = Vec::new();
    for jql in lanes {
        match run(jql) {
            Some(found) => answered.push((!is_off(jql), found)),
            // What is in it can't be told from the rest.
            None => has_rest |= !is_off(jql),
        }
    }
    let lanes = answered;
    let has_rest = has_rest || lanes.is_empty();
    let fits = |id: &&u64| {
        let Some(item) = index.item(**id) else {
            let mut answered = filters.iter();
            return answered.all(|it| match it {
                Found::AtJira(_, ids) => ids.contains(id),
                Found::Here(_) => true,
            });
        };
        let lane = lanes.iter().find(|(_, found)| found.has(item));
        filters.iter().all(|it| it.has(item)) && lane.map_or(has_rest, |(is_on, _)| *is_on)
    };
    let items = items.iter().filter(fits).copied().collect();
    Refined {
        items,
        asks: runner.asks,
        unanswered,
    }
}

/// The ones of `items` that the filters of this person leave, also those that are in no column or
/// in another sprint. Like cards: a work item with a sub-task that matches stays, and one that
/// matches keeps all of its sub-tasks. Doesn't look at the filter on sprints. Keeps a work item that
/// isn't in the local copy, so a report can say that it misses some.
pub fn filtered(
    items: &[u64],
    settings: &BoardSettings,
    view: &BoardView,
    index: &Index,
    names: &Names,
    answers: &Answers,
    now: DateTime<Utc>,
) -> Vec<u64> {
    let filters = Filters {
        sprints: Vec::new(),
        ..view.filters.clone()
    };
    if filters == Filters::default() {
        return items.to_vec();
    }
    let view = BoardView {
        filters,
        subtasks: view.subtasks,
        ..BoardView::default()
    };
    let mut queries = Queries::new(index, names, answers, now);
    let mut reader = Reader::new(settings, &view, index, names, &mut queries, false);
    let known = items.iter().filter_map(|id| index.item(*id));
    let seen: Vec<Seen> = known.filter_map(|item| reader.read(item)).collect();
    let in_parent = view.subtasks_on(reader.spaces.len()) == Subtasks::InParent;
    let accepted = seen.iter().filter(|it| it.accepted);
    let mut stays: HashSet<u64> = accepted.clone().map(|it| it.item.id).collect();
    if in_parent {
        let subtasks = seen.iter().filter(|it| it.subtask);
        let below = subtasks.filter(|it| it.parent_id().is_some_and(|id| stays.contains(&id)));
        let below: Vec<u64> = below.map(|it| it.item.id).collect();
        let above = accepted.filter(|it| it.subtask);
        let above: Vec<u64> = above.filter_map(Seen::parent_id).collect();
        stays.extend(below.into_iter().chain(above));
    }
    let stays = |id: &&u64| stays.contains(*id) || index.item(**id).is_none();
    items.iter().filter(stays).copied().collect()
}

/// Works out what is on a board. Only looks at what it is given, and never asks Jira.
pub fn build(
    settings: &BoardSettings,
    view: &BoardView,
    index: &Index,
    names: &Names,
    answers: &Answers,
    now: DateTime<Utc>,
) -> Board {
    let mut queries = Queries::new(index, names, answers, now);
    let is_ranked = is_ranked(settings, answers, index, names, now);
    let found = queries.filter(settings, is_ranked).unwrap_or_default();
    let mut reader = Reader::new(settings, view, index, names, &mut queries, true);
    let seen: Vec<Seen> = found.iter().filter_map(|item| reader.read(item)).collect();
    let mut spaces: Vec<String> = reader.spaces.iter().map(|id| id.to_string()).collect();
    spaces.sort();

    let mut columns: Vec<ColumnHead> = settings.columns.iter().map(head).collect();
    for it in seen.iter().filter(|it| !it.old) {
        if let Some(column) = it.column
            && !(it.subtask && settings.limits == LimitCounts::WithoutSubtasks)
        {
            columns[column].counted += 1;
        }
    }
    let stories = view.swimlanes == Swimlanes::Stories;
    let in_parent = !stories && view.subtasks_on(spaces.len()) == Subtasks::InParent;
    let (mut cards, hidden_done) = cards(seen, in_parent);
    let options = options(&cards, &view.filters, index);
    let people = people(&cards, names);
    let items = items_in(&cards);
    if stories {
        // A story with sub-tasks on the board is the title of their lane.
        let subtasks = cards.iter().filter(|it| it.card.subtask);
        let titles: HashSet<u64> = subtasks.filter_map(|it| it.card.parent_id()).collect();
        cards.retain(|it| !titles.contains(&it.card.item.id));
    }
    for card in &cards {
        columns[card.column].total += 1;
    }
    cards.retain_mut(|it| {
        if stories && it.card.subtask && !it.card.accepted {
            let story = it.card.parent_id().and_then(|id| index.item(id));
            return story.is_some_and(|story| reader.accepts(story));
        }
        it.is_let_through()
    });
    for card in &cards {
        columns[card.column].shown += 1;
    }
    for (head, column) in columns.iter_mut().zip(&settings.columns) {
        let count = head.counted as u64;
        head.limit = match settings.limits {
            LimitCounts::None => Limit::Fine,
            _ if column.max.is_some_and(|max| count > max.into()) => Limit::Over,
            _ if column.min.is_some_and(|min| count < min.into()) => Limit::Under,
            _ => Limit::Fine,
        };
    }
    let faces = Faces::new(settings, view, index, names, now);
    let lanes = lanes(cards, settings, view, index, names, &faces);

    let epics_left_out = reader.epics_left_out;
    let (notes, asks) = queries.finish(settings, epics_left_out);
    Board {
        columns,
        lanes,
        options,
        people,
        items,
        notes,
        hidden_done,
        asks,
        spaces,
        is_ranked,
    }
}

fn head(column: &Column) -> ColumnHead {
    ColumnHead {
        name: column.name.clone(),
        total: 0,
        shown: 0,
        counted: 0,
        limit: Limit::Fine,
    }
}

/// Reads work items for one board and one person.
pub(crate) struct Reader<'a> {
    index: &'a Index,
    work_types: HashMap<&'a str, WorkType<'a>>,
    done: HashSet<&'a str>,
    sub_filter: Option<Found<'a>>,
    columns: HashMap<&'a str, usize>,
    /// The active ones, on a board with sprints.
    sprints: Option<HashSet<String>>,
    sprint_field: &'a str,
    backlog: HashSet<u64>,
    /// Leaves out what is on neither the board nor its filter. Without it, epics and all other
    /// sprints come too.
    only_board: bool,
    /// Whether epics are cards.
    pub epics: bool,
    /// Whether that was a guess.
    guessed: bool,
    hide_before: Option<DateTime<Utc>>,
    filters: &'a Filters,
    text: String,
    /// The chosen sprints that are active, or open in a backlog.
    chosen_sprints: Vec<String>,
    custom: Vec<Found<'a>>,
    /// Those that Jirst answers itself, and whether they look at the parent of a sub-task.
    more: Vec<(&'a FieldFilter, bool)>,
    now: DateTime<Utc>,
    swimlanes: Swimlanes,
    lane_queries: Vec<(Ref<'a>, Found<'a>)>,
    colours: &'a Colours,
    /// By the id of a work type, priority or person.
    known_colours: HashMap<&'a str, CardColour>,
    colour_queries: Vec<(CardColour, Found<'a>)>,
    names: &'a Names,
    pub spaces: HashSet<&'a str>,
    epics_left_out: usize,
}

impl<'a> Reader<'a> {
    pub fn new(
        settings: &'a BoardSettings,
        view: &'a BoardView,
        index: &'a Index,
        names: &'a Names,
        queries: &mut Queries<'a>,
        only_board: bool,
    ) -> Reader<'a> {
        let mut run = |jql: &str| queries.run(jql, Some(jql));
        let sub_filter = settings.sub_filter.as_deref().and_then(&mut run);
        let filters = &view.filters;
        let custom = settings.custom_filters.iter();
        let custom = custom.filter(|filter| filters.custom.contains(&filter.id));
        let mut custom: Vec<_> = custom.filter_map(|filter| run(&filter.jql)).collect();
        let mut more = Vec::new();
        for filter in &filters.more {
            // Only Jira has what is in a long text.
            let is_long = names.filter_on(&filter.field).control == Control::LongText;
            if is_long && matches!(filter.test, Test::Contains(_)) {
                let basic = Basic {
                    fields: vec![filter.clone()],
                    ..Basic::default()
                };
                custom.extend(run(&write(&basic.to_query())));
            } else {
                more.push((filter, filters::is_of_parent(&filter.field, names)));
            }
        }
        let lane_queries = match view.swimlanes {
            Swimlanes::Queries => view.queries.as_slice(),
            _ => &[],
        };
        // An empty one isn't filled in yet, and would take every card.
        let lane_queries = lane_queries.iter();
        let lane_queries = lane_queries.filter(|query| !query.jql.trim().is_empty());
        let lane_queries = lane_queries.filter_map(|query| {
            let name = match query.name.trim() {
                "" => &query.jql,
                name => name,
            };
            let id = &query.jql;
            let about = Ref { id, name };
            Some((about, run(&query.jql)?))
        });
        let lane_queries = lane_queries.collect();
        let colour_queries = match view.colours.by {
            ColourBy::Queries => view.colours.queries.as_slice(),
            _ => &[],
        };
        let colour_queries = colour_queries.iter();
        let colour_queries = colour_queries.filter(|query| !query.jql.trim().is_empty());
        let colour_queries = colour_queries.filter_map(|it| Some((it.colour, run(&it.jql)?)));
        let colour_queries = colour_queries.collect();

        let mut columns = HashMap::new();
        for (at, column) in settings.columns.iter().enumerate() {
            columns.extend(column.statuses.iter().map(|status| (&**status, at)));
        }
        let active = || settings.active_sprints().map(|sprint| sprint.id);
        let sprints = settings.kind.has_sprints();
        let sprints = sprints.then(|| active().map(|id| id.to_string()).collect());
        let chosen_sprints = filters.sprints.iter().filter(|id| match only_board {
            true => active().any(|sprint| sprint == **id),
            false => names.is_closed(&id.to_string()) == Some(false),
        });
        // Jira has a setting for this, and doesn't share it. With a backlog, epics are in a
        // panel next to it.
        let (epics, guessed) = match (settings.kind, view.epics, &settings.backlog) {
            (BoardKind::Kanban, Some(epics), _) => (epics, false),
            (BoardKind::Kanban, None, Backlog::Statuses(statuses)) => (statuses.is_empty(), true),
            (BoardKind::Kanban, None, _) => (true, true),
            _ => (false, false),
        };
        Reader {
            index,
            work_types: names.work_types().map(|it| (it.id, it)).collect(),
            done: names.done_statuses().collect(),
            sub_filter,
            columns,
            hide_before: match view.hide_done_after {
                HideDone::After(days) if sprints.is_none() => {
                    Some(queries.now - Duration::days(days.into()))
                }
                _ => None,
            },
            sprints,
            sprint_field: names.sprint_field().unwrap_or_default(),
            backlog: match &settings.backlog {
                Backlog::Items(ids) => ids.iter().copied().collect(),
                _ => HashSet::new(),
            },
            only_board,
            epics,
            guessed,
            filters,
            text: filters.text.trim().to_lowercase(),
            chosen_sprints: chosen_sprints.map(|id| id.to_string()).collect(),
            custom,
            more,
            now: queries.now,
            swimlanes: view.swimlanes,
            lane_queries,
            colours: &view.colours,
            known_colours: HashMap::new(),
            colour_queries,
            names,
            spaces: HashSet::new(),
            epics_left_out: 0,
        }
    }

    /// `None` when it isn't on the board.
    pub fn read(&mut self, item: &'a Facts) -> Option<Seen<'a>> {
        let Basics {
            assignee,
            issuetype,
            labels,
            parent,
            priority,
            project,
            status,
            updated,
        } = item.basics();
        self.spaces.extend(project.map(|project| &*project.id));
        let known = issuetype.and_then(|kind| self.work_types.get(&*kind.id));
        let subtask = known.is_some_and(|it| it.is_subtask);
        // A sub-task is in the sprint and backlog that its parent is in.
        let above = match subtask {
            true => item.parent().and_then(|id| self.index.item(id)),
            false => None,
        };
        let holder = above.unwrap_or(item);
        let is_in = |sprints: &HashSet<String>| {
            let mut its = holder.items(self.sprint_field).iter();
            its.any(|sprint| sprints.contains(&*sprint.id))
        };
        if self.only_board
            && (self.sprints.as_ref().is_some_and(|sprints| !is_in(sprints))
                || self.backlog.contains(&holder.id))
            || self.sub_filter.as_ref().is_some_and(|it| !it.has(item))
        {
            return None;
        }
        let column = status.and_then(|status| self.columns.get(&*status.id).copied());
        let old = self.hide_before.is_some_and(|before| {
            updated.is_some_and(|updated| updated < before)
                && status.is_some_and(|status| self.done.contains(&*status.id))
        });
        let is_epic = known.is_some_and(|it| it.is_epic);
        if self.only_board && !self.epics && is_epic {
            self.epics_left_out += usize::from(self.guessed && column.is_some() && !old);
            return None;
        }
        let parent = parent.map(Ref::from);
        let mut seen = Seen {
            item,
            subtask,
            is_epic,
            status: status.map_or("", |status| &*status.id),
            column,
            old,
            parent,
            epic: match subtask {
                true => above.and_then(|above| above.first("parent")).map(Ref::from),
                false => parent,
            },
            work_type: issuetype.map(|kind| Ref {
                id: &kind.id,
                name: known.map_or(&*kind.name, |it| it.name),
            }),
            assignee: assignee.map(Ref::from),
            labels,
            accepted: false,
            lane: None,
            colour: None,
        };
        seen.accepted = self.lets_through(&seen, holder);
        seen.lane = match self.swimlanes {
            // Several values make one lane, so that waits until all cards are here.
            Swimlanes::None | Swimlanes::Field => None,
            Swimlanes::Assignee => seen.assignee,
            Swimlanes::Epic => seen.epic,
            Swimlanes::Stories => parent.filter(|_| subtask),
            Swimlanes::Priority => priority.map(Ref::from),
            Swimlanes::Space => project.map(Ref::from),
            Swimlanes::Queries => {
                let mut queries = self.lane_queries.iter();
                queries
                    .find(|(_, found)| found.has(item))
                    .map(|(about, _)| *about)
            }
        };
        seen.colour = self.colour(&seen, priority.map(Ref::from));
        Some(seen)
    }

    fn colour(&mut self, seen: &Seen<'a>, priority: Option<Ref<'a>>) -> Option<CardColour> {
        let (colours, names) = (self.colours, self.names);
        let about = match colours.by {
            ColourBy::Off => return None,
            ColourBy::WorkType => seen.work_type,
            ColourBy::Priority => priority,
            ColourBy::Assignee => seen.assignee,
            ColourBy::Queries => {
                let mut queries = self.colour_queries.iter();
                let first = queries.find(|(_, found)| found.has(seen.item));
                return Some(first.map_or(CardColour::Grey, |(colour, _)| *colour));
            }
        };
        let Some(about) = about else {
            return Some(CardColour::Grey);
        };
        let known = self.known_colours.entry(about.id);
        Some(*known.or_insert_with(|| match colours.by {
            ColourBy::WorkType => colours.of_work_type(about.id, about.name, names),
            ColourBy::Priority => colours.of_priority(about.id, names),
            _ => colours.of_assignee(about.id),
        }))
    }

    /// Whether the filters of this person let this work item through. Not when it's in another
    /// sprint, in the backlog or left out by the sub-filter.
    fn accepts(&mut self, item: &'a Facts) -> bool {
        self.read(item).is_some_and(|seen| seen.accepted)
    }

    fn lets_through(&self, seen: &Seen<'a>, holder: &Facts) -> bool {
        let Filters {
            assignees,
            parents,
            labels,
            work_types,
            ..
        } = self.filters;
        let any = |chosen: &[Option<String>], its: Option<&str>| {
            chosen.iter().any(|one| one.as_deref() == its)
        };
        let id = |one: Option<Ref<'a>>| one.map(|it| it.id);
        let label = || match seen.labels {
            [] => any(labels, None),
            some => some.iter().any(|label| any(labels, Some(&label.id))),
        };
        let work_type = || {
            let its = seen.work_type.map(|it| it.name);
            work_types.iter().any(|name| Some(&**name) == its)
        };
        let sprint = || {
            let mut its = holder.items(self.sprint_field).iter();
            its.any(|it| self.chosen_sprints.iter().any(|id| **id == *it.id))
        };
        let text = || match seen.item.get("summary") {
            _ if seen.item.key.to_lowercase().contains(&self.text) => true,
            Some(Fact::Text(summary)) => summary.to_lowercase().contains(&self.text),
            _ => false,
        };
        (assignees.is_empty() || any(assignees, id(seen.assignee)))
            && (parents.is_empty() || any(parents, id(seen.epic)))
            && (labels.is_empty() || label())
            && (work_types.is_empty() || work_type())
            && (self.chosen_sprints.is_empty() || sprint())
            && (self.text.is_empty() || text())
            && self.custom.iter().all(|found| found.has(seen.item))
            && self.more.iter().all(|(filter, of_parent)| {
                let item = if *of_parent { holder } else { seen.item };
                filter.matches(item, self.names, self.now)
            })
    }
}

/// The cards in order, and how many are hidden because they were finished a while ago.
fn cards(seen: Vec<Seen>, in_parent: bool) -> (Vec<Draft>, usize) {
    // Only those with sub-tasks matter.
    let wanted = seen.iter().filter(|it| in_parent && it.subtask);
    let wanted: HashSet<u64> = wanted.filter_map(Seen::parent_id).collect();
    // Whether a card with this id shows.
    let parents = seen.iter().filter(|it| !it.subtask && it.column.is_some());
    let parents = parents.filter(|it| !wanted.is_empty() && wanted.contains(&it.item.id));
    let parents: HashMap<u64, bool> = parents.map(|it| (it.item.id, !it.old)).collect();
    let (mut cards, mut hidden) = (Vec::with_capacity(seen.len()), 0);
    let mut subtasks: HashMap<u64, Vec<Seen>> = HashMap::new();
    for it in seen {
        let parent = it.subtask.then(|| it.parent_id()).flatten();
        match parent.and_then(|id| Some((id, *parents.get(&id)?))) {
            Some((parent, true)) => {
                subtasks.entry(parent).or_default().push(it);
                continue;
            }
            // Both are finished, so it went with its parent. An unfinished one stays.
            Some((_, false)) if it.old => continue,
            _ => {}
        }
        let Some(column) = it.column else { continue };
        if it.old {
            hidden += 1;
            continue;
        }
        cards.push(Draft {
            card: it,
            column,
            subtasks: Vec::new(),
        });
    }
    if !subtasks.is_empty() {
        for it in &mut cards {
            it.subtasks = subtasks.remove(&it.card.item.id).unwrap_or_default();
        }
    }
    (cards, hidden)
}

/// The ids of cards and their sub-tasks.
pub(crate) fn items_in(cards: &[Draft]) -> Vec<u64> {
    let all = cards.iter();
    let all = all.flat_map(|it| it.subtasks.iter().chain([&it.card]));
    all.map(|it| it.item.id).collect()
}

/// What to call a work item: its summary, or its key while it isn't copied.
pub(crate) fn title<'a>(item: Ref<'a>, index: &'a Index) -> &'a str {
    let facts = item.id.parse().ok().and_then(|id| index.item(id));
    match facts.and_then(|facts| facts.get("summary")) {
        Some(Fact::Text(summary)) => summary,
        _ => item.name,
    }
}

pub(crate) fn options<'a>(
    cards: &[Draft<'a>],
    chosen: &'a Filters,
    index: &'a Index,
) -> FilterOptions {
    /// Names by id.
    type Used<'a> = HashMap<Option<&'a str>, &'a str>;
    let (mut assignees, mut parents, mut labels) = (Used::new(), Used::new(), Used::new());
    let mut work_types: BTreeMap<&str, &str> = BTreeMap::new();
    fn add<'a>(used: &mut Used<'a>, one: Option<Ref<'a>>) {
        used.insert(one.map(|it| it.id), one.map_or("", |it| it.name));
    }
    let seen = cards
        .iter()
        .flat_map(|it| it.subtasks.iter().chain([&it.card]));
    for it in seen {
        add(&mut assignees, it.assignee);
        add(&mut parents, it.epic);
        for label in it.labels {
            add(&mut labels, Some(label.into()));
        }
        if it.labels.is_empty() {
            add(&mut labels, None);
        }
        if let Some(Ref { id, name }) = it.work_type {
            work_types.insert(name, id);
        }
    }
    // What is chosen stays in the list, or nobody could take it out.
    let keep = |used: &mut Used<'a>, chosen: &'a [Option<String>], field: &str| {
        for id in chosen.iter().map(Option::as_deref) {
            used.entry(id).or_insert_with(|| {
                let known = index.named_in(field).find(|it| Some(&*it.id) == id);
                known.map_or(id.unwrap_or_default(), |it| &it.name)
            });
        }
    };
    keep(&mut assignees, &chosen.assignees, "assignee");
    keep(&mut parents, &chosen.parents, "parent");
    keep(&mut labels, &chosen.labels, "labels");
    for name in &chosen.work_types {
        work_types.entry(name).or_default();
    }
    for (id, name) in &mut parents {
        if let Some(id) = id {
            *name = title(Ref { id, name }, index);
        }
    }
    let named = |id: &str, name: &str| Named {
        id: id.into(),
        name: name.into(),
    };
    let sorted = |used: Used| {
        let mut all: Vec<_> = used.into_iter().collect();
        all.sort_by_cached_key(|(id, name)| (id.is_none(), name.to_lowercase(), *id));
        let all = all.into_iter().map(|(id, name)| Some(named(id?, name)));
        all.collect()
    };
    FilterOptions {
        assignees: sorted(assignees),
        parents: sorted(parents),
        labels: sorted(labels),
        work_types: work_types
            .iter()
            .map(|(name, id)| named(id, name))
            .collect(),
        cards: cards.iter().map(|it| it.card.item.id).collect(),
    }
}

fn people(cards: &[Draft], names: &Names) -> Vec<Workload> {
    // First per status, so each status is looked up only once per person.
    let mut counts: HashMap<(Option<&str>, &str), (&str, usize)> = HashMap::new();
    let seen = cards
        .iter()
        .flat_map(|it| it.subtasks.iter().chain([&it.card]));
    for it in seen {
        let who = (it.assignee.map(|who| who.id), it.status);
        let name = it.assignee.map_or("", |who| who.name);
        counts.entry(who).or_insert((name, 0)).1 += 1;
    }
    let mut people: HashMap<Option<&str>, Workload> = HashMap::new();
    for ((who, status), (name, count)) in counts {
        let theirs = people.entry(who).or_insert_with(|| Workload {
            who: who.map(|id| Named {
                id: id.into(),
                name: name.into(),
            }),
            to_do: 0,
            in_progress: 0,
            done: 0,
        });
        *match names.status_category(status) {
            Some("done") => &mut theirs.done,
            Some("indeterminate") => &mut theirs.in_progress,
            _ => &mut theirs.to_do,
        } += count;
    }
    let mut people: Vec<Workload> = people.into_values().collect();
    people.sort_by_cached_key(|it| {
        let who = it.who.as_ref();
        (
            who.is_none(),
            who.map(|who| (who.name.to_lowercase(), who.id.clone())),
        )
    });
    people
}

fn lanes(
    cards: Vec<Draft>,
    settings: &BoardSettings,
    view: &BoardView,
    index: &Index,
    names: &Names,
    faces: &Faces,
) -> Vec<Lane> {
    let (by_field, lane_of_card) = match view.swimlanes {
        Swimlanes::Field => {
            let items = cards.iter().map(|it| it.card.item);
            rows::lanes_by(&view.group_field, items, index, names)
        }
        _ => Default::default(),
    };
    let mut lanes: HashMap<Option<&str>, (Option<Ref>, Lane)> = HashMap::new();
    for (at, draft) in cards.into_iter().enumerate() {
        let Draft {
            mut card,
            column,
            subtasks,
        } = draft;
        if let Some(Some(lane)) = lane_of_card.get(at) {
            card.lane = Some(Ref::from(&by_field[*lane]));
        }
        let id = card.lane.map(|about| about.id);
        let (_, lane) = lanes.entry(id).or_insert_with(|| {
            let mut lane = lane(card.lane, view.swimlanes, settings.columns.len(), index);
            if card.lane.is_none() && view.swimlanes == Swimlanes::Field {
                lane.title = format!("No {}", names.field_name(&view.group_field));
            }
            (card.lane, lane)
        });
        lane.count += 1;
        lane.cells[column].push(Card {
            id: card.item.id,
            subtasks: subtasks.iter().map(|subtask| subtask.item.id).collect(),
            parent_key: card.parent.map(|parent| parent.name.into()),
            colour: card.colour,
            face: faces.of(card.item, Some(column)),
        });
    }
    let mut lanes: Vec<_> = lanes.into_values().collect();
    let rest_first = view.swimlanes == Swimlanes::Assignee && view.unassigned_first;
    // The rest first or last, then by number, by text and by id.
    lanes.sort_by_cached_key(|(about, lane)| {
        let Some(Ref { id, name }) = *about else {
            return (!rest_first, 0, String::new(), String::new());
        };
        let (number, text) = match view.swimlanes {
            Swimlanes::Epic | Swimlanes::Stories => {
                let item = lane.item.and_then(|id| index.item(id));
                match item.and_then(|item| item.get(&settings.rank_field)) {
                    Some(Fact::Text(rank)) => (0, rank.to_string()),
                    _ => (1, String::new()),
                }
            }
            Swimlanes::Priority => {
                let place = names.priority_place(id);
                (place.unwrap_or(usize::MAX), String::new())
            }
            Swimlanes::Queries => {
                let place = view.queries.iter().position(|query| query.jql == id);
                (place.unwrap_or_default(), String::new())
            }
            Swimlanes::Field => {
                let place = by_field.iter().position(|it| *it.id == *id);
                (place.unwrap_or_default(), String::new())
            }
            _ => (0, name.to_lowercase()),
        };
        (rest_first, number, text, id.to_string())
    });
    lanes.into_iter().map(|(_, lane)| lane).collect()
}

/// An empty lane.
fn lane(about: Option<Ref>, by: Swimlanes, columns: usize, index: &Index) -> Lane {
    let is_item = matches!(by, Swimlanes::Epic | Swimlanes::Stories);
    let title = match (about, by) {
        (Some(about), _) if is_item => title(about, index),
        (Some(about), _) => about.name,
        (None, Swimlanes::None) => "",
        (None, Swimlanes::Assignee) => "Unassigned",
        (None, Swimlanes::Epic) => "Work items without parent",
        (None, Swimlanes::Stories) => "Other work items",
        (None, Swimlanes::Priority) => "No priority",
        (None, Swimlanes::Queries) => "Everything else",
        (None, Swimlanes::Space) => "No space",
        (None, Swimlanes::Field) => "No value",
    };
    let item = about.filter(|_| is_item);
    Lane {
        id: about.map_or(String::new(), |about| about.id.into()),
        // A query without a name can have several lines.
        title: title.replace('\n', " "),
        item: item.and_then(|item| item.id.parse().ok()),
        count: 0,
        cells: vec![Vec::new(); columns],
    }
}

#[cfg(test)]
pub(crate) mod tests;
