//! What happened on the work item: its comments, its history and its logged time, on tabs.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Context, FontWeight, IntoElement, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{ask::Threads, search::Part};

use super::{
    Content, Open, Panel, ROWS,
    comments::{self, Goal, Order, Shown, is_pending},
    history::{Happened, Logged},
    more, part, time_text, when, worklog,
};
use crate::{
    screens::tab_row,
    theme::ActiveRoles,
    ui::{name, person},
};

/// The tab that someone used last.
pub(super) const TAB: &str = "app.activity";
/// Everything but comments: those have three orders of their own.
pub(super) const OLDEST_FIRST: &str = "app.activity_oldest_first";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    All,
    Comments,
    History,
    WorkLog,
}

impl Tab {
    const ALL: [Tab; 4] = [Tab::All, Tab::Comments, Tab::History, Tab::WorkLog];

    /// Also for the setting.
    fn name(self) -> &'static str {
        match self {
            Tab::All => "All",
            Tab::Comments => "Comments",
            Tab::History => "History",
            Tab::WorkLog => "Work log",
        }
    }

    pub(super) fn read(setting: Option<String>) -> Tab {
        let found = Tab::ALL
            .into_iter()
            .find(|it| Some(it.name()) == setting.as_deref());
        found.unwrap_or(Tab::Comments)
    }

    /// Whether someone can write a comment there.
    pub(crate) fn has_comments(self) -> bool {
        matches!(self, Tab::All | Tab::Comments)
    }

    pub(crate) fn has_entries(self) -> bool {
        matches!(self, Tab::All | Tab::WorkLog)
    }

    pub(super) fn has_history(self) -> bool {
        matches!(self, Tab::All | Tab::History)
    }
}

/// How someone looks at it.
#[derive(Clone, Copy)]
pub(super) struct Choice {
    pub tab: Tab,
    /// Of the comments on their own tab.
    pub order: Order,
    /// Of the other tabs.
    pub is_oldest_first: bool,
}

/// Something that happened, by its place in its own list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Moment {
    Created,
    Event(usize),
    Entry(usize),
    Comment(usize),
}

/// What to draw, and whether each is a reply to the one above it.
pub(super) fn rows(
    choice: Choice,
    threads: Option<&Threads>,
    open: &Open,
    content: &Content,
) -> Shown<Moment> {
    let goal = open.goal.as_ref();
    if choice.tab == Tab::Comments {
        let goal = goal.and_then(|goal| match goal {
            Part::Comment(id) => Some(&**id),
            Part::Entry(_) => None,
        });
        let (most, all) = (open.view.comments, &content.comments);
        let shown = comments::shown(all, threads, choice.order, most, goal);
        let rows = shown.rows.into_iter();
        return Shown {
            rows: rows
                .map(|(at, is_reply)| (Moment::Comment(at), is_reply))
                .collect(),
            left: shown.left,
        };
    }
    let mut all: Vec<(Option<DateTime<Utc>>, Moment)> = Vec::new();
    if choice.tab.has_history() {
        all.push((content.created, Moment::Created));
        let events = open.history.iter().flat_map(|it| &it.events).enumerate();
        // The entry itself is there too.
        let has_entries = choice.tab == Tab::All && content.tracks_time;
        let logged = open.history.iter().flat_map(|it| &it.events);
        // One that was deleted later isn't there.
        let is_there = |it: &&Happened| match &it.entry {
            Some(id) => content.entries.iter().any(|entry| entry.id == *id),
            None => true,
        };
        let logged = logged.filter(is_there);
        let logged: HashSet<_> = logged.filter_map(|it| Some((it.at, it.logged?))).collect();
        let events = events.filter(|(_, it)| {
            let has = |what| logged.contains(&(it.at, what));
            let is_said = match it.logged {
                Some(Logged::Added) => has(Logged::Added),
                Some(Logged::Removed) => has(Logged::Entry),
                Some(Logged::Totals) => has(Logged::Added) || has(Logged::Removed),
                Some(Logged::Entry) | None => false,
            };
            !(has_entries && is_said)
        });
        all.extend(events.map(|(at, it)| (Some(it.at), Moment::Event(at))));
    }
    if choice.tab.has_comments() {
        let comments = content.comments.iter().enumerate();
        all.extend(comments.map(|(at, it)| (it.created, Moment::Comment(at))));
    }
    if choice.tab.has_entries() && content.tracks_time {
        let is_log = choice.tab == Tab::WorkLog;
        // The work log is about when someone worked, and the rest about when they said so.
        let time = |it: &worklog::Entry| if is_log { it.started } else { it.created };
        let entries = content.entries.iter().enumerate();
        all.extend(entries.map(|(at, it)| (time(it), Moment::Entry(at))));
    }
    all.sort();
    if !choice.is_oldest_first {
        all.reverse();
    }
    let total = all.len();
    let needs_a_place = |moment: &Moment| {
        let (id, created, is_goal) = match moment {
            Moment::Comment(at) => {
                let it = &content.comments[*at];
                (
                    &it.id,
                    it.created,
                    goal == Some(&Part::Comment(it.id.clone())),
                )
            }
            Moment::Entry(at) => {
                let it = &content.entries[*at];
                (
                    &it.id,
                    it.created,
                    goal == Some(&Part::Entry(it.id.clone())),
                )
            }
            Moment::Created | Moment::Event(_) => return false,
        };
        // What someone writes here stays in view when Jira has it.
        is_goal || is_pending(id) || created >= Some(open.since)
    };
    let all = all.into_iter().enumerate();
    let all = all.filter(|(at, (_, moment))| *at < open.view.activity || needs_a_place(moment));
    let rows: Vec<_> = all.map(|(_, (_, moment))| (moment, false)).collect();
    Shown {
        left: total - rows.len(),
        rows,
    }
}

