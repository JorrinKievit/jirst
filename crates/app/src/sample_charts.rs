//! Every chart with made-up numbers, for the gallery.

use chrono::NaiveDate;
use chrono_tz::{Europe::Amsterdam, Tz};
use gpui_kit::{
    App, Context, Div, Entity, FontWeight, IntoElement, Render, SharedString, Window,
    component::{ActiveTheme, h_flex, scroll::ScrollableElement, v_flex},
    div,
    prelude::*,
    px,
};

use crate::{
    charts::{
        Band, BarChart, ChartColour, ChartState, Dot, DotChart, Marked, PieChart, Series, Slice,
        TimeChart, Unit, day_start,
    },
    theme::{ActiveRoles, raised_shadow},
};

const ZONE: Tz = Amsterdam;
const DAY: f64 = 86_400.;
const WORK: Unit = Unit::Time {
    hours_per_day: 8.,
    days_per_week: 5.,
};

/// Day, hour, points left and what happened.
const BURNDOWN: [(u32, f64, f64, &str); 12] = [
    (1, 9., 42., "Sprint started"),
    (2, 11., 39., "FERRY-12 done"),
    (3, 15.5, 34., "FERRY-9 done"),
    (4, 10., 37., "FERRY-31 added"),
    (4, 16., 32., "FERRY-14 done"),
    (7, 9.5, 27., "FERRY-18 done"),
    (8, 14., 30., "FERRY-9 reopened"),
    (9, 11., 22., "FERRY-9 and FERRY-20 done"),
    (10, 16., 14., "FERRY-22 done"),
    (11, 13., 11., "FERRY-31 removed"),
    (14, 10., 5., "FERRY-25 done"),
    (14, 14., 5., "Now"),
];

pub struct SampleCharts {
    states: Vec<Entity<ChartState>>,
    opened: SharedString,
}

impl SampleCharts {
    pub fn new(cx: &mut Context<Self>) -> SampleCharts {
        let states = (0..14).map(|_| {
            let state = cx.new(|cx| ChartState::new(cx));
            cx.observe(&state, |_, _, cx| cx.notify()).detach();
            state
        });
        SampleCharts {
            states: states.collect(),
            opened: "Click a point, or press Enter on one".into(),
        }
    }

    /// The changes of a sprint. The one the chart is at is marked.
    fn changes(&self, marked: Option<Marked>, cx: &App) -> Div {
        let roles = cx.roles();
        let rows = BURNDOWN
            .iter()
            .enumerate()
            .map(|(index, (day, _, left, what))| {
                h_flex()
                    .h_6()
                    .px_2()
                    .gap_3()
                    .rounded(cx.theme().radius)
                    .when(marked.map(|marked| marked.index) == Some(index), |row| {
                        row.bg(roles.hover)
                    })
                    .child(
                        div()
                            .w_12()
                            .flex_shrink_0()
                            .text_color(roles.text_muted)
                            .child(format!("{day} Dec")),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(*what))
                    .child(div().flex_shrink_0().child(left.to_string()))
            });
        v_flex().text_sm().children(rows)
    }
}

/// A moment in December 2026.
fn december(day: u32, hour: f64) -> f64 {
    let day = NaiveDate::from_ymd_opt(2026, 12, day).expect("December has this day");
    day_start(day, ZONE) + hour * 3600.
}

fn tile(name: &'static str, chart: impl IntoElement, cx: &App) -> Div {
    v_flex()
        .w_full()
        .p_4()
        .gap_3()
        .rounded(cx.theme().radius_lg)
        .bg(cx.roles().raised)
        .shadow(raised_shadow(cx))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
        .child(chart)
}

