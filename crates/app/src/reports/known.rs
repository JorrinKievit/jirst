//! What the reports of a board need from the local copy. All reports of that board share it.

use std::sync::Arc;

use chrono::{DateTime, Utc, Weekday};
use gpui_kit::{Context, Entity, Task, prelude::*};
use jirst_core::{
    api::ApiError,
    backlog::{EpicOfBoard, epics_of},
    board::{Answers, BoardKind, BoardSettings, NamedQuery, Sprint, items_of},
    dashboards::{self, jql_of},
    duration::WorkTime,
    facts::Index,
    jql::{Names, Query, both, parse},
    log::Past,
    model::RefKind,
    query::{Results, ask_jira, for_jira, run},
    reports::{self, About, Days, Measure},
    session::Session,
    site::SiteUrl,
    store::{Store, StoreError},
};

use super::Opens;
use crate::{board::BoardArea, charts::Unit, edit::why, jql_editor::Knows, shell::LocalCopy};

/// The setting with the days nobody works, per board.
const DAYS_OFF: &str = "app.days_off.";

/// The board and everything on it, from one moment.
pub struct Known {
    pub settings: BoardSettings,
    pub index: Index,
    pub names: Names,
    pub items: Vec<u64>,
    pub past: Past,
    /// The oldest first.
    pub closed: Vec<Sprint>,
    /// Only on a scrum board, because only that has reports about them.
    pub epics: Vec<EpicOfBoard>,
    pub days: Days,
    pub work_time: WorkTime,
    /// The space of the board, if it is in one.
    pub space: Option<String>,
    /// What `items` are. `None` for what is on the board.
    pub source: Option<reports::Source>,
    /// The query of that.
    pub jql: Option<String>,
    /// Who answered it and whether that is everything, without the ids.
    pub found: Option<Results>,
    pub problem: Option<Problem>,
    /// What Jira said about the queries of the board.
    pub answers: Answers,
    /// The swimlanes with a query, in their order.
    pub lanes: Vec<NamedQuery>,
    pub site: SiteUrl,
}

impl Known {
    pub fn about(&self, now: DateTime<Utc>) -> About<'_> {
        About {
            settings: &self.settings,
            items: &self.items,
            past: &self.past,
            index: &self.index,
            names: &self.names,
            days: &self.days,
            now,
        }
    }

    pub fn unit(&self, by: &Measure) -> Unit {
        match by {
            Measure::OriginalTime | Measure::TimeLeft => Unit::Time {
                hours_per_day: self.work_time.hours_per_day,
                days_per_week: self.work_time.days_per_week,
            },
            _ => Unit::Number,
        }
    }

    /// Finds these work items of the source, which `jql` tells apart from its others.
    pub fn search(&self, jql: &str, items: &[u64]) -> Opens {
        let all = self.jql.as_deref().and_then(|own| both(own, jql).ok());
        match all {
            Some(jql) => Opens::Search(jql),
            None => Opens::Items(items.to_vec()),
        }
    }
}

/// Which work items a report is about.
#[derive(Clone, Debug, PartialEq)]
pub enum Scope {
    /// What is on the board.
    Board,
    /// Everything in the space of the board.
    Space,
    Of(reports::Source),
}

/// What Jira said about a query that Jirst can't answer.
#[derive(Clone)]
struct Answered {
    /// As it was asked.
    jql: String,
    results: Result<Results, Problem>,
}

/// Jira is asked for this many work items at most.
pub const MOST: usize = 1000;

/// Why there are no work items: what is wrong, and more about it.
pub type Problem = (&'static str, String);

/// Why there is nothing to work a report out from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    Reading,
    /// Jira is answering the query of the report.
    Asking,
    /// Jirst never got the columns of this board.
    NoBoard,
    /// Only Jira can say what is on it.
    AskJira,
    Broken(String),
}

impl From<StoreError> for Trouble {
    fn from(error: StoreError) -> Trouble {
        Trouble::Broken(error.to_string())
    }
}

/// What someone looks at: the board, and which work items.
type Place = (String, Scope);
/// That, the version of [`BoardArea`] and how many times the days off changed.
type Moment = (Place, u64, u64);

