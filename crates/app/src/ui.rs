//! Components that several screens share. `jirst gallery` shows them all.

use gpui_kit::{
    AnyElement, App, Bounds, Div, ElementId, Entity, FontWeight, Hsla, ImageSource,
    InteractiveElement, Interactivity, IntoElement, LineFragment, ObjectFit, Pixels, RenderOnce,
    Role, ScrollHandle, SharedString, Stateful, StyleRefinement, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, ElementExt, Icon, Selectable, Sizable,
        avatar::Avatar,
        button::{Button, ButtonVariants},
        calendar::{Calendar, CalendarState},
        dialog::Dialog,
        h_flex,
        input::Input,
        live_region::LiveRegion,
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
        v_flex,
    },
    div, font, img,
    prelude::*,
    px, relative, rems,
};

use jiff::civil::Weekday;
use jirst_core::board::CardColour;

use crate::{
    avatars::Avatars,
    fields::text::LONGEST,
    shell::thousands,
    theme::{ActiveRoles, Roles, focus_ring, tint_edge},
};

/// In front of every field to search in.
pub fn search_icon(cx: &App) -> Icon {
    let icon = Icon::new(IconName::Search).small();
    icon.text_color(cx.roles().text_muted)
}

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

/// That tooltip for a button: the name when it may be cut off, and else nothing.
pub fn if_long(name: &str) -> SharedString {
    match name.len() >= LONG_NAME {
        true => name.to_string().into(),
        false => SharedString::default(),
    }
}

/// For a button that opens a menu or popover, instead of `tooltip`.
pub trait Hint {
    /// A tooltip that goes when the menu opens, because it would be over it. Empty is none. The
    /// button needs a name of its own for a screen reader.
    fn hint(self, text: impl Into<SharedString>) -> Opener;
}

impl Hint for Button {
    fn hint(self, text: impl Into<SharedString>) -> Opener {
        Opener {
            button: self,
            hint: text.into(),
        }
    }
}

/// See [`Hint`].
#[derive(IntoElement)]
pub struct Opener {
    button: Button,
    hint: SharedString,
}

impl Styled for Opener {
    fn style(&mut self) -> &mut StyleRefinement {
        self.button.style()
    }
}

impl InteractiveElement for Opener {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.button.interactivity()
    }
}

impl Selectable for Opener {
    fn selected(mut self, selected: bool) -> Self {
        self.button = self.button.selected(selected);
        self
    }

    fn is_selected(&self) -> bool {
        self.button.is_selected()
    }

    fn open(mut self, open: bool) -> Self {
        self.button = self.button.open(open);
        self
    }

    fn is_open(&self) -> bool {
        self.button.is_open()
    }
}

impl DropdownMenu for Opener {}

impl RenderOnce for Opener {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        match self.button.is_open() || self.hint.is_empty() {
            true => self.button,
            false => self.button.tooltip(self.hint),
        }
    }
}

/// What the button that closes a dialog takes at the right of the title, with room beside it.
const CLOSE: Pixels = px(44.);
/// The space at the left of a dialog.
const DIALOG_EDGE: Pixels = px(16.);

/// For a dialog with a title that can be long.
pub trait Titled {
    /// The title and width. The title goes on below itself before it is under the button that
    /// closes the dialog. It stays plain text, because only that names a dialog for a screen
    /// reader, and GPUI Kit has no room to set beside it.
    fn titled(self, title: &str, width: Pixels, window: &Window, cx: &App) -> Self;
}

impl Titled for Dialog {
    fn titled(self, title: &str, width: Pixels, window: &Window, cx: &App) -> Self {
        self.title(title_lines(title, width, window, cx)).w(width)
    }
}

