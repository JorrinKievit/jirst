//! What a gadget is set up to show: by this person, in Jirst for everyone, or in the browser.
//! Jira doesn't document what its own setup looks like, so a value counts only when it has exactly
//! a form that we know, and points to something that exists.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Asks, GadgetKind};
use crate::{
    jql::{Kind, Names},
    model::RefKind,
    reports::{Source, count::can_count, over_time::Period, time::Time},
};

/// Of what Jirst stores with a gadget. A newer Jirst that changes what is in it uses another one.
const VERSION: u64 = 1;
/// How many characters Jira takes in a property.
pub(crate) const LONGEST_SETUP: usize = 32_768;

/// One part per [`Asks`]. Spaces, fields and everything else go by their id. A part that is `None`
/// wasn't chosen, and then the gadget has a default for it.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Setup {
    pub source: Option<Source>,
    pub board: Option<String>,
    /// `None` is the active one.
    pub sprint: Option<u64>,
    pub spaces: Vec<String>,
    pub field: Option<String>,
    pub second_field: Option<String>,
    pub number: Option<u16>,
    pub columns: Option<Vec<String>>,
    pub period: Option<Period>,
    pub days: Option<u16>,
    pub add_up: Option<bool>,
    pub trend: Option<bool>,
    pub versions: Option<MarkedVersions>,
    pub date_field: Option<String>,
    pub statuses: Vec<String>,
    pub which_time: Option<WhichTime>,
    pub text: Option<Text>,
    pub people: Vec<String>,
    pub resolved: Option<bool>,
    pub totals: Option<bool>,
    pub bubble_size: Option<BubbleSize>,
    pub scale: Option<Scale>,
    pub order: Option<SortBy>,
    pub counts: Option<bool>,
    pub assignees: Option<bool>,
}

/// Which versions show as a mark. A major one has a name without a second point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkedVersions {
    All,
    #[default]
    Major,
    None,
}

