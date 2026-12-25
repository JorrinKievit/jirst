//! Work that came in, next to what was resolved, and work items by one of their dates.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use gpui_kit::{AnyElement, IntoElement, WeakEntity};
use jirst_core::{
    dashboards::MarkedVersions,
    query::Control,
    reports::over_time::{created_resolved, recently_created, time_since},
};

use super::{
    Report,
    frame::{Frame, picker},
    known::Known,
    over_time::{Line, Options, Over, OverTime, Periods, Shape},
    source::{Choice, pick, switch},
};
use crate::charts::ChartColour;

const CREATED: &str = "created";

/// The work items behind the number of each period, each once. With `add_up` that number is of all
/// periods until then.
// ponytail: a list per period, and every row on the screen copies its own. That is some tens of MB
// for 10,000 work items in 300 days. Add them up when someone opens a period if that is too much.
fn behind<'a, const N: usize>(
    periods: impl Iterator<Item = [&'a [u64]; N]>,
    add_up: bool,
) -> Vec<Vec<u64>> {
    let (mut seen, mut items) = (HashSet::new(), Vec::new());
    let each = periods.map(|lists| {
        if !add_up {
            seen.clear();
            items.clear();
        }
        let new = lists.into_iter().flatten().copied();
        items.extend(new.filter(|id| seen.insert(*id)));
        items.clone()
    });
    each.collect()
}

pub struct CreatedResolved;

impl OverTime for CreatedResolved {
    const REPORT: Report = Report::CreatedResolved;
    const NEEDS_PAST: bool = true;

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Periods {
        let about = known.about(now).lookup();
        let (per, days) = (options.per, options.days());
        let mut all = created_resolved(&known.items, &about, per, days, options.add_up);
        all.versions.retain(|(_, name)| options.versions.has(name));
        let periods = all.periods.iter();
        let values = |value: fn(&_) -> usize| periods.clone().map(|it| value(it) as f64).collect();
        let open = options.trend.then_some(ChartColour::Four);
        Periods {
            shape: Shape::Lines,
            axis: "Work items".into(),
            at: periods.clone().map(|it| it.at).collect(),
            lines: vec![
                Line {
                    name: "Created".into(),
                    colour: Some(ChartColour::Two),
                    values: values(|it: &jirst_core::reports::over_time::CreatedResolvedIn| {
                        it.created_count
                    }),
                },
                Line {
                    name: "Resolved".into(),
                    colour: Some(ChartColour::Done),
                    values: values(|it| it.resolved_count),
                },
                Line {
                    name: "Open".into(),
                    colour: open,
                    values: values(|it| it.open),
                },
            ],
            items: behind(
                periods.clone().map(|it| [&it.created[..], &it.resolved]),
                options.add_up,
            ),
            marks: all.versions,
        }
    }

    fn controls(
        options: &Options,
        _: &Known,
        frame: &WeakEntity<Frame<Over<Self>>>,
    ) -> Vec<AnyElement> {
        let versions = [
            ("All", MarkedVersions::All),
            ("Major", MarkedVersions::Major),
            ("None", MarkedVersions::None),
        ];
        let versions = versions.map(|(name, it)| (name.into(), it)).into();
        let set = |options: &mut Options, versions| options.versions = versions;
        vec![
            picker(
                "versions",
                "Versions",
                versions,
                &options.versions,
                set,
                frame,
            ),
            switch(
                "add-up",
                "Add up",
                options.add_up,
                |it, on| it.add_up = on,
                frame,
            ),
            switch(
                "trend",
                "Show open work",
                options.trend,
                |it, on| it.trend = on,
                frame,
            ),
        ]
    }
}

pub struct RecentlyCreated;

impl OverTime for RecentlyCreated {
    const REPORT: Report = Report::RecentlyCreated;

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Periods {
        let about = known.about(now).lookup();
        let all = recently_created(&known.items, &about, options.per, options.days());
        Periods {
            shape: Shape::Bars,
            axis: "Created work items".into(),
            at: all.iter().map(|it| it.0).collect(),
            lines: vec![
                Line {
                    name: "Resolved".into(),
                    colour: Some(ChartColour::Done),
                    values: all.iter().map(|it| it.2.len() as f64).collect(),
                },
                Line {
                    name: "Open".into(),
                    colour: Some(ChartColour::Two),
                    values: all.iter().map(|it| it.1.len() as f64).collect(),
                },
            ],
            items: all.into_iter().map(|it| [it.1, it.2].concat()).collect(),
            marks: Vec::new(),
        }
    }
}

pub struct TimeSince;

impl OverTime for TimeSince {
    const REPORT: Report = Report::TimeSince;
    const WHY_EMPTY: &'static str = "There are no work items with a date to count here.";

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Periods {
        let about = known.about(now).lookup();
        let field = options.field.as_deref().unwrap_or(CREATED);
        let (per, days) = (options.per, options.days());
        let all = time_since(&known.items, field, &about, per, days, options.add_up);
        Periods {
            shape: Shape::Bars,
            axis: format!("Work items by {}", known.names.field_name(field)).into(),
            at: all.iter().map(|it| it.at).collect(),
            lines: vec![Line {
                name: "Work items".into(),
                colour: Some(ChartColour::One),
                values: all.iter().map(|it| it.value).collect(),
            }],
            items: behind(all.iter().map(|it| [&it.items[..]]), options.add_up),
            marks: Vec::new(),
        }
    }

    fn controls(
        options: &Options,
        known: &Known,
        frame: &WeakEntity<Frame<Over<Self>>>,
    ) -> Vec<AnyElement> {
        let fields = known.names.filter_fields().into_iter();
        let dates = fields.filter(|it| it.control == Control::Dates);
        let dates = dates.map(|it| pick(it.id, it.name)).collect();
        let now = options.field.clone().unwrap_or(CREATED.into());
        let otherwise = known.names.field_name(&now).to_string();
        let set = |options: &mut Options, field| options.field = Some(field);
        let field = Choice::new(("date-field", "Date"), dates, now, otherwise, set, frame);
        vec![
            field.into_any_element(),
            switch(
                "add-up",
                "Add up",
                options.add_up,
                |it, on| it.add_up = on,
                frame,
            ),
        ]
    }
}
