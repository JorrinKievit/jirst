//! What the reports of a board need from the local copy. All reports of that board share it.

use std::sync::Arc;

use chrono::{DateTime, Utc, Weekday};
use gpui_kit::{Context, Entity, Task, prelude::*};
use jirst_core::{
    board::{BoardSettings, Sprint, items_of},
    duration::WorkTime,
    facts::Index,
    jql::Names,
    log::Past,
    reports::{About, Days, Measure},
    session::Session,
    store::{Store, StoreError},
};

use crate::{
    board::BoardArea,
    charts::Unit,
    shell::{LocalCopy, Reader},
};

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
    pub days: Days,
    pub work_time: WorkTime,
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
}

/// Why there is nothing to work a report out from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    Reading,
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

/// The board, the version of [`BoardArea`] and how many times the days off changed.
type Moment = (String, u64, u64);

pub struct Source {
    area: Entity<BoardArea>,
    session: Session,
    copy: Reader,
    known: Option<(String, Arc<Known>)>,
    trouble: Option<(String, Trouble)>,
    /// What was read last, or is being read now.
    read: Option<Moment>,
    is_reading: bool,
    changes: u64,
    _reading: Task<()>,
}

impl Source {
    pub fn new(session: &Session, copy: &LocalCopy, area: Entity<BoardArea>) -> Source {
        Source {
            area,
            session: session.clone(),
            copy: copy.reader(),
            known: None,
            trouble: None,
            read: None,
            is_reading: false,
            changes: 0,
            _reading: Task::ready(()),
        }
    }

    /// The newest there is. When something changed since, it reads that and notifies. Only a
    /// report that is drawn asks for this, so nothing is read for the others.
    pub fn latest(&mut self, board: &str, cx: &mut Context<Self>) -> Result<Arc<Known>, Trouble> {
        let version = self.area.read(cx).version();
        let moment = (board.to_string(), version, self.changes);
        // One at a time, or news that keeps coming would never let it finish.
        if !self.is_reading && self.read.as_ref() != Some(&moment) {
            self.read(moment, cx);
        }
        let known = self.known.as_ref().filter(|(it, _)| it == board);
        let trouble = self.trouble.as_ref().filter(|(it, _)| it == board);
        match (known, trouble) {
            (Some((_, known)), _) => Ok(known.clone()),
            (_, Some((_, trouble))) => Err(trouble.clone()),
            _ => Err(Trouble::Reading),
        }
    }

    /// Why [`Source::latest`] is older than the last change, if it is.
    pub fn trouble(&self, board: &str) -> Option<&Trouble> {
        let trouble = self.trouble.as_ref().filter(|(it, _)| it == board);
        trouble.map(|(_, trouble)| trouble)
    }

    // ponytail: reads the past of the whole board again for every change. That is on another
    // thread, and one read at a time. Read only what changed if a board gets too large for it.
    fn read(&mut self, moment: Moment, cx: &mut Context<Self>) {
        let Some(index) = self.area.read(cx).index().cloned() else {
            return;
        };
        let (session, copy) = (self.session.clone(), self.copy.clone());
        let board = moment.0.clone();
        self.read = Some(moment);
        self.is_reading = true;
        let id = board.clone();
        let reading = cx.background_spawn(async move { copy.read(|| load(&session, &id, index)) });
        self._reading = cx.spawn(async move |this, cx| {
            let answer = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.is_reading = false;
                match answer {
                    // The local copy was closed.
                    None => return,
                    Some(Ok(known)) => {
                        this.known = Some((board, Arc::new(known)));
                        this.trouble = None;
                    }
                    Some(Err(trouble)) => this.trouble = Some((board, trouble)),
                }
                cx.notify();
            });
        });
    }

    /// As if the newest state of this board couldn't be read.
    #[cfg(test)]
    pub fn fail(&mut self, board: &str, trouble: Trouble, cx: &mut Context<Self>) {
        self.read = Some((board.into(), self.area.read(cx).version(), self.changes));
        self.trouble = Some((board.into(), trouble));
        cx.notify();
    }

    /// Someone chose other working days, or wants to try again.
    pub fn read_again(&mut self, cx: &mut Context<Self>) {
        self.changes += 1;
        cx.notify();
    }
}

fn load(session: &Session, board: &str, index: Index) -> Result<Known, Trouble> {
    let store = Store::open(&session.db_path, &session.db_key)?;
    let settings = store.board_settings(board)?.ok_or(Trouble::NoBoard)?;
    let names = Names::load(&store, &session.account.account_id)?;
    let answers = store.board_answers(board)?;
    let items = items_of(&settings, &index, &names, &answers, Utc::now());
    let items = items.map_err(|_| Trouble::AskJira)?;
    Ok(Known {
        past: Past::load(&store, &index, &items)?,
        closed: store.closed_sprints(board)?,
        days: Days {
            zone: names.zone(),
            off: days_off(&store, board),
        },
        work_time: store.work_time()?,
        settings,
        index,
        names,
        items,
    })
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
