//! The panel in which someone chooses how a board looks to them.

use std::{mem, sync::Arc};

use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, Role,
    ScrollHandle, SharedString, Subscription, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    ask::Questions,
    board::{
        Backlog, BoardKind, BoardView, CardColour, CardField, ColourBy, ColourQuery, Colours,
        HideDone, MOST_FIELDS, NamedQuery, Note, Subtasks, Swimlanes,
    },
    jql::{Names, Query, parse},
    query::{Asked, PersonIn, people, suggest},
};

use super::{BoardArea, filters::Field, flip, lanes::key};
use crate::{
    filter_bar::{Adding, add_button},
    jql_editor::{JqlEditor, JqlEvent, Knows, help},
    settings::group,
    theme::ActiveRoles,
    ui::{chosen, colour_button, colour_square, section},
};

const GROUP_BY: &str = "group-by";
pub const GROUPS: &[(&str, Swimlanes)] = &[
    ("None", Swimlanes::None),
    ("Assignee", Swimlanes::Assignee),
    ("Epic", Swimlanes::Epic),
    ("Sub-task", Swimlanes::Stories),
    ("Priority", Swimlanes::Priority),
    ("Queries", Swimlanes::Queries),
    ("Space", Swimlanes::Space),
    ("Another field…", Swimlanes::Field),
];
const UNASSIGNED: &[(&str, bool)] = &[("Above the people", true), ("Below the people", false)];
/// What a card shows until someone hides it. As on the rows of the backlog.
const ALWAYS_THERE: [(&str, &str, CardField); 5] = [
    ("show-type", "Work type", CardField::WorkType),
    ("show-key", "Key", CardField::Key),
    ("show-parent", "Parent", CardField::Parent),
    ("show-priority", "Priority", CardField::Priority),
    ("show-assignee", "Assignee", CardField::Assignee),
];
const HIDE: &[(&str, HideDone)] = &[
    ("1 day", HideDone::After(1)),
    ("7 days", HideDone::After(7)),
    ("14 days", HideDone::After(14)),
    ("28 days", HideDone::After(28)),
    ("60 days", HideDone::After(60)),
    ("Never", HideDone::Never),
];
const SUBTASKS: &[(&str, Subtasks)] = &[
    ("In their parent", Subtasks::InParent),
    ("As cards", Subtasks::AsCards),
];
const COLOURS: &[(&str, ColourBy)] = &[
    ("None", ColourBy::Off),
    ("Work type", ColourBy::WorkType),
    ("Priority", ColourBy::Priority),
    ("Assignee", ColourBy::Assignee),
    ("Queries", ColourBy::Queries),
];

/// Which list of queries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Queries {
    Lanes,
    Colours,
}

/// The panel, with the queries of one board as someone types them.
pub struct Panel {
    /// The id of that board.
    board: String,
    lanes: Vec<Row>,
    colours: Vec<Row>,
    scroll: ScrollHandle,
    /// The focus of its first control.
    pub(super) first: FocusHandle,
}

/// How much higher the panel gets with one more query.
const ROW: f32 = 82.;

/// A query to type in. The view has the last one without mistakes, at the same place.
struct Row {
    /// Of a swimlane.
    name: Option<Entity<InputState>>,
    jql: Entity<JqlEditor>,
    _typing: Vec<Subscription>,
}

impl Knows for WeakEntity<BoardArea> {
    fn suggest(&self, jql: &str, caret: usize, cx: &App) -> Option<Asked> {
        let area = self.upgrade()?;
        let area = area.read(cx);
        let (names, index) = (area.names.as_ref()?, area.index.as_ref()?);
        Some(suggest(jql, caret, &area.words, names, index))
    }

    fn people(&self, jql: &str, cx: &App) -> Vec<PersonIn> {
        let Some(area) = self.upgrade() else {
            return Vec::new();
        };
        let area = area.read(cx);
        let known = area.names.as_ref().zip(area.index.as_ref());
        known.map_or(Vec::new(), |(names, index)| people(jql, names, index))
    }

    fn can_answer(&self, query: &Query, cx: &App) -> bool {
        let Some(area) = self.upgrade() else {
            return true;
        };
        let area = area.read(cx);
        let known = area.names.as_ref().zip(area.index.as_ref());
        known.is_none_or(|(names, index)| query.bind(names, index, (area.clock)()).is_ok())
    }

