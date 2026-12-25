//! What the insights work out, away from the screen.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use jirst_core::{
    board::{Answers, BoardView, Filters, Sprint},
    facts::Named,
    reports::{
        About, Measure, Missing, filtered,
        insights::{self, Attention, Commitment},
        sprint::{self, What},
    },
};

use crate::{
    charts::Unit,
    releases::work_items,
    reports::{Known, sprint as report},
};

/// What someone looks at. Something else here means that the numbers are old.
#[derive(Clone, PartialEq)]
pub struct Looked {
    pub board: String,
    pub is_backlog: bool,
    /// The filters of this person, and where sub-tasks go. The rest is as in every view.
    pub view: BoardView,
    /// On a board without sprints. The history of a sprint isn't in its cards.
    pub cards: Vec<u64>,
}

impl Looked {
    /// The filter on sprints says which sprint, and leaves nothing out.
    pub fn is_filtered(&self) -> bool {
        let filters = Filters {
            sprints: Vec::new(),
            ..self.view.filters.clone()
        };
        filters != Filters::default()
    }
}

pub struct Numbers {
    pub known: Arc<Known>,
    pub looked: Looked,
    /// The ones to choose from.
    pub sprints: Vec<Sprint>,
    pub sprint: Option<Sprint>,
    pub by: Measure,
    pub missing: Missing,
    /// For a backlog.
    pub planning: Option<Planning>,
    /// For a sprint on a board.
    pub running: Option<Running>,
    /// For every board.
    pub attention: Vec<Attention>,
    pub times: Vec<(String, f64)>,
}

pub struct Planning {
    pub commitment: Commitment,
    pub types: Vec<(Named, usize)>,
}

pub struct Running {
    pub progress: [f64; 3],
    pub report: report::Numbers,
    pub epics: Vec<(Option<u64>, [f64; 3])>,
}

impl Numbers {
    pub fn work_out(
        known: Arc<Known>,
        looked: Looked,
        chosen: Option<u64>,
        answers: &Answers,
        now: DateTime<Utc>,
    ) -> Numbers {
        let (by, by_name) = report::measure(None, &known);
        let has_sprints = known.settings.kind.has_sprints();
        let sprints = known.settings.sprints.iter();
        let sprints = sprints.filter(|it| has_sprints && (looked.is_backlog || it.active));
        let sprints: Vec<Sprint> = sprints.cloned().collect();
        let find = |id: u64| sprints.iter().find(|it| it.id == id);
        let filter = looked.view.filters.sprints.iter();
        let next = || sprints.iter().find(|it| looked.is_backlog && !it.active);
        let sprint = chosen.and_then(find);
        let sprint = sprint.or_else(|| filter.copied().find_map(find));
        let sprint = sprint.or_else(next).or(sprints.first()).cloned();

        let all = known.about(now);
        let left = filtered(
            &known.items,
            &known.settings,
            &looked.view,
            &known.index,
            &known.names,
            answers,
            now,
        );
        let about = About {
            items: &left,
            ..all
        };
        let in_sprint = sprint.as_ref();
        let in_sprint = in_sprint.map(|it| insights::in_sprint(&about, &left, it.id));
        let planning = sprint.as_ref().zip(in_sprint.as_ref());
        let planning = planning.filter(|_| looked.is_backlog);
        let planning = planning.map(|(sprint, items)| Planning {
            commitment: insights::commitment(&about, sprint, &known.closed, &by),
            types: insights::work_types(&about, items),
        });
        let running = sprint.as_ref().zip(in_sprint.as_ref());
        let running = running.filter(|_| !looked.is_backlog);
        let running = running.map(|(it, items)| Running {
            progress: insights::progress(&about, items, &by),
            report: report::Numbers {
                sprint: Some(it.clone()),
                by: by.clone(),
                by_name,
                report: sprint::sprint(&about, it, &by),
            },
            epics: insights::epics(&about, items, &by),
        });
        let here = match has_sprints {
            true => in_sprint.unwrap_or_default(),
            false => looked.cards.clone(),
        };
        // What is normal goes by everything on the board, whatever is filtered.
        let all = known.about(now);
        let (attention, times) = match looked.is_backlog {
            true => Default::default(),
            false => (
                insights::attention(&all, &here),
                insights::time_in_status(&all, &here),
            ),
        };
        Numbers {
            missing: insights::missing(&all, &by),
            looked,
            sprints,
            sprint,
            by,
            planning,
            running,
            attention,
            times,
            known,
        }
    }

    pub fn unit(&self) -> Unit {
        self.known.unit(&self.by)
    }

    /// Such as "8 points", "8 work items" or "2d 3h".
    pub fn amount(&self, value: f64) -> String {
        let text = self.unit().write(value);
        match &self.by {
            Measure::Items if value.fract() == 0. => work_items(value as usize),
            // An average.
            Measure::Items => format!("{text} work items"),
            Measure::Number(_) if value == 1. => "1 point".into(),
            Measure::Number(_) => format!("{text} points"),
            _ => text,
        }
    }
}

/// Where the planned work is, compared to what this team usually completes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Below,
    Within,
    Above,
}

impl Planning {
    /// In round numbers, so the words and the comparison say the same.
    pub fn range(&self, unit: Unit) -> Option<(f64, f64)> {
        let (low, high) = self.commitment.range?;
        let step = match unit {
            Unit::Number | Unit::Days if high >= 5. => 1.,
            Unit::Number | Unit::Days => 0.1,
            Unit::Time { .. } if high >= 36_000. => 3600.,
            Unit::Time { .. } => 60.,
        };
        // Dividing by ten leaves 0.30000000000000004.
        let round = |it: f64| ((it / step).round() * step * 1e6).round() / 1e6;
        Some((round(low), round(high)))
    }

    pub fn fit(&self, unit: Unit) -> Option<Fit> {
        let (low, high) = self.range(unit)?;
        let planned = self.commitment.planned;
        Some(match planned {
            _ if planned < low => Fit::Below,
            _ if planned > high => Fit::Above,
            _ => Fit::Within,
        })
    }
}

/// Such as "9 days".
pub fn days(days: f64) -> String {
    match days.floor() as u64 {
        0 => match (days * 24.).floor() as u64 {
            0 => "under an hour".into(),
            1 => "1 hour".into(),
            hours => format!("{hours} hours"),
        },
        1 => "1 day".into(),
        days => format!("{} days", crate::shell::thousands(days)),
    }
}

/// Whether a step of the burndown chart is about how much work the sprint has.
pub fn is_scope(what: What) -> bool {
    matches!(what, What::Added | What::Removed | What::Estimate { .. })
}
