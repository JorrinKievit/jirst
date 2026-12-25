//! The panel "Filter": the fields that someone wants there, in their order.

use std::{rc::Rc, time::Instant};

use gpui_kit::{
    AnyElement, App, Context, CursorStyle, Div, Entity, EventEmitter, FocusHandle, FontWeight,
    IntoElement, Pixels, Render, Role, ScrollHandle, SharedString, Subscription, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        tooltip::Tooltip,
        v_flex,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::query::{Choice, FieldFilter, Test};
use serde::{Deserialize, Serialize};

use super::{Adding, FilterChanged, FilterField, Offers, add_button};
use crate::{
    board::{FASTEST, pull},
    theme::{ActiveRoles, left_behind, lifted_shadow, seen, unseen},
    ui::{chosen, name},
};

/// Which fields the panel has, and which of them also have a button in the bar. The same for every
/// screen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    pub fields: Vec<String>,
    pub pinned: Vec<String>,
}

/// The fields that Jira starts with.
impl Default for Setup {
    fn default() -> Setup {
        let fields = [
            "assignee",
            "issuetype",
            "status",
            "priority",
            "labels",
            "parent",
            "duedate",
        ];
        Setup {
            fields: fields.map(String::from).into(),
            pinned: Vec::new(),
        }
    }
}

impl Setup {
    /// Where it is kept.
    pub const SETTING: &str = "app.filter_panel";

    pub fn read(json: Option<String>) -> Setup {
        let setup = json.and_then(|json| serde_json::from_str(&json).ok());
        setup.unwrap_or_default()
    }

    /// Puts a field at the place of another one.
    fn move_to(&mut self, field: &str, to: &str) {
        let place = |id: &str| self.fields.iter().position(|it| it == id);
        if let (Some(from), Some(to)) = (place(field), place(to)) {
            let field = self.fields.remove(from);
            self.fields.insert(to, field);
        }
    }
}

pub enum PanelEvent {
    Changed(FieldFilter),
    /// The screen keeps it, and shows the pinned ones.
    Arranged(Setup),
    ClearAll,
    Close,
}

/// Filters that people use every day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quick {
    Mine,
    DueThisWeek,
    Done,
}

impl Quick {
    const ALL: [Quick; 3] = [Quick::Mine, Quick::DueThisWeek, Quick::Done];

    fn name(self) -> &'static str {
        match self {
            Quick::Mine => "Assigned to me",
            Quick::DueThisWeek => "Due this week",
            Quick::Done => "Done work items",
        }
    }

    fn filter(self, offers: &dyn Offers, cx: &App) -> FieldFilter {
        let one = |name: &str, id: String| {
            let (name, ids) = (name.into(), vec![id]);
            Test::Any(vec![Some(Choice { name, ids })])
        };
        let (field, test) = match self {
            Quick::Mine => ("assignee", one("Current user", offers.me(cx))),
            Quick::DueThisWeek => ("duedate", Test::ThisWeek),
            // Every site has this category under the same id.
            Quick::Done => ("statusCategory", one("Done", "3".into())),
        };
        let field = field.into();
        FieldFilter { field, test }
    }
}

/// Whether two tests find the same, whatever their choices are called.
fn is_same(one: &Test, other: &Test) -> bool {
    match (one, other) {
        (Test::Any(one), Test::Any(other)) => {
            let ids = |it: &Option<Choice>| it.as_ref().map(|it| it.ids.clone());
            one.iter().map(ids).eq(other.iter().map(ids))
        }
        (one, other) => one == other,
    }
}

/// A field in the hand.
struct InHand {
    id: String,
    place: usize,
}

/// What moves with the pointer.
struct Carried(SharedString);

impl Render for Carried {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        carried(self.0.clone(), cx)
    }
}

pub(crate) fn carried(name: SharedString, cx: &App) -> Div {
    div()
        .px_4()
        .py_1()
        .rounded(cx.theme().radius)
        .bg(cx.roles().raised)
        .shadow(lifted_shadow(cx))
        .text_sm()
        .text_color(cx.roles().text)
        .child(name)
}

