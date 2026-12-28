//! Filters on any field. [`FilterBar`] is a row of buttons, for the fields that people use most,
//! and [`FilterPanel`] has room for all of them.

mod field;
mod panel;
pub mod sample;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use chrono::Weekday;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    SharedString, Subscription, Window,
    assets::IconName,
    component::{
        button::{Button, ButtonVariants},
        h_flex,
        list::{List, ListEvent, ListState},
        popover::Popover,
        switch::Switch,
        v_flex,
    },
    prelude::*,
    px,
};
use jirst_core::query::{FieldFilter, FilterOn, Found, Test};
use serde_json::Value;

use crate::{
    fields::{
        DateStyle,
        choice::{Look, Offer, Pick, Picks, Source},
    },
    theme::ActiveRoles,
    ui::{Hint, chosen},
};
pub use field::{FilterField, summary};
pub(crate) use panel::carried;
pub use panel::{FilterPanel, PanelEvent, Setup};

/// What a screen knows about the work items that it filters.
pub trait Offers {
    /// Every field to filter on, by name.
    fn fields(&self, cx: &App) -> Vec<FilterOn>;
    fn field(&self, id: &str, cx: &App) -> FilterOn;
    /// What there is to choose from in a field.
    fn options(&self, field: &str, test: Option<&Test>, cx: &App) -> Vec<Found>;
    /// Whether it is known how often this choice is used.
    fn has_count(&self, _field: &str, _id: &str) -> bool {
        true
    }
    /// What is in front of a choice, by its first id.
    fn look(&self, field: &str, id: &str, cx: &App) -> Look;
    /// What a list that folds says while nothing is chosen.
    fn nothing(&self) -> &'static str {
        "Any"
    }
    /// What that list says while something is.
    fn words(&self, test: &Test, field: &str) -> String {
        summary(test, field, self.dates())
    }
    /// The account id of the person who is signed in.
    fn me(&self, cx: &App) -> String;
    /// The first day of the week, as Jira has it.
    fn week_start(&self, cx: &App) -> Weekday;
    /// A panel next to the work items that is about this field: what to call it, and whether it
    /// shows.
    fn side(&self, _field: &str, _cx: &App) -> Option<(&'static str, bool)> {
        None
    }
    fn toggle_side(&self, _field: &str, _window: &mut Window, _cx: &mut App) {}
    fn dates(&self) -> DateStyle {
        DateStyle::of_system()
    }
}

/// The line below the list of a filter that shows or hides that panel.
pub fn side_switch(
    (label, is_on): (&'static str, bool),
    field: &str,
    offers: Rc<dyn Offers>,
    cx: &App,
) -> AnyElement {
    let field = field.to_string();
    let switch = Switch::new("side")
        .label(label)
        .checked(is_on)
        .on_change(move |_, window, cx| offers.toggle_side(&field, window, cx));
    // It is no option of the filter.
    let line = h_flex().px_3().py_2().border_t_1();
    line.border_color(cx.roles().line)
        .child(switch)
        .into_any_element()
}

/// What a field has to be from now on. An empty test takes the filter away.
pub struct FilterChanged(pub FieldFilter);

/// What a list calls an empty field.
pub fn empty_name(field: &str) -> &'static str {
    match field {
        "assignee" => "Unassigned",
        "parent" => "No parent",
        "labels" => "No label",
        jirst_core::plan::TEAM => "No team",
        crate::wiki::manage::STATUS => "No status",
        crate::wiki::manage::OWNER => "No owner",
        _ => "Empty",
    }
}

/// The list behind "Add field" and "More".
pub(crate) struct Adding {
    pub list: Entity<ListState<Picks>>,
    _choosing: Subscription,
}

impl Adding {
    /// Lists all fields to filter on but these. `add` gets the id of the one that someone chooses.
    pub fn new<V: 'static>(
        offers: &dyn Offers,
        without: &[String],
        add: fn(&mut V, String, &mut Window, &mut Context<V>),
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Adding {
        let fields = offers.fields(cx).into_iter();
        let fields = fields.map(|it| (it.id, it.name)).collect();
        Adding::of(fields, without, add, window, cx)
    }