pub struct Source {
    area: Entity<BoardArea>,
    session: Session,
    copy: LocalCopy,
    known: Option<(Place, Arc<Known>)>,
    trouble: Option<(Place, Trouble)>,
    answered: Option<Answered>,
    /// Jira couldn't answer the last time, even when its answer from before is here.
    has_failed: bool,
    could_ask: bool,
    /// What was read last, or is being read now.
    read: Option<Moment>,
    is_reading: bool,
    is_asking: bool,
    changes: u64,
    _reading: Task<()>,
}

impl Source {
    pub fn new(session: &Session, copy: &LocalCopy, area: Entity<BoardArea>) -> Source {
        Source {
            area,
            session: session.clone(),
            copy: copy.clone(),
            known: None,
            trouble: None,
            answered: None,
            has_failed: false,
            could_ask: false,
            read: None,
            is_reading: false,
            is_asking: false,
            changes: 0,
            _reading: Task::ready(()),
        }
    }

    /// The newest there is. When something changed since, it reads that and notifies. Only a
    /// report that is drawn asks for this, so nothing is read for the others.
    pub fn latest(
        &mut self,
        board: &str,
        scope: Scope,
        cx: &mut Context<Self>,
    ) -> Result<Arc<Known>, Trouble> {
        let version = self.area.read(cx).version();
        if !self.is_reading {
            let can_ask = !self.area.read(cx).is_offline();
            // The connection came back.
            if self.has_failed && can_ask && !self.could_ask {
                (self.answered, self.read) = (None, None);
            }
            self.could_ask = can_ask;
        } else if self.area.read(cx).is_offline() {
            // It can come back before the question fails.
            self.could_ask = false;
        }
        let place = (board.to_string(), scope);
        // One at a time, or news that keeps coming would never let it finish.
        let is_other = self.read.as_ref().is_none_or(|(it, ..)| *it != place);
        let moment = (place, version, self.changes);
        if (is_other || !self.is_reading) && self.read.as_ref() != Some(&moment) {
            self.read(moment.clone(), cx);
        }
        let place = moment.0;
        let known = self.known.as_ref().filter(|(it, _)| *it == place);
        let trouble = self.trouble.as_ref().filter(|(it, _)| *it == place);
        match (known, trouble) {
            (Some((_, known)), _) => Ok(known.clone()),
            (_, Some((_, trouble))) => Err(trouble.clone()),
            _ if self.is_asking => Err(Trouble::Asking),
            _ => Err(Trouble::Reading),
        }
    }

    /// Why [`Source::latest`] is older than the last change, if it is.
    pub fn trouble(&self, board: &str, scope: &Scope) -> Option<&Trouble> {
        let trouble = self.trouble.as_ref();
        let trouble = trouble.filter(|((it, about), _)| it == board && about == scope);
        trouble.map(|(_, trouble)| trouble)
    }

    pub fn area(&self) -> Entity<BoardArea> {
        self.area.clone()
    }

    /// Has Jira answer the query again. Until then its last answer stays.
    pub fn ask_again(&mut self, cx: &mut Context<Self>) {
        // Only when Jira was asked something.
        if self.answered.take().is_some() {
            self.read = None;
            cx.notify();
        }
    }

    pub fn is_asking(&self) -> bool {
        self.is_asking
    }

    /// Whether it helps to ask Jira again, because it couldn't answer.
    pub fn has_failed(&self) -> bool {
        self.has_failed
    }