/// When something happened, with the exact time in a tooltip.
pub(crate) fn time(at: DateTime<Utc>, now: DateTime<Utc>) -> impl IntoElement {
    let whole = time_text(at);
    div()
        .id("time")
        .flex_shrink_0()
        .child(when(at, now))
        .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
}

/// Something special about a comment or an entry, in a few words.
pub(super) fn about(id: &'static str, icon: IconName, text: SharedString) -> impl IntoElement {
    h_flex()
        .id(id)
        .min_w_0()
        .gap_1()
        .role(Role::Note)
        .aria_label(text.clone())
        .test_support()
        .child(Icon::new(icon).size_3().flex_shrink_0())
        .child(name("who", text))
}

/// Small muted text above or below a list.
pub(super) fn line(id: &'static str, text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let text = text.into();
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(text.clone())
        .test_support()
        .text_xs()
        .text_color(cx.roles().text_muted)
        .child(text)
        .into_any_element()
}

/// Someone did something, on one line. What else there is to say goes below it.
pub(super) struct Deed {
    pub id: SharedString,
    pub who: SharedString,
    /// Their account, for the picture.
    pub who_id: Option<SharedString>,
    /// Such as "changed the status".
    pub did: SharedString,
    pub at: Option<DateTime<Utc>>,
    /// All of it for a screen reader.
    pub label: SharedString,
}

impl Deed {
    /// `beside` is what comes after the time.
    pub fn draw(
        self,
        beside: Vec<AnyElement>,
        below: Vec<AnyElement>,
        now: DateTime<Utc>,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let roles = cx.roles();
        let who = div()
            .min_w_0()
            .max_w(px(280.))
            .text_sm()
            .text_color(roles.text)
            .font_weight(FontWeight::SEMIBOLD)
            .child(name("author", self.who.clone()));
        let did = div().min_w_0().text_sm().text_color(roles.text);
        h_flex()
            .id(self.id)
            .role(Role::ListItem)
            .aria_label(self.label)
            .when_some(self.at, |it, at| it.aria_description(time_text(at)))
            .test_support()
            .items_start()
            .gap_2()
            .child(
                div()
                    .flex_shrink_0()
                    .child(person(Some(self.who), cx).of(self.who_id)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .min_h_6()
                            .flex_wrap()
                            .gap_x_2()
                            .text_xs()
                            .text_color(roles.text_muted)
                            .child(who)
                            .child(did.child(self.did))
                            .children(self.at.map(|at| time(at, now)))
                            .children(beside),
                    )
                    .children(below),
            )
    }
}