    fn questions(&self, cx: &App) -> Option<Arc<dyn Questions>> {
        self.upgrade()?.read(cx).questions.clone()
    }
}

impl Panel {
    fn rows(&mut self, list: Queries) -> &mut Vec<Row> {
        match list {
            Queries::Lanes => &mut self.lanes,
            Queries::Colours => &mut self.colours,
        }
    }
}

/// Changes a query of the view, if it's still there.
fn set_jql(view: &mut BoardView, list: Queries, at: usize, jql: String) {
    let old = match list {
        Queries::Lanes => view.queries.get_mut(at).map(|it| &mut it.jql),
        Queries::Colours => view.colours.queries.get_mut(at).map(|it| &mut it.jql),
    };
    let Some(old) = old else { return };
    let old = mem::replace(old, jql.clone());
    // Its lane stays collapsed. An empty query has none, and its key is that of the rest.
    if list == Queries::Lanes && !old.is_empty() && !jql.is_empty() {
        let (old, new) = [old, jql].map(|jql| key(Swimlanes::Queries, &jql)).into();
        let mut lanes = view.collapsed_lanes.iter_mut();
        if let Some(lane) = lanes.find(|lane| **lane == old) {
            *lane = new;
        }
    }
}

/// The choices, with a check at the one that is on now.
fn choices<T: Copy + PartialEq + 'static>(
    menu: PopupMenu,
    area: &WeakEntity<BoardArea>,
    now: T,
    all: &'static [(&'static str, T)],
    choose: fn(&mut BoardArea, T, &mut Window, &mut Context<BoardArea>),
) -> PopupMenu {
    all.iter().fold(menu, |menu, (text, value)| {
        let (area, value) = (area.clone(), *value);
        let item = PopupMenuItem::new(*text).checked(value == now);
        menu.item(item.on_click(move |_, window, cx| {
            let _ = area.update(cx, |area, cx| choose(area, value, window, cx));
        }))
    })
}

fn swap_or_remove<T>(list: &mut Vec<T>, at: usize, to: Option<usize>) {
    match to {
        Some(to) if to < list.len() && at < list.len() => list.swap(at, to),
        None if at < list.len() => drop(list.remove(at)),
        _ => {}
    }
}

