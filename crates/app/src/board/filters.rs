//! The bar above the columns, that narrows down which cards show.

use std::rc::Rc;

use chrono::Weekday;
use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, IntoElement, SharedString, Task, WeakEntity,
    Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        IndexPath, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::Input,
        list::{List, ListDelegate, ListItem, ListState},
        menu::{DropdownMenu, PopupMenuItem},
        popover::Popover,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    backlog::{ListKind, SidePanel},
    board::{BoardKind, BoardView, MOST_FIELDS, fields_to_show},
    facts::Named,
    jql::Names,
    model::RefKind,
    query::{FieldFilter, FilterOn, Found, Test},
};

use super::{Action, BoardArea, BoardEvent, Connection, card::work_type_of, flip, standup_label};
use crate::{
    fields::choice::Look,
    filter_bar::{FilterPanel, Offers, PanelEvent, Setup, side_switch},
    releases::{OFFLINE, work_items},
    theme::{ActiveRoles, ring},
    ui::{Hint, Priority, chosen, enter_bar, name, person, search_icon},
};

/// More people than this are in a list behind "+7".
const PEOPLE: usize = 6;
/// More custom filters than this are under "More filters".
const BUTTONS: usize = 5;
/// With less room than this, the buttons on the right have a line of their own that has to fit.
const SMALL: f32 = 760.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Assignee,
    Parent,
    Label,
    WorkType,
    Sprint,
    Custom,
    /// Not a filter: the fields that cards show.
    OnCards,
    /// The same for the rows of the backlog.
    OnRows,
}

impl Field {
    /// What the button says, and what the list says about nothing being filled in.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Field::Assignee => ("Assignee", "Unassigned"),
            Field::Parent => ("Parent", "No parent"),
            Field::Label => ("Label", "No label"),
            Field::WorkType => ("Work type", ""),
            Field::Sprint => ("Sprint", ""),
            Field::Custom => ("More filters", ""),
            Field::OnCards | Field::OnRows => ("Show fields", ""),
        }
    }
}

/// Something to filter on. `None` is for an empty field.
#[derive(Clone)]
struct Choice {
    id: Option<String>,
    name: SharedString,
}

fn is_chosen(view: &BoardView, field: Field, id: &Option<String>) -> bool {
    let filters = &view.filters;
    let number = || id.as_ref()?.parse::<u64>().ok();
    match field {
        Field::Assignee => filters.assignees.contains(id),
        Field::Parent => filters.parents.contains(id),
        Field::Label => filters.labels.contains(id),
        Field::WorkType => id
            .as_ref()
            .is_some_and(|id| filters.work_types.contains(id)),
        Field::Sprint => number().is_some_and(|id| filters.sprints.contains(&id)),
        Field::Custom => number().is_some_and(|id| filters.custom.contains(&id)),
        Field::OnCards => id.as_ref().is_some_and(|id| view.fields.contains(id)),
        Field::OnRows => {
            let id = id.as_ref();
            id.is_some_and(|id| view.backlog.fields.contains(id))
        }
    }
}

fn choose(view: &mut BoardView, field: Field, id: Option<String>) {
    let filters = &mut view.filters;
    let number = id.as_ref().and_then(|id| id.parse::<u64>().ok());
    match (field, id, number) {
        (Field::Assignee, id, _) => {
            // The panel can say "is not", and a field has one filter.
            filters.more.retain(|it| it.field != "assignee");
            flip(&mut filters.assignees, id);
        }
        (Field::Parent, id, _) => flip(&mut filters.parents, id),
        (Field::Label, id, _) => flip(&mut filters.labels, id),
        (Field::WorkType, Some(name), _) => flip(&mut filters.work_types, name),
        (Field::Sprint, _, Some(id)) => flip(&mut filters.sprints, id),
        (Field::Custom, _, Some(id)) => flip(&mut filters.custom, id),
        (Field::OnCards, Some(id), _)
            if view.fields.contains(&id) || view.fields.len() < MOST_FIELDS =>
        {
            flip(&mut view.fields, id);
        }
        (Field::OnRows, Some(id), _)
            if view.backlog.fields.contains(&id) || view.backlog.fields.len() < MOST_FIELDS =>
        {
            flip(&mut view.backlog.fields, id);
        }
        _ => {}
    }
}

