//! What someone leaves out of a report about flow: columns, custom filters and swimlanes. And the
//! time that it is about.

use chrono::{DateTime, NaiveDate, Utc};
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, Focusable, IntoElement, RenderOnce,
    Role, ScrollHandle, SharedString, Subscription, WeakEntity, Window,
    assets::IconName,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        input::{Input, InputEvent, InputState},
        popover::Popover,
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    board::Answer,
    reports::{Stage, Window as Time, refine, stages},
};
use serde::{Deserialize, Serialize};

use super::{
    frame::{Frame, ReportView, picker},
    known::Known,
};
use crate::{
    fields::DateStyle,
    ui::{follows_focus, problem, section},
};

/// Only what differs from how the report starts, so a new column or swimlane is as it should be.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Refine {
    /// The columns that someone turned on or off, by [`key`], and which of the two.
    columns: Vec<(String, bool)>,
    /// The ids of the custom filters that are on.
    filters: Vec<u64>,
    /// The queries of the swimlanes that are off. "" is the lane for the rest.
    lanes: Vec<String>,
}

/// Which columns are on until someone changes that.
pub type Start = fn(&[Stage]) -> Vec<bool>;

/// All but the backlog.
pub fn all(stages: &[Stage]) -> Vec<bool> {
    stages.iter().map(|it| !it.is_backlog).collect()
}

/// All but the first and the last, where nobody works on it yet or any more.
pub fn in_progress(stages: &[Stage]) -> Vec<bool> {
    let real = |it: &&Stage| !it.is_backlog && !it.statuses.is_empty();
    let ends = [stages.iter().find(real), stages.iter().rfind(real)];
    let is_end = |it: &Stage| ends.iter().flatten().any(|end| std::ptr::eq(*end, it));
    let on: Vec<_> = stages
        .iter()
        .map(|it| !it.is_backlog && !is_end(it))
        .collect();
    match on.contains(&true) {
        true => on,
        // Two columns: the time until it was done.
        false => {
            let is_first = |it: &Stage| ends[0].is_some_and(|end| std::ptr::eq(end, it));
            stages.iter().map(is_first).collect()
        }
    }
}

/// Two columns can have the same name, and they can change places.
fn key(stages: &[Stage], at: usize) -> String {
    let same = stages[..at].iter().filter(|it| it.name == stages[at].name);
    match same.count() {
        0 => stages[at].name.clone(),
        count => format!("{}\n{count}", stages[at].name),
    }
}

fn flip<T: PartialEq>(all: &mut Vec<T>, one: T) {
    match all.iter().position(|it| *it == one) {
        Some(at) => drop(all.remove(at)),
        None => all.push(one),
    }
}

/// The work that is left, and which columns of it count.
pub struct Refined {
    pub items: Vec<u64>,
    /// Places in [`stages`].
    pub columns: Vec<usize>,
    pub asks: Vec<String>,
    pub notes: Vec<String>,
}

impl Refine {
    /// For each column whether it counts, and whether someone chose that.
    fn on(&self, stages: &[Stage], start: Start) -> Vec<(bool, bool)> {
        let start = start(stages).into_iter().enumerate();
        start
            .map(|(at, is_on)| {
                let key = key(stages, at);
                let chosen = self.columns.iter().find(|(it, _)| *it == key);
                let now = chosen.map_or(is_on, |(_, now)| *now);
                (now, now != is_on)
            })
            .collect()
    }

