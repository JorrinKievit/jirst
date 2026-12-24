//! Components that several screens share. `jirst gallery` shows them all.

use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, Hsla, IntoElement, RenderOnce,
    SharedString, Window,
    assets::IconName,
    component::{
        ActiveTheme, Icon, Selectable, Sizable, avatar::Avatar, button::Button, h_flex,
        input::Input, tooltip::Tooltip, v_flex,
    },
    div,
    prelude::*,
    px, relative,
};

use crate::{
    shell::thousands,
    theme::{ActiveRoles, Roles, focus_ring, lifted_shadow, raised_shadow, ring},
};

/// Line height of text that wraps in a small space, such as the summary on a card.
pub const TIGHT: f32 = 1.4;
/// Line height of text to read, such as a description.
pub const READING: f32 = 1.55;
/// Names from this many bytes can be cut off in a narrow place, so they get a tooltip.
/// Bytes, because letters that take more of them, like Japanese, are wider too.
pub const LONG_NAME: usize = 18;

/// A name on one line. One that may be cut off shows all of it in a tooltip.
/// Rows in a list need an id of their own, or their tooltips get in each other's way.
pub fn name(id: &'static str, name: impl Into<SharedString>) -> AnyElement {
    let name = name.into();
    let line = div().min_w_0().truncate().child(name.clone());
    if name.len() < LONG_NAME {
        return line.into_any_element();
    }
    line.id(id)
        .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
        .into_any_element()
}

/// A button that is on or off, such as a filter or a tab.
pub fn chosen(button: Button, on: bool, cx: &App) -> Button {
    button
        .selected(on)
        .when(on, |button| button.text_color(cx.roles().accent_text))
}

/// An input with something wrong in it. It stays red with the focus on it.
pub fn wrong(input: Input, focused: bool, cx: &App) -> gpui_kit::Div {
    let danger = cx.roles().danger;
    div()
        .relative()
        .child(input.focus_bordered(false).border_color(danger))
        .when(focused, |input| input.child(focus_ring(danger, cx)))
}

/// Jira gives every status one of these.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StatusCategory {
    ToDo,
    InProgress,
    Done,
}

/// A status, coloured by its category.
#[derive(IntoElement)]
pub struct Lozenge {
    name: SharedString,
    category: StatusCategory,
}

impl Lozenge {
    pub fn new(name: impl Into<SharedString>, category: StatusCategory) -> Lozenge {
        Lozenge {
            name: name.into(),
            category,
        }
    }
}

impl StatusCategory {
    /// Text and background.
    pub fn colors(self, roles: &Roles) -> (Hsla, Hsla) {
        match self {
            StatusCategory::ToDo => (roles.todo, roles.todo_tint),
            StatusCategory::InProgress => (roles.in_progress, roles.in_progress_tint),
            StatusCategory::Done => (roles.done, roles.done_tint),
        }
    }
}

impl RenderOnce for Lozenge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (text, tint) = self.category.colors(cx.roles());
        h_flex()
            .h_5()
            .min_w_0()
            .px_1p5()
            .rounded(cx.theme().radius_tokens().sm)
            .bg(tint)
            .text_color(text)
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            // In a button the line would be lower, and cut off the tails of letters.
            .line_height(px(20.))
            .child(name("status", self.name))
    }
}

/// Jira's own work types. A site can have others, and those are `Other`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WorkType {
    Epic,
    Story,
    Task,
    Bug,
    Subtask,
    Other,
}

impl WorkType {
    pub fn icon(self, cx: &App) -> Icon {
        let roles = cx.roles();
        let (icon, color) = match self {
            WorkType::Epic => (IconName::Zap, roles.epic),
            WorkType::Story => (IconName::Bookmark, roles.story),
            WorkType::Task => (IconName::SquareCheck, roles.task),
            WorkType::Bug => (IconName::Bug, roles.bug),
            WorkType::Subtask => (IconName::CornerDownRight, roles.task),
            WorkType::Other => (IconName::Square, roles.text_muted),
        };
        Icon::new(icon).size_3p5().text_color(color)
    }
}

/// Jira's own priorities.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    Highest,
    High,
    Medium,
    Low,
    Lowest,
}

impl Priority {
    pub fn name(self) -> &'static str {
        match self {
            Priority::Highest => "Highest",
            Priority::High => "High",
            Priority::Medium => "Medium",
            Priority::Low => "Low",
            Priority::Lowest => "Lowest",
        }
    }

    pub fn icon(self, cx: &App) -> Icon {
        let roles = cx.roles();
        let (icon, color) = match self {
            Priority::Highest => (IconName::ChevronsUp, roles.danger),
            Priority::High => (IconName::ChevronUp, roles.danger),
            Priority::Medium => (IconName::Equal, roles.warning),
            Priority::Low => (IconName::ChevronDown, roles.text_muted),
            Priority::Lowest => (IconName::ChevronsDown, roles.text_muted),
        };
        Icon::new(icon).size_4().text_color(color)
    }
}

/// Who a work item is assigned to, or an empty person for nobody.
pub fn person(name: Option<SharedString>, cx: &App) -> AnyElement {
    let roles = cx.roles();
    match name {
        Some(name) => Avatar::new().name(name).small().into_any_element(),
        None => h_flex()
            .size_6()
            .flex_shrink_0()
            .justify_center()
            .rounded_full()
            .bg(roles.pressed)
            .child(
                Icon::new(IconName::User)
                    .size_3p5()
                    .text_color(roles.text_muted),
            )
            .into_any_element(),
    }
}

