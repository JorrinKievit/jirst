//! A work item on a board: what a card shows, and how it looks.

use gpui_kit::{
    App, Bounds, ClickEvent, ElementId, FontWeight, IntoElement, MouseButton, Pixels, RenderOnce,
    Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        ActiveTheme, Icon, Sizable,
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
    board::{self, CardColour},
    facts::{Fact, Facts, Index},
    jql::Names,
    site::SiteUrl,
};

use crate::{
    theme::{ActiveRoles, lifted_shadow, raised_shadow, ring},
    ui::{Priority, TIGHT, WorkType, card_colour, name, person},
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
    /// A Sub-task has another parent than an epic.
    pub parent: Option<(WorkType, SharedString)>,
    pub is_done: bool,
    /// Where the key leads to.
    pub href: Option<SharedString>,
    /// The ones that aren't cards of their own.
    pub subtasks: Vec<Subtask>,
}

#[derive(Clone)]
pub struct Subtask {
    pub id: u64,
    pub key: SharedString,
    pub summary: SharedString,
    pub is_done: bool,
}

pub fn browse_url(site: &SiteUrl, key: &str) -> SharedString {
    format!("{site}/browse/{key}").into()
}

/// The icon of a work type. Unknown ones get the grey square.
pub fn work_type(item: &Facts, names: &Names) -> WorkType {
    let kind = item.first("issuetype");
    let Some(kind) = kind.and_then(|kind| names.work_type(&kind.id)) else {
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

fn summary(item: &Facts) -> SharedString {
    match item.get("summary") {
        Some(Fact::Text(summary)) => summary.clone().into(),
        // Jira doesn't allow it, but an empty card would be a riddle.
        _ => item.key.clone().into(),
    }
}

fn is_done(item: &Facts, names: &Names) -> bool {
    let status = item.first("status");
    status.is_some_and(|status| names.is_done(&status.id))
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
            None => (WorkType::Other, parent.name.clone().into()),
        }
    });
    let subtasks = card.subtasks.iter().filter_map(|id| {
        let item = index.item(*id)?;
        Some(Subtask {
            id: *id,
            key: item.key.clone().into(),
            summary: summary(item),
            is_done: is_done(item, names),
        })
    });
    Some(CardContent {
        key: item.key.clone().into(),
        summary: summary(item),
        work_type: work_type(item, names),
        priority,
        assignee: item.first("assignee").map(|it| it.name.clone().into()),
        parent,
        is_done: is_done(item, names),
        href: Some(browse_url(site, &item.key)),
        subtasks: subtasks.collect(),
    })
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum CardState {
    #[default]
    Rest,
    /// Open in the work item panel.
    Open,
    /// In the hand.
    Lifted,
}

type Act<T> = Box<dyn Fn(&T, &mut Window, &mut App)>;

