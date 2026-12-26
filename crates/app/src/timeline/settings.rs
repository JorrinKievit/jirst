//! How someone wants to see a timeline: the zoom, what is on it, and what its colours mean.

use chrono::NaiveDate;
use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, IntoElement, Role, SharedString, Subscription,
    WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Sizable, Size,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        popover::Popover,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    board::CardColour,
    edits::Step,
    facts::Fact,
    jql::Names,
    plan::TEAM,
    query::Control,
    timeline::{BarColour, By, DoneParents, LinksAs, TimelineView, Zoom, clear, into_sprint},
};

use super::{
    State, Timeline, TimelineEvent,
    bars::{card_paint, release_mark},
    lines::{DASHES, sample},
};
use crate::{
    fields::DateStyle,
    shell::Shell,
    theme::{ActiveRoles, raised_shadow, runs_out, stripes},
    ui::{
        EPIC_COLOURS, Paint, StatusCategory, bar_colour, card_colour, chosen, epic_colour, problem,
        wrong,
    },
};

/// Below this width the zooms are in a menu.
const WIDE: f32 = 640.;

/// The dates that someone types for a period of their own.
pub(super) struct Period {
    from: Entity<InputState>,
    to: Entity<InputState>,
    /// What is wrong, and whether that is in the first field.
    wrong: Option<(bool, String)>,
    _typing: [Subscription; 2],
}

/// A field with a date.
pub(crate) fn day_input(day: NaiveDate, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    let style = DateStyle::of_system();
    cx.new(|cx| {
        let input = InputState::new(window, cx).placeholder(style.hint(false));
        input.default_value(style.write(day))
    })
}

/// The field for one of two days, with what is wrong with it.
pub(crate) fn day_field(
    label: &str,
    input: &Entity<InputState>,
    why: Option<&str>,
    size: Size,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let focused = input.focus_handle(cx).is_focused(window);
    let input = Input::new(input).with_size(size);
    match why {
        Some(why) => {
            let input = input.aria_label(format!("{label}, {why}"));
            wrong(input, focused, cx).into_any_element()
        }
        None => input.aria_label(label.to_string()).into_any_element(),
    }
}

/// The first and last day that someone typed, or what is wrong and whether that is in the first
/// field.
pub(crate) fn read_days(
    from: &Entity<InputState>,
    to: &Entity<InputState>,
    cx: &App,
) -> Result<(NaiveDate, NaiveDate), (bool, String)> {
    let style = DateStyle::of_system();
    let day = |input: &Entity<InputState>| style.read(&input.read(cx).value());
    match (day(from), day(to)) {
        (Some(first), Some(last)) if first <= last => Ok((first, last)),
        (Some(_), Some(_)) => Err((false, "The last day is before the first".into())),
        (first, _) => {
            let today = style.write(chrono::Utc::now().date_naive());
            Err((first.is_none(), format!("Enter dates like {today}")))
        }
    }
}

pub(super) fn zoom_name(zoom: Zoom) -> &'static str {
    match zoom {
        Zoom::Weeks => "Weeks",
        Zoom::Months => "Months",
        Zoom::Quarters => "Quarters",
        Zoom::Years => "Years",
        Zoom::Range(..) => "Period",
    }
}

type Change = fn(&mut TimelineView);

/// An entry of a menu that changes the view.
fn entry(
    this: &WeakEntity<Timeline>,
    label: impl Into<SharedString>,
    is_on: bool,
    change: impl Fn(&mut TimelineView) + 'static,
) -> PopupMenuItem {
    let this = this.clone();
    let item = PopupMenuItem::new(label).checked(is_on);
    item.on_click(move |_, _, cx| {
        let _ = this.update(cx, |this, cx| this.change_view(&change, cx));
    })
}