/// The small heading above a group, such as "Starred" in the sidebar.
pub fn section(text: impl Into<SharedString>, cx: &App) -> gpui_kit::Div {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.roles().text_muted)
        .child(text.into())
}

/// Something that went wrong, with an icon so it doesn't depend on colour.
pub fn problem(text: impl Into<SharedString>, cx: &App) -> gpui_kit::Div {
    h_flex()
        .items_start()
        .gap_2()
        .text_sm()
        .text_color(cx.roles().danger)
        .child(Icon::new(IconName::CircleX).small().mt_1())
        .child(div().flex_1().min_w_0().child(text.into()))
}

/// What a card shows.
#[derive(Clone)]
pub struct CardContent {
    pub key: SharedString,
    pub summary: SharedString,
    pub work_type: WorkType,
    pub priority: Priority,
    pub assignee: Option<SharedString>,
    /// A Sub-task has another parent than an epic.
    pub parent: Option<(WorkType, SharedString)>,
    pub is_done: bool,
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

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A work item on a board.
#[derive(IntoElement)]
pub struct Card {
    id: ElementId,
    content: CardContent,
    state: CardState,
    is_focused: bool,
    on_click: Option<OnClick>,
}

impl Card {
    pub fn new(content: CardContent) -> Card {
        Card {
            id: ElementId::Name(format!("card-{}", content.key).into()),
            content,
            state: CardState::Rest,
            is_focused: false,
            on_click: None,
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

    pub fn on_click(mut self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Card {
        self.on_click = Some(Box::new(act));
        self
    }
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
        } = self.content;
        let shadow = match self.state {
            _ if self.is_focused => vec![ring(roles.accent_text, 2.)],
            CardState::Rest => raised_shadow(cx),
            CardState::Open => vec![ring(roles.accent_text, 1.)],
            CardState::Lifted => lifted_shadow(cx),
        };
        let background = match self.state {
            CardState::Open => roles.selected,
            _ => roles.raised,
        };
        let who = assignee.clone().unwrap_or("Unassigned".into());
        v_flex()
            .id(self.id.clone())
            .w_full()
            .p_2p5()
            .gap_1p5()
            .rounded(cx.theme().radius)
            .bg(background)
            .shadow(shadow)
            .when(self.state == CardState::Rest, |card| {
                card.hover(|card| card.bg(roles.raised_hover))
            })
            .child(
                div()
                    .text_sm()
                    .line_height(relative(TIGHT))
                    .line_clamp(3)
                    .text_ellipsis()
                    .child(summary),
            )
            .children(parent.map(|(kind, parent)| {
                h_flex()
                    .gap_1()
                    .text_xs()
                    .text_color(roles.text_muted)
                    .child(kind.icon(cx).size_3())
                    .child(div().min_w_0().truncate().child(parent))
            }))
            .child(
                h_flex()
                    .gap_1p5()
                    .child(work_type.icon(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(roles.text_muted)
                            .when(is_done, |key| key.line_through())
                            .child(key),
                    )
                    .child(div().id("priority").child(priority.icon(cx)).tooltip(
                        move |window, cx| {
                            Tooltip::new(format!("{} priority", priority.name())).build(window, cx)
                        },
                    ))
                    .child(
                        div()
                            .id("assignee")
                            .child(person(assignee, cx))
                            .tooltip(move |window, cx| Tooltip::new(who.clone()).build(window, cx)),
                    ),
            )
            .when_some(self.on_click, |card, act| card.on_click(act))
    }
}

/// The top of a column: its name, how many cards, and the limit from Jira if it is broken.
#[derive(IntoElement)]
pub struct ColumnHeader {
    name: SharedString,
    count: usize,
    limit: Limit,
}

/// The fewest and the most cards a column should have.
#[derive(Clone, Copy, Default)]
pub struct Limit {
    pub min: Option<usize>,
    pub max: Option<usize>,
}

impl ColumnHeader {
    pub fn new(name: impl Into<SharedString>, count: usize) -> ColumnHeader {
        ColumnHeader {
            name: name.into(),
            count,
            limit: Limit::default(),
        }
    }

    pub fn limit(mut self, limit: Limit) -> ColumnHeader {
        self.limit = limit;
        self
    }
}

impl Limit {
    /// What is wrong with this many cards.
    pub fn broken_by(self, count: usize) -> Option<String> {
        match self {
            Limit { max: Some(max), .. } if count > max => Some(format!("Max {max}")),
            Limit { min: Some(min), .. } if count < min => Some(format!("Min {min}")),
            _ => None,
        }
    }
}

impl RenderOnce for ColumnHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let roles = cx.roles();
        let broken = self.limit.broken_by(self.count);
        h_flex()
            .h_8()
            .px_2p5()
            .gap_2()
            .flex_shrink_0()
            .text_xs()
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name("column", self.name)),
            )
            .child(
                div()
                    .text_color(roles.text_muted)
                    .child(thousands(self.count as u64)),
            )
            .children(broken.map(|text| {
                h_flex()
                    .ml_auto()
                    .flex_shrink_0()
                    .gap_1()
                    .text_color(roles.warning)
                    .child(Icon::new(IconName::TriangleAlert).size_3())
                    .child(text)
            }))
    }
}

/// The trough that a column's cards lie in. The list in it adds `p_0p5`, room for the focus ring.
pub fn column(cx: &App) -> gpui_kit::Div {
    v_flex()
        .p_0p5()
        .rounded(cx.theme().radius_lg)
        .bg(cx.roles().sunken)
        .min_w(px(0.))
}
