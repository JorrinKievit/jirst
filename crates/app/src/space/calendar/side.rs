//! The panels beside the calendar: work without a due date, and "View settings".

use std::rc::Rc;

use chrono::Weekday;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, CursorStyle, Entity, FocusHandle, FontWeight,
    IntoElement, MouseButton, Pixels, Role, ScrollHandle, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px, uniform_list,
};
use jirst_core::{
    month::Entry,
    query::{Basic, FieldFilter},
};

use super::{Calendar, Held, draw::InHand, next_row, set_filter};
use crate::{
    board::card::{shown_key, summary, work_type_of},
    filter_bar::{FilterBar, FilterChanged},
    shell::{Shell, thousands},
    shortcuts::CARDS,
    theme::{ActiveRoles, ring},
    ui::{search_icon, section},
    window_tabs::opens::*,
};

/// Jira shows the versions of at most this many other spaces.
const MOST_SPACES: usize = 5;
/// The buttons above the list.
const FIXED: [&str; 3] = ["assignee", "priority", "status"];
const ROW: f32 = 32.;
/// The width of the panel.
pub(super) const SIDE: Pixels = px(320.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Unscheduled,
    Settings,
}

/// The list of work without a due date, with filters of its own.
pub(super) struct Unscheduled {
    search: Entity<InputState>,
    bar: Entity<FilterBar>,
    filter: Basic,
    /// What passes the filter. `None` until that is worked out again.
    found: Option<Rc<[u64]>>,
    scroll: UniformListScrollHandle,
    pub focus: FocusHandle,
    /// The work item that the keyboard is on.
    at: Option<u64>,
    settings: ScrollHandle,
}