impl Timeline {
    /// At the bottom right of the bars, as in Jira.
    pub(super) fn tools(&self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let zoom = self.view.zoom;
        let today = Button::new("go-today")
            .ghost()
            .small()
            .label("Today")
            .on_click(cx.listener(|this, _, _, cx| this.go_to_today(cx)));
        let zooms: AnyElement = match self.width() >= WIDE {
            true => {
                let all = super::ZOOMS.map(|it| {
                    let button = Button::new(zoom_name(it)).ghost().small();
                    let button = button
                        .label(zoom_name(it))
                        .aria_selected(it == zoom)
                        .on_click(cx.listener(move |this, _, _, cx| this.zoom(it, cx)));
                    chosen(button, it == zoom, cx)
                });
                h_flex().gap_0p5().children(all).into_any_element()
            }
            false => {
                let this = cx.weak_entity();
                let button = Button::new("zoom").ghost().small().dropdown_caret(true);
                button
                    .label(zoom_name(zoom))
                    .dropdown_menu(move |menu, _, _| {
                        super::ZOOMS.into_iter().fold(menu, |menu, it| {
                            let this = this.clone();
                            let item = PopupMenuItem::new(zoom_name(it)).checked(it == zoom);
                            menu.item(item.on_click(move |_, _, cx| {
                                let _ = this.update(cx, |this, cx| this.zoom(it, cx));
                            }))
                        })
                    })
                    .into_any_element()
            }
        };
        h_flex()
            .id("timeline-tools")
            .occlude()
            .p_0p5()
            .gap_0p5()
            .rounded(cx.theme().radius_lg)
            .bg(cx.roles().menu)
            .shadow(raised_shadow(cx))
            .child(today)
            .child(zooms)
            .child(self.period_button(cx))
            .child(self.legend_button(cx))
            .into_any_element()
    }

    pub(crate) fn days_in_view(&self, cx: &App) -> (NaiveDate, NaiveDate) {
        match self.view.zoom {
            Zoom::Range(first, last) => (first, last),
            _ => {
                // Before it is drawn for the first time, it isn't at a day yet.
                let Some(left) = self.left else {
                    return (self.today(cx), self.today(cx));
                };
                let right = left + f64::from(self.width()) / self.day_width();
                (super::date(left.ceil() as i64), super::date(right as i64))
            }
        }
    }