/// The title of a dialog with an end of line wherever it goes on below itself.
pub fn title_lines(title: &str, width: Pixels, window: &Window, cx: &App) -> String {
    // A small window makes the dialog narrower.
    let margin = cx.theme().spacing_tokens().lg;
    let shown = width.min(window.viewport_size().width - margin * 2.);
    let mut font = font(cx.theme().font_family.clone());
    font.weight = FontWeight::SEMIBOLD;
    let mut wrapper = cx.text_system().line_wrapper(font, window.rem_size());
    let fragments = [LineFragment::text(title)];
    let room = shown - DIALOG_EDGE - CLOSE;
    let mut lines = String::with_capacity(title.len());
    let mut from = 0;
    for end in wrapper.wrap_line(&fragments, room, Default::default()) {
        lines += title[from..end.ix].trim_end();
        lines.push('\n');
        from = end.ix;
    }
    lines += &title[from..];
    lines
}

/// Opens a web page. GPUI Kit's own `Link` can't be reached with Tab.
pub fn web_link(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    url: impl Into<String>,
) -> Button {
    let url = url.into();
    let link = Button::new(id).link().small().label(text);
    link.on_click(move |_, _, cx| cx.open_url(&url))
}

/// The summary of the work item that is open, also while someone changes it.
pub fn title<E: Styled>(text: E) -> E {
    text.text_xl()
        .line_height(relative(TIGHT))
        .font_weight(FontWeight::SEMIBOLD)
}

/// A text of at most this many lines, with all of it in a tooltip when it can be cut off.
pub fn clamped(id: &'static str, text: String, lines: usize) -> Stateful<Div> {
    let is_long = text.len() > lines * LONG_NAME || text.lines().count() > lines;
    let all = SharedString::from(text);
    div()
        .id(id)
        .min_w_0()
        .line_clamp(lines)
        .text_ellipsis()
        .child(all.clone())
        .when(is_long, |line| {
            line.tooltip(move |window, cx| Tooltip::new(all.clone()).build(window, cx))
        })
}

/// A button that is on or off, such as a filter or a tab.
pub fn chosen(button: Button, on: bool, cx: &App) -> Button {
    button
        .selected(on)
        .when(on, |button| button.text_color(cx.roles().accent_text))
}

/// The star of a thing such as a "board", to press.
pub fn star(id: SharedString, what: &str, name: &str, is_starred: bool, cx: &App) -> Button {
    let roles = cx.roles();
    let (icon, colour, label) = match is_starred {
        true => (IconName::StarFill, roles.star, "Remove star".to_string()),
        false => (
            IconName::Star,
            roles.line_input,
            format!("Star this {what}"),
        ),
    };
    Button::new(id)
        .ghost()
        .small()
        .icon(Icon::new(icon).text_color(colour))
        .accessibility_label(format!("{label}: {name}"))
        .tooltip(label)
}

/// An input with something wrong in it. It stays red with the focus on it.
pub fn wrong(input: Input, focused: bool, cx: &App) -> gpui_kit::Div {
    let danger = cx.roles().danger;
    div()
        .relative()
        .child(input.focus_bordered(false).border_color(danger))
        .when(focused, |input| input.child(focus_ring(danger, cx)))
}

/// How long a new summary is, once Jira finds it too long.
pub fn too_long(summary: &str, cx: &App) -> Option<AnyElement> {
    let length = summary.trim().chars().count();
    (length > LONGEST).then(|| {
        div()
            .id("summary-count")
            .role(Role::Alert)
            .aria_label(format!("{length} of {LONGEST} characters"))
            .test_support()
            .flex_shrink_0()
            .text_xs()
            .text_color(cx.roles().danger)
            .child(format!("{length}/{LONGEST}"))
            .into_any_element()
    })
}