impl Render for SampleCharts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut states = self.states.iter();
        let mut state = || states.next().expect("a state for every chart");
        let weekends = [(5, 7), (12, 14)].map(|(from, to)| (december(from, 0.), december(to, 0.)));
        let this = cx.weak_entity();
        let opened = move |marked: Marked, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.opened = format!("Opened point {}", marked.index + 1).into();
                cx.notify();
            });
        };

        let first = state();
        let marked = first.read(cx).marked(window);
        let left = BURNDOWN.map(|(day, hour, left, _)| (december(day, hour), left));
        let guide = [(december(1, 9.), 42.), (december(15, 9.), 0.)];
        let burndown = TimeChart::new(first, "Burndown chart", "No sprint", ZONE)
            .steps(Series::new("Remaining work", ChartColour::Remaining, left))
            .guide(Series::new("Guideline", ChartColour::Quiet, guide))
            .off(weekends)
            .mark(december(14, 14.), "Today")
            .span(december(1, 9.), december(15, 9.))
            .axis("Story points")
            .on_open(opened.clone());

        let scope =
            [(1, 42.), (4, 45.), (11, 42.), (15, 42.)].map(|(day, y)| (december(day, 10.), y));
        let done = [
            (1, 0.),
            (2, 3.),
            (3, 8.),
            (7, 18.),
            (9, 23.),
            (14, 37.),
            (15, 37.),
        ];
        let done = done.map(|(day, y)| (december(day, 10.), y));
        let burnup = TimeChart::new(state(), "Burnup chart", "No sprint", ZONE)
            .steps(Series::new("Work scope", ChartColour::Scope, scope))
            .steps(Series::new("Completed work", ChartColour::Done, done))
            .guide(Series::new(
                "Guideline",
                ChartColour::Quiet,
                [(december(1, 9.), 0.), (december(15, 9.), 42.)],
            ))
            .off(weekends)
            .span(december(1, 9.), december(15, 9.));

        let day = |at: usize| december(1, 0.) + at as f64 * DAY;
        let wave = |at: usize, size: f64| (size * (1.5 + (at as f64 / 9.).sin())).round();
        let flow = [
            ("Done", ChartColour::Done, 0.),
            ("Waiting for the harbour master", ChartColour::One, 4.),
            ("In review", ChartColour::Two, 3.),
            ("In progress", ChartColour::Three, 6.),
            ("To do", ChartColour::Four, 14.),
        ];
        let flow = flow.into_iter().fold(
            TimeChart::new(state(), "Cumulative flow diagram", "No history", ZONE).names_at_end(),
            |chart, (name, colour, size)| {
                let days = (0..90).map(|at| {
                    let count = if size == 0. {
                        (at as f64 * 0.8).round()
                    } else {
                        wave(at, size)
                    };
                    (day(at), count)
                });
                chart.area(Series::new(name, colour, days))
            },
        );

        let sprints = [
            "Sprint 18",
            "Sprint 19",
            "Sprint 20",
            "Sprint 21",
            "Sprint 22",
        ];
        let bars = |name: &'static str, colour, values: &[f64]| {
            let points = values
                .iter()
                .enumerate()
                .map(|(at, value)| (at as f64, *value));
            Series::new(name, colour, points)
        };
        let velocity = BarChart::new(state(), "Velocity", "Needs a completed sprint", sprints)
            .bars(bars(
                "Commitment",
                ChartColour::Quiet,
                &[40., 42., 36., 45., 42.],
            ))
            .bars(bars(
                "Completed",
                ChartColour::Done,
                &[31.5, 42., 30., 38.5, 37.],
            ))
            .across(35.8, "Average")
            .on_open(opened.clone())
            .axis("Story points");

        let forecast = BarChart::new(
            state(),
            "Epic burndown",
            "Needs a completed sprint",
            [
                "Start",
                "Sprint 20",
                "Sprint 21",
                "Sprint 22",
                "Forecast 1",
                "Forecast 2",
            ],
        )
        .bars(bars(
            "Work left",
            ChartColour::Remaining,
            &[60., 48., 36., 22.],
        ))
        .bars(bars("Work added", ChartColour::Scope, &[0., 8., 0., 6.]))
        .bars(bars(
            "Work completed",
            ChartColour::Done,
            &[0., 12., 20., 14.],
        ))
        .bars(Series::new(
            "Forecast",
            ChartColour::Quiet,
            [(4., 18.), (5., 8.)],
        ))
        .stacked();

        let days = (0..120).map(|at| {
            let x = december(1, 0.) - DAY * 90. + at as f64 * DAY * 0.75;
            (
                x,
                2. + ((at * 37 % 23) as f64) * if at % 17 == 0 { 3. } else { 0.4 },
            )
        });
        let dots = days.clone().enumerate().map(|(at, (x, y))| Dot {
            x,
            y,
            name: match at % 11 {
                0 => "7 work items".into(),
                _ => format!("FERRY-{at}").into(),
            },
            items: vec![at as u64; if at % 11 == 0 { 7 } else { 1 }],
        });
        let average = days
            .clone()
            .map(|(x, _)| (x, 7. + (x / DAY / 14.).sin() * 2.));
        let spread = average.clone().map(|(x, y)| (x, (y - 4.).max(0.), y + 5.));
        let control = DotChart::new(
            state(),
            "Control chart",
            "Nothing was finished in this time",
            ZONE,
            "Work item",
            dots,
        )
        .band(Band {
            name: "Standard deviation".into(),
            colour: ChartColour::Three,
            points: spread.collect(),
        })
        .line(Series::new("Rolling average", ChartColour::Three, average))
        .across(7.4, "Average")
        .cube_root()
        .span(december(1, 0.) - DAY * 90., december(1, 0.))
        .height(px(320.))
        .on_open({
            let opened = opened.clone();
            move |dot, window, cx| {
                let index = dot.items[0] as usize;
                opened(Marked { index, x: dot.x }, window, cx)
            }
        })
        .axis("Elapsed time, in days");

        let types = [
            ("Story", 48.),
            ("Bug", 31.),
            ("Task", 22.),
            ("Sub-task", 17.),
            ("Change request from the harbour master", 9.),
            ("Epic", 6.),
            ("Spike", 4.),
        ];
        let series = [
            ChartColour::One,
            ChartColour::Two,
            ChartColour::Three,
            ChartColour::Four,
            ChartColour::Five,
            ChartColour::Six,
            ChartColour::Seven,
            ChartColour::Eight,
        ];
        let slices = types
            .iter()
            .zip(series)
            .map(|((name, value), colour)| Slice {
                name: (*name).into(),
                colour,
                value: *value,
            });
        let other = Slice {
            name: "Other".into(),
            colour: ChartColour::Quiet,
            value: 3.,
        };
        let pie = PieChart::new(state(), "Work items by work type", "No work items", {
            slices.chain([other])
        })
        .on_open(opened);
        let one_slice = PieChart::new(
            state(),
            "Work left by assignee",
            "Nothing is left",
            [Slice {
                name: "Unassigned".into(),
                colour: ChartColour::One,
                value: 13. * 8. * 3600.,
            }],
        )
        .unit(WORK);

        let weeks = (1..=26).map(|week| format!("Week {week}"));
        let counts = (0..26).map(|week| (week as f64, (week * 29 % 17) as f64));
        let many = BarChart::new(state(), "Recently created", "Nothing was created", weeks)
            .bars(Series::new("Created", ChartColour::One, counts))
            .height(px(200.));
        let logged = [(1, 0.), (4, 9.), (8, 31.), (11, 44.)];
        let logged = logged.map(|(day, hours)| (december(day, 9.), hours * 3600.));
        let time = TimeChart::new(state(), "Time spent", "No time was logged", ZONE)
            .line(Series::new("Time spent", ChartColour::Eight, logged))
            .unit(WORK)
            .height(px(200.));
        let hours = [31., 12.5, 40., 3.].iter().enumerate();
        let hours = hours.map(|(at, hours)| (at as f64, hours * 3600.));
        let people = [
            "Aleksandra Wiśniewska-Kowalczyk",
            "Bo",
            "Chidi",
            "Unassigned",
        ];
        let workload = BarChart::new(state(), "Work left per person", "Nothing is left", people)
            .bars(Series::new("Time left", ChartColour::Remaining, hours))
            .unit(WORK)
            .height(px(200.));
        let nothing = [(december(1, 0.), 0.), (december(9, 0.), 0.)];
        let zero = TimeChart::new(state(), "All zero", "", ZONE)
            .line(Series::new("Bugs", ChartColour::Two, nothing))
            .height(px(200.));
        let one = TimeChart::new(state(), "One point", "", ZONE)
            .line(Series::new(
                "Bugs",
                ChartColour::Two,
                [(december(3, 0.), 1_000_000.)],
            ))
            .height(px(200.));
        let empty = TimeChart::new(
            state(),
            "Velocity",
            "Needs a completed sprint. Complete one to compare its commitment with the work \
             completed.",
            ZONE,
        )
        .height(px(200.));

        let row = |children: Vec<Div>| {
            let children = children
                .into_iter()
                .map(|tile| tile.flex_1().min_w(px(360.)));
            h_flex()
                .flex_wrap()
                .items_start()
                .gap_4()
                .children(children)
        };
        let content = v_flex()
            .p_6()
            .gap_4()
            .child(
                tile("Burndown chart", burndown, cx)
                    .child(self.changes(marked, cx))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.roles().text_muted)
                            .child(self.opened.clone()),
                    ),
            )
            .child(row(vec![
                tile("Burnup chart", burnup, cx),
                tile("Cumulative flow diagram", flow, cx),
            ]))
            .child(row(vec![
                tile("Velocity chart", velocity, cx),
                tile("Epic burndown", forecast, cx),
            ]))
            .child(tile("Control chart", control, cx))
            .child(row(vec![
                tile("Pie chart", pie, cx),
                tile("One slice, in time", one_slice, cx),
            ]))
            .child(row(vec![
                tile("Many places", many, cx),
                tile("In time", time, cx),
                tile("Workload", workload, cx),
            ]))
            .child(row(vec![
                tile("All zero", zero, cx),
                tile("One point", one, cx),
                tile("Nothing to show", empty, cx),
            ]));
        div().size_full().overflow_y_scrollbar().child(content)
    }
}