struct Row {
    field: Entity<FilterField>,
    _changing: Subscription,
}

pub struct FilterPanel {
    offers: Rc<dyn Offers>,
    setup: Setup,
    /// What its filters are about, such as a board.
    screen: String,
    /// Fields that the bar of this screen has anyway, so pinning them changes nothing.
    always: Vec<String>,
    filters: Vec<FieldFilter>,
    /// Whether the screen filters on something, also when that isn't a field.
    is_filtered: bool,
    rows: Vec<Row>,
    /// The fields of the panel that this site has.
    known: Vec<String>,
    adding: Option<Adding>,
    scroll: ScrollHandle,
    /// The focus of its first control.
    pub first: FocusHandle,
    /// The field in the hand.
    carried: Option<String>,
    /// When it last scrolled for a field that is held near its top or bottom.
    scrolled: Option<Instant>,
    is_scrolling: bool,
    _keys: Subscription,
}

impl EventEmitter<PanelEvent> for FilterPanel {}

impl FilterPanel {
    pub fn new(offers: Rc<dyn Offers>, setup: Setup, cx: &mut Context<Self>) -> FilterPanel {
        let panel = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let is_carrying = |panel: &FilterPanel| panel.carried.is_some();
            if event.keystroke.key == "escape"
                && cx.has_active_drag()
                && panel.upgrade().is_some_and(|it| is_carrying(it.read(cx)))
            {
                cx.stop_propagation();
                cx.stop_active_drag(window);
                let _ = panel.update(cx, |_, cx| cx.notify());
            }
        });
        FilterPanel {
            offers,
            setup,
            screen: String::new(),
            always: Vec::new(),
            filters: Vec::new(),
            is_filtered: false,
            rows: Vec::new(),
            known: Vec::new(),
            adding: None,
            scroll: ScrollHandle::new(),
            first: cx.focus_handle(),
            carried: None,
            scrolled: None,
            is_scrolling: false,
            _keys: keys,
        }
    }

    /// Goes along to another board. What was half done there doesn't count here.
    pub fn go_to(&mut self, screen: &str, always: Vec<String>) {
        if self.screen != screen {
            self.screen = screen.into();
            self.rows.clear();
        }
        self.always = always;
    }

    /// Follows the filters of the screen. A filter on another field than those of the panel shows
    /// below them.
    pub fn show(
        &mut self,
        filters: Vec<FieldFilter>,
        is_filtered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.filters = filters;
        self.is_filtered = is_filtered;
        self.arrange(window, cx);
    }

    fn test(&self, field: &str) -> Option<Test> {
        let mut all = self.filters.iter();
        all.find(|it| it.field == field).map(|it| it.test.clone())
    }

    fn ids(&self) -> Vec<String> {
        let mut ids = self.known.clone();
        for filter in &self.filters {
            if !ids.contains(&filter.field) {
                ids.push(filter.field.clone());
            }
        }
        ids
    }

    /// Makes the rows again. What someone typed in one stays.
    fn arrange(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.offers.fields(cx);
        self.known = self.setup.fields.clone();
        self.known.retain(|id| all.iter().any(|it| it.id == *id));
        let mut old = std::mem::take(&mut self.rows);
        for id in self.ids() {
            let test = self.test(&id);
            let known = old.iter().position(|row| row.field.read(cx).id() == id);
            if let Some(at) = known {
                let row = old.remove(at);
                row.field
                    .update(cx, |field, cx| field.set_test(test, window, cx));
                self.rows.push(row);
                continue;
            }
            let (offers, about) = (self.offers.clone(), self.offers.field(&id, cx));
            let field = cx.new(|cx| FilterField::new(offers, about, test, true, window, cx));
            let changing = cx.subscribe(&field, |_, _, FilterChanged(filter), cx| {
                cx.emit(PanelEvent::Changed(filter.clone()));
            });
            self.rows.push(Row {
                field,
                _changing: changing,
            });
        }
        cx.notify();
    }

    fn set_up(&mut self, setup: Setup, window: &mut Window, cx: &mut Context<Self>) {
        self.setup = setup.clone();
        cx.emit(PanelEvent::Arranged(setup));
        self.arrange(window, cx);
    }

    fn open_adding(&mut self, is_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.ids();
        self.adding =
            is_open.then(|| Adding::new(self.offers.clone().as_ref(), &ids, Self::add, window, cx));
        cx.notify();
    }

    fn add(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.adding = None;
        let mut setup = self.setup.clone();
        setup.fields.push(id.clone());
        self.set_up(setup, window, cx);
        // Those that are only here for their filter are below it.
        let mut rows = self.rows.iter();
        if let Some(at) = rows.position(|row| row.field.read(cx).id() == id) {
            // The quick filters come first.
            self.scroll.scroll_to_item(at + 1);
            self.focus_row(at, window, cx);
        }
    }

    fn focus_row(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.rows.get(at) {
            Some(row) => row
                .field
                .update(cx, |field, cx| field.focus_first(window, cx)),
            None => self.first.focus(window, cx),
        }
    }

    /// Someone closes it. Gives what still waited until they stopped typing.
    pub fn end(&mut self, cx: &mut Context<Self>) -> Vec<FieldFilter> {
        let all = self.rows.iter();
        all.filter_map(|row| row.field.update(cx, |field, cx| field.end(cx)))
            .collect()
    }

    /// Its filter goes too, because nobody would see it any more.
    fn remove(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut rows = self.rows.iter();
        let at = rows.position(|row| row.field.read(cx).id() == id);
        let mut setup = self.setup.clone();
        setup.fields.retain(|it| it != id);
        setup.pinned.retain(|it| it != id);
        self.filters.retain(|it| it.field != id);
        self.set_up(setup, window, cx);
        cx.emit(PanelEvent::Changed(FieldFilter {
            field: id.into(),
            test: Test::Any(Vec::new()),
        }));
        // The row had the keyboard, so the next one gets it. After the menu, which gives it back.
        if window.last_input_was_keyboard() {
            let at = at.unwrap_or_default();
            cx.defer_in(window, move |this, window, cx| {
                this.focus_row(at.min(this.rows.len().saturating_sub(1)), window, cx);
            });
        }
    }

    fn pin(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut setup = self.setup.clone();
        match setup.pinned.iter().position(|it| it == id) {
            Some(at) => drop(setup.pinned.remove(at)),
            None => setup.pinned.push(id.into()),
        }
        // One that is only here for its filter would go with it.
        if !setup.fields.iter().any(|it| it == id) {
            setup.fields.push(id.into());
        }
        self.set_up(setup, window, cx);
    }

    fn move_to(&mut self, id: &str, to: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut setup = self.setup.clone();
        setup.move_to(id, to);
        self.set_up(setup, window, cx);
    }

    fn quick(&self, cx: &mut Context<Self>) -> AnyElement {
        let buttons = Quick::ALL.map(|quick| {
            let filter = quick.filter(self.offers.as_ref(), cx);
            let now = self.test(&filter.field);
            let is_on = now.is_some_and(|now| is_same(&now, &filter.test));
            let button = Button::new(quick.name());
            chosen(button, is_on, cx)
                .small()
                .toggled(is_on)
                .label(quick.name())
                .when(is_on, |it| it.bg(cx.roles().selected))
                .when(quick == Quick::ALL[0], |it| it.track_focus(&self.first))
                .on_click(cx.listener(move |_, _, _, cx| {
                    let mut filter = filter.clone();
                    if is_on {
                        filter.test = Test::Any(Vec::new());
                    }
                    cx.emit(PanelEvent::Changed(filter));
                }))
        });
        h_flex()
            .flex_wrap()
            .gap_1()
            .children(buttons)
            .into_any_element()
    }

    fn menu(&self, id: &str, title: &str, cx: &mut Context<Self>) -> AnyElement {
        // Those that this site doesn't have keep their place, and nobody sees them.
        let shown = &self.known;
        let at = shown.iter().position(|it| *it == id);
        let next_to = |by: isize| {
            let to = at?.checked_add_signed(by)?;
            shown.get(to).cloned()
        };
        let (above, below) = (next_to(-1), next_to(1));
        let is_pinned = self.setup.pinned.iter().any(|it| it == id);
        let is_always = self.always.iter().any(|it| it == id);
        let (panel, id) = (cx.weak_entity(), id.to_string());
        type Act = fn(&mut FilterPanel, &str, &str, &mut Window, &mut Context<FilterPanel>);
        Button::new(SharedString::from(format!("arrange-{id}")))
            .ghost()
            .xsmall()
            .icon(Icon::new(IconName::Ellipsis).text_color(cx.roles().text_muted))
            .tooltip("More actions")
            .accessibility_label(format!("More actions for {title}"))
            .dropdown_menu(move |menu, _, _| {
                let item = |name: &'static str, to: Option<String>, act: Act| {
                    let (panel, id) = (panel.clone(), id.clone());
                    let is_off = to.is_none();
                    let to = to.unwrap_or_default();
                    let item = PopupMenuItem::new(name).disabled(is_off);
                    item.on_click(move |_, window, cx| {
                        let _ = panel.update(cx, |panel, cx| act(panel, &id, &to, window, cx));
                    })
                };
                let here = Some(String::new());
                let pin: Act = |panel, id, _, window, cx| panel.pin(id, window, cx);
                let pin = match (is_always, is_pinned) {
                    (true, _) => item("Always in the bar", None, pin),
                    (_, true) => item("Remove from the bar", here.clone(), pin),
                    _ => item("Pin to the bar", here.clone(), pin),
                };
                menu.item(item("Move up", above.clone(), FilterPanel::move_to))
                    .item(item("Move down", below.clone(), FilterPanel::move_to))
                    .item(pin)
                    .separator()
                    .item(item("Remove field", here, |panel, id, _, window, cx| {
                        panel.remove(id, window, cx);
                    }))
            })
            .into_any_element()
    }

    /// Scrolls while a field is held near the top or bottom, like the board does.
    fn scroll_at_edges(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (at, view) = (window.mouse_position(), self.scroll.bounds());
        let pull = match view.contains(&at) {
            true => pull(at.y, view.top(), view.bottom()),
            false => 0.,
        };
        let (was, most) = (self.scroll.offset(), self.scroll.max_offset().y);
        let to = move |by: Pixels| (was.y - by).clamp(-most, px(0.));
        if to(px(pull)) == was.y {
            self.scrolled = None;
            return;
        }
        // The pointer can move several times in a frame.
        if std::mem::replace(&mut self.is_scrolling, true) {
            return;
        }
        cx.on_next_frame(window, move |this, _, cx| {
            this.is_scrolling = false;
            let now = Instant::now();
            let since = this.scrolled.replace(now);
            let since = since.map_or(0.016, |before| (now - before).as_secs_f32());
            // After a hiccup it doesn't jump.
            let step = px(pull * FASTEST * since.clamp(0.004, 0.032));
            this.scroll.set_offset(point(was.x, to(step)));
            cx.notify();
        });
    }

    fn row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let field = row.field.read(cx);
        let (id, title) = (field.id().to_string(), field.name().to_string());
        // One that is only here for its filter has no place of its own yet.
        let place = self.setup.fields.iter().position(|it| *it == id);
        let is_pinned = self.setup.pinned.contains(&id);
        let is_carried = cx.has_active_drag() && self.carried.as_ref() == Some(&id);
        let grip = place.map(|place| {
            let (panel, id) = (cx.weak_entity(), id.clone());
            let carried = SharedString::from(title.clone());
            div()
                .id(SharedString::from(format!("grip-{id}")))
                .test_support()
                .absolute()
                .left(px(3.))
                .top_0()
                .h_5()
                .w(px(12.))
                .flex()
                .items_center()
                .cursor_grab()
                .map(unseen)
                .group_hover("filter", seen)
                .child(
                    Icon::new(IconName::GripVertical)
                        .xsmall()
                        .text_color(roles.text_muted),
                )
                .on_drag(
                    InHand {
                        id: id.clone(),
                        place,
                    },
                    move |_, _, _, cx| {
                        let _ = panel.update(cx, |panel, cx| {
                            panel.carried = Some(id.clone());
                            cx.notify();
                        });
                        cx.new(|_| Carried(carried.clone()))
                    },
                )
        });
        let pin = is_pinned.then(|| {
            div()
                .id("pinned")
                .role(Role::Image)
                .aria_label("In the bar")
                .tooltip(|window, cx| Tooltip::new("In the bar").build(window, cx))
                .child(
                    Icon::new(IconName::Pin)
                        .size_3()
                        .text_color(roles.text_muted),
                )
        });
        let head = h_flex()
            .h_5()
            .gap_1()
            .child(
                div()
                    .min_w_0()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(roles.text_muted)
                    .child(name("title", title.clone())),
            )
            .children(pin)
            .child(div().flex_1())
            .child(self.menu(&id, &title, cx));
        let (line, hidden) = (roles.accent_text, roles.raised);
        let content = v_flex()
            .id(SharedString::from(format!("row-{id}")))
            .test_support()
            .group("filter")
            .relative()
            .px_4()
            .py_2()
            .gap_1()
            // As thick as the line that shows the place, so nothing moves.
            .border_t_2()
            .border_b_2()
            .border_color(hidden)
            .when(is_carried, left_behind)
            .children(grip)
            .child(head)
            .child(row.field.clone());
        let content = match place {
            None => content,
            Some(place) => content
                .drag_over::<InHand>(move |row, held, _, _| {
                    let row = row.border_color(line);
                    match held.place.cmp(&place) {
                        std::cmp::Ordering::Less => row.border_t_0(),
                        std::cmp::Ordering::Greater => row.border_b_0(),
                        std::cmp::Ordering::Equal => row.border_color(hidden),
                    }
                })
                .on_drop(cx.listener(move |this, held: &InHand, window, cx| {
                    this.carried = None;
                    this.move_to(&held.id, &id, window, cx);
                })),
        };
        content.into_any_element()
    }
}