/// The open list of one filter.
pub struct Menu {
    field: Field,
    list: Entity<ListState<Choices>>,
}

/// What is in that list. It stays the same while the list is open, so nothing moves under the
/// pointer.
struct Choices {
    area: WeakEntity<BoardArea>,
    field: Field,
    all: Rc<[Choice]>,
    /// The places in `all` of the ones that match the search.
    found: Vec<usize>,
    selected: Option<IndexPath>,
}

impl ListDelegate for Choices {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.found.len()
    }

    fn perform_search(
        &mut self,
        query: &str,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        let query = query.to_lowercase();
        let all = self.all.iter().enumerate();
        let found = all.filter(|(_, it)| it.name.to_lowercase().contains(&query));
        self.found = found.map(|(at, _)| at).collect();
        Task::ready(())
    }

    /// The keyboard skips these.
    fn is_item_disabled(&self, at: IndexPath, cx: &App) -> bool {
        let choice = self.found.get(at.row).map(|at| &self.all[*at]);
        choice.is_some_and(|it| self.is_full(cx) && !self.is_on(it, cx))
    }

    fn render_item(
        &mut self,
        at: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let choice = &self.all[*self.found.get(at.row)?];
        let is_on = self.is_on(choice, cx);
        let icon = match (self.field, &choice.id) {
            (Field::Assignee, None) => Some(person(None, cx)),
            (Field::Assignee, _) => {
                Some(person(Some(choice.name.clone()), cx).of(choice.id.clone()))
            }
            _ => None,
        };
        let line = h_flex()
            .w_full()
            .relative()
            .min_h_6()
            .children((self.selected == Some(at)).then(|| enter_bar(cx)))
            .min_w_0()
            .gap_2()
            .text_sm()
            .children(icon)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(name("name", choice.name.clone())),
            );
        let item = ListItem::new(at).h_8().px_2().confirmed(is_on);
        let item = item.disabled(self.is_item_disabled(at, cx));
        Some(item.check_icon(IconName::Check).child(line))
    }

    fn item_accessibility_label(&self, at: IndexPath, cx: &App) -> Option<SharedString> {
        let choice = &self.all[*self.found.get(at.row)?];
        Some(match self.is_on(choice, cx) {
            true => format!("{}, chosen", choice.name).into(),
            false => choice.name.clone(),
        })
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        let line = div().py_3().px_2().text_sm();
        line.text_color(cx.roles().text_muted)
            .child("Nothing found")
    }

    fn set_selected_index(
        &mut self,
        at: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = at;
    }

    fn confirm(&mut self, _: bool, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        let at = self.selected.and_then(|at| self.found.get(at.row));
        let Some(at) = at else { return };
        let (field, id) = (self.field, self.all[*at].id.clone());
        let _ = self.area.update(cx, |area, cx| {
            area.change_view(|view| choose(view, field, id), cx);
        });
    }
}

impl Choices {
    /// Whether nothing more can be chosen.
    fn is_full(&self, cx: &App) -> bool {
        let area = self.area.upgrade();
        let open = area.as_ref().and_then(|area| area.read(cx).open.as_ref());
        open.is_some_and(|it| match self.field {
            Field::OnCards => it.view.fields.len() >= MOST_FIELDS,
            Field::OnRows => it.view.backlog.fields.len() >= MOST_FIELDS,
            _ => false,
        })
    }

    fn is_on(&self, choice: &Choice, cx: &App) -> bool {
        let area = self.area.upgrade();
        area.is_some_and(|area| {
            let open = area.read(cx).open.as_ref();
            open.is_some_and(|open| is_chosen(&open.view, self.field, &choice.id))
        })
    }
}

/// The button that fills the window with a screen, or gives the rest back. What it does follows.
pub fn full_screen_button(is_full: bool) -> Button {
    let label = full_screen_label(is_full);
    let icon = match is_full {
        true => IconName::Minimize2,
        false => IconName::Maximize2,
    };
    Button::new("full-screen")
        .ghost()
        .icon(icon)
        .tooltip(label)
        .accessibility_label(label)
}

/// What the button or action does.
pub fn full_screen_label(is_full: bool) -> &'static str {
    match is_full {
        true => "Exit full screen",
        false => "Enter full screen",
    }
}

