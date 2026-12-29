//! A work item on a board: what a card shows, and how it looks.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Context, ElementId, Entity, FontWeight, IntoElement,
    MouseButton, Pixels, Point, Render, RenderOnce, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        link::Link,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px, relative,
};
use jirst_core::{
    board::{self, CardColour, CardField, Face},
    facts::{Fact, Facts, Index},
    jql::Names,
    site::SiteUrl,
};

use super::{
    cover,
    face::{self, LinkedItem, OnLinks},
};
use crate::{
    panel::rich_text::Picture,
    theme::{ActiveRoles, lifted_shadow, raised_shadow, ring},
    ui::{EpicLozenge, Priority, TIGHT, WorkType, card_colour, name, person},
    window_tabs::opens::*,
};

/// What a card shows.
#[derive(Clone)]
pub struct CardContent {
    pub key: SharedString,
    pub summary: SharedString,
    pub work_type: WorkType,
    /// With the name that the site gave it.
    pub priority: Option<(Priority, SharedString)>,
    pub assignee: Option<SharedString>,
    pub assignee_id: Option<SharedString>,
    /// A Sub-task has another parent than an epic.
    pub parent: Option<(WorkType, SharedString)>,
    /// Of the parent, when that is an epic with one. As Jira calls it.
    pub parent_colour: Option<SharedString>,
    pub is_done: bool,
    /// Where the key leads to.
    pub href: Option<SharedString>,
    /// The ones that aren't cards of their own.
    pub subtasks: Vec<Subtask>,
    /// What someone chose to see.
    pub face: Face,
    /// Of its cover.
    pub picture: Option<Picture>,
    /// While their list is open.
    pub linked: Option<Vec<LinkedItem>>,
}

#[derive(Clone)]
pub struct Subtask {
    pub id: u64,
    pub key: SharedString,
    pub summary: SharedString,
    pub is_done: bool,
    /// What someone has to look at.
    pub mark: Option<SharedString>,
    /// See [`Card::has_menu`].
    pub has_menu: bool,
}

pub fn browse_url(site: &SiteUrl, key: &str) -> SharedString {
    format!("{site}/browse/{key}").into()
}

pub fn is_new_key(key: &str) -> bool {
    key.starts_with("new:")
}

/// The key as people see it. A new work item gets one from Jira.
pub fn shown_key(key: &str) -> SharedString {
    match is_new_key(key) {
        true => "New".into(),
        false => key.to_string().into(),
    }
}

/// Where the key leads to. `None` for one that Jira doesn't have.
pub fn link_to(site: &SiteUrl, key: &str) -> Option<SharedString> {
    (!is_new_key(key)).then(|| browse_url(site, key))
}

/// The icon of a work type. Unknown ones get the grey square.
pub fn work_type(item: &Facts, names: &Names) -> WorkType {
    let kind = item.first("issuetype");
    kind.map_or(WorkType::Other, |kind| work_type_of(&kind.id, names))
}

/// The same, by the id of the work type.
pub fn work_type_of(id: &str, names: &Names) -> WorkType {
    let Some(kind) = names.work_type(id) else {
        return WorkType::Other;
    };
    match kind.jql_name.to_lowercase().as_str() {
        _ if kind.is_epic => WorkType::Epic,
        _ if kind.is_subtask => WorkType::Subtask,
        "story" => WorkType::Story,
        "task" => WorkType::Task,
        "bug" => WorkType::Bug,
        _ => WorkType::Other,
    }
}

pub fn summary(item: &Facts) -> SharedString {
    match item.get("summary") {
        Some(Fact::Text(summary)) => summary.clone().into(),
        // Jira doesn't allow it, but an empty card would be a riddle.
        _ => item.key.clone().into(),
    }
}

pub fn is_done(item: &Facts, names: &Names) -> bool {
    let status = item.first("status");
    status.is_some_and(|status| names.is_done(&status.id))
}

/// The colour of an epic, as Jira calls it.
pub fn colour_of(epic: &Facts, names: &Names) -> Option<SharedString> {
    match epic.get(names.colour_field()?)? {
        Fact::Text(colour) => Some(colour.to_string().into()),
        _ => None,
    }
}

