//! Cycle time: how long work took from "In progress" to "Done", one week next to the 12 before it.

use chrono::{DateTime, Datelike, Days, NaiveDate, Utc};
use gpui_kit::{
    AnyElement, App, Entity, Role, SharedString, WeakEntity,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::reports::{
    Missing,
    control::Dot,
    cycle::{self, Finished},
};
use serde::{Deserialize, Serialize};

use super::{
    Opens, Report,
    control::{columns, dots, row, write_days},
    frame::{Chart, Frame, ReportView, Section, picker},
    known::Known,
    report_url,
};
use crate::{
    charts::{BarChart, ChartColour, ChartState, Marked, Series, Unit, day_start},
    theme::ActiveRoles,
};

const OURS: &str = "From In progress to Done. Jira measures from the first commit to the \
    deployment, and doesn't share that.";
/// How many weeks there are to choose from.
const WEEKS: u64 = 52;

pub struct CycleTime;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// The first day of it. `None` for this week.
    week: Option<NaiveDate>,
}

pub struct Numbers {
    cycle: cycle::Cycle,
    /// The first days of this week and of the chosen one.
    this_week: NaiveDate,
    week: NaiveDate,
}

impl Numbers {
    fn median(&self) -> Option<f64> {
        self.cycle.weeks.last()?.1
    }

    /// What the chosen week says about the ones before it, and whether that is good news.
    fn compared(&self) -> (String, Option<bool>) {
        let (now, before) = match (self.median(), self.cycle.before) {
            (None, _) => {
                return (
                    "Nothing went from In progress to Done in this week".into(),
                    None,
                );
            }
            (_, None) => {
                return (
                    "Nothing to compare with in the 12 weeks before".into(),
                    None,
                );
            }
            (Some(now), Some(before)) => (now, before),
        };
        let apart = now - before;
        match apart.abs() < 0.05 {
            true => ("As fast as the 12 weeks before".into(), None),
            false => {
                let word = if apart < 0. { "faster" } else { "slower" };
                let text = write_days(apart.abs());
                (
                    format!("{text} {word} than the 12 weeks before"),
                    Some(apart < 0.),
                )
            }
        }
    }
}

/// "14 – 20 Dec 2026"
fn write_week(first: NaiveDate) -> String {
    let last = first + Days::new(6);
    let start = match (first.year() == last.year(), first.month() == last.month()) {
        (true, true) => "%-d",
        (true, false) => "%-d %b",
        _ => "%-d %b %Y",
    };
    format!("{} – {}", first.format(start), last.format("%-d %b %Y"))
}

impl ReportView for CycleTime {
    const REPORT: Report = Report::Cycle;
    const HAS_DAYS_OFF: bool = false;
    const CAN_PRESS: bool = true;
    type Options = Options;
    type Numbers = Numbers;

    fn compute(options: &Options, known: &Known, now: DateTime<Utc>) -> Numbers {
        let first = |day: NaiveDate| day.week(known.names.week_start()).first_day();
        let this_week = first(known.days.day(now));
        let week = options.week.map_or(this_week, first).min(this_week);
        Numbers {
            cycle: cycle::cycle(&known.about(now), week),
            this_week,
            week,
        }
    }

    fn missing(numbers: &Numbers) -> Missing {
        numbers.cycle.missing
    }

    fn subject(numbers: &Numbers) -> Option<String> {
        Some(write_week(numbers.week))
    }

    fn controls(
        _: &Options,
        numbers: &Numbers,
        _: &Known,
        frame: &WeakEntity<Frame<Self>>,
    ) -> Vec<AnyElement> {
        let mut weeks: Vec<_> = (0..WEEKS)
            .map(|back| numbers.this_week - Days::new(back * 7))
            .collect();
        // Someone can go further back in the chart.
        if !weeks.contains(&numbers.week) {
            weeks.push(numbers.week);
        }
        let weeks = weeks.into_iter().map(|week| {
            let is_now = week == numbers.this_week;
            let name = match is_now {
                true => "This week".into(),
                false => write_week(week),
            };
            // This week stays this week when the next one starts.
            (SharedString::from(name), (!is_now).then_some(week))
        });
        let now = (numbers.week != numbers.this_week).then_some(numbers.week);
        let set = |options: &mut Options, week| options.week = week;
        vec![picker("week", "Week", weeks.collect(), &now, set, frame)]
    }