pub(super) fn render(
    panel: &Panel,
    open: &Open,
    content: &Content,
    cx: &mut Context<Panel>,
) -> Option<AnyElement> {
    let choice = panel.looking();
    let tab = choice.tab;
    let shown = rows(choice, panel.threads.get(&open.view.id), open, content);
    let now = Utc::now();
    let drawn = shown.rows.iter().map(|(moment, is_reply)| {
        let row = match moment {
            Moment::Comment(at) => panel.comment(open, &content.comments[*at], content, now, cx),
            Moment::Entry(at) => panel.entry(open, &content.entries[*at], content, now, cx),
            Moment::Event(at) => panel.event(open, *at, now, cx),
            Moment::Created => panel.created(content, now, cx),
        };
        div().when(*is_reply, |row| row.pl_8()).child(row)
    });
    let drawn: Vec<_> = drawn.collect();
    let is_oldest_first = match tab {
        Tab::Comments => choice.order == Order::Oldest,
        _ => choice.is_oldest_first,
    };
    let more = (shown.left > 0).then(|| {
        let (id, what) = match tab {
            Tab::Comments => ("more-comments", "comments"),
            _ => ("more-activity", "activity"),
        };
        let label = if is_oldest_first { "newer" } else { "older" };
        let more = more(id, format!("Show {label} {what}"));
        h_flex()
            .pt_2()
            .child(more.on_click(cx.listener(move |this, _, _, cx| {
                if let Some(open) = &mut this.open {
                    match tab {
                        Tab::Comments => open.view.comments += ROWS,
                        _ => open.view.activity += ROWS,
                    }
                }
                this.load(cx);
                cx.notify();
            })))
    });
    let count = match tab {
        Tab::Comments => content.comments.len(),
        _ => shown.rows.len() + shown.left,
    };
    let order = (count > 1).then(|| panel.order_button(choice, cx));
    let tabs = panel.activity_tabs(tab, content, cx);
    let above = match tab {
        Tab::All | Tab::Comments => panel.write_part(open, content, cx),
        Tab::History => Vec::new(),
        Tab::WorkLog => panel.time_part(content, cx),
    };
    let notes = [
        (tab == Tab::Comments)
            .then(|| Some(line("no-replies", open.no_replies?, cx)))
            .flatten(),
        tab.has_history()
            .then(|| panel.history_line(open, now, cx))
            .flatten(),
    ];
    let notes = notes
        .into_iter()
        .flatten()
        .map(|note| div().pt_2().child(note));
    let notes: Vec<_> = notes.collect();
    let is_asking = tab.has_history() && open.is_asking_history();
    let room = open.scroll.bounds().size.height;
    let activity = part("Activity", order, cx)
        .when(open.keeps_room, |part| part.min_h(room))
        .child(tabs)
        .children(above)
        .children(notes)
        .when(!drawn.is_empty(), |part| {
            let list = v_flex().id("activity").role(Role::List);
            part.child(list.aria_label(tab.name()).pt_3().gap_4().children(drawn))
        })
        // Below, so what is here already stays in its place.
        .children(is_asking.then(|| div().pt_2().child(line("asking", "Asking Jira…", cx))))
        .children(more);
    Some(activity.into_any_element())
}

impl Panel {
    /// The tab goes by what this work item has: without time tracking there is no work log.
    pub(super) fn looking(&self) -> Choice {
        let tracks_time = self.content().is_none_or(|it| it.tracks_time);
        let of_link = self.open.as_ref().and_then(|open| open.tab);
        let tab = match of_link.unwrap_or(self.tab) {
            Tab::WorkLog if !tracks_time => Tab::Comments,
            tab => tab,
        };
        Choice {
            tab,
            order: self.order,
            is_oldest_first: self.is_oldest_first,
        }
    }