/// A work item on a board.
#[derive(IntoElement)]
pub struct Card {
    id: ElementId,
    content: CardContent,
    state: CardState,
    is_focused: bool,
    is_expanded: bool,
    selected_subtask: Option<u64>,
    colour: Option<CardColour>,
    on_click: Option<Act<ClickEvent>>,
    on_expand: Option<Act<ClickEvent>>,
    on_subtask: Option<Act<u64>>,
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
            colour: None,
            on_click: None,
            on_expand: None,
            on_subtask: None,
        }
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

    /// Of the strip on the left. What it means is up to the person who chose it.
    pub fn colour(mut self, colour: Option<CardColour>) -> Card {
        self.colour = colour;
        self
    }

    pub fn on_click(mut self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Card {
        self.on_click = Some(Box::new(act));
        self
    }

    /// Opens or closes the list of sub-tasks.
    pub fn on_expand(mut self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Card {
        self.on_expand = Some(Box::new(act));
        self
    }

    /// Gets the id of a sub-task that was clicked.
    pub fn on_subtask(mut self, act: impl Fn(&u64, &mut Window, &mut App) + 'static) -> Card {
        self.on_subtask = Some(Box::new(act));
        self
    }
}

/// The button with "1 of 3 done", and the sub-tasks when it is open.
fn subtasks(
    all: Vec<Subtask>,
    is_expanded: bool,
    selected: Option<u64>,
    (is_current, has_ring): (bool, bool),
    on_expand: Option<Act<ClickEvent>>,
    on_subtask: Option<Act<u64>>,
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
        .when_some(on_expand, |toggle, act| toggle.on_click(act));
    let on_subtask = on_subtask.map(std::rc::Rc::new);
    let rows = all.into_iter().filter(|_| is_expanded);
    let rows = rows.map(|subtask| SubtaskRow {
        is_selected: selected == Some(subtask.id),
        has_ring: has_ring && selected == Some(subtask.id),
        subtask,
        is_current,
        on_click: on_subtask.clone(),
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
    /// Whether the keyboard is on the board, with this one selected.
    has_ring: bool,
    /// Whether it is in the card that the keyboard is on.
    is_current: bool,
    on_click: Option<std::rc::Rc<Act<u64>>>,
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
            let follow = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
                let is_focused = focus.is_focused(window);
                let had_focus = had_focus.update(cx, |had, _| std::mem::replace(had, is_focused));
                if is_focused && !had_focus {
                    window.request_autoscroll(bounds.dilate(px(4.)));
                }
            };
            canvas(follow, |_, _, _, _| {}).absolute().inset_0()
        };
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
            .aria_label(format!("{} {}", subtask.key, subtask.summary))
            .aria_description(if subtask.is_done { "Done" } else { "" })
            .aria_selected(self.is_selected)
            // As on a card. GPUI doesn't allow it on what has the focus itself.
            .when(self.is_selected && !has_focus, |row| {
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
                    .hover(|row| row.bg(roles.hover))
                    .active(|row| row.bg(roles.selected)),
            })
            // The card would take this click too.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(small_icon(WorkType::Subtask.icon(cx)))
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(roles.text_muted)
                    .when(subtask.is_done, |key| key.line_through())
                    .child(subtask.key),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(name("summary", subtask.summary)),
            )
            .when_some(self.on_click, |row, act| {
                row.on_click(move |_, window, cx| act(&subtask.id, window, cx))
            })
            .child(follow)
            .children(ring)
    }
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
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let roles = cx.roles();
        let CardContent {
            key,
            summary,
            work_type,
            priority,
            assignee,
            parent,
            is_done,
            href,
            subtasks: all_subtasks,
        } = self.content;
        // A sub-task that is open but not in view marks its parent.
        let mut has_selected = all_subtasks.iter().map(|it| Some(it.id));
        let has_selected = has_selected.any(|id| id == self.selected_subtask);
        let state = match self.state {
            CardState::Rest if has_selected && !self.is_expanded => CardState::Open,
            state => state,
        };
        // The keyboard is on the sub-task when you see it, and else on its card.
        let is_on_subtask = has_selected && self.is_expanded;
        let shadow = match state {
            _ if self.is_focused && !is_on_subtask => vec![ring(roles.accent_text, 2.)],
            CardState::Rest => raised_shadow(cx),
            CardState::Open => vec![ring(roles.accent_text, 1.)],
            CardState::Lifted => lifted_shadow(cx),
        };
        let background = match state {
            CardState::Open => roles.selected,
            _ => roles.raised,
        };
        let who = assignee.clone().unwrap_or("Unassigned".into());
        let label = format!("{key} {summary}");
        // What sighted people get from icons and colours.
        let mut description = vec![work_type.name().to_string()];
        description.extend(priority.iter().map(|(_, name)| format!("{name} priority")));
        description.push(who.to_string());
        description.extend(parent.iter().map(|(_, parent)| format!("Parent {parent}")));
        description.extend(is_done.then(|| "Done".into()));
        let strip = self.colour.map(|colour| card_colour(colour, cx));
        description.extend(strip.map(|(name, _)| format!("Card colour: {name}")));
        let key_text = Link::new("link")
            .min_w_0()
            .truncate()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(roles.text_muted)
            .text_decoration_0()
            .when(is_done, |key| key.line_through())
            .when_some(href, |link, href| link.href(href))
            .child(key);
        let key_text = div().id("key").min_w_0().child(key_text).test_support();
        v_flex()
            .id(self.id.clone())
            .role(Role::ListItem)
            .aria_label(label)
            .aria_description(description.join(", "))
            .aria_selected(state == CardState::Open)
            // For screen readers the keyboard is on this card, while it is on the board.
            .when(state == CardState::Open, |card| {
                card.aria_active_descendant()
            })
            .when_some(strip, |card, (_, colour)| {
                let strip = div().absolute().left_1().top_2p5().bottom_2p5().w_0p5();
                card.relative().child(strip.rounded_full().bg(colour))
            })
            .w_full()
            .p_2p5()
            .gap_1p5()
            .rounded(cx.theme().radius)
            .bg(background)
            .shadow(shadow)
            .when(state == CardState::Rest, |card| {
                card.hover(|card| card.bg(roles.raised_hover))
                    .active(|card| card.bg(roles.selected))
            })
            .child(
                div()
                    .text_sm()
                    .line_height(relative(TIGHT))
                    .line_clamp(4)
                    .text_ellipsis()
                    .child(summary),
            )
            .children(parent.map(|(kind, parent)| {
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
                card.child(subtasks(
                    all_subtasks,
                    is_expanded,
                    selected,
                    (
                        has_selected || state == CardState::Open,
                        self.is_focused && is_on_subtask,
                    ),
                    expand,
                    open,
                    cx,
                ))
            })
            .child(
                h_flex()
                    .gap_1p5()
                    .child(work_type.icon(cx))
                    .child(h_flex().flex_1().min_w_0().child(key_text))
                    .children(priority.map(|(priority, name)| {
                        div()
                            .id("priority")
                            .child(priority.icon(cx))
                            .tooltip(move |window, cx| {
                                Tooltip::new(format!("{name} priority")).build(window, cx)
                            })
                    }))
                    .child(
                        div()
                            .id("assignee")
                            .child(person(assignee, cx))
                            .tooltip(move |window, cx| Tooltip::new(who.clone()).build(window, cx)),
                    ),
            )
            .when_some(self.on_click, |card, act| card.on_click(act))
            .test_support()
    }
}
