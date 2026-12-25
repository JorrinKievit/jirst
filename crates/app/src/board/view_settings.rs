//! The panel in which someone chooses how a board looks to them.

use std::mem;

use gpui_kit::{
    AnyElement, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent,
    Role, ScrollHandle, SharedString, Subscription, Window,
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
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    board::{
        Backlog, BoardKind, BoardView, CardColour, ColourBy, ColourQuery, Colours, HideDone,
        NamedQuery, Note, Subtasks, Swimlanes,
    },
    jql::parse,
};

use super::{BoardArea, lanes::key};
use crate::{
    theme::ActiveRoles,
    ui::{card_colour, section, wrong},
};

const GROUP_BY: &str = "group-by";
const GROUPS: &[(&str, Swimlanes)] = &[
    ("None", Swimlanes::None),
    ("Assignee", Swimlanes::Assignee),
    ("Epic", Swimlanes::Epic),
    ("Sub-task", Swimlanes::Stories),
    ("Priority", Swimlanes::Priority),
    ("Queries", Swimlanes::Queries),
    ("Space", Swimlanes::Space),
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
    first: FocusHandle,
}

/// How much higher the panel gets with one more query.
const ROW: f32 = 80.;

/// A query to type in. The view has the last one without mistakes, at the same place.
struct Row {
    /// Of a swimlane.
    name: Option<Entity<InputState>>,
    jql: Entity<InputState>,
    mistake: Option<&'static str>,
    _typing: Vec<Subscription>,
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
        let mut input = |text: &str, hint: &'static str| {
            let text = text.to_string();
            cx.new(|cx| {
                let input = InputState::new(window, cx).placeholder(hint);
                input.default_value(text)
            })
        };
        let name = name.map(|name| input(name, "Name"));
        let jql = input(jql, "JQL, such as priority = High");
        let mut typing = vec![cx.subscribe(&jql, move |this, input, event, cx| {
            let Some(at) = this.place(list, &input) else {
                return;
            };
            match event {
                // Only what is known to be wrong follows every key. Someone halfway a query
                // hasn't made a mistake, and Jira may have to answer it.
                InputEvent::Change => this.check(list, at, cx),
                InputEvent::Blur | InputEvent::PressEnter { .. } => this.save(list, at, cx),
                _ => {}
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
            mistake: None,
            _typing: typing,
        }
    }

    fn place(&mut self, list: Queries, jql: &Entity<InputState>) -> Option<usize> {
        let mut rows = self.panel.as_mut()?.rows(list).iter();
        rows.position(|row| row.jql == *jql)
    }

    /// Takes the message away as soon as the mistake is gone.
    fn check(&mut self, list: Queries, at: usize, cx: &mut Context<Self>) {
        let row = self.panel.as_mut().map(|panel| &mut panel.rows(list)[at]);
        if let Some(row) = row
            && row.mistake.is_some()
        {
            row.mistake = parse(&row.jql.read(cx).value()).err().map(|it| it.message);
            cx.notify();
        }
    }

    /// Uses this query from now on. With a mistake in it, the last one stays.
    fn save(&mut self, list: Queries, at: usize, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let Some(panel) = self.panel.as_mut().filter(|panel| panel.board == open.id) else {
            return;
        };
        let row = &mut panel.rows(list)[at];
        let jql = row.jql.read(cx).value().trim().to_string();
        let parsed = match jql.is_empty() {
            true => Ok(()),
            false => parse(&jql).map(|_| ()),
        };
        row.mistake = parsed.err().map(|error| error.message);
        let old = match list {
            Queries::Lanes => open.view.queries.get(at).map(|it| &it.jql),
            Queries::Colours => open.view.colours.queries.get(at).map(|it| &it.jql),
        };
        match row.mistake.is_none() && old != Some(&jql) {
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
            let first = row.name.as_ref().unwrap_or(&row.jql);
            first.update(cx, |input, cx| input.focus(window, cx));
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

    fn group_by(&mut self, by: Swimlanes, window: &mut Window, cx: &mut Context<Self>) {
        self.change_view(|view| view.swimlanes = by, cx);
        let has_queries = self
            .open
            .as_ref()
            .is_some_and(|it| !it.view.queries.is_empty());
        if by == Swimlanes::Queries && !has_queries {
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
        let text = text.map_or("", |(text, _)| text);
        let area = cx.weak_entity();
        let first = self.panel.as_ref().map(|panel| panel.first.clone());
        let button = Button::new(id)
            .w_full()
            .when_some(first.filter(|_| id == GROUP_BY), |button, first| {
                button.track_focus(&first)
            })
            .accessibility_label(format!("{label}: {text}"))
            .child(div().flex_1().child(text))
            .child(Icon::new(IconName::ChevronDown).xsmall())
            .dropdown_menu(move |menu, _, _| {
                all.iter().fold(menu, |menu, (text, value)| {
                    let (area, value) = (area.clone(), *value);
                    let item = PopupMenuItem::new(*text).checked(value == now);
                    menu.item(item.on_click(move |_, window, cx| {
                        let _ = area.update(cx, |area, cx| choose(area, value, window, cx));
                    }))
                })
            });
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
        let square = |colour: CardColour, cx: &gpui_kit::App| {
            let shape = div().size_3p5().flex_shrink_0();
            let shape = shape.rounded(cx.theme().radius_tokens().sm);
            shape.bg(card_colour(colour, cx).1)
        };
        let (now_name, _) = card_colour(now, cx);
        let area = cx.weak_entity();
        Button::new(id)
            .ghost()
            .small()
            .accessibility_label(format!("Colour of {about}: {now_name}"))
            .tooltip(format!("{about}: {now_name}. Change colour"))
            .child(square(now, cx))
            .children(name.map(|name| div().min_w_0().truncate().child(name)))
            .child(
                Icon::new(IconName::ChevronDown)
                    .xsmall()
                    .text_color(cx.roles().text_muted),
            )
            .dropdown_menu(move |menu, _, cx| {
                CardColour::ALL.into_iter().fold(menu, |menu, colour| {
                    let (area, choose) = (area.clone(), choose.clone());
                    let item = PopupMenuItem::element(move |_, cx| {
                        let line = h_flex().gap_2().child(square(colour, cx));
                        line.child(card_colour(colour, cx).0)
                    });
                    let item = item.accessibility_label(card_colour(colour, cx).0);
                    menu.item(item.checked(colour == now).on_click(move |_, _, cx| {
                        let choose = choose.clone();
                        let _ = area.update(cx, |area, cx| {
                            area.change_view(|view| choose(view, colour), cx);
                        });
                    }))
                })
            })
            .into_any_element()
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
    fn about_query(&self, row: &Row, jql: &str) -> Option<(SharedString, bool)> {
        if let Some(mistake) = row.mistake {
            return Some((mistake.into(), true));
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

    fn query_rows(
        &self,
        list: Queries,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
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
            let about = self.about_query(row, jql);
            let is_wrong = about.as_ref().is_some_and(|(_, is_wrong)| *is_wrong);
            let input = Input::new(&row.jql)
                .id(SharedString::from(format!("jql-{list:?}-{at}")))
                .aria_label(format!("JQL of {what} {place}"));
            let is_focused = row.jql.focus_handle(cx).is_focused(window);
            let input = match is_wrong {
                true => wrong(input, is_focused, cx).into_any_element(),
                false => input.into_any_element(),
            };
            let about = about.map(|(text, is_wrong)| {
                div()
                    .id("about")
                    .role(Role::Note)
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
                .gap_1()
                .child(
                    h_flex()
                        .gap_1()
                        .child(div().flex_1().min_w_0().child(first))
                        .child(tools),
                )
                .child(input)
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
        let hint = div().text_xs().text_color(roles.text_muted).child(hint);
        let all = v_flex().gap_3().child(hint).children(lines);
        Some(all.child(h_flex().child(add)).into_any_element())
    }

    pub(super) fn view_settings(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let scroll = &self.panel.as_ref()?.scroll;
        let open = self.open.as_ref()?;
        let (view, settings) = (&open.view, open.settings.as_ref()?);
        let spaces = open.board.as_ref()?.spaces.len();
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
        let lanes = (view.swimlanes == Swimlanes::Queries)
            .then(|| self.query_rows(Queries::Lanes, window, cx));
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
            ColourBy::Queries => self.query_rows(Queries::Colours, window, cx),
            _ => self.legend(cx),
        };
        let content = v_flex()
            .p_4()
            .gap_4()
            .child(v_flex().gap_1().child(title).child(mine))
            // What belongs together is closer together.
            .child(v_flex().gap_2().child(group).children(lanes.flatten()))
            .children(hide)
            .children(subtasks)
            .children(epics)
            .child(v_flex().gap_2().child(colours).children(legend));
        let panel = div()
            .id("settings-panel")
            // An open menu takes it first.
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.toggle_panel(window, cx);
                }
            }))
            .w(px(320.))
            .flex_shrink_0()
            .h_full()
            .bg(roles.raised)
            .border_l_1()
            .border_t_1()
            .border_color(roles.line)
            .relative()
            .child(
                div()
                    .id("settings")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .child(content),
            )
            .vertical_scrollbar(scroll)
            .test_support();
        Some(panel.into_any_element())
    }
}
