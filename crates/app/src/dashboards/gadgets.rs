//! How each kind of gadget is drawn. A new kind gets its line in [`view`].

mod activity;
mod bubble;
mod calendar;
mod chart;
mod grid;
mod heat;
mod links;
mod periods;
mod pie;
mod report;
pub mod setup;
mod sprint;
mod stats;
mod tables;
mod text;
mod versions;

use std::{cell::Cell, collections::HashSet, rc::Rc, sync::Arc};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Context, IntoElement, Pixels, SharedString, WeakEntity, Window,
    component::{
        ElementExt, Sizable,
        button::{Button, ButtonVariants},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    dashboards::{Content, Filled, GadgetKind, Setup},
    reports::Measure,
};
pub use report::report;
#[cfg(test)]
pub use sprint::left_in_words;

use super::{Known, both, gadget::GadgetFrame};
use crate::{
    all_work::{Base, Search},
    charts::Unit,
    reports::Opens,
    shell::Shell,
    theme::ActiveRoles,
    wallboard::layout::Fits,
    window_tabs::opens::*,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GadgetSize {
    Narrow,
    Wide,
    /// Large text, nothing to press, and no more than fits.
    Wallboard,
}

/// What a gadget can use, next to what it shows.
pub struct Around {
    pub shell: WeakEntity<Shell>,
    pub known: Arc<Known>,
    pub content: Rc<Content>,
    /// The query that it is about.
    pub jql: Option<String>,
    pub setup: Setup,
    pub title: SharedString,
    pub size: GadgetSize,
    /// Without [`Around::scale`], so that a width means the same everywhere.
    pub width: Pixels,
    /// How much larger than usual it is drawn. Sizes in pixels go times this.
    pub scale: f32,
    /// What there is for the content on a wallboard, without the scale too.
    pub height: Pixels,
    /// To scroll to where the keyboard is.
    pub frame: WeakEntity<GadgetFrame>,
    /// Goes up when there is something else to show.
    pub version: u64,
    pub now: DateTime<Utc>,
    /// In place of its chart.
    pub as_table: bool,
    /// In a page, which scrolls itself.
    pub is_in_text: bool,
    /// Someone chose the sprint here, because more than one is active.
    pub chose_sprint: bool,
}

impl Around {
    pub fn is_wall(&self) -> bool {
        self.size == GadgetSize::Wallboard
    }

    fn time(&self) -> Unit {
        let time = self.known.names.work_time();
        Unit::Time {
            hours_per_day: time.hours_per_day,
            days_per_week: time.days_per_week,
        }
    }

    fn unit(&self, measure: &Measure) -> Unit {
        match measure {
            Measure::OriginalTime | Measure::TimeLeft => self.time(),
            Measure::Items | Measure::Number(_) => Unit::Number,
        }
    }

    /// Everything that the gadget is about. Together these have all of it.
    fn everything<'a>(&self, parts: impl Iterator<Item = &'a [u64]>) -> Opens {
        match &self.jql {
            Some(jql) => Opens::Search(jql.clone()),
            None => {
                let mut seen = HashSet::new();
                let all = parts.flatten().copied();
                Opens::Items(all.filter(|id| seen.insert(*id)).collect())
            }
        }
    }
}

/// One per kind. It keeps what someone does in the gadget, such as the month they look at.
pub trait GadgetView {
    /// How high the content is, close enough for the first time that someone sees it.
    fn usual_height(&self, _: &Setup) -> Pixels {
        px(280.)
    }

    /// `cx` is of the frame, which has given this view away for the moment.
    fn draw(
        &mut self,
        filled: &Filled,
        around: &Around,
        window: &mut Window,
        cx: &mut Context<GadgetFrame>,
    ) -> AnyElement;

    /// What someone should know about what was drawn last.
    fn notes(&self) -> Vec<String> {
        Vec::new()
    }

    /// Whether it has a chart, which can be a table too.
    fn has_chart(&self) -> bool {
        false
    }

    /// Someone goes to another page or month, or wants to see more.
    fn go_to(&mut self, _: i32) {}
}