/// `wrong` for a control that has no edge of its own to colour. It lies over the control.
pub fn wrong_control(control: AnyElement, focused: bool, cx: &App) -> gpui_kit::Div {
    let danger = cx.roles().danger;
    let edge = div().absolute().inset_0().border_1().border_color(danger);
    div()
        .relative()
        .child(control)
        .child(edge.rounded(cx.theme().radius))
        .when(focused, |control| control.child(focus_ring(danger, cx)))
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
    /// By Jira's key for it.
    pub fn of(key: Option<&str>) -> StatusCategory {
        match key {
            Some("done") => StatusCategory::Done,
            Some("indeterminate") => StatusCategory::InProgress,
            _ => StatusCategory::ToDo,
        }
    }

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
            .shadow(vec![tint_edge(text)])
            .text_color(text)
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            // In a button the line would be lower, and cut off the tails of letters.
            .line_height(rems(1.25))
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
    /// For screen readers, which don't get the icon.
    pub fn name(self) -> &'static str {
        match self {
            WorkType::Epic => "Epic",
            WorkType::Story => "Story",
            WorkType::Task => "Task",
            WorkType::Bug => "Bug",
            WorkType::Subtask => "Sub-task",
            WorkType::Other => "Work item",
        }
    }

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
    pub const ALL: [Priority; 5] = [
        Priority::Highest,
        Priority::High,
        Priority::Medium,
        Priority::Low,
        Priority::Lowest,
    ];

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

/// What to call a colour of a card, and how it looks.
pub fn card_colour(colour: CardColour, cx: &App) -> (&'static str, Hsla) {
    let roles = cx.roles();
    match colour {
        CardColour::Red => ("Red", roles.card_red),
        CardColour::Orange => ("Orange", roles.card_orange),
        CardColour::Yellow => ("Yellow", roles.card_yellow),
        CardColour::Green => ("Green", roles.card_green),
        CardColour::Teal => ("Teal", roles.card_teal),
        CardColour::Blue => ("Blue", roles.card_blue),
        CardColour::LightBlue => ("Light blue", roles.card_light_blue),
        CardColour::Purple => ("Purple", roles.card_purple),
        CardColour::Grey => ("Grey", roles.card_grey),
    }
}

/// That colour behind a row or cell of a list. [`format_fill`] makes the states of it.
///
/// [`format_fill`]: crate::theme::format_fill
pub fn format_colour(colour: CardColour, cx: &App) -> Hsla {
    let roles = cx.roles();
    match colour {
        CardColour::Red => roles.format_red,
        CardColour::Orange => roles.format_orange,
        CardColour::Yellow => roles.format_yellow,
        CardColour::Green => roles.format_green,
        CardColour::Teal => roles.format_teal,
        CardColour::Blue => roles.format_blue,
        CardColour::LightBlue => roles.format_light_blue,
        CardColour::Purple => roles.format_purple,
        CardColour::Grey => roles.format_grey,
    }
}

/// The square that shows a colour.
pub fn colour_square(colour: CardColour, cx: &App) -> Div {
    let shape = div().size_3p5().flex_shrink_0();
    let shape = shape.rounded(cx.theme().radius_tokens().sm);
    shape.bg(card_colour(colour, cx).1)
}

/// The square of a format rule: what it does to a row, in an edge that can be told apart.
pub fn format_square(colour: CardColour, cx: &App) -> Div {
    let edge = card_colour(colour, cx).1;
    let shape = colour_square(colour, cx).bg(format_colour(colour, cx));
    shape.border_2().border_color(edge)
}

/// That square as a button that opens the other colours. `name` stands next to it.
pub fn colour_button(
    id: SharedString,
    about: &str,
    name: Option<SharedString>,
    now: CardColour,
    square: fn(CardColour, &App) -> Div,
    choose: impl Fn(CardColour, &mut App) + Clone + 'static,
    cx: &App,
) -> AnyElement {
    let (now_name, _) = card_colour(now, cx);
    Button::new(id)
        .ghost()
        .small()
        .accessibility_label(format!("Colour of {about}: {now_name}"))
        .child(square(now, cx))
        .children(name.map(|name| div().ml_1().min_w_0().truncate().child(name)))
        .child(
            Icon::new(IconName::ChevronDown)
                .xsmall()
                .text_color(cx.roles().text_muted),
        )
        .hint(format!("{about}: {now_name}. Change colour"))
        .dropdown_menu(move |menu, _, cx| {
            CardColour::ALL.into_iter().fold(menu, |menu, colour| {
                let choose = choose.clone();
                let item = PopupMenuItem::element(move |_, cx| {
                    let line = h_flex().gap_2().child(square(colour, cx));
                    line.child(card_colour(colour, cx).0)
                });
                let item = item.accessibility_label(card_colour(colour, cx).0);
                let item = item.checked(colour == now);
                menu.item(item.on_click(move |_, _, cx| choose(colour, cx)))
            })
        })
        .into_any_element()
}