impl Unscheduled {
    pub fn new(
        bar: Entity<FilterBar>,
        window: &mut Window,
        cx: &mut Context<Calendar>,
    ) -> Unscheduled {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search unscheduled"));
        cx.subscribe(&search, |this, search, event, cx| {
            if let InputEvent::Change = event {
                this.unscheduled.filter.text = search.read(cx).value().to_string();
                this.unscheduled.found = None;
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(&bar, window, |this, _, event, window, cx| {
            let FilterChanged(filter) = event;
            this.unscheduled.set(filter.clone(), window, cx);
        })
        .detach();
        let mut list = Unscheduled {
            search,
            bar,
            filter: Basic::default(),
            found: None,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            at: None,
            settings: ScrollHandle::new(),
        };
        list.show(window, cx);
        list
    }

    pub fn set(&mut self, filter: FieldFilter, window: &mut Window, cx: &mut Context<Calendar>) {
        set_filter(&mut self.filter.fields, filter);
        self.show(window, cx);
    }

    fn show(&mut self, window: &mut Window, cx: &mut Context<Calendar>) {
        let (fixed, fields) = (FIXED.map(String::from).to_vec(), self.filter.fields.clone());
        self.bar
            .update(cx, |bar, cx| bar.show(fixed, fields, window, cx));
        self.found = None;
        cx.notify();
    }

    pub fn is_real(&mut self, was: u64, id: u64) {
        if self.at == Some(was) {
            self.at = Some(id);
        }
    }

    pub fn has(&self, id: u64) -> bool {
        self.found.as_ref().is_some_and(|it| it.contains(&id))
    }

    /// The work items changed.
    pub fn forget(&mut self) {
        self.found = None;
    }
}

impl Calendar {
    pub(super) fn toggle_side(&mut self, side: Side, cx: &mut Context<Self>) {
        self.side = (self.side != Some(side)).then_some(side);
        self.leave_popup();
        cx.notify();
    }

    /// Goes through the list of unscheduled work with the arrow keys.
    pub(super) fn step_unscheduled(&mut self, down: bool, cx: &mut Context<Self>) {
        let found = self.find_unscheduled(cx);
        let now = self.unscheduled.at;
        let now = now.and_then(|now| found.iter().position(|it| *it == now));
        let last = found.len().saturating_sub(1);
        let row = now.map_or(0, |now| next_row(now, down, last));
        self.unscheduled.at = found.get(row).copied();
        self.selected = self.unscheduled.at.map(Entry::Item);
        let scroll = &self.unscheduled.scroll;
        scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Opens the one that the keyboard is on.
    pub(super) fn open_unscheduled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.unscheduled.at.filter(|it| self.unscheduled.has(*it));
        if let Some(item) = at {
            self.open_item(item, window, cx);
        }
    }

    fn find_unscheduled(&mut self, cx: &App) -> Rc<[u64]> {
        if let Some(found) = &self.unscheduled.found {
            return found.clone();
        }
        let area = self.area.read(cx);
        let all = self.known.as_ref().map(|it| &it.contents.unscheduled);
        let known = self.index(cx).zip(area.names());
        let found: Rc<[u64]> = match all.zip(known) {
            None => Rc::new([]),
            Some((all, (index, names))) => {
                let store = self.copy.store.borrow();
                let filter = &self.unscheduled.filter;
                let passes = filter.passes(index, store.as_ref(), names, chrono::Utc::now());
                let fits = |id: &&u64| index.item(**id).is_some_and(&passes);
                all.iter().filter(fits).copied().collect()
            }
        };
        self.unscheduled.found = Some(found.clone());
        found
    }

    pub(super) fn side_panel(
        &mut self,
        is_alone: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let side = self.side?;
        let (title, close, content) = match side {
            Side::Unscheduled => (
                "Unscheduled work",
                "Close unscheduled work",
                self.unscheduled_list(window, cx),
            ),
            Side::Settings => ("View settings", "Close view settings", self.settings(cx)),
        };
        let roles = cx.roles();
        let close = Button::new("close-side")
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip("Close")
            .accessibility_label(close)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_side(side, cx);
                this.focus.focus(window, cx);
            }));
        let title = h_flex()
            .flex_shrink_0()
            .justify_between()
            .px_4()
            .pt_4()
            .pb_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(close);
        let target = roles.selected;
        let panel = v_flex()
            .id("calendar-side")
            .role(Role::Group)
            .aria_label(match side {
                Side::Unscheduled => "Unscheduled work",
                Side::Settings => "View settings",
            })
            .test_support()
            .map(|panel| match is_alone {
                true => panel.flex_1().min_w_0(),
                false => panel.w(SIDE).flex_shrink_0(),
            })
            .h_full()
            .bg(roles.raised)
            .border_l_1()
            .border_t_1()
            .border_color(roles.line)
            .when(side == Side::Unscheduled, |panel| {
                panel
                    .drag_over::<Held>(move |style, held, _, _| match held {
                        Held::Entry {
                            entry: jirst_core::month::Entry::Item(_),
                            grip: jirst_core::spans::Grip::Whole,
                            ..
                        } => style.bg(target),
                        _ => style,
                    })
                    .on_drop(cx.listener(|this, _: &Held, _, cx| this.drop_on_list(cx)))
            })
            .child(title)
            .child(content);
        Some(panel.into_any_element())
    }