/// `None` when the work item isn't in the local copy any more.
pub fn content(
    card: &board::Card,
    index: &Index,
    names: &Names,
    site: &SiteUrl,
) -> Option<CardContent> {
    let item = index.item(card.id)?;
    let priority = item.first("priority").and_then(|priority| {
        let level = Priority::ALL[names.priority_level(&priority.id)?];
        Some((level, priority.name.clone().into()))
    });
    let parent = item.first("parent").map(|parent| {
        let id = parent.id.parse().ok();
        match id.and_then(|id| index.item(id)) {
            Some(parent) => (work_type(parent, names), summary(parent)),
            // Not copied, so only its key is known.
            None => (WorkType::Other, shown_key(&parent.name)),
        }
    });
    let above = item.first("parent").and_then(|it| it.id.parse().ok());
    let above = above.and_then(|id| index.item(id));
    let subtasks = card.subtasks.iter().filter_map(|id| {
        let item = index.item(*id)?;
        Some(Subtask {
            id: *id,
            key: item.key.clone().into(),
            summary: summary(item),
            is_done: is_done(item, names),
            mark: None,
            has_menu: false,
        })
    });
    Some(CardContent {
        key: item.key.clone().into(),
        summary: summary(item),
        work_type: work_type(item, names),
        priority,
        assignee: item.first("assignee").map(|it| it.name.clone().into()),
        assignee_id: item.first("assignee").map(|it| it.id.clone().into()),
        parent,
        parent_colour: above.and_then(|epic| colour_of(epic, names)),
        is_done: is_done(item, names),
        href: link_to(site, &item.key),
        subtasks: subtasks.collect(),
        face: card.face.clone(),
        picture: None,
        linked: None,
    })
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum CardState {
    #[default]
    Rest,
    /// Open in the work item panel.
    Open,
    /// One of several that are selected, and not the last one.
    Chosen,
    /// In the hand.
    Lifted,
}

pub type Act<T> = Rc<dyn Fn(&T, &mut Window, &mut App)>;

/// A field on a card, and where its value is in the window.
pub type Place = (&'static str, Bounds<Pixels>);

/// A work item on a board.
#[derive(IntoElement)]
pub struct Card {
    id: ElementId,
    content: CardContent,
    state: CardState,
    is_focused: bool,
    is_expanded: bool,
    selected_subtask: Option<u64>,
    chosen_subtasks: Vec<u64>,
    /// What someone has to look at.
    mark: Option<SharedString>,
    on_menu: Option<Act<Option<u64>>>,
    has_menu: bool,
    colour: Option<CardColour>,
    on_click: Option<Act<ClickEvent>>,
    on_expand: Option<Act<ClickEvent>>,
    on_subtask: Option<Act<u64>>,
    on_links: Option<OnLinks>,
    on_development: Option<Act<()>>,
    on_edit: Option<Act<Place>>,
    grip: Option<Grip>,
    is_held: bool,
    /// Before the others, such as the links of a program board.
    sign: Option<AnyElement>,
}

type Lift = dyn Fn(Option<u64>, Point<Pixels>, &mut Window, &mut App) -> Entity<Carried>;

/// What makes a card something you can pick up.
#[derive(Clone)]
pub struct Grip {
    /// Takes the card, or the sub-task with this id, in the hand.
    pub lift: Rc<Lift>,
    /// Where a sub-task was drawn.
    pub drawn: Rc<dyn Fn(u64, Bounds<Pixels>)>,
    /// Whether this one is in the hand now.
    pub is_held: Rc<dyn Fn(u64) -> bool>,
}

/// The value of a drag. What is in the hand is in the board area.
pub struct InHand;

/// A card while it is in the hand.
pub struct Carried {
    /// `None` when it went just before someone took it.
    pub content: Option<CardContent>,
    /// As high as the one on the board, so the pointer keeps it where it took it.
    pub is_expanded: bool,
    pub colour: Option<CardColour>,
    pub width: Pixels,
    /// How many go along, this one included.
    pub count: usize,
}

impl Render for Carried {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = self.content.clone().map(|content| {
            // The pointer is always on this card, and its key would light up as a link.
            let content = CardContent {
                href: None,
                ..content
            };
            let card = Card::new(content).state(CardState::Lifted);
            card.colour(self.colour).expanded(self.is_expanded)
        });
        let roles = cx.roles();
        let (count, radius) = (self.count, cx.theme().radius);
        // The edge of a card below it says more than a second card would.
        let below = (count > 1).then(|| {
            let below = div().absolute().top_1().left_1().right(px(-4.));
            let below = below.bottom(px(-4.)).rounded(radius).bg(roles.raised);
            below.shadow(lifted_shadow(cx))
        });
        let number = (count > 1).then(|| {
            let number = h_flex().absolute().top(px(-8.)).right(px(-8.));
            let number = number.h_6().min_w_6().px_1p5().justify_center();
            number
                .rounded_full()
                .bg(roles.accent)
                .text_color(roles.on_accent)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .child(crate::shell::thousands(count as u64))
        });
        // GPUI draws this outside the window's own view, so it doesn't inherit the colour.
        div()
            .relative()
            .w(self.width)
            .text_color(roles.text)
            .children(below)
            .children(card.map(|card| div().relative().child(card)))
            .children(number)
    }
}

impl Card {
    pub fn new(content: CardContent) -> Card {
        Card {
            id: ElementId::Name(format!("card-{}", content.key).into()),
            content,
            state: CardState::Rest,
            is_focused: false,
            is_expanded: false,
            selected_subtask: None,
            chosen_subtasks: Vec::new(),
            mark: None,
            on_menu: None,
            has_menu: false,
            colour: None,
            on_click: None,
            on_expand: None,
            on_subtask: None,
            on_links: None,
            on_development: None,
            on_edit: None,
            grip: None,
            is_held: false,
            sign: None,
        }
    }

    /// A small thing of one screen in the row with the key.
    pub fn sign(mut self, sign: Option<AnyElement>) -> Card {
        self.sign = sign;
        self
    }

    /// Lets people drag the card and the sub-tasks in it.
    pub fn grip(mut self, grip: Grip, card: u64) -> Card {
        self.is_held = (grip.is_held)(card);
        self.grip = Some(grip);
        self
    }

    pub fn state(mut self, state: CardState) -> Card {
        self.state = state;
        self
    }

    /// Whether the keyboard is here. An open card can have it too.
    pub fn focused(mut self, is_focused: bool) -> Card {
        self.is_focused = is_focused;
        self
    }

    /// Whether the list of sub-tasks is open.
    pub fn expanded(mut self, is_expanded: bool) -> Card {
        self.is_expanded = is_expanded;
        self
    }

    /// The one that is open in the work item panel, if it is in this card.
    pub fn selected_subtask(mut self, id: Option<u64>) -> Card {
        self.selected_subtask = id;
        self
    }

    /// Those that are selected, when several work items are.
    pub fn chosen_subtasks(mut self, ids: Vec<u64>) -> Card {
        self.chosen_subtasks = ids;
        self
    }

    /// Of the strip on the left. What it means is up to the person who chose it.
    pub fn colour(mut self, colour: Option<CardColour>) -> Card {
        self.colour = colour;
        self
    }

    /// What someone has to look at, such as a change that Jira didn't take.
    pub fn mark(mut self, mark: Option<SharedString>) -> Card {
        self.mark = mark;
        self
    }

    /// Asks for the menu of the card, or of the sub-task with this id.
    pub fn on_menu(mut self, act: impl Fn(&Option<u64>, &mut Window, &mut App) + 'static) -> Card {
        self.on_menu = Some(Rc::new(act));
        self
    }

    /// While its menu is open, because the pointer is on the menu then.
    pub fn has_menu(mut self, has_menu: bool) -> Card {
        self.has_menu = has_menu;
        self
    }

    pub fn on_click(mut self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Card {
        self.on_click = Some(Rc::new(act));
        self
    }

    /// Opens or closes the list of sub-tasks.
    pub fn on_expand(mut self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Card {
        self.on_expand = Some(Rc::new(act));
        self
    }

    /// What happens in the list of linked work items.
    pub fn on_links(mut self, on_links: OnLinks) -> Card {
        self.on_links = Some(on_links);
        self
    }

    /// What the pull requests, commits and branches open. Without it, that is the browser.
    pub fn on_development(mut self, act: impl Fn(&(), &mut Window, &mut App) + 'static) -> Card {
        self.on_development = Some(Rc::new(act));
        self
    }

    /// Someone wants to change a field that the card shows.
    pub fn on_edit(mut self, act: impl Fn(&Place, &mut Window, &mut App) + 'static) -> Card {
        self.on_edit = Some(Rc::new(act));
        self
    }

    /// Gets the id of a sub-task that was clicked.
    pub fn on_subtask(mut self, act: impl Fn(&u64, &mut Window, &mut App) + 'static) -> Card {
        self.on_subtask = Some(Rc::new(act));
        self
    }
}

/// The button with "1 of 3 done", and the sub-tasks when it is open.
#[expect(clippy::too_many_arguments, reason = "only the card calls this")]
fn subtasks(
    all: Vec<Subtask>,
    is_expanded: bool,
    selected: Option<u64>,
    chosen: Vec<u64>,
    (is_current, has_ring): (bool, bool),
    on_expand: Option<Act<ClickEvent>>,
    on_subtask: Option<Act<u64>>,
    on_menu: Option<Act<Option<u64>>>,
    grip: Option<Grip>,
    cx: &App,
) -> impl IntoElement {
    let roles = cx.roles();
    let done = all.iter().filter(|it| it.is_done).count();
    let count = format!("{done} of {} done", all.len());
    let (chevron, label) = match is_expanded {
        true => (IconName::ChevronDown, "Hide sub-tasks"),
        false => (IconName::ChevronRight, "Show sub-tasks"),
    };
    let toggle = Button::new("subtasks")
        .ghost()
        .xsmall()
        // Tab would otherwise stop at every card of the board.
        .tab_stop(is_current)
        .accessibility_label(format!("{label}: {count}"))
        .child(
            h_flex()
                .gap_1p5()
                .text_color(roles.text_muted)
                .child(small_icon(Icon::new(chevron)))
                .child(count),
        )
        .when_some(on_expand, |toggle, act| {
            toggle.on_click(move |click, window, cx| act(click, window, cx))
        });
    let rows = all.into_iter().filter(|_| is_expanded);
    let rows = rows.map(|subtask| SubtaskRow {
        is_selected: selected == Some(subtask.id) || chosen.contains(&subtask.id),
        is_last: selected == Some(subtask.id),
        has_ring: has_ring && selected == Some(subtask.id),
        subtask,
        is_current,
        on_click: on_subtask.clone(),
        on_menu: on_menu.clone(),
        grip: grip.clone(),
    });
    v_flex()
        // The text of the button lines up with the rest of the card.
        .mx_neg_1()
        .child(
            h_flex().child(
                div()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(toggle),
            ),
        )
        .children(rows)
}

#[derive(IntoElement)]
struct SubtaskRow {
    subtask: Subtask,
    is_selected: bool,
    /// Of several that are selected.
    is_last: bool,
    /// Whether the keyboard is on the board, with this one selected.
    has_ring: bool,
    /// Whether it is in the card that the keyboard is on.
    is_current: bool,
    on_click: Option<Act<u64>>,
    on_menu: Option<Act<Option<u64>>>,
    grip: Option<Grip>,
}

impl RenderOnce for SubtaskRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let subtask = self.subtask;
        let id = SharedString::from(format!("subtask-{}", subtask.key));
        let had_focus = window.use_keyed_state(id.clone(), cx, |_, _| false);
        let focus = window.use_keyed_state((ElementId::from(id.clone()), "focus"), cx, |_, cx| {
            cx.focus_handle()
        });
        let focus = focus.read(cx).clone();
        // It can be below the edge of the view when Tab gets here.
        let follow = {
            let focus = focus.clone();
            let drawn = self.grip.as_ref().map(|grip| grip.drawn.clone());
            let follow = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
                if let Some(drawn) = &drawn {
                    drawn(subtask.id, bounds);
                }
                let is_focused = focus.is_focused(window);
                let had_focus = had_focus.update(cx, |had, _| std::mem::replace(had, is_focused));
                if is_focused && !had_focus {
                    window.request_autoscroll(bounds.dilate(px(4.)));
                }
            };
            canvas(follow, |_, _, _, _| {}).absolute().inset_0()
        };
        let mut description: Vec<SharedString> = Vec::new();
        description.extend(subtask.is_done.then(|| "Done".into()));
        description.extend(subtask.mark.clone());
        let roles = cx.roles();
        let radius = cx.theme().radius_tokens().sm;
        // Not a shadow, because that shows through a row without a background.
        let has_focus = focus.is_focused(window);
        let has_ring = self.has_ring || has_focus && window.last_input_was_keyboard();
        let ring = has_ring.then(|| {
            let ring = div().absolute().inset_0().rounded(radius).border_2();
            ring.border_color(roles.accent_text)
        });
        h_flex()
            .id(id)
            .role(Role::ListItem)
            .aria_label(format!("{} {}", shown_key(&subtask.key), subtask.summary))
            .aria_description(description.join(", "))
            .aria_selected(self.is_selected)
            // As on a card. GPUI doesn't allow it on what has the focus itself.
            .when(self.is_last && !has_focus, |row| {
                row.aria_active_descendant()
            })
            .test_support()
            .track_focus(&focus.tab_index(0).tab_stop(self.is_current))
            .relative()
            .h_6()
            .px_1()
            .gap_1p5()
            .rounded(radius)
            .text_xs()
            .map(|row| match self.is_selected {
                true => row.bg(roles.selected),
                false => row
                    .when(subtask.has_menu, |row| row.bg(roles.hover))
                    .hover(|row| row.bg(roles.hover))
                    .active(|row| row.bg(roles.selected)),
            })
            // The card would take this click too.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(self.on_menu, |row, act| {
                row.on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    cx.stop_propagation();
                    act(&Some(subtask.id), window, cx)
                })
            })
            .child(small_icon(WorkType::Subtask.icon(cx)))
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(roles.text_muted)
                    .when(subtask.is_done, |key| key.line_through())
                    .child(shown_key(&subtask.key)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(name("summary", subtask.summary)),
            )
            .children(subtask.mark.map(|text| mark(text, cx)))
            .when_some(self.on_click, |row, act| {
                row.on_open(move |_, window, cx| act(&subtask.id, window, cx))
            })
            .when_some(self.grip, |row, grip| {
                let row = row.when((grip.is_held)(subtask.id), crate::theme::left_behind);
                row.on_drag(InHand, move |_, at, window, cx| {
                    (grip.lift)(Some(subtask.id), at, window, cx)
                })
            })
            .child(follow)
            .children(ring)
    }
}