pub fn view(kind: &GadgetKind) -> Box<dyn GadgetView> {
    let chart = |read| Box::new(chart::ChartGadget::new(read));
    match kind.id {
        "assigned-to-me-gadget"
        | "in-progress-gadget"
        | "voted-gadget"
        | "watched-gadget"
        | "filter-results-gadget" => Box::<tables::Table>::default(),
        "favourite-filters-gadget" | "quicklinks-gadget" | "project-gadget" => {
            Box::new(links::Links)
        }
        "labels-gadget" => Box::new(links::Labels),
        "introduction-dashboard-item" => Box::<text::Text>::default(),
        "activitystream-gadget" => Box::new(activity::Stream),
        "road-map-gadget" => Box::new(versions::RoadMap),
        "issuescalendar-gadget" => Box::<calendar::Calendar>::default(),
        "stats-gadget" => Box::<stats::Statistics>::default(),
        "two-dimensional-stats-gadget" => Box::<grid::TwoFields>::default(),
        "heat-map-gadget" => Box::<heat::HeatMap>::default(),
        "pie-chart-gadget" => chart(pie::items),
        "workloadpie-gadget" => chart(pie::time),
        "created-vs-resolved-issues-chart-gadget" => chart(periods::created_resolved),
        "recently-created-chart-gadget" => chart(periods::recently_created),
        "resolution-time-gadget" => chart(periods::resolution_time),
        "average-age-chart-gadget" => chart(periods::average_age),
        "time-since-chart-gadget" => chart(periods::time_since),
        "timeinstatus-gadget" | "numberoftimesinstatus-gadget" => chart(periods::in_status),
        "firstresponse-gadget" => chart(periods::first_response),
        "bubble-chart-dashboard-item" => chart(bubble::bubbles),
        "greenhopper-gadget-sprint-burndown" => {
            Box::new(chart::ChartGadget::of_sprint(sprint::burndown))
        }
        "greenhopper-gadget-sprint-days-remaining" => Box::new(sprint::DaysLeft),
        "greenhopper-gadget-sprint-health" => Box::<sprint::SprintHealth>::default(),
        // The spacer. A test draws every other kind.
        _ => Box::new(Spacer),
    }
}

/// The work items whose facts are on the screen.
pub fn shown_items(filled: &Filled) -> Vec<u64> {
    match filled {
        Filled::Table { results, .. } => results.ids.clone(),
        Filled::Activity(all) => all.iter().map(|it| it.item).collect(),
        Filled::Calendar { items, .. } => items.iter().map(|(_, id)| *id).collect(),
        Filled::Bubbles { all, .. } => all.iter().map(|it| it.item).collect(),
        _ => Vec::new(),
    }
}

struct Spacer;

impl GadgetView for Spacer {
    fn usual_height(&self, _: &Setup) -> Pixels {
        px(0.)
    }

    fn draw(
        &mut self,
        _: &Filled,
        _: &Around,
        _: &mut Window,
        _: &mut Context<GadgetFrame>,
    ) -> AnyElement {
        div().into_any_element()
    }
}

/// Does something with the shell after a press.
fn press(
    around: &Around,
    act: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static {
    let shell = around.shell.clone();
    move |_, window, cx| {
        let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
    }
}

/// A button that comes into view when the keyboard goes to it. GPUI doesn't scroll for that.
#[derive(IntoElement)]
struct Follow {
    id: SharedString,
    button: Button,
    /// Shows in its place where nobody can press it.
    text: Option<AnyElement>,
    frame: WeakEntity<GadgetFrame>,
}

impl Follow {
    fn new(id: impl Into<SharedString>, button: Button, around: &Around) -> Follow {
        Follow {
            id: id.into(),
            button,
            text: None,
            frame: around.frame.clone(),
        }
    }

    fn with(mut self, change: impl FnOnce(Button) -> Button) -> Follow {
        self.button = change(self.button);
        self
    }
}

impl RenderOnce for Follow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if let Some(text) = self.text {
            return div().min_w_0().max_w_full().child(text);
        }
        let key = SharedString::from(format!("follow-{}", self.id));
        let state = window.use_keyed_state(key, cx, |_, cx| {
            (cx.focus_handle().tab_stop(true), Rc::new(Cell::new(false)))
        });
        let (focus, was_here) = state.read(cx).clone();
        let (button, frame) = (self.button.track_focus(&focus), self.frame);
        let place = move |bounds, window: &mut Window, cx: &mut App| {
            let is_here = focus.is_focused(window);
            // Only once, so someone can still scroll away.
            if !was_here.replace(is_here) && is_here && window.last_input_was_keyboard() {
                let frame = frame.clone();
                cx.defer(move |cx| drop(frame.update(cx, |it, cx| it.reveal(bounds, cx))));
            }
        };
        let around = div().min_w_0().max_w_full().on_prepaint(place);
        around.child(button)
    }
}

