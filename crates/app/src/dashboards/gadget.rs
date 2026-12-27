//! One gadget: its frame, and in it the content or why there is none. The frame keeps its size
//! while it is open, so nothing moves when content comes.

use std::{cell::Cell, rc::Rc, sync::Arc};

use chrono::{DateTime, Utc};
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, Context, CursorStyle, Entity, FocusHandle, Focusable,
    FontWeight, Hsla, IntoElement, Pixels, Render, Role, ScrollHandle, SharedString, Subscription,
    WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Escape, Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        scroll::{Scrollbar, ScrollbarMode},
        v_flex,
    },
    div, point,
    prelude::*,
    px,
};
use jirst_core::{
    dashboards::{
        Content, Filled, Gadget, GadgetColour, Kind, Problem, Setup, SetupFrom, SetupState,
    },
    model::RefKind,
    query::AnsweredBy,
};

use super::{
    Known,
    edit::{self, Held, What},
    gadgets::{self, Around, GadgetSize, GadgetView, report, shown_items},
    page::DashboardPage,
};
use crate::{
    all_work::Search,
    shell::{Shell, ago, thousands},
    theme::{ActiveRoles, raised_shadow},
    ui::{Hint, Note, name, notes_below},
};

/// The title with the line below it.
pub const HEAD: Pixels = px(42.);
/// Narrower than this, a gadget leaves something out.
const NARROW: Pixels = px(440.);
/// Room around the content.
const EDGE: Pixels = px(12.);
/// A gadget without content is never lower, so a sentence with a button always fits.
const LOWEST: Pixels = px(144.);
/// The same with content, which is one line at least.
const ONE_LINE: Pixels = px(96.);
/// What doesn't fit scrolls.
const HIGHEST: Pixels = px(480.);
/// What the title and the space around the content take of a gadget on a wallboard.
const ABOVE: Pixels = px(54.);

/// How a gadget looks, from Jira's name for the colour.
pub fn colour(colour: GadgetColour, cx: &App) -> (&'static str, Hsla) {
    let roles = cx.roles();
    match colour {
        GadgetColour::Blue => ("Blue", roles.card_blue),
        GadgetColour::Red => ("Red", roles.card_red),
        GadgetColour::Yellow => ("Yellow", roles.card_yellow),
        GadgetColour::Green => ("Green", roles.card_green),
        GadgetColour::Cyan => ("Cyan", roles.card_teal),
        GadgetColour::Purple => ("Purple", roles.card_purple),
        GadgetColour::Gray => ("Grey", roles.card_grey),
        GadgetColour::White => ("White", roles.line),
    }
}

/// Scrolls until this is in view, and says how far it went.
pub fn scroll_to(scroll: &ScrollHandle, at: Bounds<Pixels>) -> Pixels {
    let (view, offset) = (scroll.bounds(), scroll.offset());
    let by = if at.top() < view.top() + EDGE {
        view.top() + EDGE - at.top()
    } else if at.bottom() > view.bottom() - EDGE {
        view.bottom() - EDGE - at.bottom()
    } else {
        return px(0.);
    };
    let to = (offset.y + by).clamp(-scroll.max_offset().y, px(0.));
    scroll.set_offset(point(offset.x, to));
    to - offset.y
}

/// What to do about a gadget that shows nothing.
enum Way {
    Nothing,
    Browser,
    /// The id and name of each that someone can choose.
    Sprints(Vec<(u64, String)>),
    /// Set it up here.
    Choose,
}

/// Someone gives it another title.
struct Renaming {
    input: Entity<InputState>,
    _listening: Subscription,
}

/// The height of this many notes, when each has a line of its own.
pub fn notes_take(count: usize) -> Pixels {
    match count {
        0 => px(0.),
        count => px(12. + 24. * count as f32),
    }
}

/// The place of a gadget on a wallboard.
#[derive(Clone, Copy, PartialEq)]
pub struct Wall {
    pub width: Pixels,
    pub height: Pixels,
    /// How much larger than usual everything is.
    pub scale: f32,
}