impl MarkedVersions {
    pub fn has(self, name: &str) -> bool {
        match self {
            MarkedVersions::All => true,
            MarkedVersions::Major => name.matches('.').count() < 2,
            MarkedVersions::None => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WhichTime {
    Left,
    Original,
    Spent,
}

impl WhichTime {
    pub fn of(self, time: &Time) -> Option<f64> {
        match self {
            WhichTime::Left => time.left,
            WhichTime::Original => time.original,
            WhichTime::Spent => time.spent,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BubbleSize {
    /// How many people commented.
    People,
    Votes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scale {
    Straight,
    Logarithmic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortBy {
    /// Otherwise in the order of the values themselves.
    pub count: bool,
    pub descending: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Text {
    /// As someone wrote it in the browser.
    Html(String),
    /// Rich text as Jira keeps it.
    Document(Value),
}

#[derive(Clone, PartialEq)]
pub enum SetupState {
    Ready {
        setup: Setup,
        from: SetupFrom,
    },
    /// Someone has to choose. `known` is what we do know.
    Asks {
        known: Setup,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupFrom {
    /// Only on this computer.
    Mine,
    /// Stored with the gadget, for everyone with Jirst.
    Jirst,
    /// The same, but someone changed it in the browser since, in a way that we can't read.
    JirstBeforeJira,
    Jira,
    /// Nobody chose anything, and it doesn't have to be.
    Nothing,
}

/// What Jirst stores with a gadget in Jira.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    version: u64,
    setup: Setup,
    /// The hash of Jira's own setup at that moment, to see whether someone changed it since.
    jira: String,
}

/// What to store with a gadget. `config` is what the browser has for it now.
pub fn stored_setup(setup: &Setup, config: Option<&Value>) -> Value {
    json!({"version": VERSION, "setup": setup, "jira": config_hash(config)})
}

fn config_hash(config: Option<&Value>) -> String {
    // The order of the names means nothing, and depends on how this was built.
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(all) => {
                let all: BTreeMap<_, _> = all.iter().map(|(k, v)| (k, sorted(v))).collect();
                json!(all.into_iter().collect::<Vec<_>>())
            }
            Value::Array(all) => all.iter().map(sorted).collect(),
            other => other.clone(),
        }
    }
    let text = sorted(config.unwrap_or(&Value::Null)).to_string();
    let hash = Sha256::digest(text.as_bytes());
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl GadgetKind {
    /// The parts that someone still has to choose.
    pub fn missing(&self, setup: &Setup) -> Vec<Asks> {
        let is_there = |ask: &Asks| match ask {
            Asks::Source => setup.source.is_some(),
            Asks::Board => setup.board.is_some(),
            Asks::Spaces => !setup.spaces.is_empty(),
            Asks::Field => setup.field.is_some(),
            Asks::SecondField => setup.second_field.is_some(),
            Asks::Text => setup.text.is_some(),
            // Nothing needs the others.
            _ => true,
        };
        let needs = self.needs.iter().filter(|ask| !is_there(ask));
        needs.copied().collect()
    }
}

/// `mine` is of this person, `ours` what Jirst stored with the gadget, and `jiras` its setup in the
/// browser. The newest of the last two counts.
pub fn setup_of(
    kind: &GadgetKind,
    mine: Option<&Setup>,
    ours: Option<&Value>,
    jiras: Option<&Value>,
    names: &Names,
) -> SetupState {
    let state = |setup: Setup, from| match kind.missing(&setup).is_empty() {
        true => SetupState::Ready { setup, from },
        false => SetupState::Asks { known: setup },
    };
    if let Some(mine) = mine {
        return state(mine.clone(), SetupFrom::Mine);
    }
    let theirs = read_jiras(kind, jiras, names);
    let by_jira = |theirs: Read| match theirs {
        Read { ok: false, .. } => SetupState::Asks {
            known: theirs.setup,
        },
        Read { says: false, .. } => state(theirs.setup, SetupFrom::Nothing),
        Read { .. } => state(theirs.setup, SetupFrom::Jira),
    };
    let Some(ours) = ours else {
        return by_jira(theirs);
    };
    let stored = serde_json::from_value::<Stored>(ours.clone()).ok();
    let Some(stored) = stored.filter(|it| it.version == VERSION) else {
        return SetupState::Asks {
            known: theirs.setup,
        };
    };
    if stored.jira == config_hash(jiras) {
        return state(stored.setup, SetupFrom::Jirst);
    }
    let is_readable = theirs.ok && theirs.says && kind.missing(&theirs.setup).is_empty();
    match is_readable {
        true => by_jira(theirs),
        false => state(stored.setup, SetupFrom::JirstBeforeJira),
    }
}

/// Reads what someone chose in a text of Confluence, which has Jira's names for the parts of a
/// gadget. `None` when there is something in it that we don't know.
pub(crate) fn setup_in(kind: &GadgetKind, chosen: &Value, names: &Names) -> Option<Setup> {
    let read = read_jiras(kind, Some(chosen), names);
    read.ok.then_some(read.setup)
}

/// What we understand of Jira's setup.
struct Read {
    setup: Setup,
    /// There was nothing that we should have understood and didn't.
    ok: bool,
    /// There was something in it that we know.
    says: bool,
}

/// Reads one text of Jira's setup. `None` when it isn't in a form we know.
type Reader = fn(&str, &Names, &mut Setup) -> Option<()>;

fn read_jiras(kind: &GadgetKind, jiras: Option<&Value>, names: &Names) -> Read {
    let mut read = Read {
        setup: Setup::default(),
        ok: true,
        says: false,
    };
    let config = match jiras {
        None | Some(Value::Null) => return read,
        Some(Value::Object(config)) => config,
        Some(_) => {
            read.ok = false;
            return read;
        }
    };
    for (name, reader) in readers(kind.id) {
        let Some(value) = config.get(*name) else {
            continue;
        };
        read.says = true;
        // Jira keeps everything as text.
        let done = value
            .as_str()
            .and_then(|text| reader(text, names, &mut read.setup));
        read.ok &= done.is_some();
    }
    read
}

/// The names that Jira has for the parts of each kind.
fn readers(kind: &str) -> &'static [(&'static str, Reader)] {
    const NUM: (&str, Reader) = ("num", number);
    const COLUMNS: (&str, Reader) = ("columnNames", columns);
    const RESOLVED: (&str, Reader) = ("showResolved", |text, _, setup| {
        setup.resolved = Some(yes(text)?);
        Some(())
    });
    const SOURCE: (&str, Reader) = ("projectOrFilterId", source);
    const FILTER: (&str, Reader) = ("filterId", filter);
    const SPACES: (&str, Reader) = ("projectsOrCategories", spaces);
    const FIELD: (&str, Reader) = ("statType", |text, names, setup| {
        setup.field = Some(statistic(text, names)?);
        Some(())
    });
    const PERIOD: (&str, Reader) = ("periodName", period);
    const DAYS: (&str, Reader) = ("daysprevious", days);
    const ADD_UP: (&str, Reader) = ("isCumulative", |text, _, setup| {
        setup.add_up = Some(yes(text)?);
        Some(())
    });
    const STATUSES: (&str, Reader) = ("statuses", |text, names, setup| {
        setup.statuses = ids(text, RefKind::Status, names)?;
        Some(())
    });
    const BOARD: (&str, Reader) = ("rapidViewId", |text, names, setup| {
        setup.board = Some(known(text, RefKind::Board, names)?);
        Some(())
    });
    const SPRINT: (&str, Reader) = ("sprintId", sprint);
    match kind {
        "assigned-to-me-gadget" | "in-progress-gadget" => &[NUM, COLUMNS],
        "voted-gadget" | "watched-gadget" => &[NUM, COLUMNS, RESOLVED],
        "filter-results-gadget" => &[FILTER, NUM, COLUMNS],
        "favourite-filters-gadget" => &[("showCounts", |text, _, setup| {
            setup.counts = Some(yes(text)?);
            Some(())
        })],
        "project-gadget" => &[SPACES],
        "introduction-dashboard-item" => &[("html", |text, _, setup| {
            setup.text = Some(Text::Html(text.into()));
            Some(())
        })],
        "activitystream-gadget" => &[
            ("numofentries", number),
            // Anything else is about some spaces, and we don't know how it says which.
            ("keys", |text, _, _| {
                (text == "__all_projects__").then_some(())
            }),
        ],
        "labels-gadget" => &[
            ("projectid", |text, names, setup| {
                setup.spaces = vec![known(text, RefKind::Space, names)?];
                Some(())
            }),
            ("fieldId", |text, names, setup| {
                let is_label = names.kind_of(text) == Some(Kind::Label);
                setup.field = Some(is_label.then(|| text.into())?);
                Some(())
            }),
        ],
        "road-map-gadget" => &[SPACES, ("days", days), NUM],
        "issuescalendar-gadget" => &[
            SOURCE,
            ("dateFieldName", date_field),
            ("displayVersions", |text, _, setup| {
                setup.versions = Some(match yes(text)? {
                    true => MarkedVersions::All,
                    false => MarkedVersions::None,
                });
                Some(())
            }),
        ],
        "stats-gadget" => &[
            SOURCE,
            FIELD,
            ("sortBy", |text, _, setup| {
                let count = one_of(text, &[("natural", false), ("total", true)])?;
                setup.order.get_or_insert(super::fill::ORDER).count = count;
                Some(())
            }),
            ("sortDirection", |text, _, setup| {
                let descending = one_of(text, &[("asc", false), ("desc", true)])?;
                setup.order.get_or_insert(super::fill::ORDER).descending = descending;
                Some(())
            }),
            ("includeResolvedIssues", RESOLVED.1),
        ],
        "two-dimensional-stats-gadget" => &[
            FILTER,
            ("xstattype", FIELD.1),
            ("ystattype", |text, names, setup| {
                setup.second_field = Some(statistic(text, names)?);
                Some(())
            }),
            ("numberToShow", number),
            ("showTotals", |text, _, setup| {
                setup.totals = Some(yes(text)?);
                Some(())
            }),
        ],
        "pie-chart-gadget" | "heat-map-gadget" => &[SOURCE, FIELD],
        "workloadpie-gadget" => &[
            SOURCE,
            ("statistictype", FIELD.1),
            ("issuetimetype", |text, _, setup| {
                setup.which_time = Some(one_of(
                    text,
                    &[
                        ("currentestimate", WhichTime::Left),
                        ("originalestimate", WhichTime::Original),
                        ("timespent", WhichTime::Spent),
                    ],
                )?);
                Some(())
            }),
        ],
        "created-vs-resolved-issues-chart-gadget" => &[
            SOURCE,
            PERIOD,
            DAYS,
            ADD_UP,
            ("showUnresolvedTrend", |text, _, setup| {
                setup.trend = Some(yes(text)?);
                Some(())
            }),
            ("versionLabel", |text, _, setup| {
                setup.versions = Some(one_of(
                    text,
                    &[
                        ("all", MarkedVersions::All),
                        ("major", MarkedVersions::Major),
                        ("none", MarkedVersions::None),
                    ],
                )?);
                Some(())
            }),
        ],
        "recently-created-chart-gadget"
        | "resolution-time-gadget"
        | "average-age-chart-gadget"
        | "firstresponse-gadget" => &[SOURCE, PERIOD, DAYS],
        "time-since-chart-gadget" => &[SOURCE, PERIOD, DAYS, ("dateField", date_field), ADD_UP],
        "timeinstatus-gadget" | "numberoftimesinstatus-gadget" => &[SOURCE, PERIOD, DAYS, STATUSES],
        "bubble-chart-dashboard-item" => &[
            SOURCE,
            ("bubbleType", |text, _, setup| {
                setup.bubble_size = Some(one_of(
                    text,
                    &[
                        ("participants", BubbleSize::People),
                        ("votes", BubbleSize::Votes),
                    ],
                )?);
                Some(())
            }),
        ],
        "greenhopper-gadget-sprint-burndown" | "greenhopper-gadget-sprint-days-remaining" => {
            &[BOARD, SPRINT]
        }
        "greenhopper-gadget-sprint-health" => &[
            BOARD,
            SPRINT,
            ("showAssignees", |text, _, setup| {
                setup.assignees = Some(yes(text)?);
                Some(())
            }),
        ],
        _ => &[],
    }
}

fn one_of<T: Copy>(text: &str, all: &[(&str, T)]) -> Option<T> {
    all.iter().find(|(it, _)| *it == text).map(|(_, it)| *it)
}

fn yes(text: &str) -> Option<bool> {
    one_of(text, &[("true", true), ("false", false)])
}

/// The id of something that is in the lists of the site.
fn known(id: &str, kind: RefKind, names: &Names) -> Option<String> {
    names.thing(kind, id).map(|_| id.into())
}

fn ids(text: &str, kind: RefKind, names: &Names) -> Option<Vec<String>> {
    text.split('|').map(|id| known(id, kind, names)).collect()
}

fn number(text: &str, _: &Names, setup: &mut Setup) -> Option<()> {
    setup.number = Some(text.parse().ok().filter(|it| *it > 0)?);
    Some(())
}

fn days(text: &str, _: &Names, setup: &mut Setup) -> Option<()> {
    setup.days = Some(text.parse().ok().filter(|it| *it > 0)?);
    Some(())
}

fn columns(text: &str, names: &Names, setup: &mut Setup) -> Option<()> {
    // Nobody chose any.
    if text != "--Default--" {
        setup.columns = Some(ids(text, RefKind::Field, names)?);
    }
    Some(())
}

fn source(text: &str, names: &Names, setup: &mut Setup) -> Option<()> {
    let (kind, id) = text.split_once('-')?;
    setup.source = Some(match kind {
        "filter" => Source::Filter(known(id, RefKind::Filter, names)?),
        "project" => Source::Space(known(id, RefKind::Space, names)?),
        _ => return None,
    });
    Some(())
}

/// Only a filter, with or without `filter-` in front.
fn filter(text: &str, names: &Names, setup: &mut Setup) -> Option<()> {
    let id = text.strip_prefix("filter-").unwrap_or(text);
    setup.source = Some(Source::Filter(known(id, RefKind::Filter, names)?));
    Some(())
}

fn spaces(text: &str, names: &Names, setup: &mut Setup) -> Option<()> {
    if text != "allprojects" {
        setup.spaces = ids(text, RefKind::Space, names)?;
    }
    Some(())
}

fn period(text: &str, _: &Names, setup: &mut Setup) -> Option<()> {
    let all = [
        ("hourly", Period::Hour),
        ("daily", Period::Day),
        ("weekly", Period::Week),
        ("monthly", Period::Month),
        ("quarterly", Period::Quarter),
        ("yearly", Period::Year),
    ];
    setup.period = Some(one_of(text, &all)?);
    Some(())
}

fn sprint(text: &str, names: &Names, setup: &mut Setup) -> Option<()> {
    if text != "auto" {
        setup.sprint = known(text, RefKind::Sprint, names)?.parse().ok();
        setup.sprint?;
    }
    Some(())
}

fn date_field(text: &str, names: &Names, setup: &mut Setup) -> Option<()> {
    let is_date = matches!(names.kind_of(text), Some(Kind::Time | Kind::Day));
    setup.date_field = Some(is_date.then(|| text.into())?);
    Some(())
}

/// The id of the field that Jira counts by.
fn statistic(text: &str, names: &Names) -> Option<String> {
    let field = match text {
        "assignees" => "assignee",
        "statuses" => "status",
        "priorities" => "priority",
        // The first leaves out archived versions in Jira.
        "fixfor" | "allFixfor" => "fixVersions",
        "version" => "versions",
        "sprint" => names.sprint_field()?,
        "reporter" | "creator" | "issuetype" | "components" | "labels" | "resolution"
        | "project" => text,
        custom if custom.starts_with("customfield_") => custom,
        _ => return None,
    };
    let is_there = names.thing(RefKind::Field, field).is_some();
    (is_there && can_count(names, field)).then(|| field.into())
}