    pub(super) fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        if let Some(open) = &mut self.open {
            open.tab = None;
            open.keeps_room = true;
        }
        self.remember(TAB, tab.name());
        // Others can be on the screen now.
        self.load(cx);
        self.ask_history(cx);
        cx.notify();
    }

    pub(super) fn set_oldest_first(&mut self, is_on: bool, cx: &mut Context<Self>) {
        self.is_oldest_first = is_on;
        self.remember(OLDEST_FIRST, &is_on.to_string());
        self.load(cx);
        cx.notify();
    }

    fn activity_tabs(&self, on: Tab, content: &Content, cx: &mut Context<Self>) -> AnyElement {
        let has = |tab: &Tab| *tab != Tab::WorkLog || content.tracks_time;
        let tabs: Vec<Tab> = Tab::ALL.into_iter().filter(has).collect();
        let at = tabs.iter().position(|it| *it == on);
        let names: Vec<_> = tabs.iter().map(|it| it.name()).collect();
        let panel = cx.weak_entity();
        let open = move |at: usize, _: &mut Window, cx: &mut App| {
            let _ = panel.update(cx, |panel, cx| {
                if let Some(tab) = tabs.get(at) {
                    panel.set_tab(*tab, cx);
                }
            });
        };
        let row = tab_row(
            "Activity",
            names.into_iter(),
            at,
            open,
            &self.tabs_scroll,
            cx.roles().raised,
            cx,
        );
        // The names line up with the heading.
        div().mx(px(-16.)).child(row).into_any_element()
    }

    fn order_button(&self, now: Choice, cx: &mut Context<Self>) -> AnyElement {
        type Choose = fn(&mut Panel, usize, &mut Context<Panel>);
        let (names, on, choose): (Vec<&'static str>, _, Choose) = match now.tab {
            Tab::Comments => (
                Order::ALL.map(Order::name).to_vec(),
                Order::ALL.iter().position(|it| *it == now.order),
                |panel, at, cx| panel.set_order(Order::ALL[at], cx),
            ),
            _ => (
                vec![Order::Newest.name(), Order::Oldest.name()],
                Some(usize::from(now.is_oldest_first)),
                |panel, at, cx| panel.set_oldest_first(at == 1, cx),
            ),
        };
        let panel = cx.weak_entity();
        let name = on.map_or("", |at| names[at]);
        let what = if now.tab == Tab::Comments {
            "comments"
        } else {
            "activity"
        };
        let id = if now.tab == Tab::Comments {
            "comment-order"
        } else {
            "activity-order"
        };
        Button::new(id)
            .ghost()
            .xsmall()
            .accessibility_label(format!("Order of {what}: {name}"))
            .child(name)
            .child(Icon::new(IconName::ChevronDown).xsmall())
            .dropdown_menu(move |menu, _, _| {
                names.iter().enumerate().fold(menu, |menu, (at, name)| {
                    let panel = panel.clone();
                    let item = PopupMenuItem::new(*name).checked(Some(at) == on);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = panel.update(cx, |panel, cx| choose(panel, at, cx));
                    }))
                })
            })
            .into_any_element()
    }

    /// Goes to a comment or an entry of the open work item, as a link to it does.
    pub fn go_to_part(&mut self, part: Part, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let Some(content) = &open.content else { return };
        let (tab, is_here, what) = match &part {
            Part::Comment(id) => {
                let is_here = content.comments.iter().any(|it| it.id == *id);
                (Tab::Comments, is_here, "comment")
            }
            Part::Entry(id) => {
                let is_here = content.entries.iter().any(|it| it.id == *id);
                (
                    Tab::WorkLog,
                    is_here && content.tracks_time,
                    "work log entry",
                )
            }
        };
        if !is_here {
            let text = format!("That {what} isn't here. It may be deleted, or too new.");
            let shell = self.shell.clone();
            // The one who asks for this can be in the middle of something.
            return cx.defer(move |cx| {
                let _ = shell.update(cx, |shell, cx| shell.inform(text, cx));
            });
        }
        open.goal = Some(part.clone());
        open.show(Goal::Part(part));
        // Only here, because nobody chose it.
        open.tab = Some(tab);
        self.load(cx);
        cx.notify();
    }

    /// Marks a row that a link goes to, and says where it is.
    pub(super) fn mark_goal(
        &self,
        open: &Open,
        part: Part,
        row: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        if open.goal.as_ref() != Some(&part) {
            return row.into_any_element();
        }
        let place = (open.shows == Some(Goal::Part(part))).then(|| open.field_at.clone());
        div()
            .id("goal")
            .test_support()
            .mx_neg_2()
            .p_2()
            .rounded(cx.theme().radius)
            .bg(cx.roles().selected)
            .when_some(place, |it, place| {
                it.on_prepaint(move |bounds, _, _| place.set(bounds))
            })
            .child(row)
            .into_any_element()
    }
}