/// Text that goes somewhere.
fn link(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    around: &Around,
    to: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> Follow {
    let (id, label) = (id.into(), label.into());
    if around.size == GadgetSize::Wallboard {
        let text = gpui_kit::base::TestSupportExt::test_support(div().id(id.clone()))
            .text_sm()
            .truncate()
            .child(crate::ui::name("name", label));
        let mut it = Follow::new(id.clone(), Button::new(id), around);
        it.text = Some(text.into_any_element());
        return it;
    }
    let button = Button::new(id.clone())
        .link()
        .small()
        .min_w_0()
        .max_w_full()
        .accessibility_label(label.clone())
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(crate::ui::name("name", label)),
        )
        .on_open(to);
    Follow::new(id, button, around)
}

/// A number, or anything else about several work items, that opens them in "All work".
fn to_all_work(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    jql: String,
    base: Option<Base>,
    around: &Around,
) -> Follow {
    let search = Search { jql, base };
    let to = press(around, move |shell, window, cx| {
        shell.search_for(search.clone(), window, cx);
    });
    link(id, label, around, to)
}

/// No screen has room for more rows of text that large.
const MOST_ON_WALL: usize = 60;

/// How many rows a gadget draws, when someone wants to see this many.
fn at_most(rows: usize, around: &Around) -> usize {
    if around.is_wall() { MOST_ON_WALL } else { rows }
}

/// Rows below each other. On a wallboard as many as fit, with how many more there are.
fn rows_that_fit(rows: Vec<AnyElement>, gap: Pixels, around: &Around) -> AnyElement {
    match around.size {
        GadgetSize::Wallboard => fitting(rows, 0, gap, around),
        _ => v_flex().gap(gap).children(rows).into_any_element(),
    }
}

/// For a wallboard, with how many there are besides these. It takes the room that others leave.
fn fitting(rows: Vec<AnyElement>, besides: usize, gap: Pixels, around: &Around) -> AnyElement {
    let rows = Fits::rows(rows, gap * around.scale).with_more(besides);
    div()
        .size_full()
        .flex_1()
        .min_h_0()
        .child(rows)
        .into_any_element()
}

/// Where a part of the gadget leads to: what its query finds together with this one, or these work
/// items when the gadget has no query.
fn behind(around: &Around, jql: &str, items: &[u64]) -> Opens {
    let all = around.jql.as_deref().and_then(|own| both(own, jql));
    all.map_or_else(|| Opens::Items(items.to_vec()), Opens::Search)
}

/// Goes there after this event, because the shell can be busy now.
fn open(shell: &WeakEntity<Shell>, opens: Opens, window: &mut Window, cx: &mut App) {
    let shell = shell.clone();
    window.defer(cx, move |window, cx| {
        let _ = shell.update(cx, |shell, cx| match opens {
            Opens::Items(items) => shell.open_items(&items, window, cx),
            Opens::Search(jql) => shell.search_for(Search { jql, base: None }, window, cx),
            // Only the report about the velocity has the first, and a table looks up the other.
            Opens::Sprint(_) | Opens::Point => {}
        });
    });
}

fn to_items(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    to: Opens,
    around: &Around,
) -> Follow {
    let shell = around.shell.clone();
    link(id, label, around, move |_, window, cx| {
        open(&shell, to.clone(), window, cx);
    })
}

/// Shows more of a list that is cut off, such as "Show 20 more rows".
fn more(count: usize, what: &str, around: &Around, cx: &mut Context<GadgetFrame>) -> Follow {
    more_rows(count, what, 1, around, cx)
}

/// `to` is what the gadget hears.
fn more_rows(
    count: usize,
    what: &str,
    to: i32,
    around: &Around,
    cx: &mut Context<GadgetFrame>,
) -> Follow {
    let s = if count == 1 { "" } else { "s" };
    let button = Button::new("show-more")
        .link()
        .small()
        .label(format!("Show {count} more {what}{s}"))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.with_view(|view| view.go_to(to), cx);
        }));
    Follow::new("show-more", button, around)
}

/// Said in the place of rows.
fn nothing(text: &'static str, cx: &App) -> AnyElement {
    let text = div()
        .text_sm()
        .text_color(cx.roles().text_muted)
        .child(text);
    text.into_any_element()
}