    pub fn apply(&self, known: &Known, start: Start, now: DateTime<Utc>) -> Refined {
        let stages = stages(&known.settings);
        let on = self.on(&stages, start).into_iter().enumerate();
        let columns = on.filter(|(_, (is_on, _))| *is_on).map(|(at, _)| at);
        let filters = known.settings.custom_filters.iter();
        let filters: Vec<_> = filters.filter(|it| self.filters.contains(&it.id)).collect();
        let queries: Vec<&str> = filters.iter().map(|it| &*it.jql).collect();
        let lanes: Vec<&str> = known.lanes.iter().map(|it| &*it.jql).collect();
        // The rest of nothing is everything.
        let off = if lanes.is_empty() {
            &[]
        } else {
            &self.lanes[..]
        };
        let found = refine(
            &known.items,
            &queries,
            (&lanes, off),
            &known.index,
            &known.names,
            &known.answers,
            now,
        );
        let notes = found.unanswered.iter().map(|jql| {
            let filter = filters.iter().find(|it| it.jql == *jql);
            let lane = known.lanes.iter().find(|it| it.jql == *jql);
            let name = match (filter, lane) {
                (Some(filter), _) => format!("The custom filter \"{}\"", filter.name),
                (_, Some(lane)) => format!("The swimlane \"{}\"", lane.name),
                _ => String::new(),
            };
            match known.answers.get(jql) {
                Some(Answer::Refused { message }) => {
                    format!("{name} isn't used, because Jira refused it: {message}")
                }
                _ => format!("{name} isn't used yet, because only Jira can answer it"),
            }
        });
        Refined {
            columns: columns.collect(),
            notes: notes.collect(),
            items: found.items,
            asks: found.asks,
        }
    }