pub struct GadgetFrame {
    page: WeakEntity<DashboardPage>,
    shell: WeakEntity<Shell>,
    pub gadget: Gadget,
    /// Of the dashboard.
    url: SharedString,
    /// `None` when Jirst can't draw it.
    view: Option<Box<dyn GadgetView>>,
    known: Option<Arc<Known>>,
    content: Option<Rc<Content>>,
    /// The one that someone chose of those that are active, for as long as the dashboard is open.
    pub sprint: Option<u64>,
    pub as_table: bool,
    /// Goes up when there is something else to show.
    version: u64,
    width: Pixels,
    wall: Option<Wall>,
    pub is_folded: bool,
    is_offline: bool,
    /// It takes so long that someone wonders.
    is_slow: bool,
    /// Its height while it isn't folded.
    pub height: Pixels,
    /// What the content turned out to need.
    needs: Rc<Cell<Pixels>>,
    /// It has a new setup, so it takes the height of its content as soon as that is there.
    is_guess: bool,
    pub focus: FocusHandle,
    scroll: ScrollHandle,
    is_editing: bool,
    can_drag: bool,
    /// It only shows what a setup does, in the form for that.
    is_example: bool,
    /// It is part of a text, which has room for all of it.
    is_in_text: bool,
    /// Where the keyboard is, until the text scrolls to it.
    finds: Rc<Cell<Option<Bounds<Pixels>>>>,
    renaming: Option<Renaming>,
    _focused: Subscription,
    #[cfg(test)]
    pub drawn: usize,
}