    fn head(numbers: &Numbers, known: &Known, cx: &App) -> Option<AnyElement> {
        let roles = cx.roles();
        let (compared, is_good) = numbers.compared();
        let median = numbers.median();
        let median = median.map(|it| format!("Median {}", write_days(it)));
        let label = median.iter().chain([&compared]).cloned();
        let label = label.collect::<Vec<_>>().join(", ");
        let colour = match is_good {
            Some(true) => roles.success,
            Some(false) => roles.danger,
            None => roles.text,
        };
        let facts = h_flex()
            .id("cycle-facts")
            .role(Role::Group)
            .aria_label(label)
            .test_support()
            .flex_wrap()
            .gap_x_4()
            .gap_y_1()
            .children(median)
            .child(div().text_color(colour).child(compared));
        let url = report_url(known, "cycle-time");
        let link = url.map(|url| {
            Button::new("jira-report")
                .link()
                .small()
                .label("Open Jira's report")
                .on_click(move |_, _, cx| cx.open_url(&url))
        });
        let ours = div()
            .id("ours")
            .role(Role::Note)
            .aria_label(OURS)
            .test_support()
            .text_color(roles.text_muted)
            .child(OURS);
        let ours = h_flex().flex_wrap().gap_x_2().child(ours).children(link);
        let head = v_flex().gap_1().text_sm().child(facts).child(ours);
        Some(head.into_any_element())
    }

    fn chart(_: &Options, numbers: &Numbers, _: &Known, state: &Entity<ChartState>) -> Chart {
        let weeks = &numbers.cycle.weeks;
        let places = weeks.iter().map(|it| it.0.format("%-d %b").to_string());
        let bars = weeks.iter().enumerate();
        let bars = bars.filter_map(|(at, it)| Some((at as f64, it.1?)));
        let why = "Nothing went from In progress to Done in these 13 weeks.";
        let chart = BarChart::new(state, Self::REPORT.name(), why, places)
            .axis("Median elapsed time per week, in days")
            .unit(Unit::Days)
            .bars(Series::new("Median, in days", ChartColour::One, bars))
            .chosen(weeks.len() - 1);
        Chart::Bars(match numbers.cycle.before {
            Some(before) => chart.across(before, "Median of the 12 weeks before"),
            None => chart,
        })
    }

    fn second(
        numbers: &Numbers,
        known: &Known,
        state: &Entity<ChartState>,
    ) -> Option<(SharedString, Chart)> {
        if numbers.cycle.items.is_empty() {
            // The line above the first chart says so.
            return None;
        }
        let all = numbers.cycle.items.iter().map(|it| Dot {
            at: it.at,
            days: it.days,
            items: vec![it.item],
        });
        let mut all: Vec<_> = all.collect();
        all.sort_by_key(|dot| dot.at);
        let start = |day| day_start(day, known.days.zone);
        let chart = dots("Work items of this week", "", &all, known, state)
            .span(start(numbers.week), start(numbers.week + Days::new(7)));
        let chart = match numbers.median() {
            Some(median) => chart.across(median, "Median"),
            None => chart,
        };
        let title = format!("Done in {}", write_week(numbers.week));
        Some((title.into(), Chart::Dots(chart)))
    }

    fn press(numbers: &Numbers, marked: Marked) -> Option<Box<dyn Fn(&mut Options)>> {
        let week = numbers.cycle.weeks.get(marked.index)?.0;
        let week = (week != numbers.this_week).then_some(week);
        Some(Box::new(move |options| options.week = week))
    }

    fn sections(numbers: &Numbers, known: &Known) -> Vec<Section> {
        let rows = numbers.cycle.items.iter();
        let rows = rows.map(|Finished { item, at, days }| row(*item, *at, *days, known));
        vec![Section {
            title: None,
            columns: columns("Done"),
            rows: rows.collect(),
        }]
    }

    fn points(_: &Numbers) -> Vec<(f64, Opens)> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weeks_in_words() {
        let day = |text: &str| write_week(text.parse().unwrap());
        assert_eq!(day("2026-12-14"), "14 – 20 Dec 2026");
        assert_eq!(day("2026-11-30"), "30 Nov – 6 Dec 2026");
        assert_eq!(day("2026-12-28"), "28 Dec 2026 – 3 Jan 2027");
    }
}