    fn unscheduled_list(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let has_keyboard = self.unscheduled.focus.is_focused(window) && self.by_key;
        let found = self.find_unscheduled(cx);
        let muted = cx.roles().text_muted;
        let has_some = self
            .known
            .as_ref()
            .is_some_and(|it| !it.contents.unscheduled.is_empty());
        let search = Input::new(&self.unscheduled.search)
            .id("search-unscheduled")
            .aria_label("Search unscheduled work")
            .cleanable(true)
            .prefix(search_icon(cx));
        let count = match found.len() {
            1 => "1 work item without a due date".into(),
            count => format!("{} work items without a due date", thousands(count as u64)),
        };
        let top = v_flex()
            .flex_shrink_0()
            .px_4()
            .pb_2()
            .gap_2()
            .child(search)
            .child(self.unscheduled.bar.clone())
            .child(
                div()
                    .id("unscheduled-count")
                    .role(Role::Status)
                    .aria_label(count.clone())
                    .test_support()
                    .text_xs()
                    .text_color(muted)
                    .child(count),
            );
        let body = match (found.is_empty(), has_some) {
            (true, true) => {
                let clear = Button::new("clear-unscheduled")
                    .small()
                    .label("Clear filters")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let list = &mut this.unscheduled;
                        list.filter = Basic::default();
                        list.search
                            .update(cx, |search, cx| search.set_value("", window, cx));
                        list.show(window, cx);
                    }));
                v_flex()
                    .items_start()
                    .child(note("No work items match", muted))
                    .child(div().px_4().child(clear))
                    .into_any_element()
            }
            (true, false) => note("Everything here has a due date", muted),
            _ => {
                let list = uniform_list(
                    "unscheduled",
                    found.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        let ids = found[range].to_vec();
                        ids.into_iter()
                            .map(|id| this.unscheduled_row(id, has_keyboard, cx))
                            .collect::<Vec<_>>()
                    }),
                );
                div()
                    .id("unscheduled-rows")
                    .role(Role::List)
                    .aria_label("Unscheduled work")
                    .test_support()
                    .track_focus(&self.unscheduled.focus)
                    .tab_stop(true)
                    .key_context(CARDS)
                    .flex_1()
                    .min_h_0()
                    .child(
                        list.size_full()
                            .px_2()
                            .track_scroll(&self.unscheduled.scroll),
                    )
                    .vertical_scrollbar(&self.unscheduled.scroll)
                    .into_any_element()
            }
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .child(top)
            .child(body)
            .into_any_element()
    }

    fn unscheduled_row(
        &mut self,
        id: u64,
        has_keyboard: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_here = has_keyboard && self.unscheduled.at == Some(id);
        let can = self.rights(id, cx).due;
        let area = self.area.read(cx);
        let known = self.item(id, cx).zip(area.names());
        let Some((item, names)) = known else {
            return div().h(px(ROW)).into_any_element();
        };
        let kind = item.first("issuetype");
        let icon = kind.map(|kind| work_type_of(&kind.id, names).icon(cx));
        let (key, summary) = (shown_key(&item.key), summary(item));
        let name = SharedString::from(format!("{key} {summary}"));
        let roles = cx.roles();
        let (this, in_hand) = (cx.weak_entity(), name.clone());
        h_flex()
            .id(SharedString::from(format!("unscheduled-{id}")))
            .role(Role::Button)
            .aria_label(match can {
                Ok(()) => name.clone(),
                Err(why) => format!("{name}. {why}").into(),
            })
            .test_support()
            .h(px(ROW))
            .w_full()
            .px_2()
            .gap_2()
            .rounded(cx.theme().radius)
            .text_sm()
            .hover(|row| row.bg(roles.raised_hover))
            .when(is_here, |row| {
                let mut edge = ring(roles.accent_text, 2.);
                edge.inset = true;
                row.aria_active_descendant().shadow(vec![edge])
            })
            .on_open(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.open_item(id, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, press: &gpui_kit::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let (shell, at) = (this.shell.clone(), press.position);
                    window.defer(cx, move |window, cx| {
                        let _ = shell.update(cx, |shell, cx| {
                            shell.choose_at(at, Shell::open_card_menu, id, window, cx);
                        });
                    });
                }),
            )
            .when(can.is_ok(), |row| {
                row.cursor(CursorStyle::OpenHand).on_drag(
                    Held::Unscheduled(id),
                    move |held, _, _, cx| {
                        let pick = |this: &mut Calendar, cx: &mut Context<Calendar>| {
                            this.pick_up(held.clone(), in_hand.clone(), cx)
                        };
                        let chip = this.update(cx, pick);
                        chip.unwrap_or_else(|_| cx.new(|_| InHand::new("".into())))
                    },
                )
            })
            .children(icon.map(|it| it.flex_shrink_0()))
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(key),
            )
            .child(div().min_w_0().truncate().child(summary))
            .into_any_element()
    }

    fn settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.roles().text_muted;
        let mine = "Only you see these settings. Jira doesn't share its own with other apps.";
        let of_site = self.area.read(cx).names().map(|names| names.week_start());
        let of_site = format!(
            "{}, as on the site",
            day_name(of_site.unwrap_or(Weekday::Mon))
        );
        let days = [Weekday::Mon, Weekday::Sat, Weekday::Sun];
        let choices: Vec<(Option<Weekday>, String)> = std::iter::once((None, of_site))
            .chain(days.map(|day| (Some(day), day_name(day).to_string())))
            .collect();
        let now = self.view.first_day;
        let text = choices.iter().find(|(day, _)| *day == now);
        let text = text.map_or(String::new(), |(_, text)| text.clone());
        let this = cx.weak_entity();
        let first_day = Button::new("first-day")
            .w_full()
            .accessibility_label(format!("First day of the week: {text}"))
            .child(div().flex_1().child(text))
            .child(Icon::new(IconName::ChevronDown).xsmall())
            .dropdown_menu(move |menu, _, _| {
                choices.iter().fold(menu, |menu, (day, text)| {
                    let (this, day) = (this.clone(), *day);
                    let item = PopupMenuItem::new(text.clone()).checked(day == now);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.change_view(|view| view.first_day = day, cx);
                        });
                    }))
                })
            });
        type Set = fn(&mut jirst_core::month::CalendarView, bool);
        let check = |id: &'static str, label: &'static str, on: bool, set: Set| {
            Checkbox::new(id)
                .label(label)
                .checked(on)
                .on_change(cx.listener(move |this, on: &bool, _, cx| {
                    let on = *on;
                    this.change_view(|view| set(view, on), cx);
                }))
        };
        let shows = v_flex()
            .gap_2()
            .child(section("Show", cx))
            .child(check(
                "weekends",
                "Weekends",
                self.view.weekends,
                |view, on| {
                    view.weekends = on;
                },
            ))
            // A business space has neither.
            .when(!self.is_business, |it| {
                it.child(check(
                    "sprints",
                    "Sprints",
                    self.view.sprints,
                    |view, on| {
                        view.sprints = on;
                    },
                ))
                .child(check(
                    "releases",
                    "Releases",
                    self.view.versions,
                    |view, on| {
                        view.versions = on;
                    },
                ))
            });
        let spaces = self.is_business.then(|| self.other_spaces(cx));
        let content = v_flex()
            .px_4()
            .pb_4()
            .gap_4()
            .child(div().text_xs().text_color(muted).child(mine))
            .child(
                v_flex()
                    .gap_1()
                    .child(section("First day of the week", cx))
                    .child(first_day),
            )
            .child(shows)
            .children(spaces);
        div()
            .flex_1()
            .min_h_0()
            .key_context("ViewSettings")
            .child(
                div()
                    .id("calendar-settings")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.unscheduled.settings)
                    .child(content),
            )
            .vertical_scrollbar(&self.unscheduled.settings)
            .into_any_element()
    }

    /// The spaces whose versions a business space can show.
    fn other_spaces(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.roles().text_muted;
        let with_versions = self.known.as_ref().map(|it| &it.with_versions);
        let shell = self.shell.upgrade();
        let spaces = shell.iter().flat_map(|it| it.read(cx).spaces().to_vec());
        let spaces: Vec<_> = spaces
            .filter(|it| {
                it.id != self.space && with_versions.is_some_and(|all| all.contains(&it.id))
            })
            .collect();
        let chosen = &self.view.spaces;
        let is_full = chosen.len() >= MOST_SPACES;
        let rows = spaces.iter().map(|space| {
            let (id, is_on) = (space.id.clone(), chosen.contains(&space.id));
            Checkbox::new(SharedString::from(format!("versions-of-{id}")))
                .label(space.name.clone())
                .checked(is_on)
                .disabled(is_full && !is_on)
                .on_change(cx.listener(move |this, on: &bool, _, cx| {
                    let (on, id) = (*on, id.clone());
                    this.change_view(
                        |view| {
                            view.spaces.retain(|it| *it != id);
                            if on && view.spaces.len() < MOST_SPACES {
                                view.spaces.push(id);
                            }
                        },
                        cx,
                    );
                }))
        });
        let rows: Vec<_> = rows.collect();
        let about = match (rows.is_empty(), is_full) {
            (true, _) => "No other space here has versions.",
            (_, true) => "You can show 5 spaces. Turn one off to choose another.",
            _ => "Choose up to 5 spaces.",
        };
        v_flex()
            .gap_2()
            .child(section("Software release dates", cx))
            .child(div().text_xs().text_color(muted).child(about))
            .children(rows)
            .into_any_element()
    }
}

fn note(text: &'static str, colour: gpui_kit::Hsla) -> AnyElement {
    div()
        .id("nothing-unscheduled")
        .role(Role::Status)
        .aria_label(text)
        .test_support()
        .px_4()
        .text_sm()
        .text_color(colour)
        .child(text)
        .into_any_element()
}

fn day_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}