/// Something about this one needs a person.
fn mark(text: SharedString, cx: &App) -> impl IntoElement {
    let icon = Icon::new(IconName::TriangleAlert).size_4();
    div()
        .id("mark")
        .flex_shrink_0()
        .role(Role::Image)
        .aria_label(text.clone())
        .child(icon.text_color(cx.roles().warning))
        .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
        .test_support()
}

/// A value on a card. With `act` it is a button that changes the field. Tab stops at those of the
/// selected card.
fn value(
    field: &'static str,
    label: String,
    content: AnyElement,
    is_current: bool,
    act: Option<Act<Place>>,
) -> AnyElement {
    let id = match field {
        "assignee" => "person",
        field => field,
    };
    let Some(act) = act else {
        return div()
            .id(id)
            .child(content)
            .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
            .test_support()
            .into_any_element();
    };
    let place = Rc::new(Cell::new(Bounds::default()));
    let drawn = place.clone();
    let button = Button::new(id)
        .ghost()
        .xsmall()
        .p_0()
        .tab_stop(is_current)
        .tooltip(label.clone())
        .accessibility_label(label)
        .child(content)
        .on_click(move |_, window, cx| act(&(field, place.get()), window, cx));
    div()
        // The card would take this click too.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_prepaint(move |bounds, _, _| drawn.set(bounds))
        .child(button)
        .into_any_element()
}