impl GadgetFrame {
    pub fn new(
        page: WeakEntity<DashboardPage>,
        shell: WeakEntity<Shell>,
        gadget: Gadget,
        url: SharedString,
        height: Option<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> GadgetFrame {
        let focus = cx.focus_handle();
        let focused = cx.on_focus_in(&focus, window, |this, window, cx| {
            if window.last_input_was_keyboard() {
                let (page, id) = (this.page.clone(), this.gadget.id);
                cx.defer(move |cx| drop(page.update(cx, |page, cx| page.reveal(id, cx))));
            }
        });
        let view = match &gadget.kind {
            Kind::Known(kind) => Some(gadgets::view(kind)),
            Kind::Browser { .. } => None,
        };
        let mut frame = GadgetFrame {
            page,
            shell,
            url,
            view,
            known: None,
            content: None,
            sprint: None,
            as_table: false,
            version: 0,
            width: px(0.),
            wall: None,
            is_folded: false,
            is_offline: false,
            is_slow: false,
            height: LOWEST,
            needs: Rc::default(),
            is_guess: false,
            focus,
            scroll: ScrollHandle::new(),
            is_editing: false,
            can_drag: false,
            is_example: false,
            is_in_text: false,
            finds: Rc::default(),
            renaming: None,
            _focused: focused,
            #[cfg(test)]
            drawn: 0,
            gadget,
        };
        frame.height = height.unwrap_or_else(|| frame.usual_height());
        frame
    }

    /// Without a title and without a dashboard.
    pub fn example(
        shell: WeakEntity<Shell>,
        gadget: Gadget,
        url: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> GadgetFrame {
        let nowhere = WeakEntity::new_invalid();
        let frame = GadgetFrame::new(nowhere, shell, gadget, url, None, window, cx);
        GadgetFrame {
            is_example: true,
            ..frame
        }
    }

    /// Only what is in it, as wide as the text around it and as high as it needs.
    pub fn in_text(
        shell: WeakEntity<Shell>,
        gadget: Gadget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> GadgetFrame {
        let frame = GadgetFrame::example(shell, gadget, SharedString::default(), window, cx);
        GadgetFrame {
            is_in_text: true,
            ..frame
        }
    }

    /// Whether it can show its numbers in two ways.
    pub fn has_chart(&self) -> bool {
        self.view.as_ref().is_some_and(|it| it.has_chart())
    }

    pub fn set_editing(&mut self, is_editing: bool, can_drag: bool, cx: &mut Context<Self>) {
        if (self.is_editing, self.can_drag) != (is_editing, can_drag) {
            (self.is_editing, self.can_drag) = (is_editing, can_drag);
            if !is_editing {
                self.renaming = None;
            }
            cx.notify();
        }
    }

    pub fn start_renaming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(renaming) = &self.renaming {
            return renaming.input.focus_handle(cx).focus(window, cx);
        }
        if !self.is_editing || self.is_offline {
            return;
        }
        let title = self.title();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(title));
        let listening = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            // Without a connection it stays there, and the bar says that it needs one.
            if let InputEvent::PressEnter { .. } | InputEvent::Blur = event
                && !this.is_offline
            {
                this.stop_renaming(true, window, cx);
            }
        });
        input.update(cx, |input, cx| {
            let end = input.value().len();
            input.set_selected_range(0..end, cx);
        });
        input.focus_handle(cx).focus(window, cx);
        self.renaming = Some(Renaming {
            input,
            _listening: listening,
        });
        cx.notify();
    }

    /// The new title that someone is typing.
    pub fn typed_title(&self, cx: &App) -> Option<String> {
        let title = self.renaming.as_ref()?.input.read(cx).value().to_string();
        let is_new = !title.trim().is_empty() && title.trim() != self.title().trim();
        is_new.then_some(title)
    }

    fn stop_renaming(&mut self, saves: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Leaving the input is a second reason to stop.
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        cx.notify();
        if renaming.input.focus_handle(cx).is_focused(window) {
            self.focus.focus(window, cx);
        }
        if !saves {
            return;
        }
        let title = renaming.input.read(cx).value().to_string();
        let (page, id) = (self.page.clone(), self.gadget.id);
        window.defer(cx, move |window, cx| {
            let _ = page.update(cx, |page, cx| {
                page.change_look(id, Some(title), None, window, cx);
            });
        });
    }

    /// Until someone saw its content once.
    pub fn usual_height(&self) -> Pixels {
        match (&self.view, &self.gadget.setup) {
            (Some(view), SetupState::Ready { setup, .. }) => {
                view.usual_height(setup) + HEAD + EDGE * 2.
            }
            _ => LOWEST,
        }
        .clamp(LOWEST, HIGHEST)
    }

    /// Whether it has what it shows, or never will.
    pub fn is_filled(&self) -> bool {
        self.asks().is_none() || self.content.is_some()
    }

    /// The setup, when there is something to work out.
    pub fn asks(&self) -> Option<Setup> {
        self.setup()
            .filter(|_| self.view.is_some() && !self.is_folded)
    }

    /// With the sprint that someone chose here.
    pub fn setup(&self) -> Option<Setup> {
        let SetupState::Ready { setup, .. } = &self.gadget.setup else {
            return None;
        };
        let mut setup = setup.clone();
        setup.sprint = setup.sprint.or(self.sprint);
        Some(setup)
    }

    /// `None` asks again which one.
    pub fn choose_sprint(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        self.sprint = id;
        self.content = None;
        self.version += 1;
        let page = self.page.clone();
        // It looks at this frame, which is busy now.
        cx.defer(move |cx| drop(page.update(cx, |page, cx| page.fill(None, cx))));
        cx.notify();
    }

    /// Someone moved it, or gave it another title or setup.
    pub fn set_gadget(&mut self, gadget: Gadget, cx: &mut Context<Self>) {
        if self.gadget == gadget {
            return;
        }
        let is_set_up = self.gadget.setup != gadget.setup;
        if is_set_up {
            // An example keeps the last one until the next one is there, so it doesn't flash.
            if !self.is_example {
                self.content = None;
            }
            self.sprint = None;
            // It starts again, with the rows that it shows first.
            if let Kind::Known(kind) = &gadget.kind {
                self.view = Some(gadgets::view(kind));
            }
            self.version += 1;
        }
        self.gadget = gadget;
        if is_set_up {
            // The old height is for other content.
            self.height = self.usual_height();
            self.is_guess = true;
            self.measure_again();
        }
        cx.notify();
    }

    pub fn fits(&mut self, width: Pixels, cx: &mut Context<Self>) {
        if self.width != width {
            self.width = width;
            cx.notify();
        }
    }

    pub fn put_on_wall(&mut self, wall: Wall, cx: &mut Context<Self>) {
        if self.wall != Some(wall) {
            self.wall = Some(wall);
            cx.notify();
        }
    }

    /// An empty place, which only shows while someone edits the dashboard.
    pub fn is_spacer(&self) -> bool {
        matches!(&self.gadget.kind, Kind::Known(kind) if kind.id == "spacer-gadget")
    }

    /// Of the dashboard, which can move.
    pub fn set_url(&mut self, url: SharedString, cx: &mut Context<Self>) {
        if self.url != url {
            self.url = url;
            cx.notify();
        }
    }

    /// Scrolls to something in here, and the dashboard too.
    pub fn reveal(&mut self, at: Bounds<Pixels>, cx: &mut Context<Self>) {
        if self.is_in_text {
            self.finds.set(Some(at));
            return cx.notify();
        }
        let by = scroll_to(&self.scroll, at);
        let at = Bounds::new(point(at.left(), at.top() + by), at.size);
        if let Some(page) = self.page.upgrade() {
            // It can scroll to this gadget first, and then this is somewhere else.
            let was = page.read(cx).scrolled();
            cx.defer(move |cx| page.update(cx, |page, cx| page.show_place(at, was, cx)));
        }
        cx.notify();
    }

    pub fn set_offline(&mut self, is_offline: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_offline != is_offline {
            self.is_offline = is_offline;
            cx.notify();
            // Someone left the title when it couldn't be saved.
            let is_left = |it: &Renaming| !it.input.focus_handle(cx).is_focused(window);
            if !is_offline && self.renaming.as_ref().is_some_and(is_left) {
                self.stop_renaming(true, window, cx);
            }
        }
    }

    pub fn is_slow(&mut self, cx: &mut Context<Self>) {
        self.is_slow = true;
        if self.content.is_none() {
            cx.notify();
        }
    }

    /// Takes the newest content. When that looks the same, nothing is drawn.
    pub fn show(
        &mut self,
        content: impl Into<Rc<Content>>,
        known: Arc<Known>,
        cx: &mut Context<Self>,
    ) {
        let content = content.into();
        let is_same = self.content.as_ref().is_some_and(|old| *old == content)
            && self.known.as_ref().is_some_and(|old| {
                let mut items = shown_items(&content.filled).into_iter();
                items.all(|id| old.index.item(id) == known.index.item(id))
            });
        self.known = Some(known);
        if !is_same {
            self.content = Some(content);
            self.version += 1;
            if self.is_guess {
                self.measure_again();
            }
            cx.notify();
        }
    }

    /// Something that content doesn't tell can be different, such as a name or how long ago
    /// something was.
    pub fn draw_again(&mut self, cx: &mut Context<Self>) {
        self.version += 1;
        cx.notify();
    }

    /// Does something with what is in the frame.
    pub fn with_view(&mut self, act: impl FnOnce(&mut dyn GadgetView), cx: &mut Context<Self>) {
        if let Some(view) = &mut self.view {
            act(&mut **view);
            cx.notify();
        }
    }

    /// The next time it is drawn, also if it is as high as now.
    pub fn measure_again(&self) {
        self.needs.set(px(0.));
    }

    /// How high it wants to be, once its content is there.
    pub fn wanted(&self) -> Option<Pixels> {
        let has_all = self.content.is_some() && !self.is_folded;
        let needs = Some(self.needs.get()).filter(|it| has_all && *it > px(0.))?;
        let lowest = match self.trouble() {
            Some(_) => LOWEST,
            None => ONE_LINE,
        };
        Some((needs + HEAD + EDGE * 2.).clamp(lowest, HIGHEST))
    }

    /// Takes that height now, if the one it has is a guess for a new setup. With `for_now` it
    /// does that again when the content turns out higher or lower.
    pub fn settle(&mut self, wanted: Pixels, for_now: bool, cx: &mut Context<Self>) -> bool {
        // While Jira answers, there is only a message.
        if !self.is_guess || self.trouble().is_some() {
            return false;
        }
        self.is_guess = for_now;
        if self.height == wanted {
            return false;
        }
        self.height = wanted;
        cx.notify();
        true
    }

    pub fn title(&self) -> SharedString {
        let title = self.gadget.title.clone();
        let own = || match &self.gadget.kind {
            Kind::Known(kind) => kind.name.to_string(),
            Kind::Browser { name } if name.is_empty() => "Gadget".into(),
            Kind::Browser { name } => name.clone(),
        };
        title.unwrap_or_else(own).into()
    }

    #[cfg(test)]
    pub fn filled(&self) -> Option<&Filled> {
        self.content.as_ref().map(|it| &it.filled)
    }

    fn head(&self, title: SharedString, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = self.gadget.id;
        let (icon, label) = match self.is_folded {
            true => (IconName::ChevronRight, "Unfold"),
            false => (IconName::ChevronDown, "Fold"),
        };
        let fold = Button::new(("fold", id))
            .ghost()
            .xsmall()
            .icon(Icon::new(icon).text_color(cx.roles().text_muted))
            .tooltip(label)
            .accessibility_label(format!("{label} {title}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                let page = this.page.clone();
                // It looks at this frame, which is busy now.
                cx.defer(move |cx| drop(page.update(cx, |page, cx| page.fold(id, cx))));
            }));
        let jql = self.content.as_ref().and_then(|it| it.jql.clone());
        let (shell, url) = (self.shell.clone(), self.url.clone());
        let has_chart = self.has_chart();
        let has_content = self.trouble().is_none() && self.content.is_some();
        let (page, as_table) = (self.page.clone(), self.as_table);
        let about = match (&self.gadget.kind, self.setup(), &self.content) {
            (Kind::Known(kind), Some(setup), Some(content)) if has_content => {
                Some((*kind, setup, content.clone()))
            }
            _ => None,
        };
        let more = Button::new(("more-gadget", id))
            .ghost()
            .xsmall()
            .icon(Icon::new(IconName::Ellipsis).text_color(cx.roles().text_muted))
            .accessibility_label(format!("More actions for {title}"))
            .hint("More actions")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                let menu = edit::gadget_menu(menu, &page, id, window, cx);
                let menu = menu.separator();
                let all = jql.clone().map(|jql| {
                    let shell = shell.clone();
                    PopupMenuItem::new("Show in All work").on_click(move |_, window, cx| {
                        let search = Search {
                            jql: jql.clone(),
                            base: None,
                        };
                        let _ = shell.update(cx, |shell, cx| shell.search_for(search, window, cx));
                    })
                });
                let page = page.clone();
                let flip = (has_chart && has_content).then(|| {
                    let name = match as_table {
                        true => "Show as chart",
                        false => "Show as table",
                    };
                    PopupMenuItem::new(name).on_click(move |_, _, cx| {
                        let _ = page.update(cx, |page, cx| page.flip_table(id, cx));
                    })
                });
                let to = about.as_ref().and_then(|(kind, setup, content)| {
                    let board = shell.upgrade().and_then(|it| it.read(cx).last_board());
                    report(kind, setup, &content.filled, board)
                });
                let report = to.map(|to| {
                    let shell = shell.clone();
                    PopupMenuItem::new("Open as report").on_click(move |_, window, cx| {
                        let to = to.clone();
                        let _ = shell.update(cx, |shell, cx| shell.go(to, window, cx));
                    })
                });
                let url = url.clone();
                let browser = PopupMenuItem::new("Open in browser");
                let browser = browser.on_click(move |_, _, cx| cx.open_url(&url));
                let own = [flip, report, all].into_iter().flatten();
                own.fold(menu, |menu, item| menu.item(item)).item(browser)
            });
        let (_, colour) = colour(self.gadget.colour, cx);
        let held = Held {
            what: What::Gadget(id),
            name: title.clone(),
        };
        let page = self.page.clone();
        let shown = match &self.renaming {
            Some(renaming) => div()
                .flex_1()
                .min_w_0()
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.stop_renaming(false, window, cx);
                }))
                .child(
                    Input::new(&renaming.input)
                        .id("gadget-name")
                        .aria_label("Title")
                        .small(),
                )
                .into_any_element(),
            None => div()
                .id(("gadget-title", id))
                .role(Role::Heading)
                .aria_label(title.clone())
                .test_support()
                .flex_1()
                .min_w_0()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .when(self.is_editing, |it| {
                    it.on_click(cx.listener(|this, _, window, cx| {
                        this.start_renaming(window, cx);
                    }))
                })
                .child(name("title", title))
                .into_any_element(),
        };
        let can_drag = self.can_drag && self.renaming.is_none();
        v_flex()
            .flex_shrink_0()
            .h(HEAD)
            .child(
                h_flex()
                    .id(("gadget-head", id))
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .pl_1p5()
                    .pr_2()
                    .gap_1()
                    .when(can_drag, |head| {
                        head.cursor(CursorStyle::OpenHand)
                            .on_drag(held, move |held, _, _, cx| {
                                let what = held.what;
                                let _ = page.update(cx, |page, cx| page.pick_up(what, cx));
                                cx.new(|_| held.clone())
                            })
                    })
                    .child(fold)
                    .child(shown)
                    .child(more),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .mx_3()
                    .h(px(2.))
                    .rounded_full()
                    .bg(colour),
            )
    }

    /// Why there is no content.
    fn trouble(&self) -> Option<(SharedString, SharedString, Way)> {
        let said = |title: &str, text: &str, way: Way| {
            Some((title.to_string().into(), text.to_string().into(), way))
        };
        let kind = match &self.gadget.kind {
            Kind::Browser { .. } => {
                let title = format!("{} only works in Jira", self.title());
                return said(
                    &title,
                    "It belongs to an add-on, or to Jira itself.",
                    Way::Browser,
                );
            }
            Kind::Known(kind) => kind,
        };
        if let SetupState::Asks { .. } = self.gadget.setup {
            let title = match self.is_example {
                true => "Choose what this shows",
                false => "Jirst doesn't know what this should show",
            };
            return said(title, kind.about, Way::Choose);
        }
        let Some(content) = &self.content else {
            return match self.is_slow {
                true => said("Working this out", "", Way::Nothing),
                false => None,
            };
        };
        let Filled::Problem(problem) = &content.filled else {
            return None;
        };
        let needs_jira = |busy: &str| match self.is_offline {
            true => said(
                "Waiting for a connection",
                "Only Jira can answer this.",
                Way::Nothing,
            ),
            false => said(busy, "", Way::Nothing),
        };
        match problem {
            Problem::FilterNotShared => said(
                "This filter isn't shared with you",
                "Ask its owner to share it. It may also have been deleted.",
                Way::Browser,
            ),
            Problem::Gone(kind) => {
                let title = match kind {
                    RefKind::Space => "The space of this gadget is gone",
                    RefKind::Board => "The board of this gadget is gone",
                    RefKind::Sprint => "The sprint of this gadget is gone",
                    _ => "What this gadget shows is gone",
                };
                said(title, "It was deleted, or you can't see it.", Way::Browser)
            }
            Problem::NeedsJira { .. } => needs_jira("Jira is answering this"),
            Problem::BoardComing => needs_jira("Getting this board from Jira"),
            Problem::Refused(why) => said("Jira doesn't accept this query", why, Way::Browser),
            Problem::HistoryComing(count) => {
                let text = format!("Of {}.", crate::edit::many::work_items(*count));
                said("The history is still coming in", &text, Way::Nothing)
            }
            Problem::NoSprint => said(
                "No active sprint",
                "This shows something when a sprint starts.",
                Way::Nothing,
            ),
            Problem::WhichSprint(all) => said(
                "More than one sprint is active",
                "Choose the one to show here.",
                Way::Sprints(all.clone()),
            ),
            Problem::Unreadable => said(
                "The local copy can't be read",
                "Something that this gadget needs is damaged. The others go on.",
                Way::Browser,
            ),
            Problem::NotSetUp => said(
                "Jirst doesn't know what this should show",
                kind.about,
                Way::Choose,
            ),
        }
    }

    fn say(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (title, text, way) = self.trouble()?;
        let sprints = match &way {
            // In the form there is a field for it.
            Way::Sprints(all) if !self.is_example => &all[..],
            _ => &[],
        };
        let is_wall = self.wall.is_some();
        let text = match way {
            Way::Sprints(_) if is_wall => {
                "Choose one on the dashboard, and start the wallboard from there.".into()
            }
            _ => text,
        };
        let sprints = sprints.iter().filter(|_| !is_wall).map(|(id, name)| {
            let id = *id;
            Button::new(("choose-sprint", id))
                .outline()
                .small()
                .max_w_full()
                .accessibility_label(name.clone())
                .child(div().min_w_0().truncate().child(name.clone()))
                .on_click(cx.listener(move |this, _, _, cx| this.choose_sprint(Some(id), cx)))
        });
        let sprints: Vec<_> = sprints.collect();
        let url = self.url.clone();
        // Nobody can press it on a wall, and an example only shows.
        let can_press = !is_wall && !self.is_example;
        let (page, id) = (self.page.clone(), self.gadget.id);
        let choose = (matches!(way, Way::Choose) && can_press).then(|| {
            Button::new(("choose-setup", id))
                .small()
                .label("Choose")
                .accessibility_label(format!("Choose what {} shows", self.title()))
                .on_click(move |_, window, cx| {
                    let _ = page.update(cx, |page, cx| page.set_up(id, window, cx));
                })
        });
        let leads_on = matches!(way, Way::Browser | Way::Choose) && can_press;
        let browser = leads_on.then(|| {
            Button::new(("gadget-in-browser", self.gadget.id))
                .link()
                .small()
                .icon(IconName::ExternalLink)
                .label("Open in browser")
                .on_click(move |_, _, cx| cx.open_url(&url))
        });
        let said = v_flex()
            .id(("gadget-says", self.gadget.id))
            .role(Role::Status)
            .aria_label(title.clone())
            .aria_description(text.clone())
            .test_support()
            .gap_0p5()
            .text_sm()
            .child(div().child(title))
            .when(!text.is_empty(), |it| {
                it.child(div().text_color(cx.roles().text_muted).child(text))
            });
        let sprints = (!sprints.is_empty()).then(|| {
            h_flex()
                .max_w_full()
                .flex_wrap()
                .pt_1()
                .gap_2()
                .children(sprints)
        });
        let all = v_flex().items_start().gap_1().child(said);
        let ways = leads_on.then(|| h_flex().gap_2().children(choose).children(browser));
        Some(all.children(ways).children(sprints).into_any_element())
    }

    /// What someone should know about the content.
    fn notes(&self, now: DateTime<Utc>, own: Vec<String>) -> Vec<Note> {
        let from = match &self.gadget.setup {
            SetupState::Ready { from, .. } => *from,
            SetupState::Asks { .. } => SetupFrom::Nothing,
        };
        let Some(content) = &self.content else {
            return Vec::new();
        };
        if matches!(content.filled, Filled::Problem(_)) {
            return Vec::new();
        }
        let mut notes = Vec::new();
        let mut add = |text: String, detail: &str| {
            notes.push(Note {
                text: text.into(),
                detail: detail.to_string().into(),
                is_problem: false,
                button: None,
            });
        };
        match from {
            SetupFrom::Mine => add("Only you see this".into(), "You chose it on this computer"),
            SetupFrom::JirstBeforeJira => add(
                "Someone changed this in the browser".into(),
                "Jirst can't read that, so it shows what was chosen here before",
            ),
            _ => {}
        }
        if let Some(AnsweredBy::Jira { part, at }) = &content.by {
            add(format!("Jira answered this {}", ago(*at, now)), part);
        }
        if !content.complete {
            add("Jira has more than these".into(), "");
        }
        if content.only_copied_spaces {
            add("Only the spaces you copied are here".into(), "");
        }
        match content.missing.not_copied {
            0 => {}
            1 => add("1 work item isn't copied yet".into(), ""),
            count => {
                let count = thousands(count as u64);
                add(format!("{count} work items aren't copied yet"), "");
            }
        }
        match content.missing.history {
            0 => {}
            1 => add("The history of 1 work item is still coming in".into(), ""),
            count => {
                let count = thousands(count as u64);
                let text = format!("The history of {count} work items is still coming in");
                add(text, "");
            }
        }
        own.into_iter().for_each(|text| add(text, ""));
        notes
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(said) = self.say(cx) {
            return Some(said);
        }
        let now = Utc::now();
        let (content, known) = self.content.clone().zip(self.known.clone())?;
        let setup = self.setup()?;
        // It gets this frame too.
        let mut view = self.view.take()?;
        let before = self.notes(now, view.notes()).len();
        let mut around = Around {
            shell: self.shell.clone(),
            known,
            content: content.clone(),
            jql: content.jql.clone(),
            as_table: self.as_table,
            is_in_text: self.is_in_text,
            chose_sprint: self.sprint.is_some(),
            setup,
            title: self.title(),
            size: match self.wall {
                Some(_) => GadgetSize::Wallboard,
                None if self.width < NARROW => GadgetSize::Narrow,
                None => GadgetSize::Wide,
            },
            width: self.wall.map_or(self.width, |it| it.width / it.scale),
            scale: self.wall.map_or(1., |it| it.scale),
            height: self.wall.map_or(Pixels::MAX, |it| {
                it.height / it.scale - ABOVE - notes_take(before)
            }),
            frame: cx.weak_entity(),
            version: self.version,
            now,
        };
        let mut drawn = view.draw(&content.filled, &around, window, cx);
        let notes = self.notes(now, view.notes());
        if around.is_wall() && notes.len() != before {
            // Now it says how much room its notes take.
            around.height += notes_take(before) - notes_take(notes.len());
            drawn = view.draw(&content.filled, &around, window, cx);
        }
        let notes = notes_below(notes, cx);
        self.view = Some(view);
        let notes = notes.map(|notes| div().mx(px(-16.)).pt_2().child(notes));
        let body = match self.wall {
            // The rows see how much room there is.
            Some(_) => v_flex()
                .size_full()
                .child(div().flex_1().min_h_0().overflow_hidden().child(drawn))
                .children(notes.map(|it| it.flex_shrink_0())),
            None => v_flex().child(drawn).children(notes),
        };
        Some(body.into_any_element())
    }
}