    // ponytail: reads the past of all these work items again for every change. That is on another
    // thread, and one read at a time. Read only what changed if a board gets too large for it.
    fn read(&mut self, moment: Moment, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let Some(index) = area.index().cloned() else {
            return;
        };
        let questions = self.area.downgrade().questions(cx);
        let questions = questions.filter(|_| !area.is_offline());
        self.could_ask = questions.is_some();
        let (session, copy) = (self.session.clone(), self.copy.clone());
        let place = moment.0.clone();
        if self.has_failed && self.read.as_ref().is_none_or(|(it, ..)| *it != place) {
            self.answered = None;
        }
        let mut given = self.answered.clone();
        self.read = Some(moment);
        self.is_reading = true;
        self.is_asking = false;
        // News doesn't make Jira answer.
        self.has_failed &= self.answered.is_some();
        self._reading = cx.spawn(async move |this, cx| {
            loop {
                let (session, reader) = (session.clone(), copy.reader());
                let (place_now, index) = (place.clone(), index.clone());
                let answers = given.clone();
                let reading = cx.background_spawn(async move {
                    reader.read(|| load(&session, &place_now, index, answers))
                });
                let result = match reading.await {
                    // The local copy was closed.
                    None => return drop(this.update(cx, |this, _| this.is_reading = false)),
                    Some(Ok(Loaded::Ask(query, part))) => {
                        let _ = this.update(cx, |this, cx| {
                            this.is_asking = true;
                            cx.notify();
                        });
                        let questions = questions.clone();
                        let jql = for_jira(&query);
                        let asking = cx.background_spawn(async move {
                            let more = |it: &Results| it.ids.len() < MOST;
                            let questions = questions.ok_or(ApiError::Offline)?;
                            ask_jira(&*questions, &query, &part, |_| true, Utc::now(), more)
                        });
                        let answer = asking.await;
                        let has_failed = answer.is_err();
                        let answered = answer_of(jql, answer, &copy);
                        let _ = this.update(cx, |this, _| {
                            this.has_failed = has_failed;
                            // Also a failure, or every change would ask again.
                            this.answered = Some(answered.clone());
                        });
                        given = Some(answered);
                        continue;
                    }
                    Some(Ok(Loaded::Known(known))) => Ok(known),
                    Some(Err(trouble)) => Err(trouble),
                };
                let _ = this.update(cx, |this, cx| {
                    (this.is_reading, this.is_asking) = (false, false);
                    match result {
                        Ok(known) => {
                            this.known = Some((place, known));
                            this.trouble = None;
                        }
                        Err(trouble) => this.trouble = Some((place, trouble)),
                    }
                    cx.notify();
                });
                return;
            }
        });
    }

    /// For when a report shows, also one that was kept. Someone can have changed the swimlanes, which isn't news of Jira.
    pub fn follow_lanes(&mut self, board: &str, cx: &mut Context<Self>) {
        let Some((_, known)) = self.known.as_ref().filter(|((it, _), _)| it == board) else {
            return;
        };
        let store = self.copy.store.borrow();
        let now = store.as_ref().and_then(|it| lanes(it, board).ok());
        drop(store);
        if now.is_some_and(|now| now != known.lanes) {
            self.read_again(cx);
        }
    }

    /// As if the newest state of this board couldn't be read.
    #[cfg(test)]
    pub fn fail(&mut self, board: &str, trouble: Trouble, cx: &mut Context<Self>) {
        let place = (board.to_string(), Scope::Board);
        self.read = Some((place.clone(), self.area.read(cx).version(), self.changes));
        self.trouble = Some((place, trouble));
        cx.notify();
    }

    /// Someone chose other working days, or wants to try again.
    pub fn read_again(&mut self, cx: &mut Context<Self>) {
        self.changes += 1;
        cx.notify();
    }
}

/// Keeps what Jira said for when there is no connection, or takes what it said before.
fn answer_of(jql: String, answer: Result<Results, ApiError>, copy: &LocalCopy) -> Answered {
    let mut store = copy.store.borrow_mut();
    let results = match answer {
        Ok(mut results) => {
            // "All work" uses it too, and shows more of them.
            if let Some(store) = store.as_mut() {
                // Then it is asked again next time.
                let _ = store.save_answer(&jql, &results);
            }
            if results.ids.len() > MOST {
                results.ids.truncate(MOST);
                results.complete = false;
            }
            Ok(results)
        }
        Err(error) => {
            let last = store.as_ref().and_then(|it| it.answer(&jql).ok()?);
            last.map(|mut last| {
                // "All work" can have loaded more of them.
                last.complete &= last.ids.len() <= MOST;
                last.ids.truncate(MOST);
                last
            })
            .ok_or_else(|| match error {
                ApiError::Offline => (
                    "Only Jira can answer this",
                    "It needs a connection once.".to_string(),
                ),
                error => ("Jira can't answer this", why(&error)),
            })
        }
    };
    Answered { jql, results }
}

/// The swimlanes of a board that have a query. Jirst keeps them.
fn lanes(store: &Store, board: &str) -> Result<Vec<NamedQuery>, StoreError> {
    let mut lanes = store.board_view(board)?.queries;
    lanes.retain(|lane| !lane.jql.trim().is_empty());
    // As on the board.
    for lane in lanes.iter_mut().filter(|it| it.name.trim().is_empty()) {
        lane.name = lane.jql.clone();
    }
    Ok(lanes)
}

enum Loaded {
    Known(Arc<Known>),
    /// Only Jira can answer this query, because of this part of it.
    Ask(Query, String),
}