    /// The same for other fields, by their id and name.
    pub fn of<V: 'static>(
        mut fields: Vec<(String, String)>,
        without: &[String],
        add: fn(&mut V, String, &mut Window, &mut Context<V>),
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Adding {
        fields.retain(|(id, _)| !without.contains(id));
        fields.sort_by_cached_key(|(id, name)| (name.to_lowercase(), id.clone()));
        let fields = fields
            .into_iter()
            .map(|(id, name)| Pick::new(id, name, Value::Null));
        let offer = Offer {
            none: None,
            look: Look::Plain,
            several: false,
            known: fields.collect(),
            headings: &[],
            source: Source::Known,
            creates: false,
        };
        let picks = Picks::new(offer, Vec::new(), None, cx);
        let list = cx.new(|cx| ListState::new(picks, window, cx).searchable(true));
        list.focus_handle(cx).focus(window, cx);
        let choosing = cx.subscribe_in(&list, window, move |this, list, event, window, cx| {
            if let ListEvent::Confirm(_) = event {
                let chosen = &list.read(cx).delegate().chosen;
                if let Some(id) = chosen.first().map(|it| it.id.clone()) {
                    add(this, id, window, cx);
                }
            }
        });
        Adding {
            list,
            _choosing: choosing,
        }
    }
}

/// The button with that list.
pub(crate) fn add_button<V: 'static>(
    button: Button,
    adding: Option<&Adding>,
    open: fn(&mut V, bool, &mut Window, &mut Context<V>),
    cx: &mut Context<V>,
) -> AnyElement {
    let popover = Popover::new("add-field")
        .p_0()
        .open(adding.is_some())
        .on_open_change(cx.listener(move |this, is_open: &bool, window, cx| {
            open(this, *is_open, window, cx);
        }))
        .trigger(button);
    let Some(adding) = adding else {
        return popover.into_any_element();
    };
    let list = adding.list.clone();
    popover
        .track_focus(&adding.list.focus_handle(cx))
        .content(move |_, _, _| {
            List::new(&list)
                .search_placeholder("Search fields")
                .w(px(280.))
                .max_h(px(320.))
                .p_1()
        })
        .into_any_element()
}

struct OpenField {
    id: String,
    /// What its button said when it opened. Until it closes it says that, or the buttons after it
    /// would move with every choice.
    label: String,
    field: Entity<FilterField>,
    _changing: Subscription,
}

/// A button per field, such as "Status: 2". Its screen has the filters and gives them to
/// [`FilterBar::show`].
pub struct FilterBar {
    offers: Rc<dyn Offers>,
    /// The fields that are always there.
    fixed: Vec<String>,
    /// Those that someone added here. They can be removed.
    added: Vec<String>,
    /// Whether there is a "More" button.
    adds: bool,
    filters: Vec<FieldFilter>,
    open: Option<OpenField>,
    adding: Option<Adding>,
    /// What gets the keyboard when a button goes. With "More" it is that one.
    rest: FocusHandle,
}

impl EventEmitter<FilterChanged> for FilterBar {}

impl FilterBar {
    pub fn new(offers: Rc<dyn Offers>, adds: bool, rest: FocusHandle) -> FilterBar {
        FilterBar {
            offers,
            fixed: Vec::new(),
            added: Vec::new(),
            adds,
            filters: Vec::new(),
            open: None,
            adding: None,
            rest,
        }
    }

    /// `fixed` are the fields that always have a button. Every filter has one too.
    pub fn show(
        &mut self,
        fixed: Vec<String>,
        filters: Vec<FieldFilter>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fixed = fixed;
        self.filters = filters;
        if let Some(open) = &self.open {
            let test = self.test(&open.id).cloned();
            open.field
                .update(cx, |field, cx| field.set_test(test, window, cx));
        }
        cx.notify();
    }

    /// Closes what is open, for when the screen shows something else. Gives what still waited until
    /// someone stopped typing.
    pub fn close(&mut self, cx: &mut Context<Self>) -> Option<FieldFilter> {
        self.adding = None;
        self.added.clear();
        cx.notify();
        let open = self.open.take()?;
        open.field.update(cx, |field, cx| field.end(cx))
    }

    fn test(&self, field: &str) -> Option<&Test> {
        let mut all = self.filters.iter();
        all.find(|it| it.field == field).map(|it| &it.test)
    }

    /// The fields with a button, in their order.
    fn shown(&self) -> Vec<String> {
        let mut all = self.fixed.clone();
        let filters = self.filters.iter().map(|it| &it.field);
        // One that is open stays until it closes, also when its filter is gone.
        let open = self.open.iter().map(|it| &it.id);
        for field in self.added.iter().chain(filters).chain(open) {
            if !all.contains(field) {
                all.push(field.clone());
            }
        }
        all
    }