/// The colours that an epic can have, as Jira calls them.
pub const EPIC_COLOURS: [&str; 14] = [
    "purple",
    "blue",
    "green",
    "teal",
    "yellow",
    "orange",
    "grey",
    "dark_purple",
    "dark_blue",
    "dark_green",
    "dark_teal",
    "dark_yellow",
    "dark_orange",
    "dark_grey",
];

/// The colour of an epic: what to call it, how it looks, and the text on it.
pub fn epic_colour(colour: Option<&str>, cx: &App) -> (&'static str, Hsla, Hsla) {
    let roles = cx.roles();
    let (name, fill) = match colour {
        Some("blue") => ("Blue", roles.epic_blue),
        Some("green") => ("Green", roles.epic_green),
        Some("teal") => ("Teal", roles.epic_teal),
        Some("yellow") => ("Yellow", roles.epic_yellow),
        Some("orange") => ("Orange", roles.epic_orange),
        Some("grey") => ("Grey", roles.epic_grey),
        Some("dark_purple") => ("Dark purple", roles.epic_dark_purple),
        Some("dark_blue") => ("Dark blue", roles.epic_dark_blue),
        Some("dark_green") => ("Dark green", roles.epic_dark_green),
        Some("dark_teal") => ("Dark teal", roles.epic_dark_teal),
        Some("dark_yellow") => ("Dark yellow", roles.epic_dark_yellow),
        Some("dark_orange") => ("Dark orange", roles.epic_dark_orange),
        Some("dark_grey") => ("Dark grey", roles.epic_dark_grey),
        // Also without one.
        _ => ("Purple", roles.epic_purple),
    };
    let is_dark = colour.is_some_and(|it| it.starts_with("dark_"));
    let text = if is_dark {
        roles.on_accent
    } else {
        roles.on_epic
    };
    (name, fill, text)
}

/// The square in front of an epic.
pub fn epic_square(colour: Option<&str>, cx: &App) -> Div {
    let square = div().size_3().flex_shrink_0();
    square
        .rounded(cx.theme().radius_tokens().sm)
        .bg(epic_colour(colour, cx).1)
}

/// The name of an epic in its colour.
#[derive(IntoElement)]
pub struct EpicLozenge {
    name: SharedString,
    colour: Option<SharedString>,
}

impl EpicLozenge {
    pub fn new(name: impl Into<SharedString>, colour: Option<SharedString>) -> EpicLozenge {
        EpicLozenge {
            name: name.into(),
            colour,
        }
    }
}

impl RenderOnce for EpicLozenge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (_, fill, text) = epic_colour(self.colour.as_deref(), cx);
        div()
            .min_w_0()
            .px_1p5()
            .rounded(cx.theme().radius_tokens().sm)
            .bg(fill)
            .text_color(text)
            .text_xs()
            .line_height(rems(1.25))
            .truncate()
            .child(self.name)
    }
}

/// How a bar looks.
#[derive(Clone, Copy)]
pub struct Paint {
    pub fill: Hsla,
    /// Around it.
    pub edge: Hsla,
    pub text: Hsla,
}

/// The colour of an epic for a bar. The edge is the other one of the pair, pale or dark.
pub fn bar_colour(name: &str, cx: &App) -> Paint {
    let name = EPIC_COLOURS.into_iter().find(|it| *it == name);
    let name = name.unwrap_or("purple");
    let other = match name.strip_prefix("dark_") {
        Some(pale) => pale.to_string(),
        None => format!("dark_{name}"),
    };
    let (_, fill, text) = epic_colour(Some(name), cx);
    let edge = epic_colour(Some(&other), cx).1;
    Paint { fill, edge, text }
}