impl Offers for WeakEntity<BoardArea> {
    fn fields(&self, cx: &App) -> Vec<FilterOn> {
        let Some(area) = self.upgrade() else {
            return Vec::new();
        };
        let names = area.read(cx).names.as_deref();
        names.map_or(Vec::new(), Names::filter_fields)
    }

    fn field(&self, id: &str, cx: &App) -> FilterOn {
        let area = self.upgrade();
        let names = area.as_ref().and_then(|it| it.read(cx).names.as_deref());
        let mut on = names.map_or_else(
            || Names::default().filter_on(id),
            |names| names.filter_on(id),
        );
        // Jira calls the field "Fix versions", and its own filter "Version".
        if id == VERSION {
            on.name = "Version".into();
        }
        on
    }

    fn options(&self, field: &str, test: Option<&Test>, cx: &App) -> Vec<Found> {
        let area = self.upgrade();
        let found = area.as_ref().and_then(|area| {
            let area = area.read(cx);
            let open = area.open.as_ref()?;
            let (index, names) = (area.index.as_ref()?, area.names.as_ref()?);
            let settings = open.settings.as_ref()?;
            if let Some(page) = area.page() {
                return Some(page.options_for(field, test, settings, index, names));
            }
            Some(
                area.board()?
                    .options_for(field, test, settings, index, names),
            )
        });
        found.unwrap_or_default()
    }

    fn look(&self, field: &str, id: &str, cx: &App) -> Look {
        let area = self.upgrade();
        let look = area.as_ref().and_then(|area| {
            let names = area.read(cx).names.as_ref()?;
            match field {
                "issuetype" => Some(Look::WorkType(work_type_of(id, names))),
                "priority" => {
                    let level = names.priority_level(id)?;
                    Some(Look::Priority(*Priority::ALL.get(level)?))
                }
                _ => None,
            }
        });
        look.unwrap_or(Look::Plain)
    }

    fn week_start(&self, cx: &App) -> Weekday {
        let start = self.upgrade().and_then(|area| {
            let store = area.read(cx).copy.store.borrow();
            store.as_ref()?.week_start().ok()?
        });
        start.unwrap_or(Weekday::Mon)
    }

    fn side(&self, field: &str, cx: &App) -> Option<(&'static str, bool)> {
        self.upgrade()?.read(cx).side_switch(field)
    }

    fn toggle_side(&self, field: &str, window: &mut Window, cx: &mut App) {
        let side = side_of(field);
        let _ = self.update(cx, |area, cx| {
            if let Some(side) = side {
                area.toggle_side(side, window, cx);
            }
        });
    }

    fn me(&self, cx: &App) -> String {
        let area = self.upgrade();
        area.map_or(String::new(), |area| area.read(cx).account_id.clone())
    }
}

/// What the panel next to the backlog has about a field.
fn side_of(field: &str) -> Option<SidePanel> {
    match field {
        "parent" => Some(SidePanel::Epics),
        VERSION => Some(SidePanel::Versions),
        _ => None,
    }
}

/// The id of the field that Jira calls "Fix versions".
const VERSION: &str = "fixVersions";

/// The fields that this bar has a button for, when there is something to choose.
const OWN: [Field; 5] = [
    Field::Assignee,
    Field::Parent,
    Field::Label,
    Field::WorkType,
    Field::Sprint,
];

impl BoardArea {
    /// The id of the field that a button is about.
    fn field_of(&self, field: Field) -> Option<&str> {
        let settings = self.open.as_ref().and_then(|it| it.settings.as_ref());
        Some(match field {
            Field::Assignee => "assignee",
            Field::Parent => "parent",
            Field::Label => "labels",
            Field::WorkType => "issuetype",
            Field::Sprint if settings?.kind.has_sprints() => self.names.as_ref()?.sprint_field()?,
            _ => return None,
        })
    }

    /// What the list of a filter says about the panel next to the backlog, and whether that shows.
    fn side_switch(&self, field: &str) -> Option<(&'static str, bool)> {
        let side = side_of(field).filter(|_| self.page().is_some())?;
        let label = match side {
            SidePanel::Epics => "Show epics next to the backlog",
            SidePanel::Versions => "Show versions next to the backlog",
        };
        Some((label, self.side() == Some(side)))
    }

