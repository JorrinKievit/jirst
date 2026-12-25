//! Work that came in, next to what was resolved, and work items by one of their dates.

use chrono::{DateTime, Utc};
use gpui_kit::{AnyElement, IntoElement, WeakEntity};
use jirst_core::{
    dashboards::MarkedVersions,
    jql::Names,
    query::Control,
    reports::over_time::{
        self, Bar, CreatedResolvedIn, created_resolved, recently_created, time_since,
    },
};

use super::{
    Report,
    frame::{Frame, picker},
    known::Known,
    over_time::{Behind, Line, Options, Over, OverTime, Periods, Shape},
    source::{Choice, pick, switch},
};
use crate::charts::ChartColour;

const CREATED: &str = "created";

/// With the open work when `trend` is on.
pub fn created_and_resolved(
    all: &over_time::CreatedResolved,
    trend: bool,
    add_up: bool,
) -> Periods {
    let periods = all.periods.iter();
    let values = |value: fn(&CreatedResolvedIn) -> usize| {
        periods.clone().map(|it| value(it) as f64).collect()
    };
    let line = |name: &'static str, colour, values| Line {
        name: name.into(),
        colour,
        values,
    };
    let behind = periods.clone();
    let behind = behind.map(|it| [&it.created[..], &it.resolved].concat());
    Periods {
        shape: Shape::Lines,
        axis: "Work items".into(),
        at: periods.clone().map(|it| it.at).collect(),
        lines: vec![
            line(
                "Created",
                Some(ChartColour::Two),
                values(|it| it.created_count),
            ),
            line(
                "Resolved",
                Some(ChartColour::Done),
                values(|it| it.resolved_count),
            ),
            line(
                "Open",
                trend.then_some(ChartColour::Four),
                values(|it| it.open),
            ),
        ],
        behind: Behind::new(behind.collect(), add_up),
        marks: all.versions.clone(),
    }
}

/// Per period what is open now, and what is resolved.
pub fn recent(all: &[(DateTime<Utc>, Vec<u64>, Vec<u64>)]) -> Periods {
    let line = |name: &'static str, colour, values| Line {
        name: name.into(),
        colour: Some(colour),
        values,
    };
    let resolved = all.iter().map(|it| it.2.len() as f64).collect();
    let open = all.iter().map(|it| it.1.len() as f64).collect();
    let behind = all.iter().map(|it| [&it.1[..], &it.2].concat());
    Periods {
        shape: Shape::Bars,
        axis: "Created work items".into(),
        at: all.iter().map(|it| it.0).collect(),
        lines: vec![
            line("Resolved", ChartColour::Done, resolved),
            line("Open", ChartColour::Two, open),
        ],
        behind: Behind::Each(behind.collect()),
        marks: Vec::new(),
    }
}

/// How many have a date in this field.
pub fn since(all: &[Bar], field: &str, names: &Names, add_up: bool) -> Periods {
    Periods {
        shape: Shape::Bars,
        axis: format!("Work items by {}", names.field_name(field)).into(),
        at: all.iter().map(|it| it.at).collect(),
        lines: vec![Line {
            name: "Work items".into(),
            colour: Some(ChartColour::One),
            values: all.iter().map(|it| it.value).collect(),
        }],
        behind: Behind::new(all.iter().map(|it| it.items.clone()).collect(), add_up),
        marks: Vec::new(),
    }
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
        created_and_resolved(&all, options.trend, options.add_up)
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
        recent(&all)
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
        since(&all, field, &known.names, options.add_up)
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