/// Who a work item is assigned to, or an empty person for nobody. Say with [`PersonIcon::of`]
/// which account it is: two people can have the same name.
pub fn person(name: Option<SharedString>, _: &App) -> PersonIcon {
    PersonIcon {
        name,
        account: None,
        is_tiny: false,
        is_large: false,
    }
}

#[derive(IntoElement)]
pub struct PersonIcon {
    name: Option<SharedString>,
    account: Option<SharedString>,
    is_tiny: bool,
    is_large: bool,
}

impl PersonIcon {
    /// At the top of a profile.
    pub fn large(mut self) -> PersonIcon {
        self.is_large = true;
        self
    }

    /// Fits in a bar of the timeline.
    pub fn tiny(mut self) -> PersonIcon {
        self.is_tiny = true;
        self
    }

    /// Shows the profile picture of this account in place of the initials, once it's there.
    pub fn of(mut self, account: Option<impl Into<SharedString>>) -> PersonIcon {
        self.account = account.map(Into::into);
        self
    }
}

impl RenderOnce for PersonIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let account = self.account.filter(|_| self.name.is_some());
        let picture = account.and_then(|account| Avatars::picture(&account, cx));
        // The initials stay until it is decoded, and when it can't be.
        let picture = picture.and_then(|picture| picture.use_render_image(window, cx));
        let roles = cx.roles();
        match self.name {
            Some(name) => Avatar::new()
                .name(name)
                .small()
                .when(self.is_tiny, |avatar| avatar.xsmall())
                .when(self.is_large, |avatar| avatar.with_size(px(56.)))
                // Its own sizes are in pixels, and don't grow on a wallboard.
                .when(window.rem_size() > px(16.), |avatar| {
                    avatar.with_size(window.rem_size() * 1.5)
                })
                .when_some(picture, |avatar, picture| {
                    avatar.src(ImageSource::Render(picture))
                })
                .into_any_element(),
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
}

/// The picture of a space, or its first letter. `address` is where Jira says the picture is.
#[derive(Clone, IntoElement)]
pub struct SpaceIcon {
    pub name: SharedString,
    pub address: Option<SharedString>,
}

impl RenderOnce for SpaceIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let picture = self.address.and_then(|it| Avatars::at(&it, cx));
        let picture = picture.and_then(|picture| picture.use_render_image(window, cx));
        let roles = cx.roles();
        let radius = cx.theme().radius_tokens().sm;
        let square = h_flex()
            .size_5()
            .flex_shrink_0()
            .justify_center()
            .rounded(radius)
            .border_1()
            .border_color(roles.line)
            .overflow_hidden();
        match picture {
            Some(picture) => square.child(
                img(ImageSource::Render(picture))
                    .size_full()
                    .rounded(radius)
                    .object_fit(ObjectFit::Cover),
            ),
            None => {
                let letter = self.name.chars().next().map(|it| it.to_uppercase());
                let letter = letter.map(|it| it.collect::<String>());
                square
                    .bg(roles.pressed)
                    .text_xs()
                    .text_color(roles.text)
                    .children(letter)
            }
        }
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

/// Keeps the row that Tab goes to in the rows that a virtual list draws, also after the wheel. Give
/// it what the list asks for. `count` is how many rows there are.
pub fn stay_in_view(cursor: &mut usize, drawn: &std::ops::Range<usize>, count: usize) {
    // To measure, the list asks for only the first row.
    let is_measuring = drawn.len() == 1 && count > 1;
    if !is_measuring && !drawn.contains(cursor) {
        // The first one can be cut off.
        *cursor = (drawn.start + 1).min(drawn.end.saturating_sub(1));
    }
}

/// With `JIRST_TIMING=1`, prints how long it takes from now until this is drawn.
pub fn time_until_drawn(what: &'static str, window: &Window) {
    if std::env::var_os("JIRST_TIMING").is_none() {
        return;
    }
    let started = std::time::Instant::now();
    // The first of these runs before the frame with the change in it, and the second after it.
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |_, _| {
            let time = started.elapsed().as_secs_f32() * 1000.;
            println!("{what} drawn after {time:.1} ms");
        });
    });
}