    /// Opens the two dates of a period, or closes them.
    pub fn ask_period(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if !open {
            self.period = None;
            self.focus.focus(window, cx);
            return;
        }
        let (first, last) = self.days_in_view(cx);
        let (from, to) = (day_input(first, window, cx), day_input(last, window, cx));
        let typing = [&from, &to].map(|input| {
            cx.subscribe_in(input, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.take_period(window, cx);
                }
            })
        });
        self.period = Some(Period {
            from,
            to,
            wrong: None,
            _typing: typing,
        });
    }

    fn take_period(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(period) = &mut self.period else {
            return;
        };
        let zoom = match read_days(&period.from, &period.to, cx) {
            Ok((first, last)) => Zoom::Range(first, last),
            Err(why) => {
                let field = if why.0 { &period.from } else { &period.to };
                field.focus_handle(cx).focus(window, cx);
                period.wrong = Some(why);
                return cx.notify();
            }
        };
        self.ask_period(false, window, cx);
        self.zoom(zoom, cx);
    }

    fn period_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_on = matches!(self.view.zoom, Zoom::Range(..));
        let button = Button::new("period")
            .ghost()
            .small()
            .icon(IconName::CalendarRange)
            .tooltip("Choose a period")
            .accessibility_label("Choose a period");
        let this = cx.weak_entity();
        let first = self.period.as_ref().map(|it| it.from.focus_handle(cx));
        Popover::new("period-dates")
            .open(self.period.is_some())
            .when_some(first, |it, first| it.track_focus(&first))
            .on_open_change(cx.listener(|this, open: &bool, window, cx| {
                this.ask_period(*open, window, cx);
            }))
            .trigger(chosen(button, is_on, cx))
            .content(move |_, window, cx| {
                let this = this.clone();
                let form = this.upgrade().and_then(|it| {
                    let period = it.read(cx).period.as_ref()?;
                    let field = |label: &'static str, input: &Entity<InputState>, is_first| {
                        let why = period.wrong.as_ref().filter(|it| it.0 == is_first);
                        let why = why.map(|it| &*it.1);
                        let input = day_field(label, input, why, Size::Small, window, cx);
                        v_flex().gap_1().text_sm().child(label).child(input)
                    };
                    let show = Button::new("show-period").primary().small().label("Show");
                    let show = show.on_click(move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| this.take_period(window, cx));
                    });
                    Some(
                        v_flex()
                            .w(px(220.))
                            .gap_3()
                            .child(field("First day", &period.from, true))
                            .child(field("Last day", &period.to, false))
                            .children(period.wrong.clone().map(|it| problem(it.1, cx)))
                            .child(show),
                    )
                });
                div().children(form)
            })
    }

    fn legend_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.weak_entity();
        Popover::new("legend-list")
            .trigger(Button::new("legend").ghost().small().label("Legend"))
            .content(move |_, _, cx| {
                let legend = this.upgrade().map(|it| it.read(cx).legend(&this, cx));
                legend.unwrap_or_else(|| div().into_any_element())
            })
    }

    /// What everything on the timeline means. The colours of a field are chosen here.
    fn legend(&self, this: &WeakEntity<Self>, cx: &App) -> AnyElement {
        let roles = cx.roles();
        let row = |sample: AnyElement, text: SharedString| {
            h_flex()
                .id(text.clone())
                .role(Role::ListItem)
                .aria_label(text.clone())
                .gap_2()
                .min_h_6()
                .child(
                    h_flex()
                        .w_8()
                        .flex_shrink_0()
                        .justify_center()
                        .child(sample),
                )
                .child(div().min_w_0().child(text))
                .test_support()
                .into_any_element()
        };
        let bar = |paint: Paint| {
            let bar = div().relative().w_8().h_4().rounded(cx.theme().radius);
            bar.bg(paint.fill).border_1().border_color(paint.edge)
        };
        let mut lines: Vec<AnyElement> = Vec::new();
        match &self.view.colour {
            BarColour::Status => {
                for (name, category) in [
                    ("To do", StatusCategory::ToDo),
                    ("In progress", StatusCategory::InProgress),
                    ("Done", StatusCategory::Done),
                ] {
                    let (text, fill) = category.colors(roles);
                    let paint = Paint {
                        fill,
                        edge: text,
                        text,
                    };
                    lines.push(row(bar(paint).into_any_element(), name.into()));
                }
            }
            BarColour::Own => {
                let sample = bar(bar_colour("purple", cx)).into_any_element();
                lines.push(row(sample, "The colour of its epic".into()));
            }
            BarColour::Field(..) => {
                for (value, colour) in &self.values {
                    let sample = self.colour_choice(this, value.id.to_string(), *colour, cx);
                    lines.push(row(sample, value.name.to_string().into()));
                }
                let none = bar(card_paint(CardColour::Grey, cx)).into_any_element();
                lines.push(row(none, "Nothing filled in".into()));
            }
        }
        let paint = bar_colour("purple", cx);
        let over = div().absolute().inset_0().rounded(cx.theme().radius);
        let striped = bar(paint).child(over.bg(stripes(paint.text)));
        lines.push(row(
            striped.into_any_element(),
            "The dates come from its child items".into(),
        ));
        let fade = div().absolute().right(px(-1.)).top(px(-1.)).bottom(px(-1.));
        let open = bar(paint)
            .border_r_0()
            .child(fade.w_4().bg(runs_out(roles.menu, false)));
        lines.push(row(
            open.into_any_element(),
            "A child item has no date at this side".into(),
        ));
        let dot = div().size_3().rounded_full().bg(paint.fill);
        let dot = dot.border_2().border_color(paint.edge);
        lines.push(row(dot.into_any_element(), "Only one date".into()));
        if !self.data.before.is_empty() {
            let was = div().w_8().h_4().rounded(cx.theme().radius).border_1();
            let was = was.border_dashed().border_color(roles.line_input);
            let text = "Where it was before this schedule";
            lines.push(row(was.into_any_element(), text.into()));
        }
        let today = div().w(px(2.)).h_4().bg(roles.accent_text);
        lines.push(row(today.into_any_element(), "Today".into()));
        if self.view.links == LinksAs::Lines && self.has_link_types(cx) {
            for (late, has_arrow, name) in self.meanings() {
                lines.push(row(
                    sample(if late { &DASHES } else { &[] }, late, has_arrow, cx),
                    name.into(),
                ));
            }
        }
        for (name, state) in [
            ("A version that is out", State::Released),
            ("A version to come", State::Unreleased),
            ("A version that is late", State::Overdue),
        ] {
            lines.push(row(release_mark(state, cx), name.into()));
        }
        v_flex()
            .id("legend-lines")
            .role(Role::List)
            .aria_label("Legend")
            .w(px(280.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .text_sm()
            .children(lines)
            .test_support()
            .into_any_element()
    }

    fn colour_choice(
        &self,
        this: &WeakEntity<Self>,
        value: String,
        now: CardColour,
        cx: &App,
    ) -> AnyElement {
        let this = this.clone();
        let square = div().size_4().rounded_sm().bg(card_colour(now, cx).1);
        Button::new(SharedString::from(format!("colour-{value}")))
            .ghost()
            .xsmall()
            .child(square)
            .accessibility_label(format!("Colour: {}", card_colour(now, cx).0))
            .dropdown_menu(move |menu, _, cx| {
                CardColour::ALL.into_iter().fold(menu, |menu, colour| {
                    let value = value.clone();
                    let item = entry(
                        &this,
                        card_colour(colour, cx).0,
                        colour == now,
                        move |view| {
                            if let BarColour::Field(_, all) = &mut view.colour {
                                all.insert(value.clone(), colour);
                            }
                        },
                    );
                    menu.item(item)
                })
            })
            .into_any_element()
    }

    /// "View settings", for above the rows. `can_follow` when the board has sprints.
    pub fn settings_button(
        &self,
        can_follow: bool,
        is_business: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let this = cx.weak_entity();
        let view = self.view.clone();
        // The levels above epics that this site has, with the names of their work types.
        let levels: Vec<(u8, String)> = {
            let names = self.area.read(cx).names();
            let mut levels: Vec<(u8, String)> = Vec::new();
            for (id, level) in names.map(|it| it.levels()).unwrap_or_default() {
                let Some(level) = u8::try_from(level).ok().filter(|level| *level >= 1) else {
                    continue;
                };
                let name = names.and_then(|it| it.work_type(id));
                let name = name.map_or("", |it| it.name).to_string();
                match levels.iter_mut().find(|it| it.0 == level) {
                    Some((_, all)) => *all = format!("{all}, {name}"),
                    None => levels.push((level, name)),
                }
            }
            levels.sort();
            levels
        };
        let in_plan = self.data.marks.is_some();
        // Those of which a work item has one, so it can have one colour.
        let mut fields: Vec<(String, String)> = {
            let area = self.area.read(cx);
            let fields = area.names().map(|names| names.fields()).unwrap_or_default();
            let fields = fields.into_iter().filter(|it| {
                let control = area.names().map(|names| names.filter_on(&it.id).control);
                let is_list = matches!(control, Some(Control::Choices | Control::People));
                // Everything else is in one space.
                let is_same = it.id == "project" && !in_plan;
                is_list && !is_same && !matches!(&*it.id, "status" | "parent")
            });
            fields.map(|it| (it.id, it.name)).collect()
        };
        if in_plan {
            let of_site = |names: &Names| Some(names.field_of_type("atlassian-team")?.to_string());
            let of_site = self.area.read(cx).names().and_then(of_site);
            fields.retain(|it| Some(&it.0) != of_site.as_ref());
            fields.insert(0, (TEAM.into(), "Team".into()));
        }
        // The types of links that this site has, and whether they show.
        let kinds: Vec<(String, String, bool)> = {
            let names = self.area.read(cx).names();
            let on = names.map(|it| view.kinds(it)).unwrap_or_default();
            let all = names.into_iter().flat_map(|it| it.link_types());
            all.map(|(id, it)| {
                let name = it["name"].as_str().unwrap_or(id);
                (id.into(), name.into(), on.iter().any(|on| on == id))
            })
            .collect()
        };
        // Rows alone have no bars to change.
        let has_bars = !self.is_hidden;
        let capacity = self.data.capacity.filter(|_| has_bars);
        Button::new("timeline-settings")
            .ghost()
            .small()
            .icon(IconName::SlidersHorizontal)
            .label("View settings")
            .dropdown_menu(move |menu: PopupMenu, window, cx| {
                let flip = |label: &'static str, is_on: bool, change: Change| {
                    entry(&this, label, is_on, change)
                };
                let menu = menu
                    .when(has_bars, |menu| {
                        menu.item(flip("Sprints", view.sprints, |it| it.sprints = !it.sprints))
                            .item(flip("Releases", view.versions, |it| {
                                it.versions = !it.versions
                            }))
                    })
                    // The rows show it too, next to a status.
                    .item(flip("Progress", view.progress, |it| {
                        it.progress = !it.progress
                    }))
                    .when_some(capacity, |menu, (is_on, has_teams)| {
                        let this = this.clone();
                        let label = match has_teams {
                            true => "Capacity",
                            false => "Capacity (add a team first)",
                        };
                        let line = PopupMenuItem::new(label).checked(is_on && has_teams);
                        menu.item(line.disabled(!has_teams).on_click(move |_, _, cx| {
                            let _ = this.update(cx, |_, cx| {
                                cx.emit(TimelineEvent::Capacity(!is_on));
                            });
                        }))
                    })
                    .item(flip("Show inline hierarchy", view.rows.nested, |it| {
                        it.rows.nested = !it.rows.nested;
                    }))
                    .separator();
                let menu = menu.when(can_follow, |menu| {
                    let (this, by) = (this.clone(), view.by);
                    menu.submenu("Dates of work items", window, cx, move |menu, _, _| {
                        let sprints = |it: &mut TimelineView| it.by = By::Sprints;
                        let own = |it: &mut TimelineView| it.by = By::Dates;
                        menu.item(entry(
                            &this,
                            "From their sprint",
                            by == By::Sprints,
                            sprints,
                        ))
                        .item(entry(
                            &this,
                            "Their own",
                            by == By::Dates,
                            own,
                        ))
                    })
                });
                // One flat list has no parents to hide.
                let menu = menu.when(view.rows.nested, |menu| {
                    let (this, now) = (this.clone(), view.done_parents);
                    menu.submenu("Finished parents", window, cx, move |menu, _, _| {
                        let choice = |menu: PopupMenu, label: String, to: DoneParents| {
                            let change = move |it: &mut TimelineView| it.done_parents = to;
                            menu.item(entry(&this, label, now == to, change))
                        };
                        let menu = choice(menu, "Always show".into(), DoneParents::Always);
                        let menu = [1, 3, 6, 9, 12].into_iter().fold(menu, |menu, months| {
                            let label = match months {
                                1 => "Hide after 1 month".into(),
                                months => format!("Hide after {months} months"),
                            };
                            choice(menu, label, DoneParents::Months(months))
                        });
                        choice(menu, "Never show".into(), DoneParents::Never)
                    })
                });
                let has_levels = levels.len() > 1 && view.rows.nested && !is_business;
                let menu = menu.when(has_levels, |menu| {
                    let (this, levels) = (this.clone(), levels.clone());
                    let now = view.top_level.unwrap_or(1);
                    menu.submenu("Highest level", window, cx, move |menu, _, _| {
                        levels.iter().fold(menu, |menu, (level, name)| {
                            let level = *level;
                            let change = move |it: &mut TimelineView| it.top_level = Some(level);
                            menu.item(entry(&this, name.clone(), now == level, change))
                        })
                    })
                });
                // Without types, the site has links turned off.
                let menu = menu.when(!kinds.is_empty(), |menu| {
                    let (this, kinds) = (this.clone(), kinds.clone());
                    let (links, counts) = (view.links, view.counts);
                    menu.submenu("Dependencies", window, cx, move |menu, _, _| {
                        let menu = menu.scrollable(true).max_h(px(360.));
                        let ways = [
                            ("Lines", LinksAs::Lines),
                            ("Badges", LinksAs::Badges),
                            ("Off", LinksAs::Off),
                        ];
                        // The columns with dependencies follow the types too.
                        let menu = menu.when(has_bars, |menu| {
                            let menu = ways.into_iter().fold(menu, |menu, (name, to)| {
                                let change = move |it: &mut TimelineView| it.links = to;
                                menu.item(entry(&this, name, links == to, change))
                            });
                            let count: Change = |it| it.counts = !it.counts;
                            menu.separator()
                                .item(
                                    entry(&this, "Number on badges", counts, count)
                                        .disabled(links != LinksAs::Badges),
                                )
                                .separator()
                        });
                        let on = kinds.iter().filter(|it| it.2).map(|it| it.0.clone());
                        let on: Vec<String> = on.collect();
                        kinds.iter().fold(menu, |menu, (id, name, is_on)| {
                            let mut next = on.clone();
                            match is_on {
                                true => next.retain(|it| it != id),
                                false => next.push(id.clone()),
                            }
                            let change = move |it: &mut TimelineView| {
                                it.link_types = Some(next.clone());
                            };
                            menu.item(entry(&this, name.clone(), *is_on, change))
                        })
                    })
                });
                if !has_bars {
                    return menu;
                }
                let (this, now, fields) = (this.clone(), view.colour.clone(), fields.clone());
                menu.submenu("Colour of the bars", window, cx, move |menu, _, _| {
                    let own = |it: &mut TimelineView| it.colour = BarColour::Own;
                    let status = |it: &mut TimelineView| it.colour = BarColour::Status;
                    let menu = menu
                        .scrollable(true)
                        .max_h(px(360.))
                        .item(entry(&this, "Epic colour", now == BarColour::Own, own))
                        .item(entry(&this, "Status", now == BarColour::Status, status))
                        .separator();
                    fields.iter().fold(menu, |menu, (id, name)| {
                        let is_on = matches!(&now, BarColour::Field(field, _) if field == id);
                        let id = id.clone();
                        menu.item(entry(&this, name.clone(), is_on, move |view| {
                            if !is_on {
                                view.colour = BarColour::Field(id.clone(), Default::default());
                            }
                        }))
                    })
                })
            })
    }

    /// `false` when the site has links turned off.
    fn has_link_types(&self, cx: &App) -> bool {
        let names = self.area.read(cx).names();
        names.is_some_and(|names| names.link_types().next().is_some())
    }

    /// What the menu of a work item has more here. `None` when that is nothing.
    pub fn menu_of(&self, item: u64, this: &Entity<Self>, cx: &App) -> Option<ItemMenu> {
        let links = !self.is_hidden && self.has_links(item, cx);
        if !self.can_change(item, cx) {
            return links.then(|| ItemMenu {
                this: this.clone(),
                shell: self.shell.clone(),
                item,
                links,
                dates: None,
                sprints: Vec::new(),
                in_none: false,
                colour: None,
            });
        }
        let from = self.drag_from(&self.data.spans, cx)?;
        let facts = from.index.item(item)?;
        let has = |field: &str| facts.get(field).is_some();
        let dates = (has(&from.rules.start), has(&from.rules.end));
        let level = from.level(facts);
        let sprints = facts.items(from.names.sprint_field().unwrap_or_default());
        let open = self.data.sprints.iter().filter(|(_, is_closed)| !is_closed);
        let open = open.map(|(sprint, _)| {
            let id = sprint.id.to_string();
            let is_in = sprints.iter().any(|it| *it.id == *id);
            (sprint.id, sprint.name.clone(), is_in)
        });
        let open: Vec<_> = open.collect();
        // It can be in one of another board.
        let all = from.names.sprints();
        let in_none = !open.iter().any(|it| it.2)
            && !all.iter().any(|(sprint, is_closed)| {
                !is_closed && sprints.iter().any(|it| *it.id == *sprint.id.to_string())
            });
        let field = from.names.colour_field().filter(|_| level >= 1);
        // A plan keeps no colours of work items.
        let field = field.filter(|_| self.data.marks.is_none());
        Some(ItemMenu {
            this: this.clone(),
            shell: self.shell.clone(),
            item,
            links,
            dates: (!from.goes_by_sprint(facts)).then_some(dates),
            in_none,
            sprints: if level == 0 { open } else { Vec::new() },
            colour: field.map(|field| match facts.get(field) {
                Some(Fact::Text(colour)) => colour.to_string(),
                _ => "purple".into(),
            }),
        })
    }

    fn clear(&mut self, item: u64, (start, end): (bool, bool), cx: &mut Context<Self>) {
        let from = self.drag_from(&self.data.spans, cx);
        let steps = from.map_or_else(Vec::new, |from| clear(item, start, end, &from));
        if !steps.is_empty() {
            cx.emit(TimelineEvent::Change { item, steps });
        }
    }

    /// The sprints that work can go to.
    pub fn open_sprints(&self) -> Vec<(u64, String)> {
        let open = self.data.sprints.iter().filter(|(_, is_closed)| !is_closed);
        open.map(|(sprint, _)| (sprint.id, sprint.name.clone()))
            .collect()
    }

    /// The changes that put work items in a sprint, or in none. Only those at the level of stories
    /// have one of their own.
    pub fn steps_to_sprint(&self, items: &[u64], sprint: Option<u64>, cx: &App) -> Vec<Step> {
        let Some(from) = self.drag_from(&self.data.spans, cx) else {
            return Vec::new();
        };
        let is_plain = |id: &&u64| from.index.item(**id).is_some_and(|it| from.level(it) == 0);
        let items = items.iter().filter(is_plain);
        items
            .filter_map(|item| into_sprint(*item, sprint, &from))
            .collect()
    }

    fn put_in(&mut self, item: u64, sprint: Option<u64>, cx: &mut Context<Self>) {
        let from = self.drag_from(&self.data.spans, cx);
        if let Some(step) = from.and_then(|from| into_sprint(item, sprint, &from)) {
            let steps = vec![step];
            cx.emit(TimelineEvent::Change { item, steps });
        }
    }
}