    fn own_fields(&self) -> Vec<String> {
        let all = OWN.into_iter().filter_map(|it| self.field_of(it));
        all.map(String::from).collect()
    }

    fn filter_setup(&self) -> Setup {
        let store = self.copy.store.borrow();
        let setup = store
            .as_ref()
            .and_then(|it| it.setting(Setup::SETTING).ok()?);
        Setup::read(setup)
    }

    pub(super) fn filter(&mut self, filter: FieldFilter, cx: &mut Context<Self>) {
        let Some((open, names)) = self.open.as_ref().zip(self.names.as_ref()) else {
            return;
        };
        let Some(settings) = &open.settings else {
            return;
        };
        let mut filters = open.view.filters.clone();
        filters.set(filter, settings, names);
        self.change_view(|view| view.filters = filters, cx);
    }

    /// Filters on what someone just typed in the panel, before it goes or shows another board.
    pub(super) fn end_filters(&mut self, cx: &mut Context<Self>) {
        let Some((panel, _)) = &self.filter_panel else {
            return;
        };
        for filter in panel.clone().update(cx, |panel, cx| panel.end(cx)) {
            self.filter(filter, cx);
        }
    }

    /// Opens or closes the panel with every field.
    pub fn toggle_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let by_key = window.last_input_was_keyboard();
        self.end_filters(cx);
        if self.filter_panel.take().is_some() {
            if by_key {
                self.opens_filters.focus(window, cx);
            }
        } else if self.options().is_some() {
            if self.panel.is_some() {
                self.toggle_panel(window, cx);
            }
            let (offers, setup) = (Rc::new(cx.weak_entity()), self.filter_setup());
            let panel = cx.new(|cx| FilterPanel::new(offers, setup, cx));
            let listening =
                cx.subscribe_in(&panel, window, |this, _, event, window, cx| match event {
                    PanelEvent::Changed(filter) => this.filter(filter.clone(), cx),
                    PanelEvent::Arranged(setup) => this.save_setup(setup, cx),
                    PanelEvent::ClearAll => this.act(Action::ClearFilters, cx),
                    PanelEvent::Close => this.toggle_filters(window, cx),
                });
            if by_key {
                panel.read(cx).first.clone().focus(window, cx);
            }
            self.filter_panel = Some((panel, listening));
        }
        self.followed = None;
        cx.notify();
    }

    fn save_setup(&mut self, setup: &Setup, cx: &mut Context<Self>) {
        let saved = serde_json::to_string(setup).ok().and_then(|json| {
            let mut store = self.copy.store.borrow_mut();
            Some(store.as_mut()?.set_setting(Setup::SETTING, &json))
        });
        if let Some(Err(error)) = saved {
            cx.emit(BoardEvent::Say(format!(
                "Jirst couldn't save the filter panel: {error}"
            )));
        }
        self.followed = None;
        cx.notify();
    }

    /// Has the panel and the bar follow the view, wherever a filter was changed.
    pub(super) fn follow_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_ref().filter(|_| self.options().is_some()) else {
            self.filter_panel = None;
            return;
        };
        let now = (open.id.clone(), open.view.filters.clone());
        if self.followed.as_ref() == Some(&now) {
            return;
        }
        let (Some(settings), Some(index), Some(names)) = (&open.settings, &self.index, &self.names)
        else {
            return;
        };
        let all = match self.page() {
            Some(page) => page.filtered(&now.1, settings, index, names),
            None => now.1.fields(settings, index, names),
        };
        let is_filtered = open.is_filtered();
        let more = now.1.more.clone();
        let (board, own) = (open.id.clone(), self.own_fields());
        let mut pinned = self.filter_setup().pinned;
        // Also when this one says something that the button of the bar itself can't.
        // What goes in a release is planned here, so this one is always at hand.
        if self.is_backlog && !pinned.iter().any(|id| id == VERSION) {
            pinned.insert(0, VERSION.into());
        }
        pinned.retain(|id| !own.contains(id));
        self.followed = Some(now);
        let panel = self.filter_panel.as_ref().map(|(panel, _)| panel.clone());
        let bar = self.more_filters.clone();
        // They ask this one what there is to choose, and it is busy now.
        window.defer(cx, move |window, cx| {
            if let Some(panel) = panel {
                panel.update(cx, |panel, cx| {
                    panel.go_to(&board, own);
                    panel.show(all, is_filtered, window, cx);
                });
            }
            bar.update(cx, |bar, cx| bar.show(pinned, more, window, cx));
        });
    }

    /// All there is to choose from.
    fn choices(&self, field: Field) -> Vec<Choice> {
        let Some((open, options)) = self.open.as_ref().zip(self.options()) else {
            return Vec::new();
        };
        let numbered = |id: u64, name: &str| Choice {
            id: Some(id.to_string()),
            name: name.to_string().into(),
        };
        let settings = open.settings.as_ref();
        let named = |all: &[Option<Named>]| -> Vec<Choice> {
            let all = all.iter().map(|one| Choice {
                id: one.as_ref().map(|one| one.id.to_string()),
                name: match one {
                    Some(one) => one.name.to_string().into(),
                    None => field.names().1.into(),
                },
            });
            all.collect()
        };
        match field {
            Field::Assignee => {
                let mut all = named(&options.assignees);
                // "Only mine" is what people look for most.
                all.sort_by_key(|it| it.id.as_deref() != Some(&*self.account_id));
                all
            }
            Field::Parent => named(&options.parents),
            Field::Label => named(&options.labels),
            Field::WorkType => {
                let all = options.work_types.iter().map(|it| Choice {
                    id: Some(it.name.to_string()),
                    name: it.name.to_string().into(),
                });
                all.collect()
            }
            Field::Sprint => {
                if let Some(page) = self.page() {
                    let all = page.lists.iter().filter_map(|list| match list.kind {
                        ListKind::Sprint(id) => Some(numbered(id, &list.name)),
                        _ => None,
                    });
                    return all.collect();
                }
                let all = settings.into_iter().flat_map(|it| it.active_sprints());
                all.map(|it| numbered(it.id, &it.name)).collect()
            }
            Field::OnCards | Field::OnRows => {
                let fields = match field {
                    Field::OnRows => &open.view.backlog.fields,
                    _ => &open.view.fields,
                };
                let known = self.index.as_ref().zip(self.names.as_ref());
                let Some((index, names)) = known else {
                    return Vec::new();
                };
                // Also the ones that a filter hides now.
                let cards = options.cards.iter().copied();
                let mut all = fields_to_show(cards, index, names);
                // One that no card has a value for any more can still be turned off.
                let gone = fields.iter();
                let gone = gone.filter(|id| !all.iter().any(|it| *it.id == ***id));
                let gone: Vec<Named> = gone
                    .map(|id| Named {
                        id: id.as_str().into(),
                        name: names.field_name(id).into(),
                    })
                    .collect();
                all.splice(0..0, gone);
                let all = all.into_iter().map(|it| Choice {
                    id: Some(it.id.to_string()),
                    name: it.name.to_string().into(),
                });
                all.collect()
            }
            Field::Custom => {
                let all = settings.into_iter().flat_map(|it| &it.custom_filters);
                all.map(|it| numbered(it.id, &it.name)).collect()
            }
        }
    }

    fn open_menu(&mut self, field: Field, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !open {
            // Another one can be open already.
            self.menu.take_if(|menu| menu.field == field);
            return cx.notify();
        }
        let mut all = self.choices(field);
        if field == Field::Custom {
            all.drain(..BUTTONS.min(all.len()));
        }
        let choices = Choices {
            area: cx.weak_entity(),
            field,
            found: (0..all.len()).collect(),
            all: all.into(),
            selected: None,
        };
        let list = cx.new(|cx| ListState::new(choices, window, cx).searchable(true));
        list.focus_handle(cx).focus(window, cx);
        self.menu = Some(Menu { field, list });
        cx.notify();
    }

    /// A button that opens the list of one filter.
    pub(super) fn menu(&self, field: Field, button: Button, cx: &mut Context<Self>) -> AnyElement {
        let menu = self.menu.as_ref().filter(|menu| menu.field == field);
        let id = SharedString::from(format!("filter-{field:?}"));
        let popover = Popover::new(id)
            .p_0()
            .open(menu.is_some())
            .on_open_change(cx.listener(move |this, open: &bool, window, cx| {
                this.open_menu(field, *open, window, cx);
            }))
            .trigger(button);
        let Some(menu) = menu else {
            return popover.into_any_element();
        };
        let list = menu.list.clone();
        let side = (field == Field::Parent).then(|| self.side_switch("parent"));
        let (side, area) = (side.flatten(), Rc::new(cx.weak_entity()));
        let popover = popover.track_focus(&menu.list.focus_handle(cx));
        popover
            .content(move |_, _, cx| {
                let list = List::new(&list)
                    .search_placeholder("Search")
                    .w(px(280.))
                    .max_h(px(320.))
                    .p_1();
                let side = side.map(|side| side_switch(side, "parent", area.clone(), cx));
                v_flex().child(list).children(side)
            })
            .into_any_element()
    }

    /// Such as "Label", or "Label: 2" when two are chosen.
    fn list_filter(&self, field: Field, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = &self.open.as_ref()?.view;
        let id = self.field_of(field);
        if view.filters.more.iter().any(|it| Some(&*it.field) == id) {
            // It says something that this list can't, and has a button of its own.
            return None;
        }
        let mut all = self.choices(field);
        if field == Field::Custom {
            all.drain(..BUTTONS.min(all.len()));
        }
        let count = all.iter().filter(|it| is_chosen(view, field, &it.id));
        let count = count.count();
        let is_useful = match field {
            Field::Parent | Field::Label => all.iter().any(|it| it.id.is_some()),
            Field::Custom => !all.is_empty(),
            _ => all.len() > 1,
        };
        if !is_useful && count == 0 {
            return None;
        }
        let name = field.names().0;
        let label = match count {
            0 => name.to_string(),
            count => format!("{name}: {count}"),
        };
        let id = SharedString::from(format!("{field:?}"));
        let button = chosen(Button::new(id), count > 0, cx)
            .ghost()
            .label(label)
            .dropdown_caret(true);
        Some(self.menu(field, button, cx))
    }

    /// A circle per person, and "+7" for the rest.
    fn people(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = &self.open.as_ref()?.view;
        let all = self.choices(Field::Assignee);
        let ring = ring(cx.roles().accent_text, 2.);
        let circle = |choice: &Choice, cx: &mut Context<Self>| {
            let id = choice.id.clone();
            let is_on = is_chosen(view, Field::Assignee, &id);
            let who = id.is_some().then(|| choice.name.clone());
            let key = id.clone().unwrap_or_default();
            Button::new(SharedString::from(format!("person-{key}")))
                .ghost()
                .size_7()
                .p_0()
                .rounded_full()
                .toggled(is_on)
                .accessibility_label(choice.name.clone())
                .tooltip(choice.name.clone())
                .child(
                    div()
                        .rounded_full()
                        .when(is_on, |it| it.shadow(vec![ring.clone()]))
                        .child(person(who, cx).of(id.clone())),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = id.clone();
                    this.change_view(|view| choose(view, Field::Assignee, id), cx);
                }))
        };
        let circles: Vec<_> = all.iter().take(PEOPLE).map(|it| circle(it, cx)).collect();
        let more = all.get(PEOPLE..).filter(|rest| !rest.is_empty());
        let more = more.map(|rest| {
            let is_on = rest
                .iter()
                .any(|it| is_chosen(view, Field::Assignee, &it.id));
            let button = chosen(Button::new("more-people"), is_on, cx)
                .ghost()
                .small()
                .rounded_full()
                .label(format!("+{}", rest.len()))
                .accessibility_label(format!("{} more people", rest.len()))
                .tooltip("More people");
            self.menu(Field::Assignee, button, cx)
        });
        let group = h_flex().gap_0p5().children(circles).children(more);
        Some(group.into_any_element())
    }

    fn custom_filters(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let view = &open.view;
        let queries = open.settings.iter().flat_map(|it| &it.custom_filters);
        let buttons = self.choices(Field::Custom).into_iter().zip(queries);
        let buttons = buttons.take(BUTTONS).map(|(Choice { id, name }, filter)| {
            let is_on = is_chosen(view, Field::Custom, &id);
            chosen(Button::new(("custom", filter.id)), is_on, cx)
                .ghost()
                .toggled(is_on)
                .max_w(px(240.))
                .accessibility_label(name.clone())
                .tooltip(format!("{name}\n{}", filter.jql))
                .child(div().min_w_0().truncate().line_height(px(20.)).child(name))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = id.clone();
                    this.change_view(|view| choose(view, Field::Custom, id), cx);
                }))
                .into_any_element()
        });
        buttons.collect()
    }

    pub(super) fn full_screen_button(&self, cx: &mut Context<Self>) -> Button {
        let is_full = self.is_full;
        full_screen_button(is_full)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(BoardEvent::FullScreen(!is_full))))
    }

    /// The board of a team-managed space goes only with that space.
    pub(crate) fn can_delete(&self) -> bool {
        let Some(open) = &self.open else {
            return false;
        };
        match &open.settings {
            Some(it) => matches!(it.kind, BoardKind::Kanban | BoardKind::Scrum),
            // Someone wants to lose a broken one too.
            None => open.failed.is_some() && !self.is_team,
        }
    }

    /// The menu "…", where Jira has these too.
    pub(super) fn more_actions(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let area = cx.weak_entity();
        let standup = self.has_standup();
        let can_delete = self.can_delete();
        let is_offline = self.connection != Connection::Fine;
        Button::new("more-actions")
            .ghost()
            .icon(IconName::Ellipsis)
            .accessibility_label("More actions")
            .hint("More actions")
            .dropdown_menu(move |menu, _, _| {
                let (area, to_delete) = (area.clone(), area.clone());
                let menu = menu.when_some(standup, |menu, is_on| {
                    let item = PopupMenuItem::new(standup_label(is_on));
                    menu.item(item.on_click(move |_, window, cx| {
                        let _ = area.update(cx, |area, cx| area.toggle_standup(window, cx));
                    }))
                });
                if !can_delete {
                    return menu;
                }
                let delete = PopupMenuItem::new("Delete board…").disabled(is_offline);
                menu.when(standup.is_some(), |menu| menu.separator())
                    .when(is_offline, |menu| menu.label(OFFLINE))
                    .item(delete.on_click(move |_, _, cx| {
                        let _ = to_delete.update(cx, |_, cx| cx.emit(BoardEvent::Delete));
                    }))
            })
    }

    /// Releases what is finished on a kanban board. What there is, it works out when it opens.
    fn release_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let settings = self.open.as_ref()?.settings.as_ref()?;
        if self.releases.is_none() || settings.kind.has_sprints() {
            return None;
        }
        let area = cx.weak_entity();
        let release = Button::new("release")
            .ghost()
            .label("Release")
            .dropdown_caret(true);
        let release = release.dropdown_menu(move |menu, _, cx| {
            let Some(this) = area.upgrade() else {
                return menu;
            };
            let this = this.read(cx);
            let is_offline = this.connection != Connection::Fine;
            let found = this.finished().unwrap_or_default();
            let item = |label: String, version: Option<String>| {
                let area = area.clone();
                PopupMenuItem::new(label).on_click(move |_, _, cx| {
                    let _ = area.update(cx, |_, cx| cx.emit(BoardEvent::Release(version.clone())));
                })
            };
            let named = |id: &str| {
                let store = this.copy.store.borrow();
                let all = store.as_ref()?.references(RefKind::Version).ok()?;
                all.into_iter().find(|it| it.id == id).map(|it| it.name)
            };
            let versions = found.versions.iter();
            let versions = versions
                .filter_map(|id| Some(item(format!("Release {}…", named(id)?), Some(id.clone()))))
                .map(|it| it.disabled(is_offline));
            let menu = menu.when(is_offline, |menu| menu.label(OFFLINE));
            let menu = versions.fold(menu, |menu, it| menu.item(it));
            let count = found.without.len();
            let label = match count {
                0 => "New version, for finished work without one".into(),
                count => format!("New version with {}…", work_items(count)),
            };
            let new = item(label, None).disabled(count == 0 || is_offline);
            menu.item(new)
        });
        Some(release.into_any_element())
    }

    pub(super) fn filter_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.open.as_ref()?;
        self.options()?;
        let search = Input::new(&self.search)
            .id("search-board")
            .aria_label("Search this board")
            .w(px(200.))
            .cleanable(true)
            .prefix(search_icon(cx));
        let fields = [Field::Parent, Field::Label, Field::WorkType, Field::Sprint];
        let lists: Vec<_> = fields
            .into_iter()
            .filter_map(|field| self.list_filter(field, cx))
            .collect();
        let custom = self.custom_filters(cx);
        // Without any cards it is in their place, and the panel has its own.
        let is_elsewhere = self.nothing().is_some() || self.filter_panel.is_some();
        let clear = open.is_filtered() && !is_elsewhere;
        let clear = clear.then(|| self.button(Action::ClearFilters, cx).link());
        // Always takes its room, or the first filter would move the board down.
        let clear = h_flex()
            .flex_shrink_0()
            .ml_auto()
            .w(px(96.))
            .h_8()
            .justify_end()
            .children(clear);
        let lanes = self.all_lanes_collapsed().filter(|_| !self.is_backlog);
        let lanes = lanes.map(|is_collapsed| {
            let (icon, label) = match is_collapsed {
                true => (IconName::ChevronsUpDown, "Expand all swimlanes"),
                false => (IconName::ChevronsDownUp, "Collapse all swimlanes"),
            };
            Button::new("all-lanes")
                .ghost()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.collapse_all_lanes(!is_collapsed, cx);
                }))
        });
        let has_panel = self.panel.is_some();
        // Before the first frame nobody knows.
        let room = self.groups.room.get();
        let is_small = room > px(0.) && room < px(SMALL);
        let has_filters = self.filter_panel.is_some();
        let panel = chosen(Button::new("show-filters"), has_filters, cx)
            .ghost()
            .track_focus(&self.opens_filters)
            .toggled(has_filters)
            .icon(IconName::Funnel)
            .label("Filter")
            .tooltip("Filter on any field")
            .on_click(cx.listener(|this, _, window, cx| this.toggle_filters(window, cx)));
        let settings = chosen(Button::new("view-settings"), has_panel, cx)
            .ghost()
            .track_focus(&self.opens_panel)
            .toggled(has_panel)
            .icon(IconName::SlidersHorizontal)
            .accessibility_label("View settings")
            .map(|button| match is_small {
                true => button.tooltip("View settings"),
                false => button.label("View settings"),
            })
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(window, cx)));
        let has_insights = self.has_insights;
        let insights = self.can_have_insights().then(|| {
            chosen(Button::new("insights-button"), has_insights, cx)
                .ghost()
                .toggled(has_insights)
                .icon(IconName::Lightbulb)
                .tooltip("Insights")
                .accessibility_label("Insights")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(BoardEvent::Insights)))
        });
        // Only a board has a stand-up.
        let more = (!self.is_backlog && (self.has_standup().is_some() || self.can_delete()))
            .then(|| self.more_actions(cx));
        let full_screen = self.full_screen_button(cx);
        // With the filters it can get an empty line to itself, so only where the buttons need the room.
        let (in_filters, in_buttons) = match is_small {
            true => (Some(clear), None),
            false => (None, Some(clear)),
        };
        // Next to a panel or in a small window, the buttons get a line of their own.
        let filters = h_flex()
            .flex_grow(1.)
            .flex_basis(px(400.))
            .min_w_0()
            .flex_wrap()
            .gap_1()
            .child(search)
            .child(h_flex().mx_2().children(self.people(cx)))
            .children(lists)
            .children(custom)
            .children(self.list_filter(Field::Custom, cx))
            // Last, because their names grow. The panel has them too.
            .when(!has_filters, |bar| bar.child(self.more_filters.clone()))
            .children(in_filters);
        let bar = h_flex()
            .id("filters")
            .flex_shrink_0()
            .items_start()
            .flex_wrap()
            .px_4()
            .pb_2()
            .gap_1()
            .child(filters)
            .child(
                h_flex()
                    .id("board-buttons")
                    .ml_auto()
                    .flex_wrap()
                    .justify_end()
                    .max_w_full()
                    .gap_1()
                    .children(in_buttons)
                    .children(self.group_button(cx))
                    .children(lanes)
                    .child(panel)
                    .children(self.release_button(cx))
                    .child(settings)
                    .children(insights)
                    .child(full_screen)
                    .children(more)
                    .test_support(),
            )
            .test_support();
        Some(bar.into_any_element())
    }
}