/// Something about what is above it that isn't as in Jira, on one line.
pub struct Note {
    pub text: SharedString,
    /// For the tooltip. Can be empty.
    pub detail: SharedString,
    /// Whether something is wrong, and not only different.
    pub is_problem: bool,
    pub button: Option<Button>,
}

/// At the left of the row that Enter chooses, in a line that is `relative`. The fill of such a row
/// alone is too faint in dark.
pub fn enter_bar(cx: &App) -> gpui_kit::Div {
    let bar = div().absolute().left(px(-6.)).top_1().bottom_1().w(px(2.));
    bar.rounded_full().bg(cx.roles().accent_text)
}

/// The calendar of GPUI Kit, to choose a day in.
pub fn month(state: &Entity<CalendarState>, first: Weekday, cx: &App) -> gpui_kit::Div {
    const NAMES: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
    let start = first.to_sunday_zero_offset() as usize;
    let names = (0..7).map(|at| {
        let name = NAMES[(start + at) % 7];
        div()
            .size_8()
            .flex()
            .items_center()
            .justify_center()
            .child(name)
    });
    // It draws them as something that is off, which is too faint to read. So over those.
    let names = h_flex()
        .absolute()
        .top(px(46.))
        .left_3()
        .right_3()
        .justify_around()
        .bg(cx.roles().menu)
        .text_xs()
        .text_color(cx.roles().text_muted)
        .children(names);
    let is_days = state.read(cx).view().is_day();
    let calendar = Calendar::new(state).first_day_of_week(first).border_0();
    div()
        .relative()
        .child(calendar)
        .children(is_days.then_some(names))
}

/// With `JIRST_TIMING=1`, prints how long after this moment the next frame is on the screen.
pub fn time_drawn(what: &'static str, window: &Window) {
    if std::env::var_os("JIRST_TIMING").is_none() {
        return;
    }
    let start = std::time::Instant::now();
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |_, _| {
            println!("{what} drawn after {} ms", start.elapsed().as_millis());
        });
        window.refresh();
    });
}

/// Scrolls as little as it takes to show all of something. For while it is laid out.
pub fn scroll_to(bounds: Bounds<Pixels>, scroll: &ScrollHandle, window: &mut Window) {
    let view = scroll.bounds();
    let over = (bounds.bottom() - view.bottom()).max(px(0.));
    let under = (view.top() - bounds.top()).max(px(0.));
    if over + under > px(0.) {
        let mut offset = scroll.offset();
        offset.y += under - over;
        scroll.set_offset(offset);
        // This frame has its place already, and a refresh does nothing while it is drawn.
        window.on_next_frame(|window, _| window.refresh());
    }
}