impl BoardArea {
    pub(super) fn toggle_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.is_some() {
            self.save_queries(cx);
            self.panel = None;
            if window.last_input_was_keyboard() {
                self.opens_panel.focus(window, cx);
            }
        } else {
            self.end_filters(cx);
            self.filter_panel = None;
            self.open_panel(window, cx);
            // The whole board is between the button and the panel.
            if let Some(panel) = &self.panel
                && window.last_input_was_keyboard()
            {
                panel.first.focus(window, cx);
            }
        }
        cx.notify();
    }

    fn open_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            self.panel = None;
            return;
        };
        let (board, view) = (open.id.clone(), open.view.clone());
        let lanes = view.queries.iter();
        let lanes = lanes.map(|it| self.row(Queries::Lanes, Some(&it.name), &it.jql, window, cx));
        let lanes = lanes.collect();
        let colours = view.colours.queries.iter();
        let colours = colours.map(|it| self.row(Queries::Colours, None, &it.jql, window, cx));
        self.panel = Some(Panel {
            board,
            lanes,
            colours: colours.collect(),
            scroll: ScrollHandle::new(),
            first: cx.focus_handle(),
        });
    }

    fn row(
        &self,
        list: Queries,
        name: Option<&str>,
        jql: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Row {
        let name = name.map(|name| {
            let name = name.to_string();
            cx.new(|cx| {
                let input = InputState::new(window, cx).placeholder("Name");
                input.default_value(name)
            })
        });
        let knows = cx.weak_entity();
        let jql = cx.new(|cx| JqlEditor::new(jql, knows, window, cx));
        let mut typing = vec![cx.subscribe(&jql, move |this, jql, event, cx| {
            let Some(at) = this.place(list, &jql) else {
                return;
            };
            match event {
                // Someone halfway a query hasn't chosen it yet, and Jira may have to answer it.
                JqlEvent::Changed => cx.notify(),
                JqlEvent::Run | JqlEvent::Left => this.save(list, at, cx),
            }
        })];
        typing.extend(name.as_ref().map(|name| {
            cx.subscribe(name, |this, input, event, cx| {
                let rows = this.panel.iter().flat_map(|panel| panel.lanes.iter());
                let at = rows
                    .into_iter()
                    .position(|row| row.name.as_ref() == Some(&input));
                if let (InputEvent::Change, Some(at)) = (event, at) {
                    let name = input.read(cx).value().to_string();
                    let set = |view: &mut BoardView| {
                        if let Some(query) = view.queries.get_mut(at) {
                            query.name = name;
                        }
                    };
                    this.change_view(set, cx);
                }
            })
        }));
        Row {
            name,
            jql,
            _typing: typing,
        }
    }

    fn place(&mut self, list: Queries, jql: &Entity<JqlEditor>) -> Option<usize> {
        let mut rows = self.panel.as_mut()?.rows(list).iter();
        rows.position(|row| row.jql == *jql)
    }

    /// Uses this query from now on. With a mistake in it, the last one stays.
    fn save(&mut self, list: Queries, at: usize, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let Some(panel) = self.panel.as_mut().filter(|panel| panel.board == open.id) else {
            return;
        };
        let row = &panel.rows(list)[at];
        let editor = row.jql.read(cx);
        let jql = editor.text().trim().to_string();
        // Jira can refuse one that reads well.
        let is_right = parse(&jql).is_ok() && editor.wrong().is_none();
        let old = match list {
            Queries::Lanes => open.view.queries.get(at).map(|it| &it.jql),
            Queries::Colours => open.view.colours.queries.get(at).map(|it| &it.jql),
        };
        match is_right && old != Some(&jql) {
            true => self.change_view(|view| set_jql(view, list, at, jql), cx),
            false => cx.notify(),
        }
    }

    /// Before the panel or the board goes away. Not everything takes the focus out of a field.
    pub(crate) fn save_queries(&mut self, cx: &mut Context<Self>) {
        for list in [Queries::Lanes, Queries::Colours] {
            let count = self
                .panel
                .as_mut()
                .map_or(0, |panel| panel.rows(list).len());
            for at in 0..count {
                self.save(list, at, cx);
            }
        }
    }

    /// Has the fields follow the view, which can change in other ways than by typing.
    pub(super) fn follow_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.open.as_ref();
        let text = open.map_or("", |open| &open.view.filters.text).to_string();
        if self.search_text != text {
            self.search_text.clone_from(&text);
            self.search
                .update(cx, |search, cx| search.set_value(text, window, cx));
        }
        let open = self.open.as_ref().map(|open| open.id.clone());
        if self
            .panel
            .as_ref()
            .is_some_and(|it| Some(&it.board) != open.as_ref())
        {
            self.open_panel(window, cx);
        }
    }

    /// Adds a query, and goes to its first field.
    fn add_query(
        &mut self,
        list: Queries,
        query: NamedQuery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = (list == Queries::Lanes).then_some(&*query.name);
        let row = self.row(list, name, &query.jql, window, cx);
        if query.jql.is_empty() {
            let name = row.name.as_ref().map(|name| name.focus_handle(cx));
            let first = name.unwrap_or_else(|| row.jql.focus_handle(cx));
            first.focus(window, cx);
        }
        let Some(panel) = &mut self.panel else { return };
        panel.rows(list).push(row);
        // Its fields come above the button that was just used, which can be the last thing in view.
        let scroll = panel.scroll.offset();
        panel.scroll.set_offset(point(scroll.x, scroll.y - px(ROW)));
        let add = |view: &mut BoardView| match list {
            Queries::Lanes => view.queries.push(query),
            Queries::Colours => {
                let used = view.colours.queries.len();
                view.colours.queries.push(ColourQuery {
                    jql: query.jql,
                    colour: CardColour::ALL[used % CardColour::ALL.len()],
                });
            }
        };
        self.change_view(add, cx);
    }

    /// Moves a query to another place, or removes it.
    fn move_query(
        &mut self,
        list: Queries,
        at: usize,
        to: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &mut self.panel {
            let rows = panel.rows(list);
            swap_or_remove(rows, at, to);
            // The button that removed it is gone too.
            if to.is_none() && window.last_input_was_keyboard() {
                let next = rows.get(at).or(rows.last());
                let next = next.map(|row| row.jql.focus_handle(cx));
                next.unwrap_or(self.opens_panel.clone()).focus(window, cx);
            }
        }
        let change = |view: &mut BoardView| match list {
            Queries::Lanes => swap_or_remove(&mut view.queries, at, to),
            Queries::Colours => swap_or_remove(&mut view.colours.queries, at, to),
        };
        self.change_view(change, cx);
    }

    /// What the cards are grouped by. `None` when there is nothing to choose for yet.
    pub(crate) fn grouping(&self) -> Option<Swimlanes> {
        self.options()?;
        Some(self.open.as_ref()?.view.swimlanes)
    }

    /// What the cards are grouped by, in words.
    fn group_name(&self) -> String {
        let Some(view) = self.open.as_ref().map(|open| &open.view) else {
            return String::new();
        };
        let of_field = |names: &Names| names.field_name(&view.group_field).to_string();
        match (view.swimlanes, &self.names) {
            (Swimlanes::Field, Some(names)) => of_field(names),
            (now, _) => {
                let text = GROUPS.iter().find(|(_, by)| *by == now);
                text.map_or("", |(text, _)| text).into()
            }
        }
    }

    /// Opens or closes the list of all fields to group by.
    fn choose_lanes(&mut self, is_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        self.grouping = None;
        let Some(names) = self.names.as_ref().filter(|_| is_open) else {
            return;
        };
        // Those are in the menu, and have more to them.
        let without = ["assignee", "parent", "priority", "project"].map(String::from);
        let fields = names.group_fields();
        self.grouping = Some(Adding::of(
            fields,
            &without,
            Self::group_by_field,
            window,
            cx,
        ));
    }

    fn group_by_field(&mut self, field: String, window: &mut Window, cx: &mut Context<Self>) {
        self.grouping = None;
        let change = |view: &mut BoardView| {
            // Those of another field can have the same ids.
            let by = key(Swimlanes::Field, "");
            view.collapsed_lanes.retain(|it| !it.starts_with(&by));
            (view.swimlanes, view.group_field) = (Swimlanes::Field, field);
        };
        self.change_view(change, cx);
        self.opens_groups.focus(window, cx);
    }

    pub(crate) fn group_by(&mut self, by: Swimlanes, window: &mut Window, cx: &mut Context<Self>) {
        if by == Swimlanes::Field {
            // The menu gives the keyboard back first.
            return cx.defer_in(window, |this, window, cx| {
                this.choose_lanes(true, window, cx);
            });
        }
        self.change_view(|view| view.swimlanes = by, cx);
        let Some(open) = &self.open else { return };
        let queries = &open.view.queries;
        if by != Swimlanes::Queries || queries.iter().any(|it| !it.jql.is_empty()) {
            return;
        }
        let is_first = queries.is_empty();
        // Without a query there are no lanes, and only the panel can make one.
        let opens = self.panel.is_none();
        if opens {
            self.toggle_panel(window, cx);
        }
        if is_first {
            // Jira starts with `priority = Blocker`, which most sites don't have.
            let highest = self
                .names
                .as_ref()
                .and_then(|names| names.highest_priority());
            let jql = highest.map(|it| {
                let it = it.replace('\\', "\\\\").replace('"', "\\\"");
                format!("priority = \"{it}\"")
            });
            let expedite = NamedQuery {
                name: "Expedite".into(),
                jql: jql.unwrap_or_default(),
            };
            self.add_query(Queries::Lanes, expedite, window, cx);
        }
        if let Some(panel) = &self.panel {
            // The queries are at the top, and someone can have scrolled down.
            panel.scroll.set_offset(point(px(0.), px(0.)));
            let name = panel.lanes.first().and_then(|row| row.name.as_ref());
            if let Some(name) = name.filter(|_| opens && window.last_input_was_keyboard()) {
                name.focus_handle(cx).focus(window, cx);
            }
        }
    }

    /// The same choice as "Group by" in the panel, for above the board.
    pub(super) fn group_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.grouping().filter(|_| !self.is_backlog)?;
        let is_on = now != Swimlanes::None;
        let label = match is_on {
            true => format!("Group: {}", self.group_name()),
            false => "Group".into(),
        };
        let area = cx.weak_entity();
        let button = chosen(Button::new("group"), is_on, cx)
            .ghost()
            .track_focus(&self.opens_groups)
            .icon(IconName::ListTree)
            .label(label)
            .dropdown_caret(true);
        let button = match &self.grouping {
            Some(_) => {
                let list = self.grouping.as_ref();
                add_button(button, list, BoardArea::choose_lanes, cx)
            }
            None => button
                .dropdown_menu(move |menu, _, _| {
                    choices(menu, &area, now, GROUPS, BoardArea::group_by)
                })
                .into_any_element(),
        };
        let clear = is_on.then(|| {
            Button::new("no-group")
                .ghost()
                .small()
                .icon(IconName::X)
                .tooltip("Stop grouping")
                .accessibility_label("Stop grouping")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.group_by(Swimlanes::None, window, cx);
                    // This button is gone now.
                    if window.last_input_was_keyboard() {
                        this.opens_groups.focus(window, cx);
                    }
                }))
        });
        let both = h_flex().flex_shrink_0().child(button).children(clear);
        Some(both.into_any_element())
    }

    /// A button that shows what is chosen, and opens the other choices.
    fn choice<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        label: &'static str,
        now: T,
        all: &'static [(&'static str, T)],
        choose: fn(&mut BoardArea, T, &mut Window, &mut Context<BoardArea>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = all.iter().find(|(_, value)| *value == now);
        let text: SharedString = match id {
            GROUP_BY => self.group_name().into(),
            _ => text.map_or("", |(text, _)| text).into(),
        };
        let area = cx.weak_entity();
        let first = self.panel.as_ref().map(|panel| panel.first.clone());
        let button = Button::new(id)
            .w_full()
            .when_some(first.filter(|_| id == GROUP_BY), |button, first| {
                button.track_focus(&first)
            })
            .accessibility_label(format!("{label}: {text}"))
            .child(div().flex_1().min_w_0().truncate().child(text))
            .child(Icon::new(IconName::ChevronDown).xsmall())
            .dropdown_menu(move |menu, _, _| choices(menu, &area, now, all, choose));
        let field = v_flex().gap_1().child(section(label, cx)).child(button);
        field.into_any_element()
    }

    /// The square that shows a colour, and opens the others. `name` stands next to it.
    fn swatch(
        &self,
        id: SharedString,
        about: &str,
        name: Option<SharedString>,
        now: CardColour,
        choose: impl Fn(&mut BoardView, CardColour) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let area = cx.weak_entity();
        let choose = move |colour, cx: &mut App| {
            let choose = choose.clone();
            let _ = area.update(cx, |area, cx| {
                area.change_view(|view| choose(view, colour), cx);
            });
        };
        colour_button(id, about, name, now, colour_square, choose, cx)
    }

    /// The colours of the work types, priorities or people of this board.
    fn legend(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.open.as_ref()?;
        let (colours, names) = (&open.view.colours, self.names.as_ref()?);
        let options = &open.board.as_ref()?.options;
        let jira = Colours::default();
        /// What it is called, what its colour is stored under, and its colour now and before.
        type Line = (String, String, CardColour, CardColour);
        let lines: Vec<Line> = match colours.by {
            ColourBy::WorkType => {
                let all = options.work_types.iter().map(|it| {
                    let colour = |by: &Colours| by.of_work_type(&it.id, &it.name, names);
                    (
                        it.name.to_string(),
                        it.name.to_string(),
                        colour(colours),
                        colour(&jira),
                    )
                });
                all.collect()
            }
            ColourBy::Priority => {
                let all = names.priorities().map(|(id, name)| {
                    let colour = |by: &Colours| by.of_priority(id, names);
                    (
                        name.to_string(),
                        id.to_string(),
                        colour(colours),
                        colour(&jira),
                    )
                });
                all.collect()
            }
            ColourBy::Assignee => {
                let all = options.assignees.iter().flatten().map(|it| {
                    let colour = |by: &Colours| by.of_assignee(&it.id);
                    (
                        it.name.to_string(),
                        it.id.to_string(),
                        colour(colours),
                        colour(&jira),
                    )
                });
                all.collect()
            }
            _ => return None,
        };
        let by = colours.by;
        let lines = lines.into_iter().map(|(about, key, now, before)| {
            let id = SharedString::from(format!("colour-{key}"));
            let choose = move |view: &mut BoardView, colour| {
                let colours = &mut view.colours;
                let changed = match by {
                    ColourBy::WorkType => &mut colours.work_types,
                    ColourBy::Priority => &mut colours.priorities,
                    _ => &mut colours.assignees,
                };
                match colour == before {
                    true => drop(changed.remove(&key)),
                    false => drop(changed.insert(key.clone(), colour)),
                }
            };
            let name = Some(about.clone().into());
            h_flex().child(self.swatch(id, &about, name, now, choose, cx))
        });
        let lines: Vec<_> = lines.collect();
        Some(v_flex().ml_neg_1().children(lines).into_any_element())
    }

    /// What there is to say about a query, and whether it is wrong.
    fn about_query(&self, row: &Row, jql: &str, cx: &App) -> Option<(SharedString, bool)> {
        let editor = row.jql.read(cx);
        if let Some(wrong) = editor.wrong() {
            return Some((wrong.to_string().into(), true));
        }
        // The rest is about the query that is in use.
        if editor.text().trim() != jql {
            return None;
        }
        let board = self.board()?;
        for note in &board.notes {
            if let Note::Refused {
                jql: refused,
                message,
            } = note
                && refused == jql
                && !jql.is_empty()
            {
                return Some((message.clone().into(), true));
            }
        }
        let asks = !jql.is_empty() && board.asks.iter().any(|ask| ask == jql);
        asks.then(|| ("Jira answers this one".into(), false))
    }

    fn query_rows(&self, list: Queries, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (open, panel) = (self.open.as_ref()?, self.panel.as_ref()?);
        let (rows, what) = match list {
            Queries::Lanes => (&panel.lanes, "swimlane"),
            Queries::Colours => (&panel.colours, "colour"),
        };
        let count = rows.len();
        let roles = cx.roles();
        let lines = rows.iter().enumerate().filter_map(|(at, row)| {
            let (jql, colour) = match list {
                Queries::Lanes => (&open.view.queries.get(at)?.jql, None),
                Queries::Colours => {
                    let query = open.view.colours.queries.get(at)?;
                    (&query.jql, Some(query.colour))
                }
            };
            let place = at + 1;
            let tool = |id: &'static str, icon, label: &str, to, cx: &mut Context<Self>| {
                Button::new(id)
                    .ghost()
                    .small()
                    .icon(icon)
                    .tooltip(label.to_string())
                    .accessibility_label(format!("{label}: {what} {place}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.move_query(list, at, to, window, cx);
                    }))
            };
            let tools = h_flex()
                .flex_shrink_0()
                .child(
                    tool(
                        "up",
                        IconName::ArrowUp,
                        "Move up",
                        at.checked_sub(1).or(Some(at)),
                        cx,
                    )
                    .disabled(at == 0),
                )
                .child(
                    tool("down", IconName::ArrowDown, "Move down", Some(at + 1), cx)
                        .disabled(at + 1 == count),
                )
                .child(tool("remove", IconName::X, "Remove", None, cx));
            let first = match (&row.name, colour) {
                (Some(name), _) => Input::new(name)
                    .aria_label(format!("Name of {what} {place}"))
                    .into_any_element(),
                (None, Some(colour)) => {
                    let choose = move |view: &mut BoardView, colour| {
                        if let Some(query) = view.colours.queries.get_mut(at) {
                            query.colour = colour;
                        }
                    };
                    let id = SharedString::from(format!("query-colour-{at}"));
                    let swatch =
                        self.swatch(id, &format!("Query {place}"), None, colour, choose, cx);
                    h_flex().child(swatch).into_any_element()
                }
                _ => div().into_any_element(),
            };
            let about = self.about_query(row, jql, cx);
            row.jql.update(cx, |editor, cx| {
                editor.set_name(format!("JQL of {what} {place}"), cx);
            });
            let about = about.map(|(text, is_wrong)| {
                div()
                    .id("about")
                    .role(if is_wrong { Role::Alert } else { Role::Note })
                    .aria_label(text.clone())
                    .text_xs()
                    .text_color(if is_wrong {
                        roles.danger
                    } else {
                        roles.text_muted
                    })
                    .child(text)
                    .test_support()
            });
            let line = v_flex()
                // Moves along with the query, so the focus does too.
                .id(("query", row.jql.entity_id()))
                .gap_1p5()
                .child(
                    h_flex()
                        .gap_1()
                        .child(div().flex_1().min_w_0().child(first))
                        .child(tools),
                )
                .child(row.jql.clone())
                .children(about);
            Some(line)
        });
        let lines: Vec<_> = lines.collect();
        let add = Button::new(SharedString::from(format!("add-{list:?}")))
            .ghost()
            .small()
            .icon(IconName::Plus)
            .label("Add query")
            .on_click(cx.listener(move |this, _, window, cx| {
                let empty = NamedQuery {
                    name: String::new(),
                    jql: String::new(),
                };
                this.add_query(list, empty, window, cx);
            }));
        let hint = match list {
            Queries::Lanes => "A card goes to the first query that finds it.",
            Queries::Colours => "The first query that finds a card gives its colour.",
        };
        let help = help(match list {
            Queries::Lanes => "jql-help-lanes",
            Queries::Colours => "jql-help-colours",
        });
        let hint = h_flex()
            .items_start()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(roles.text_muted)
                    .child(hint),
            )
            .child(help);
        let all = v_flex().gap_3().child(hint).children(lines);
        Some(all.child(h_flex().child(add)).into_any_element())
    }

    /// What cards show: the fields someone chose, and what can be turned on or off.
    fn on_cards(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.open.as_ref()?;
        let (view, settings, names) = (&open.view, open.settings.as_ref()?, self.names.as_ref()?);
        let chosen = view.fields.iter().map(|id| names.field_name(id));
        let chosen = chosen.collect::<Vec<_>>().join(", ");
        let text = match chosen.is_empty() {
            true => "None".to_string(),
            false => chosen,
        };
        let button = Button::new("show-fields")
            .w_full()
            .accessibility_label(format!("Show more fields: {text}"))
            .child(div().flex_1().min_w_0().truncate().child(text))
            .child(Icon::new(IconName::ChevronDown).xsmall());
        let hint = format!("Up to {MOST_FIELDS}, from what the cards of this board have.");
        let hint = div()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(hint);
        let fields = v_flex()
            .gap_1()
            .child(section("Show more fields", cx))
            // Above, because the open list covers what is below.
            .child(hint)
            .child(self.menu(Field::OnCards, button, cx));
        let is_kanban = settings.kind == BoardKind::Kanban;
        let days = view.days.unwrap_or(!settings.kind.has_sprints());
        type Turn = fn(&mut BoardView, bool);
        let switches: [(&str, &str, bool, Turn); 5] = [
            ("show-days", "Days in column", days, |view, on| {
                view.days = Some(on)
            }),
            ("show-estimate", "Estimate", view.estimate, |view, on| {
                view.estimate = on
            }),
            ("show-links", "Linked work items", view.links, |view, on| {
                view.links = on
            }),
            (
                "show-development",
                "Development",
                view.development,
                |view, on| {
                    view.development = on;
                },
            ),
            ("show-covers", "Covers", view.covers, |view, on| {
                view.covers = on
            }),
        ];
        let switches = switches.into_iter();
        // A kanban board has no estimates.
        let switches = switches.filter(|it| !(is_kanban && it.0 == "show-estimate"));
        let switches = switches.map(|(id, label, is_on, turn)| {
            Checkbox::new(id)
                .label(label)
                .checked(is_on)
                .on_change(cx.listener(move |this, on: &bool, _, cx| {
                    this.change_view(|view| turn(view, *on), cx);
                }))
        });
        let switches: Vec<_> = switches.collect();
        let always = ALWAYS_THERE.into_iter().map(|(id, label, field)| {
            Checkbox::new(id)
                .label(label)
                .checked(!view.hidden.contains(&field))
                .on_change(cx.listener(move |this, _: &bool, _, cx| {
                    this.change_view(|view| flip(&mut view.hidden, field), cx);
                }))
        });
        let always: Vec<_> = always.collect();
        let switches = v_flex().gap_2().children(always).children(switches);
        let switches = group("Show on cards", cx).gap_1p5().child(switches);
        Some(
            v_flex()
                .gap_4()
                .child(switches)
                .child(fields)
                .into_any_element(),
        )
    }

    pub(super) fn view_settings(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let scroll = &self.panel.as_ref()?.scroll;
        let open = self.open.as_ref()?;
        let (view, settings) = (&open.view, open.settings.as_ref()?);
        let spaces = self.spaces_here().len();
        let roles = cx.roles();
        let close = Button::new("close-settings")
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip("Close")
            .accessibility_label("Close view settings")
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(window, cx)));
        let title = h_flex()
            .justify_between()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("View settings"),
            )
            .child(close);
        let mine = "Only you see these settings. Jira doesn't share its own with other apps.";
        let mine = div()
            .id("only-mine")
            .role(Role::Note)
            .aria_label(mine)
            .text_xs()
            .text_color(roles.text_muted)
            .child(mine)
            .test_support();
        let group = self.choice(
            GROUP_BY,
            "Group by",
            view.swimlanes,
            GROUPS,
            BoardArea::group_by,
            cx,
        );
        let lanes =
            (view.swimlanes == Swimlanes::Queries).then(|| self.query_rows(Queries::Lanes, cx));
        let unassigned = (view.swimlanes == Swimlanes::Assignee).then(|| {
            self.choice(
                "unassigned",
                "Unassigned work items",
                view.unassigned_first,
                UNASSIGNED,
                |this, first, _, cx| this.change_view(|view| view.unassigned_first = first, cx),
                cx,
            )
        });
        // A board with sprints keeps finished work until the sprint ends.
        let hide = (!settings.kind.has_sprints()).then(|| {
            self.choice(
                "hide-done",
                "Hide finished work after",
                view.hide_done_after,
                HIDE,
                |this, after, _, cx| this.change_view(|view| view.hide_done_after = after, cx),
                cx,
            )
        });
        // With a lane per parent they are always cards.
        let subtasks = (view.swimlanes != Swimlanes::Stories).then(|| {
            self.choice(
                "show-subtasks",
                "Show sub-tasks",
                view.subtasks_on(spaces),
                SUBTASKS,
                |this, place, _, cx| this.change_view(|view| view.subtasks = Some(place), cx),
                cx,
            )
        });
        let has_backlog =
            matches!(&settings.backlog, Backlog::Statuses(statuses) if !statuses.is_empty());
        let epics = (settings.kind == BoardKind::Kanban && has_backlog).then(|| {
            Checkbox::new("epics")
                .label("Show epics as cards")
                .checked(view.epics.unwrap_or(false))
                .on_change(cx.listener(|this, checked: &bool, _, cx| {
                    let epics = Some(*checked);
                    this.change_view(|view| view.epics = epics, cx);
                }))
        });
        let on_cards = self.on_cards(cx);
        let colours = self.choice(
            "colours",
            "Card colours",
            view.colours.by,
            COLOURS,
            |this, by, window, cx| {
                this.change_view(|view| view.colours.by = by, cx);
                let queries = this.open.as_ref().map(|it| it.view.colours.queries.len());
                if by == ColourBy::Queries && queries == Some(0) {
                    let empty = NamedQuery {
                        name: String::new(),
                        jql: String::new(),
                    };
                    this.add_query(Queries::Colours, empty, window, cx);
                }
            },
            cx,
        );
        let legend = match view.colours.by {
            ColourBy::Queries => self.query_rows(Queries::Colours, cx),
            _ => self.legend(cx),
        };
        // It stays in view, because the rest can be longer than the window.
        let top = v_flex().flex_shrink_0().px_4().pt_4().pb_3().gap_1();
        let top = top.child(title).child(mine);
        let content = match self.is_backlog {
            true => self.backlog_settings(cx)?,
            false => v_flex()
                .px_4()
                .pb_4()
                .gap_4()
                // What belongs together is closer together.
                .child(
                    v_flex()
                        .gap_2()
                        .child(group)
                        .children(lanes.flatten())
                        .children(unassigned),
                )
                .children(hide)
                .children(subtasks)
                .children(epics)
                .child(v_flex().gap_2().child(colours).children(legend))
                .children(on_cards)
                .into_any_element(),
        };
        let panel = div()
            .id("settings-panel")
            .key_context("ViewSettings")
            .w(px(320.))
            .flex_shrink_0()
            .h_full()
            .bg(roles.raised)
            .border_l_1()
            .border_t_1()
            .border_color(roles.line)
            .relative()
            .flex()
            .flex_col()
            .child(top)
            .child(
                div()
                    .id("settings")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .child(content),
            )
            .vertical_scrollbar(scroll)
            .test_support();
        Some(panel.into_any_element())
    }
}