impl GadgetFrame {
    /// The title and what fits below it.
    fn on_wall(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let title = self.title();
        let body = self.body(window, cx);
        let (called, colour) = colour(self.gadget.colour, cx);
        v_flex()
            .id(("gadget", self.gadget.id))
            .role(Role::Group)
            .aria_label(title.clone())
            .aria_description(format!("Colour: {called}"))
            .test_support()
            .size_full()
            .overflow_hidden()
            .rounded(cx.theme().radius_lg)
            .bg(cx.roles().raised)
            .shadow(raised_shadow(cx))
            .child(
                div()
                    .flex_shrink_0()
                    .px_3()
                    .pt_2()
                    .pb_1p5()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name("title", title)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .mx_3()
                    .h_0p5()
                    .rounded_full()
                    .bg(colour),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .px_3()
                    .pt_2()
                    .pb_1()
                    .children(body),
            )
            .into_any_element()
    }
}

impl Render for GadgetFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.drawn += 1;
        }
        // While someone edits it is a card, because it can be moved and removed.
        if self.is_spacer() && !self.is_editing {
            return div()
                .id(("spacer", self.gadget.id))
                .test_support()
                .into_any_element();
        }
        if self.wall.is_some() {
            return self.on_wall(window, cx);
        }
        if self.is_in_text {
            let body = self.body(window, cx);
            let (frame, was) = (cx.weak_entity(), self.width);
            let finds = self.finds.clone();
            return div()
                .id("gadget-in-text")
                .test_support()
                .track_focus(&self.focus)
                .w_full()
                .on_prepaint(move |bounds, window, cx| {
                    if let Some(at) = finds.take() {
                        // With room for the ring around it.
                        window.request_autoscroll(at.dilate(px(4.)));
                    }
                    // What it leaves out depends on it, with the edges of a dashboard counted.
                    let width = bounds.size.width + EDGE * 2.;
                    if width != was {
                        let frame = frame.clone();
                        cx.defer(move |cx| {
                            drop(frame.update(cx, |frame, cx| frame.fits(width, cx)));
                        });
                    }
                })
                .children(body)
                .into_any_element();
        }
        let title = self.title();
        let body = match self.is_folded {
            true => None,
            false => self.body(window, cx),
        };
        let has_content = self.content.is_some();
        let needs = self.needs.clone();
        let (page, id) = (self.page.clone(), self.gadget.id);
        let inside = body.map(|body| {
            let inside =
                div()
                    .id("inside")
                    .test_support()
                    .w_full()
                    .on_prepaint(move |bounds, _, cx| {
                        let height = bounds.size.height;
                        if has_content && (needs.replace(height) - height).abs() > px(1.) {
                            let page = page.clone();
                            cx.defer(move |cx| {
                                drop(page.update(cx, |page, cx| page.measured(id, cx)))
                            });
                        }
                    });
            inside.child(body)
        });
        let (colour, _) = colour(self.gadget.colour, cx);
        let head = self.head(title.clone(), cx);
        v_flex()
            .id(("gadget", self.gadget.id))
            .role(Role::Group)
            .aria_label(title)
            .aria_description(format!("Colour: {colour}"))
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .rounded(cx.theme().radius_lg)
            .bg(cx.roles().raised)
            .shadow(raised_shadow(cx))
            .children((!self.is_example).then_some(head))
            .when(!self.is_folded, |it| {
                let content = div()
                    .id("content")
                    .test_support()
                    .size_full()
                    .p(EDGE)
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(inside);
                // It always shows, or content that is cut off looks complete.
                let scrollbar = Scrollbar::vertical(&self.scroll).mode(ScrollbarMode::Always);
                let scroll = self.scroll.clone();
                let content = div().relative().flex_1().min_h_0().child(content);
                // The dashboard goes on where this ends, and not at the same time.
                let content = content.on_scroll(move |event, window, cx| {
                    let by = event.delta.pixel_delta(window.line_height()).y;
                    let (now, end) = (scroll.offset().y, -scroll.max_offset().y);
                    // The content went there already. Less than a pixel is only rounding.
                    let was = now - by;
                    let has_room = match by < px(0.) {
                        true => was > end + px(0.5),
                        false => was < px(-0.5),
                    };
                    if by != px(0.) && has_room {
                        cx.stop_propagation();
                    }
                });
                it.child(content.child(scrollbar))
            })
            .into_any_element()
    }
}