impl Render for FilterPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.carried = None;
        } else if self.carried.is_some() {
            if cx.active_drag_cursor_style() != Some(CursorStyle::ClosedHand) {
                cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
            }
            self.scroll_at_edges(window, cx);
        }
        let roles = cx.roles();
        let clear = self.is_filtered.then(|| {
            Button::new("clear-all")
                .link()
                .small()
                .label("Clear all")
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.emit(PanelEvent::ClearAll);
                    // The button goes, and the keyboard would start again at the top of the window.
                    if window.last_input_was_keyboard() {
                        this.first.focus(window, cx);
                    }
                }))
        });
        let close = Button::new("close-filters")
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip("Close")
            .accessibility_label("Close filters")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::Close)));
        let title = h_flex()
            .flex_shrink_0()
            .px_4()
            .pt_4()
            .pb_2()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Filter"))
            .child(div().flex_1())
            .children(clear)
            .child(close);
        let rows = std::mem::take(&mut self.rows);
        let lines: Vec<_> = rows.iter().map(|row| self.row(row, cx)).collect();
        self.rows = rows;
        let add = Button::new("add")
            .ghost()
            .small()
            .icon(IconName::Plus)
            .label("Add field");
        let add = add_button(add, self.adding.as_ref(), Self::open_adding, cx);
        let quick = div().px_4().pt_1().pb_2().child(self.quick(cx));
        // Always in view, however many fields there are.
        let foot = h_flex()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(roles.line)
            .child(add);
        let list = div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .id("filters-list")
                    .size_full()
                    .pb_4()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    // Each a child of its own, so that it can scroll to one.
                    .child(quick)
                    .children(lines)
                    .test_support(),
            )
            .vertical_scrollbar(&self.scroll);
        v_flex()
            .id("filter-panel")
            // Escape closes it from a field too.
            .key_context("ViewSettings")
            .w(px(320.))
            .flex_shrink_0()
            .h_full()
            .bg(roles.raised)
            .border_l_1()
            .border_t_1()
            .border_color(roles.line)
            .child(title)
            .child(list)
            .child(foot)
            .test_support()
    }
}