    /// Says what still waited until someone stopped typing.
    fn end(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self.open.take()
            && let Some(filter) = open.field.update(cx, |field, cx| field.end(cx))
        {
            cx.emit(FilterChanged(filter));
        }
        cx.notify();
    }

    fn label(&self, id: &str, cx: &App) -> String {
        let name = self.offers.field(id, cx).name;
        match self.test(id) {
            Some(test) => format!("{name}: {}", summary(test, id, self.offers.dates())),
            None => name,
        }
    }

    fn open_field(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.end(cx);
        let label = self.label(id, cx);
        let (offers, about) = (self.offers.clone(), self.offers.field(id, cx));
        let test = self.test(id).cloned();
        let field = cx.new(|cx| FilterField::new(offers, about, test, false, window, cx));
        let changing = cx.subscribe(&field, |_, _, FilterChanged(filter), cx| {
            cx.emit(FilterChanged(filter.clone()));
        });
        field.update(cx, |field, cx| field.focus_first(window, cx));
        self.open = Some(OpenField {
            id: id.into(),
            label,
            field,
            _changing: changing,
        });
        cx.notify();
    }

    fn add(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.adding = None;
        if !self.shown().contains(&id) {
            self.added.push(id.clone());
        }
        self.open_field(&id, window, cx);
    }

    fn open_adding(&mut self, is_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown();
        self.adding = is_open
            .then(|| Adding::new(self.offers.clone().as_ref(), &shown, Self::add, window, cx));
        cx.notify();
    }

    fn remove(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open = None;
        self.added.retain(|it| it != id);
        cx.emit(FilterChanged(FieldFilter {
            field: id.into(),
            test: Test::Any(Vec::new()),
        }));
        // The button had the keyboard.
        if window.last_input_was_keyboard() {
            self.rest.focus(window, cx);
        }
        cx.notify();
    }

    fn button(&self, id: String, cx: &mut Context<Self>) -> AnyElement {
        let test = self.test(&id);
        let open = self.open.as_ref().filter(|it| it.id == id);
        let label = open.map_or_else(|| self.label(&id, cx), |open| open.label.clone());
        let button = chosen(
            Button::new(SharedString::from(format!("by-{id}"))),
            test.is_some(),
            cx,
        )
        .ghost()
        .max_w(px(240.))
        .accessibility_label(label.clone())
        .child(gpui_kit::div().min_w_0().truncate().child(label.clone()))
        .dropdown_caret(true)
        .hint(if label.len() > 24 { label } else { "".into() });
        let field_id = id.clone();
        let popover = Popover::new(SharedString::from(format!("filter-by-{id}")))
            .p_0()
            .open(open.is_some())
            .on_open_change(cx.listener(move |this, is_open: &bool, window, cx| {
                if *is_open {
                    this.open_field(&field_id, window, cx);
                } else {
                    // Another one can be open already.
                    if this.open.as_ref().is_some_and(|open| open.id == field_id) {
                        this.end(cx);
                    }
                }
            }))
            .trigger(button);
        let Some(open) = open else {
            return popover.into_any_element();
        };
        let can_remove = !self.fixed.contains(&id);
        let (field, bar) = (open.field.clone(), cx.weak_entity());
        let (offers, about) = (self.offers.clone(), id.clone());
        popover
            .track_focus(&open.field.focus_handle(cx))
            .content(move |_, _, cx| {
                let (bar, id) = (bar.clone(), id.clone());
                let side = offers.side(&about, cx);
                let side = side.map(|side| side_switch(side, &about, offers.clone(), cx));
                let remove = can_remove.then(|| {
                    let remove = Button::new("remove-field")
                        .ghost()
                        .icon(IconName::X)
                        .label("Remove field")
                        .on_click(move |_, window, cx| {
                            let _ = bar.update(cx, |bar, cx| bar.remove(&id, window, cx));
                        });
                    h_flex().px_2().pb_2().child(remove)
                });
                v_flex()
                    .w(px(296.))
                    .child(field.clone())
                    .children(side)
                    .children(remove)
            })
            .into_any_element()
    }
}

impl Render for FilterBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown().into_iter();
        let buttons: Vec<_> = shown.map(|id| self.button(id, cx)).collect();
        let more = self.adds.then(|| {
            let button = Button::new("more-fields")
                .ghost()
                .track_focus(&self.rest)
                .icon(IconName::Plus)
                .label("More");
            add_button(button, self.adding.as_ref(), Self::open_adding, cx)
        });
        h_flex()
            .min_w_0()
            .flex_wrap()
            .gap_1()
            .children(buttons)
            .children(more)
    }
}