/// What a work item has more in its menu on a timeline.
pub struct ItemMenu {
    this: Entity<Timeline>,
    shell: WeakEntity<Shell>,
    item: u64,
    /// Whether it has links that show here.
    links: bool,
    /// Whether it has a start and an end of its own. `None` when it follows its sprint.
    dates: Option<(bool, bool)>,
    /// Those that it can go to, and whether it is there.
    sprints: Vec<(u64, String, bool)>,
    /// It is in no open sprint at all.
    in_none: bool,
    /// Only of an epic.
    colour: Option<String>,
}

impl ItemMenu {
    pub fn add_to(
        self,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let ItemMenu {
            this,
            shell,
            item,
            links,
            dates,
            sprints,
            in_none,
            colour,
        } = self;
        let menu = menu.when(links, |menu| {
            let this = this.clone();
            let show = PopupMenuItem::new("Show dependencies");
            menu.item(show.on_click(move |_, window, cx| {
                // This menu closes first, and gives the keyboard back.
                let this = this.clone();
                window.defer(cx, move |_, cx| {
                    this.update(cx, |this, cx| this.look_at(item, cx))
                });
            }))
        });
        let menu = menu.when_some(dates, |menu, (start, end)| {
            let this = this.clone();
            menu.submenu("Change dates", window, cx, move |menu, _, _| {
                let line = |label: &'static str, can: bool, sides: (bool, bool)| {
                    let this = this.clone();
                    let line = PopupMenuItem::new(label).disabled(!can);
                    line.on_click(move |_, _, cx| {
                        this.update(cx, |this, cx| this.clear(item, sides, cx));
                    })
                };
                menu.item(line("Remove start date", start, (true, false)))
                    .item(line("Remove due date", end, (false, true)))
                    .item(line("Clear both dates", start && end, (true, true)))
            })
        });
        let menu = menu.when(!sprints.is_empty(), |menu| {
            menu.submenu("Change sprint", window, cx, move |menu, _, _| {
                let line = |label: String, to: Option<u64>, is_on: bool| {
                    let this = this.clone();
                    let line = PopupMenuItem::new(label).checked(is_on);
                    line.on_click(move |_, _, cx| {
                        this.update(cx, |this, cx| this.put_in(item, to, cx));
                    })
                };
                let menu = sprints.iter().fold(menu, |menu, (id, name, is_in)| {
                    menu.item(line(name.clone(), Some(*id), *is_in))
                });
                menu.item(line("No sprint".into(), None, in_none))
            })
        });
        menu.when_some(colour, |menu, now| {
            menu.submenu("Change colour", window, cx, move |menu, _, cx| {
                let menu = EPIC_COLOURS.into_iter().fold(menu, |menu, colour| {
                    let shell = shell.clone();
                    let paint = bar_colour(colour, cx);
                    let text = SharedString::from(epic_colour(Some(colour), cx).0);
                    let label = text.clone();
                    let line = PopupMenuItem::element(move |_, _| {
                        let square = div().size_4().rounded_sm().bg(paint.fill);
                        let square = square.border_1().border_color(paint.edge);
                        h_flex().gap_2().child(square).child(label.clone())
                    });
                    let line = line.accessibility_label(text).checked(colour == now);
                    menu.item(line.on_click(move |_, _, cx| {
                        let _ = shell.update(cx, |shell, cx| {
                            shell.colour_epic(item, colour, cx);
                        });
                    }))
                });
                menu.separator().label("Everyone sees this colour")
            })
        })
    }
}