/// A row that scrolls into view when the keyboard gets in it.
pub fn follows_focus(
    id: impl Into<ElementId>,
    row: impl IntoElement,
    scroll: &ScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::Div {
    let state = window.use_keyed_state(id, cx, |_, cx| (cx.focus_handle(), false));
    let (focus, scroll) = (state.read(cx).0.clone(), scroll.clone());
    div()
        .track_focus(&focus)
        .child(row)
        .on_prepaint(move |bounds, window, cx| {
            let is_in = focus.contains_focused(window, cx) && window.last_input_was_keyboard();
            let was_in = state.update(cx, |state, _| std::mem::replace(&mut state.1, is_in));
            if is_in && !was_in {
                // With room for the ring around it.
                scroll_to(bounds.dilate(px(4.)), &scroll, window);
            }
        })
}

/// The lines below cards or rows. `None` without any.
pub fn notes_below(notes: Vec<Note>, cx: &App) -> Option<AnyElement> {
    if notes.is_empty() {
        return None;
    }
    let roles = cx.roles();
    let lines = notes.into_iter().enumerate().map(|(at, note)| {
        let icon = match note.is_problem {
            true => Icon::new(IconName::TriangleAlert).text_color(roles.warning),
            false => Icon::new(IconName::Info),
        };
        let detail = note.detail;
        h_flex()
            .max_w_full()
            .gap_1p5()
            .child(
                h_flex()
                    .id(("note", at))
                    .min_w_0()
                    .role(Role::Note)
                    .aria_label(note.text.clone())
                    .aria_description(detail.clone())
                    .gap_1p5()
                    .child(icon.size_3().flex_shrink_0())
                    .child(div().min_w_0().truncate().child(note.text))
                    .when(!detail.is_empty(), |line| {
                        line.tooltip(move |window, cx| {
                            Tooltip::new(detail.clone()).build(window, cx)
                        })
                    })
                    .test_support(),
            )
            .children(note.button)
    });
    let lines = h_flex()
        .flex_shrink_0()
        .flex_wrap()
        .px_4()
        .pb_2()
        .gap_x_4()
        .gap_y_1()
        .text_xs()
        .text_color(roles.text_muted)
        .children(lines);
    Some(lines.into_any_element())
}

/// Something that went wrong, with an icon so it doesn't depend on colour. A screen reader says it
/// when it comes, which `Role::Alert` alone doesn't do.
pub fn problem(text: impl Into<SharedString>, cx: &App) -> gpui_kit::Div {
    let text = text.into();
    let said = LiveRegion::new(text.clone(), text);
    h_flex()
        .items_start()
        .gap_2()
        .text_sm()
        .text_color(cx.roles().danger)
        .child(Icon::new(IconName::CircleX).small().mt_1())
        .child(div().flex_1().min_w_0().child(said))
}

/// The top of a column: its name, how many cards, and the limit from Jira if it is broken.
#[derive(IntoElement)]
pub struct ColumnHeader {
    name: SharedString,
    count: usize,
    /// Of how many, while a filter hides some.
    total: Option<usize>,
    broken: Option<String>,
    sign: Option<AnyElement>,
    action: Option<AnyElement>,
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
            total: None,
            broken: None,
            sign: None,
            action: None,
        }
    }

    /// Something small after the count.
    pub fn sign(mut self, sign: Option<impl IntoElement>) -> ColumnHeader {
        self.sign = sign.map(IntoElement::into_any_element);
        self
    }

    pub fn total(mut self, total: Option<usize>) -> ColumnHeader {
        self.total = total;
        self
    }

    /// What [`Limit::broken_by`] said.
    pub fn broken(mut self, broken: Option<String>) -> ColumnHeader {
        self.broken = broken;
        self
    }

    /// A small button on the right.
    pub fn action(mut self, action: impl IntoElement) -> ColumnHeader {
        self.action = Some(action.into_any_element());
        self
    }
}

impl Limit {
    /// What is wrong with this many cards.
    pub fn broken_by(self, count: usize) -> Option<String> {
        match self {
            Limit { max: Some(max), .. } if count > max => Some(format!("max {max}")),
            Limit { min: Some(min), .. } if count < min => Some(format!("min {min}")),
            _ => None,
        }
    }
}

/// Such as "7", "3 of 7" or "5, max 4".
pub fn count_text(count: usize, total: Option<usize>, broken: Option<&str>) -> String {
    let mut text = thousands(count as u64);
    if let Some(total) = total {
        text += &format!(" of {}", thousands(total as u64));
    }
    if let Some(broken) = broken {
        text += &format!(", {broken}");
    }
    text
}

impl RenderOnce for ColumnHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let roles = cx.roles();
        let count = count_text(self.count, self.total, self.broken.as_deref());
        h_flex()
            .id("header")
            .role(Role::Heading)
            .aria_label(format!("{}: {count}", self.name))
            .h_8()
            .pl_2p5()
            .pr_1()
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
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .text_color(roles.text_muted)
                    .when(self.broken.is_some(), |line| {
                        line.text_color(roles.warning)
                            .child(Icon::new(IconName::TriangleAlert).size_3())
                    })
                    .child(count),
            )
            .children(self.sign)
            .children(self.action.map(|action| div().ml_auto().child(action)))
            .test_support()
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