/// As wide as the icon next to the key, so the text after it starts at the same place.
fn small_icon(icon: Icon) -> impl IntoElement {
    h_flex()
        .size_3p5()
        .flex_shrink_0()
        .justify_center()
        .child(icon.size_3())
}

impl RenderOnce for Card {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let roles = cx.roles();
        let CardContent {
            key,
            summary,
            work_type,
            priority,
            assignee,
            assignee_id,
            parent,
            parent_colour,
            is_done,
            href,
            subtasks: all_subtasks,
            face,
            picture,
            linked,
        } = self.content;
        // A sub-task that is open but not in view marks its parent.
        let mut has_selected = all_subtasks.iter().map(|it| Some(it.id));
        let has_selected = has_selected.any(|id| id == self.selected_subtask);
        let has_chosen = !self.chosen_subtasks.is_empty();
        let state = match self.state {
            CardState::Rest | CardState::Chosen if has_selected && !self.is_expanded => {
                CardState::Open
            }
            CardState::Rest if has_chosen && !self.is_expanded => CardState::Chosen,
            state => state,
        };
        // The keyboard is on the sub-task when you see it, and else on its card.
        let is_on_subtask = has_selected && self.is_expanded;
        let shadow = match state {
            // It would show through a faded card.
            CardState::Open | CardState::Chosen if self.is_held => Vec::new(),
            _ if self.is_focused && !is_on_subtask => vec![ring(roles.accent_text, 2.)],
            CardState::Rest => raised_shadow(cx),
            CardState::Open | CardState::Chosen => vec![ring(roles.accent_text, 1.)],
            CardState::Lifted => lifted_shadow(cx),
        };
        let background = match state {
            CardState::Open | CardState::Chosen => roles.selected,
            _ if face.flagged => roles.flagged,
            _ => roles.raised,
        };
        let hovered = match face.flagged {
            true => roles.flagged_hover,
            false => roles.raised_hover,
        };
        let has_menu = self.has_menu;
        let background = match state {
            CardState::Rest if has_menu => hovered,
            _ => background,
        };
        let is_current = has_selected || state == CardState::Open;
        let who = assignee.clone().unwrap_or("Unassigned".into());
        let key = shown_key(&key);
        let label = format!("{key} {summary}");
        let parent = parent.filter(|_| face.shows(CardField::Parent));
        let priority = priority.filter(|_| face.shows(CardField::Priority));
        let shows_person = face.shows(CardField::Assignee);
        // What sighted people get from icons and colours. The work type stays when it is hidden, as
        // on a row of the backlog.
        let mut description = vec![work_type.name().to_string()];
        description.extend(priority.iter().map(|(_, name)| format!("{name} priority")));
        description.extend(shows_person.then(|| who.to_string()));
        description.extend(parent.iter().map(|(_, parent)| format!("Parent {parent}")));
        description.extend(is_done.then(|| "Done".into()));
        description.extend(face::in_words(&face, cx));
        description.extend(self.mark.iter().map(ToString::to_string));
        let strip = self.colour.map(|colour| card_colour(colour, cx));
        description.extend(strip.map(|(name, _)| format!("Card colour: {name}")));
        let cover_height = face.cover.as_ref().map_or(0., cover::height);
        let signs = face::signs(
            &face,
            linked.is_some(),
            is_current,
            self.on_development.or_else(|| {
                let href = href.clone()?;
                Some(Rc::new(move |(), _, cx| cx.open_url(&href)))
            }),
            self.on_links.as_ref().map(|on| on.toggle.clone()),
            cx,
        );
        let key_text = Link::new("link")
            .min_w_0()
            .truncate()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(roles.text_muted)
            .text_decoration_0()
            .when(is_done, |key| key.line_through())
            .when_some(href, |link, href| link.href(href))
            .child(key.clone());
        let key_text = div().id("key").min_w_0().child(key_text).test_support();
        let key_text = face.shows(CardField::Key).then_some(key_text);
        let type_icon = face.shows(CardField::WorkType).then(|| work_type.icon(cx));
        let has_start = type_icon.is_some() || key_text.is_some();
        let has_end = self.sign.is_some()
            || !signs.is_empty()
            || self.mark.is_some()
            || priority.is_some()
            || shows_person;
        v_flex()
            // The card that stays on the board while this one is in the hand has that id.
            .id(match state {
                CardState::Lifted => "lifted".into(),
                _ => self.id,
            })
            .role(Role::ListItem)
            .aria_label(label)
            .aria_description(description.join(", "))
            .aria_selected(matches!(state, CardState::Open | CardState::Chosen))
            // For screen readers the keyboard is on this card, while it is on the board.
            .when(state == CardState::Open, |card| {
                card.aria_active_descendant()
            })
            .when_some(strip, |card, (_, colour)| {
                let strip = div().absolute().left_1().bottom_2p5().w_0p5();
                let strip = strip.top(px(cover_height + 10.));
                card.relative().child(strip.rounded_full().bg(colour))
            })
            .w_full()
            .p_2p5()
            .gap_1p5()
            .rounded(cx.theme().radius)
            .bg(background)
            .shadow(shadow)
            .when(state == CardState::Rest, |card| {
                card.hover(|card| card.bg(hovered))
                    .active(|card| card.bg(roles.selected))
            })
            .children(face.cover.as_ref().map(|cover| {
                // Up to the edges of the card.
                let edge = div().mt(px(-10.)).mx(px(-10.)).mb_0p5();
                edge.child(cover::draw(cover, picture.as_ref(), cx))
            }))
            .child(
                div()
                    .text_sm()
                    .line_height(relative(TIGHT))
                    .line_clamp(4)
                    .text_ellipsis()
                    .child(summary),
            )
            .children(face::fields(&face, cx))
            .children(parent.map(|(kind, parent)| {
                if kind == WorkType::Epic {
                    return h_flex().child(EpicLozenge::new(parent, parent_colour));
                }
                h_flex()
                    .gap_1p5()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(small_icon(kind.icon(cx)))
                    .child(div().min_w_0().truncate().child(parent))
            }))
            .when(!all_subtasks.is_empty(), |card| {
                let (expand, open) = (self.on_expand, self.on_subtask);
                let (is_expanded, selected) = (self.is_expanded, self.selected_subtask);
                let chosen = self.chosen_subtasks;
                card.child(subtasks(
                    all_subtasks,
                    is_expanded,
                    selected,
                    chosen,
                    (is_current, self.is_focused && is_on_subtask),
                    expand,
                    open,
                    self.on_menu.clone(),
                    self.grip.clone(),
                    cx,
                ))
            })
            // With everything hidden there is no empty line.
            .children((has_start || has_end).then(|| {
                // What doesn't fit next to the key goes below it, so the key can still be read.
                h_flex()
                    .flex_wrap()
                    .gap_1p5()
                    .when(has_start, |row| {
                        row.child(
                            h_flex()
                                .flex_auto()
                                .min_w_0()
                                .max_w_full()
                                .gap_1p5()
                                .children(type_icon)
                                .children(key_text),
                        )
                    })
                    .children(has_end.then(|| {
                        h_flex()
                            .flex_wrap()
                            .justify_end()
                            .ml_auto()
                            .max_w_full()
                            .gap_1p5()
                            .children(self.sign)
                            .children(signs)
                            .children(self.mark.map(|text| mark(text, cx)))
                            .children(priority.map(|(priority, name)| {
                                let icon = priority.icon(cx).into_any_element();
                                let label = format!("Priority: {name}");
                                value("priority", label, icon, is_current, self.on_edit.clone())
                            }))
                            .children(shows_person.then(|| {
                                let icon = person(assignee, cx).of(assignee_id);
                                let label = format!("Assignee: {who}");
                                let icon = icon.into_any_element();
                                value("assignee", label, icon, is_current, self.on_edit.clone())
                            }))
                    }))
            }))
            .children(linked.map(|all| {
                let is_tinted = ![roles.raised, roles.raised_hover].contains(&background);
                face::linked(all, is_current, is_tinted, self.on_links, cx)
            }))
            .children(
                face.agent
                    .as_ref()
                    .map(|it| face::agent_row(it, px(10.), cx)),
            )
            .when_some(self.on_click, |card, act| {
                card.on_open(move |click, window, cx| act(click, window, cx))
            })
            .when_some(self.grip, |card, grip| {
                card.on_drag(InHand, move |_, at, window, cx| {
                    (grip.lift)(None, at, window, cx)
                })
            })
            .when_some(self.on_menu, |card, act| {
                let more = Button::new("more")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::Ellipsis).text_color(roles.text_muted))
                    // Tab would otherwise stop at every card of the board.
                    .tab_stop(is_current)
                    .accessibility_label(format!("More actions for {key}"))
                    .tooltip("More actions")
                    .on_click({
                        let act = act.clone();
                        move |_, window, cx| act(&None, window, cx)
                    });
                let more = div()
                    .absolute()
                    .top_1()
                    .right_1()
                    .rounded(cx.theme().radius_tokens().sm)
                    .bg(match state {
                        CardState::Open | CardState::Chosen => roles.selected,
                        _ => hovered,
                    })
                    // The card would take this click too.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Over the summary, so on the selected card only for who can't hover.
                    .when(
                        !has_menu && !(is_current && window.last_input_was_keyboard()),
                        |more| more.invisible().group_hover("card", |more| more.visible()),
                    )
                    .child(more);
                card.group("card")
                    .relative()
                    .child(more)
                    .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                        act(&None, window, cx)
                    })
            })
            .test_support()
    }
}