    /// What differs, such as "1 column, 2 filters".
    fn count(&self, known: &Known, start: Start) -> Option<String> {
        let stages = stages(&known.settings);
        let columns = self.on(&stages, start).into_iter();
        let columns = columns.filter(|(_, is_other)| *is_other).count();
        let filters = known.settings.custom_filters.iter();
        let filters = filters.filter(|it| self.filters.contains(&it.id)).count();
        let lanes = known.lanes.iter().map(|it| &*it.jql).chain([""]);
        let lanes = lanes.filter(|lane| self.lanes.iter().any(|it| it == lane));
        let lanes = if known.lanes.is_empty() {
            0
        } else {
            lanes.count()
        };
        let parts = [
            (columns, "column"),
            (filters, "filter"),
            (lanes, "swimlane"),
        ];
        let parts = parts.into_iter().filter(|(count, _)| *count > 0);
        let parts = parts.map(|(count, name)| match count {
            1 => format!("1 {name}"),
            _ => format!("{count} {name}s"),
        });
        let parts: Vec<_> = parts.collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

/// "Refine", with what is chosen and a list of everything that can be.
pub fn control<R: ReportView>(
    refine: &Refine,
    known: &Known,
    start: Start,
    get: fn(&mut R::Options) -> &mut Refine,
    frame: &WeakEntity<Frame<R>>,
) -> AnyElement {
    let stages = stages(&known.settings);
    let on = refine.on(&stages, start);
    let columns = stages.iter().enumerate().map(|(at, stage)| Line {
        id: ("refine-column", at).into(),
        name: stage.name.clone().into(),
        is_on: on[at].0,
        what: What::Column(key(&stages, at), (!on[at].1).then_some(!on[at].0)),
    });
    let filters = known.settings.custom_filters.iter().map(|filter| Line {
        id: ("refine-filter", filter.id as usize).into(),
        name: filter.name.clone().into(),
        is_on: refine.filters.contains(&filter.id),
        what: What::Filter(filter.id),
    });
    let rest = ("Everything else".into(), "".to_string());
    let lanes = known.lanes.iter();
    let lanes = lanes.map(|lane| (SharedString::from(lane.name.clone()), lane.jql.clone()));
    let lanes = lanes.chain((!known.lanes.is_empty()).then_some(rest));
    let lanes = lanes.enumerate().map(|(at, (name, jql))| Line {
        id: ("refine-lane", at).into(),
        name,
        is_on: !refine.lanes.contains(&jql),
        what: What::Lane(jql),
    });
    let lists: [(&'static str, Vec<Line>); 3] = [
        ("Columns", columns.collect()),
        ("Custom filters", filters.collect()),
        ("Swimlanes", lanes.collect()),
    ];
    let count = refine.count(known, start);
    let label = match &count {
        Some(count) => format!("Refine: {count}"),
        None => "Refine".into(),
    };
    let button = Button::new("refine")
        .label(label)
        .child(Icon::new(IconName::ChevronDown).xsmall());
    let (frame, is_same) = (frame.clone(), count.is_none());
    Popover::new("refine-list")
        .trigger(button)
        .content(move |_, window, cx| {
            let scroll = window.use_keyed_state("refine-scroll", cx, |_, _| ScrollHandle::new());
            let scroll = scroll.read(cx).clone();
            let lists = lists.iter().filter(|(_, lines)| !lines.is_empty());
            let lists = lists.map(|(name, lines)| {
                let lines = lines.iter().map(|line| {
                    let (frame, what) = (frame.clone(), line.what.clone());
                    let checkbox = Checkbox::new(line.id.clone())
                        .label(line.name.clone())
                        .checked(line.is_on)
                        .on_change(move |_: &bool, _, cx| {
                            let _ = frame.update(cx, |frame, cx| {
                                frame.change(|options| what.flip(get(options)), cx);
                            });
                        });
                    let id = ElementId::from((line.id.clone(), "row"));
                    follows_focus(id, checkbox, &scroll, window, cx)
                });
                let lines = v_flex().gap_2().children(lines.collect::<Vec<_>>());
                v_flex()
                    .id(*name)
                    .role(Role::Group)
                    .aria_label(*name)
                    .gap_1p5()
                    .child(section(*name, cx))
                    .child(lines)
            });
            let lists: Vec<_> = lists.collect();
            let reset = {
                let frame = frame.clone();
                Button::new("refine-reset")
                    .small()
                    .label("Reset")
                    .disabled(is_same)
                    .on_click(move |_, _, cx| {
                        let _ = frame.update(cx, |frame, cx| {
                            frame.change(|options| *get(options) = Refine::default(), cx);
                        });
                    })
            };
            v_flex()
                .w(px(260.))
                .gap_4()
                .child(
                    v_flex()
                        .mx_neg_1()
                        .child(
                            v_flex()
                                .id("refine-lines")
                                .max_h(px(400.))
                                .px_1()
                                .overflow_y_scroll()
                                .track_scroll(&scroll)
                                .gap_4()
                                .children(lists),
                        )
                        .vertical_scrollbar(&scroll),
                )
                .child(h_flex().child(reset))
        })
        .into_any_element()
}

struct Line {
    id: ElementId,
    name: SharedString,
    is_on: bool,
    what: What,
}

#[derive(Clone)]
enum What {
    /// And whether it goes on, or `None` when it goes back to the start.
    Column(String, Option<bool>),
    Filter(u64),
    Lane(String),
}

impl What {
    fn flip(&self, refine: &mut Refine) {
        match self {
            What::Column(key, to) => {
                refine.columns.retain(|(it, _)| it != key);
                refine.columns.extend(to.map(|to| (key.clone(), to)));
            }
            What::Filter(id) => flip(&mut refine.filters, *id),
            What::Lane(jql) => flip(&mut refine.lanes, jql.clone()),
        }
    }
}

const TIMES: [(Time, &str); 7] = [
    (Time::Week, "Past week"),
    (Time::TwoWeeks, "Past two weeks"),
    (Time::Month, "Past month"),
    (Time::ThreeMonths, "Past 3 months"),
    (Time::SixMonths, "Past 6 months"),
    (Time::Year, "Past year"),
    (Time::All, "All time"),
];

pub fn time_name(time: Time) -> String {
    if let Time::Own(from, to) = time {
        let write = |day: NaiveDate| day.format("%-d %b %Y").to_string();
        return match from == to {
            true => write(from),
            false => format!("{} – {}", write(from), write(to)),
        };
    }
    let name = TIMES.iter().find(|(it, _)| *it == time);
    name.map_or(String::new(), |(_, name)| name.to_string())
}

/// The first and the last day of what someone chose.
pub fn days_of(time: Time, known: &Known, now: DateTime<Utc>) -> (NaiveDate, NaiveDate) {
    let range = time.range(&known.about(now));
    let day = |at| known.days.day(at);
    let last = day(range.end - chrono::TimeDelta::seconds(1));
    (day(range.start), last.max(day(range.start)))
}

/// The ranges in a menu, and a button to type the first and the last day.
pub fn times<R: ReportView>(
    now: Time,
    known: &Known,
    set: fn(&mut R::Options, Time),
    frame: &WeakEntity<Frame<R>>,
) -> Vec<AnyElement> {
    let mut all: Vec<_> = TIMES.map(|(it, name)| (name.into(), it)).into();
    if let Time::Own(..) = now {
        all.push((time_name(now).into(), now));
    }
    let own = OwnDays {
        now: days_of(now, known, Utc::now()),
        today: known.days.day(Utc::now()),
        set,
        frame: frame.clone(),
    };
    vec![
        h_flex()
            .gap_1()
            .child(picker("time", "Time", all, &now, set, frame))
            .child(own)
            .into_any_element(),
    ]
}

#[derive(IntoElement)]
struct OwnDays<R: ReportView> {
    now: (NaiveDate, NaiveDate),
    today: NaiveDate,
    set: fn(&mut R::Options, Time),
    frame: WeakEntity<Frame<R>>,
}

/// What someone types.
struct Typing {
    from: Entity<InputState>,
    to: Entity<InputState>,
    wrong: Option<String>,
    _enter: [Subscription; 2],
}

struct Dates<R: ReportView> {
    typing: Option<Typing>,
    button: FocusHandle,
    today: NaiveDate,
    set: fn(&mut R::Options, Time),
    frame: WeakEntity<Frame<R>>,
}

/// The two days, or what is wrong and whether that is in the first field.
fn read_days(
    style: DateStyle,
    from: &str,
    to: &str,
    today: NaiveDate,
) -> Result<Time, (bool, String)> {
    let read = |text: &str, is_first| {
        let wrong = || (is_first, format!("Enter dates like {}", style.write(today)));
        style.read(text).ok_or_else(wrong)
    };
    let (from, to) = (read(from, true)?, read(to, false)?);
    if to < from {
        return Err((false, "The last day is before the first".into()));
    }
    if from > today {
        return Err((true, "The first day is in the future".into()));
    }
    Ok(Time::Own(from, to.min(today)))
}

impl<R: ReportView> Dates<R> {
    fn ask(&mut self, now: (NaiveDate, NaiveDate), window: &mut Window, cx: &mut Context<Self>) {
        let style = DateStyle::of_system();
        let field = |day: NaiveDate, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let input = InputState::new(window, cx).placeholder(style.hint(false));
                input.default_value(style.write(day))
            })
        };
        let (from, to) = (field(now.0, window, cx), field(now.1, window, cx));
        let enter = [&from, &to].map(|input| {
            cx.subscribe_in(input, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.take(window, cx),
                InputEvent::Change => {
                    if let Some(typing) = &mut this.typing {
                        typing.wrong = None;
                        cx.notify();
                    }
                }
                _ => {}
            })
        });
        from.focus_handle(cx).focus(window, cx);
        self.typing = Some(Typing {
            from,
            to,
            wrong: None,
            _enter: enter,
        });
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.typing = None;
        self.button.focus(window, cx);
        cx.notify();
    }

    fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(typing) = &mut self.typing else {
            return;
        };
        let [from, to] = [&typing.from, &typing.to].map(|it| it.read(cx).value().to_string());
        match read_days(DateStyle::of_system(), &from, &to, self.today) {
            Err((is_first, wrong)) => {
                typing.wrong = Some(wrong);
                let field = if is_first { &typing.from } else { &typing.to };
                field.focus_handle(cx).focus(window, cx);
                cx.notify();
            }
            Ok(time) => {
                self.close(window, cx);
                let (frame, set) = (self.frame.clone(), self.set);
                // It can be the one that draws this.
                cx.defer(move |cx| {
                    let _ = frame.update(cx, |frame, cx| {
                        frame.change(|options| set(options, time), cx);
                    });
                });
            }
        }
    }
}