fn load(
    session: &Session,
    (board, scope): &Place,
    index: Index,
    given: Option<Answered>,
) -> Result<Loaded, Trouble> {
    let store = Store::open(&session.db_path, &session.db_key)?;
    let settings = store.board_settings(board)?.ok_or(Trouble::NoBoard)?;
    let names = Names::load(&store, &session.account.account_id)?;
    let now = Utc::now();
    let on_board = |id: &str, settings: &BoardSettings| {
        let answers = store.board_answers(id)?;
        let items = items_of(settings, &index, &names, &answers, now);
        items.map_err(|_| Trouble::AskJira)
    };
    let location = names.thing(RefKind::Board, board);
    let space = location.and_then(|(_, json)| json["location"]["projectId"].as_u64());
    let space = space.map(|id| id.to_string());
    let space = space.filter(|id| names.thing(RefKind::Space, id).is_some());
    let source = match scope {
        Scope::Board => None,
        // A board can be outside every space.
        Scope::Space => Some(match &space {
            Some(space) => reports::Source::Space(space.clone()),
            None => reports::Source::Board(board.clone()),
        }),
        Scope::Of(source) => Some(source.clone()),
    };
    let (mut jql, mut found, mut problem) = (None, None, None);
    let items = match &source {
        None => on_board(board, &settings)?,
        Some(reports::Source::Board(id)) => match store.board_settings(id)? {
            Some(settings) => on_board(id, &settings)?,
            None => return Err(Trouble::NoBoard),
        },
        Some(source) => {
            let query = jql_of(source, &names).map_err(|error| match error {
                dashboards::Problem::FilterNotShared => (
                    "You can't see this filter any more",
                    "Someone deleted it or stopped sharing it. Choose something else.".to_string(),
                ),
                _ => (
                    "This space isn't here any more",
                    "Choose something else.".to_string(),
                ),
            });
            let query = query.and_then(|text| {
                let text = text.unwrap_or_default();
                let query = parse(&text);
                jql = Some(text);
                query.map_err(|error| ("Jirst can't read this query", error.message.to_string()))
            });
            let results = match query {
                Err(problem) => Err(problem),
                Ok(query) => match run(&query, &names, &index, now) {
                    Ok(results) => Ok(results),
                    Err(not_local) => {
                        let asked = for_jira(&query);
                        match given.filter(|it| it.jql == asked) {
                            Some(given) => given.results,
                            None => return Ok(Loaded::Ask(query, not_local.part)),
                        }
                    }
                },
            };
            match results {
                Ok(mut results) => {
                    let items = std::mem::take(&mut results.ids);
                    found = Some(results);
                    items
                }
                Err(text) => {
                    problem = Some(text);
                    Vec::new()
                }
            }
        }
    };
    let epics = match settings.kind {
        BoardKind::Scrum if source.is_none() => epics_of(&settings, &items, &index, &names),
        _ => Vec::new(),
    };
    // Who belonged to an epic is in its history, and the epic can be outside the board.
    let mut with_past = items.clone();
    with_past.extend(epics.iter().map(|epic| epic.id));
    Ok(Loaded::Known(Arc::new(Known {
        past: Past::load(&store, &index, &with_past)?,
        epics,
        closed: store.closed_sprints(board)?,
        answers: store.board_answers(board)?,
        lanes: lanes(&store, board)?,
        site: session.credentials.site.clone(),
        days: Days {
            zone: names.zone(),
            off: days_off(&store, board),
        },
        work_time: store.work_time()?,
        space,
        source,
        jql,
        found,
        problem,
        settings,
        index,
        names,
        items,
    })))
}

/// Saturday and Sunday, until someone chooses others.
pub fn days_off(store: &Store, board: &str) -> Vec<Weekday> {
    let stored = store.setting(&format!("{DAYS_OFF}{board}")).ok().flatten();
    let Some(stored) = stored else {
        return vec![Weekday::Sat, Weekday::Sun];
    };
    stored
        .split(',')
        .filter_map(|day| day.parse().ok())
        .collect()
}

pub fn set_days_off(store: &mut Store, board: &str, off: &[Weekday]) -> Result<(), StoreError> {
    let off: Vec<_> = off.iter().map(Weekday::to_string).collect();
    store.set_setting(&format!("{DAYS_OFF}{board}"), &off.join(","))
}