impl<R: ReportView> RenderOnce for OwnDays<R> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let OwnDays {
            now,
            today,
            set,
            frame,
        } = self;
        let state = window.use_keyed_state("own-days", cx, |_, cx| Dates {
            typing: None,
            button: cx.focus_handle(),
            today,
            set,
            frame,
        });
        let dates = state.read(cx);
        let first = dates.typing.as_ref().map(|it| it.from.focus_handle(cx));
        let button = Button::new("dates")
            .ghost()
            .icon(IconName::CalendarRange)
            .track_focus(&dates.button)
            .tooltip("Choose dates")
            .accessibility_label("Choose dates");
        let opened = state.clone();
        Popover::new("dates-list")
            .open(first.is_some())
            .when_some(first, |it, first| it.track_focus(&first))
            .on_open_change(move |open: &bool, window, cx| {
                opened.update(cx, |dates, cx| match open {
                    true => {
                        dates.today = today;
                        dates.ask(now, window, cx);
                    }
                    false => dates.close(window, cx),
                });
            })
            .trigger(button)
            .content(move |_, _, cx| {
                let form = state.read(cx).typing.as_ref().map(|typing| {
                    let field = |label: &'static str, input: &Entity<InputState>| {
                        let input = Input::new(input).small().aria_label(label);
                        v_flex().gap_1().text_sm().child(label).child(input)
                    };
                    let state = state.clone();
                    let show = Button::new("show-dates").primary().small().label("Show");
                    let show = show.on_click(move |_, window, cx| {
                        state.update(cx, |dates, cx| dates.take(window, cx));
                    });
                    v_flex()
                        .w(px(220.))
                        .gap_3()
                        .child(field("First day", &typing.from))
                        .child(field("Last day", &typing.to))
                        .children(typing.wrong.clone().map(|text| problem(text, cx)))
                        .child(show)
                });
                div().children(form)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_stays_when_the_board_changes() {
        let stage = |name: &str| Stage {
            name: name.into(),
            statuses: ["1".into()].into_iter().collect(),
            is_backlog: false,
        };
        let all = ["To do", "Doing", "Review", "Done"].map(stage);
        let refine = Refine {
            columns: vec![("Review".into(), false)],
            ..Refine::default()
        };
        let on = |stages: &[Stage]| refine.on(stages, in_progress);
        assert_eq!(on(&all)[2], (false, true));
        // Now it is the last one, which is off by itself.
        assert_eq!(on(&all[..3])[2], (false, false));
    }

    #[test]
    fn typed_days() {
        let style = DateStyle::of("nl-NL");
        let day = |day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        let read = |from, to| read_days(style, from, to, day(24));
        assert_eq!(
            read("1-12-2026", "3-12-2026"),
            Ok(Time::Own(day(1), day(3)))
        );
        // There is nothing to see after today.
        assert_eq!(
            read("1-12-2026", "3-1-2027"),
            Ok(Time::Own(day(1), day(24)))
        );
        for (from, to, is_first, wrong) in [
            ("x", "3-12-2026", true, "Enter dates like 24-12-2026"),
            ("3-12-2026", "x", false, "Enter dates like 24-12-2026"),
            (
                "4-12-2026",
                "3-12-2026",
                false,
                "The last day is before the first",
            ),
            (
                "25-12-2026",
                "26-12-2026",
                true,
                "The first day is in the future",
            ),
        ] {
            assert_eq!(read(from, to), Err((is_first, wrong.into())));
        }
    }
}
