//! Presenter mode: a page that fills the screen, a part at a time.

use std::{rc::Rc, time::Duration};

use chrono::Local;
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, ListOffset, MouseMoveEvent, Pixels, Point, Render, Role, SharedString,
    Subscription, Task, WeakEntity, Window, actions,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        ActiveTheme, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        live_region::LiveRegion,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    div, fill, point,
    prelude::*,
    px, size,
};
use jirst_core::{
    adf::Block,
    edits::is_new,
    sync::Command as SyncCommand,
    wiki::present::{Code, Part, code, parts, same_part},
};

use super::{
    header,
    keys::Keys,
    page::{Goal, PageView},
    side::Side,
    title_look,
};
use crate::{
    palette::Command,
    panel::rich_text::{Around, Reader, RichText},
    shell::Shell,
    shortcuts::{Group, Place, Shortcut},
    theme::{self, ActiveRoles, Appearance, lifted_shadow},
    ui::chosen,
    wallboard::{awake::Awake, layout::Scaled},
};

/// "Next" in a part that is higher than the screen goes this much of the screen further, so the last
/// lines stay in view.
const SCREEN: f32 = 0.85;
/// A press that moves further than this selects words.
const MOVED: f64 = 4.;
/// How large the light on the pointer is.
const LIGHT: Pixels = px(48.);
/// The least empty edge of a code, in squares. A phone doesn't see it without.
const EDGE: usize = 4;

actions!(wiki_present, [Present]);

pub const KEYS: Keys = Keys {
    group: Group {
        name: "Presenter mode",
        shortcuts: &[Shortcut {
            name: "Present the page",
            side: Some(Side::Confluence),
            place: Place::Main,
            // The first is the one on Windows, the second the one on a Mac.
            keys: &["secondary-alt-p", "secondary-alt-r"],
            action: || Box::new(Present),
        }],
    },
    act: |root, cx| {
        root.on_action(cx.listener(|shell, _: &Present, window, cx| {
            shell.present_read_page(window, cx);
        }))
    },
};

pub struct Presenter {
    shell: WeakEntity<Shell>,
    pub page: Entity<PageView>,
    /// Its own, because the page itself keeps its place.
    pub reader: Entity<Reader>,
    around: Rc<Around>,
    /// The text of the page that this shows.
    blocks: Rc<[Block]>,
    parts: Vec<Part>,
    /// The part that someone is at. `None` at the start, where nothing is faint.
    at: Option<usize>,
    /// The id that the code goes to.
    id: u64,
    pub(super) code: Option<Code>,
    shows_code: bool,
    has_light: bool,
    pointer: Option<Point<Pixels>>,
    clock: SharedString,
    /// Around the buttons.
    bar: FocusHandle,
    /// The window was that before.
    was_full: bool,
    _awake: Awake,
    _ticking: Task<()>,
    _following: [Subscription; 2],
}

/// One that Confluence doesn't have yet has no address. This one is short, so its code has large
/// squares.
fn code_of(page: &PageView) -> Option<Code> {
    let address = page.address_of(page.id).filter(|_| !is_new(page.id))?;
    code(address.as_str())
}

fn now() -> SharedString {
    Local::now().format("%H:%M").to_string().into()
}

impl Presenter {
    fn new(page: Entity<PageView>, window: &mut Window, cx: &mut Context<Shell>) -> Entity<Self> {
        let shell = cx.weak_entity();
        let around = page.update(cx, |page, cx| {
            page.take_newer(cx);
            page.around_presented(cx)
        });
        let was_full = window.is_fullscreen();
        // Someone else can be using the computer while a script drives this.
        if !was_full && !cfg!(feature = "driver") {
            window.toggle_fullscreen();
        }
        cx.new(|cx: &mut Context<Presenter>| {
            let blocks = page.read(cx).reader.read(cx).blocks().clone();
            let reader = cx.new(|cx| {
                let mut reader = Reader::new(blocks.clone(), cx);
                reader.leave_keys();
                reader
            });
            let id = page.read(cx).id;
            let ticking = cx.spawn(async move |this: WeakEntity<Presenter>, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let tick = this.update(cx, |this, cx| {
                        let now = now();
                        if this.clock != now {
                            this.clock = now;
                            cx.notify();
                        }
                    });
                    if tick.is_err() {
                        return;
                    }
                }
            });
            let following = [
                cx.observe_in(&page, window, Self::follow),
                cx.observe(&reader, |_, _, cx| cx.notify()),
            ];
            Presenter {
                shell,
                reader,
                around,
                parts: parts(&blocks),
                blocks,
                at: None,
                code: code_of(page.read(cx)),
                id,
                page,
                shows_code: false,
                has_light: true,
                pointer: None,
                clock: now(),
                bar: cx.focus_handle(),
                was_full,
                _awake: Awake::start(cx),
                _ticking: ticking,
                _following: following,
            }
        })
    }

    pub fn focus(&self, cx: &App) -> FocusHandle {
        self.reader.focus_handle(cx)
    }

    /// The page changed, or is gone.
    fn follow(&mut self, page: Entity<PageView>, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if page.read(cx).has_newer() {
            // This is called again after it.
            return page.update(cx, |page, cx| page.take_newer(cx));
        }
        if page.read(cx).id != self.id {
            // Confluence has it now.
            (self.id, self.code) = (page.read(cx).id, code_of(page.read(cx)));
        }
        let blocks = page.read(cx).reader.read(cx).blocks().clone();
        if Rc::ptr_eq(&blocks, &self.blocks) {
            return;
        }
        if blocks.is_empty() {
            // Nothing of a page that someone may not see stays on the screen.
            return self.close(window, cx);
        }
        let was_there = self.is_at_part(cx);
        let new = parts(&blocks);
        self.at = self.at.and_then(|at| same_part(&self.parts, at, &new));
        (self.parts, self.blocks) = (new, blocks.clone());
        let lit = self.lit();
        // What is in view stays there.
        self.reader.update(cx, |reader, cx| {
            reader.show(blocks, cx);
            reader.light(lit, cx);
        });
        if was_there && !self.is_at_part(cx) {
            // Someone moved the part, or it is gone.
            self.go(self.at, cx);
        }
    }

    /// Whether the first row in view is of the part that someone is at.
    fn is_at_part(&self, cx: &App) -> bool {
        let top = self.reader.read(cx).list().logical_scroll_top().item_ix;
        match self.lit() {
            Some(lit) => (lit.start + 1..=lit.end).contains(&top),
            None => top == 0,
        }
    }

    fn lit(&self) -> Option<std::ops::Range<usize>> {
        Some(self.parts.get(self.at?)?.blocks.clone())
    }

    /// Goes to a part, or to the start of the page.
    fn go(&mut self, to: Option<usize>, cx: &mut Context<Self>) {
        self.at = to.filter(|at| *at < self.parts.len());
        let lit = self.lit();
        // Above the blocks is the row with the title.
        let row = lit.as_ref().map_or(0, |it| it.start + 1);
        self.reader.update(cx, |reader, cx| {
            reader.list().scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
            reader.light(lit, cx);
        });
        cx.notify();
    }

    fn scroll(&self, screens: f32, cx: &mut Context<Self>) {
        self.reader.update(cx, |reader, cx| {
            let list = reader.list();
            list.scroll_by(list.viewport_bounds().size.height * screens);
            cx.notify();
        });
    }

    /// First the rest of a part that is higher than the screen, and then the next part.
    fn next(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.at else {
            return self.go(Some(0), cx);
        };
        let Some(part) = self.parts.get(at) else {
            return;
        };
        // The row of a block is one more.
        let last = part.blocks.end;
        let has_more = {
            let list = self.reader.read(cx).list();
            let end = list.bounds_for_item(last).map(|it| it.bottom());
            // One further down than what was drawn has no place yet.
            end.map_or(list.logical_scroll_top().item_ix <= last, |end| {
                end > list.viewport_bounds().bottom() + px(1.)
            })
        };
        if has_more {
            self.scroll(SCREEN, cx);
        } else if at + 1 < self.parts.len() {
            self.go(Some(at + 1), cx);
        }
    }

    fn previous(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.at else {
            return self.go(None, cx);
        };
        let Some(first) = self.parts.get(at).map(|it| it.blocks.start + 1) else {
            return;
        };
        let place = |this: &Self, cx: &App| {
            let top = this.reader.read(cx).list().logical_scroll_top();
            (top.item_ix, top.offset_in_item)
        };
        if place(self, cx) <= (first, px(1.)) {
            return self.go(at.checked_sub(1), cx);
        }
        self.scroll(-SCREEN, cx);
        if place(self, cx) < (first, px(0.)) {
            self.go(Some(at), cx);
        }
    }

    /// To a heading of this page, such as from its table of contents.
    fn go_to_heading(&mut self, name: &str, cx: &mut Context<Self>) {
        let headings = self.reader.read(cx).headings().clone();
        let Some(heading) = headings.iter().find(|it| it.name == name) else {
            return;
        };
        let part = |it: &Part| it.blocks.contains(&heading.block);
        self.at = self.parts.iter().position(part);
        let lit = self.lit();
        self.reader.update(cx, |reader, cx| {
            reader.light(lit, cx);
            reader.scroll_to_heading(name, cx);
        });
        cx.notify();
    }

    /// The row that the page itself goes to when this closes. `None` when someone only looked at the start.
    fn place(&self, cx: &App) -> Option<usize> {
        // The letters are smaller there, so how far in the block says nothing.
        let row = self.reader.read(cx).list().logical_scroll_top().item_ix;
        (row > 0 || self.at.is_some()).then_some(row)
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        // It holds this one, which is busy now.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.end_presenting(window, cx));
        });
    }

    /// Whether it was a key for this. `on_text` when Enter and Space don't press something else.
    fn press(&mut self, event: &KeyDownEvent, on_text: bool, cx: &mut Context<Self>) -> bool {
        let keys = &event.keystroke;
        let modifiers = keys.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return false;
        }
        match keys.key.as_str() {
            "space" if on_text && modifiers.shift => self.previous(cx),
            "enter" | "space" if on_text => self.next(cx),
            // A remote control sends the last ones.
            "right" | "down" | "pagedown" => self.next(cx),
            "left" | "up" | "pageup" => self.previous(cx),
            "home" => self.go(None, cx),
            "end" => self.go(self.parts.len().checked_sub(1), cx),
            _ => return false,
        }
        true
    }

    /// After what has the keyboard, such as a wide table that goes sideways or a button.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let on_text = self.focus(cx).is_focused(window) || self.bar.is_focused(window);
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            self.close(window, cx);
        } else if self.press(event, on_text, cx) {
            cx.stop_propagation();
        }
    }

    /// What can be pressed in the text keeps its press for itself, and a macro all of them.
    fn click(&mut self, event: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let is_plain = match event {
            ClickEvent::Mouse(it) => (it.up.position - it.down.position).magnitude() <= MOVED,
            ClickEvent::Touch(_) => true,
            ClickEvent::Keyboard(_) => false,
        };
        // The second one selects a word.
        let in_macro = self.reader.read(cx).was_in_macro();
        if is_plain && !in_macro && event.standard_click() && event.click_count() < 2 {
            self.next(cx);
        }
    }

    /// Which part it is, with its name.
    fn says(&self) -> (SharedString, SharedString) {
        let count = self.parts.len();
        match self.at.and_then(|at| Some((at, self.parts.get(at)?))) {
            Some((at, part)) => (
                format!("{} of {count}  {}", at + 1, part.name).into(),
                format!("Part {} of {count}, {}", at + 1, part.name).into(),
            ),
            None => ("Start".into(), "Start of the page".into()),
        }
    }

    fn list_of_parts(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (label, spoken) = self.says();
        let names: Vec<SharedString> = self.parts.iter().map(|it| it.name.clone().into()).collect();
        let (this, here) = (cx.weak_entity(), self.at);
        Button::new("parts")
            .ghost()
            .small()
            .child(div().max_w(px(280.)).truncate().child(label))
            .dropdown_caret(true)
            .accessibility_label(format!("{spoken}. Choose a part"))
            .dropdown_menu(move |menu: PopupMenu, window, _| {
                let room = window.viewport_size().height * 0.6;
                let menu = menu.max_h(room).max_w(px(420.)).scrollable(true);
                let first = [(None, SharedString::from("Start"))];
                let parts = names.iter().cloned().enumerate();
                let all = first.into_iter();
                let all = all.chain(parts.map(|(at, name)| (Some(at), name)));
                all.fold(menu, |menu, (to, name)| {
                    let this = this.clone();
                    let item = PopupMenuItem::new(match to {
                        Some(at) => format!("{}  {name}", at + 1).into(),
                        None => name,
                    });
                    let item = item.checked(to == here).on_click(move |_, window, cx| {
                        let this = this.clone();
                        // After the menu gave the keyboard back.
                        window.defer(cx, move |window, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.go(to, cx);
                                this.focus(cx).focus(window, cx);
                            });
                        });
                    });
                    menu.item(item)
                })
            })
    }

    fn controls(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let button = |id: &'static str, icon, label: &'static str| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
        };
        let previous = button("previous-part", IconName::ChevronLeft, "Previous");
        let previous = previous.on_click(cx.listener(|this, _, _, cx| this.previous(cx)));
        let next = button("next-part", IconName::ChevronRight, "Next");
        let next = next.on_click(cx.listener(|this, _, _, cx| this.next(cx)));
        let code = self.code.is_some().then(|| {
            let label = match self.shows_code {
                true => "Hide the QR code",
                false => "Share via QR code",
            };
            let button = button("show-code", IconName::QrCode, label);
            let button = chosen(button, self.shows_code, cx);
            button.on_click(cx.listener(|this, _, _, cx| {
                this.shows_code = !this.shows_code;
                cx.notify();
            }))
        });
        let label = match self.has_light {
            true => "Turn off the light on the pointer",
            false => "Turn on the light on the pointer",
        };
        let light = button("pointer-light", IconName::Spotlight, label);
        let light = chosen(light, self.has_light, cx);
        let light = light.on_click(cx.listener(|this, _, _, cx| {
            this.has_light = !this.has_light;
            cx.notify();
        }));
        // Only for this presentation, as in Confluence.
        let (icon, label, other) = match cx.theme().mode.is_dark() {
            true => (IconName::Sun, "Light theme", Appearance::Light),
            false => (IconName::Moon, "Dark theme", Appearance::Dark),
        };
        let theme = button("present-theme", icon, label);
        let theme = theme.on_click(move |_, window, cx| {
            Appearance::on_wall(Some(other), window, cx);
        });
        let (icon, label) = match window.is_fullscreen() {
            true => (IconName::Minimize2, "Leave full screen"),
            false => (IconName::Maximize2, "Full screen"),
        };
        let full = button("present-full", icon, label);
        let full = full.on_click(|_, window, _| window.toggle_fullscreen());
        let close = button("stop-presenting", IconName::X, "Stop presenting");
        let close = close.on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let roles = cx.roles();
        h_flex()
            .id("presenter-controls")
            .role(Role::Toolbar)
            .aria_label("Presenter mode")
            .test_support()
            .track_focus(&self.bar)
            .flex_shrink_0()
            .h_10()
            .px_3()
            .gap_1()
            .border_t_1()
            .border_color(roles.line)
            .bg(roles.page)
            .text_sm()
            .child(previous)
            .child(next)
            .child(div().min_w_0().child(self.list_of_parts(cx)))
            .child(div().flex_1())
            .child(
                div()
                    .id("clock")
                    .role(Role::Label)
                    .aria_label(format!("It is {}", self.clock))
                    .mr_2()
                    .text_color(roles.text_muted)
                    .child(self.clock.clone()),
            )
            .children(code)
            .child(light)
            .child(theme)
            .child(full)
            .child(close)
    }

    /// Black on white in every theme, because not every phone reads the opposite.
    fn draw_code(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        let code = self.code.clone().filter(|_| self.shows_code)?;
        let squares = code.width + EDGE * 2;
        let room = window.viewport_size().height * 0.35;
        // Whole pixels, or there would be lines between the squares.
        let square = (room / squares as f32).floor().max(px(2.));
        let side = square * squares as f32;
        let (dark, light) = theme::code();
        let draw = move |bounds: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
            for (row, columns) in &code.dark {
                let at = point(
                    square * (columns.start + EDGE) as f32,
                    square * (row + EDGE) as f32,
                );
                let size = size(square * columns.len() as f32, square);
                let place = Bounds::new(bounds.origin + at, size);
                window.paint_quad(fill(place, dark));
            }
        };
        let code = div()
            .id("qr-code")
            .role(Role::Image)
            .aria_label("QR code with the address of this page")
            .test_support()
            .absolute()
            .right_4()
            .bottom_4()
            .w(side)
            .h(side)
            .occlude()
            .bg(light)
            .shadow(lifted_shadow(cx))
            .child(canvas(|_, _, _| (), draw).size_full());
        Some(code.into_any_element())
    }

    // ponytail: every move of the pointer draws the text in view again. Give the text a view of its
    // own that is kept, if a full page doesn't keep up.
    fn light(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let at = self.pointer.filter(|_| self.has_light)?;
        let color = cx.roles().accent_text;
        let light = div()
            .absolute()
            .left(at.x - LIGHT / 2.)
            .top(at.y - LIGHT / 2.)
            .size(LIGHT)
            .rounded_full()
            .border_2()
            .border_color(color)
            .bg(theme::pointer_light(color));
        Some(light)
    }
}

/// How much larger everything is: 1.6 times on a screen of 1920 by 1080.
fn scale(window: &Window) -> f32 {
    let room = window.viewport_size();
    let scale = (room.width / px(1200.)).min(room.height / px(675.));
    scale.clamp(1.25, 3.)
}

impl Render for Presenter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Drawing the text says which pictures it needs, and that is after this.
        let media = self.page.read(cx).media.downgrade();
        cx.defer(move |cx| {
            let _ = media.update(cx, |media, cx| media.load_drawn(cx));
        });
        let page = self.page.clone();
        let title = page.read(cx).shown_title();
        let title = title.unwrap_or_else(|| page.read(cx).kind().into());
        let width = page.read(cx).text_width();
        let above = move |window: &mut Window, cx: &mut App| {
            let drawn = page.update(cx, |page, cx| {
                let cover = title_look::cover(page, window, cx);
                [cover, header::title(page, window, cx)]
            });
            let drawn = v_flex().children(drawn.into_iter().flatten());
            drawn.pb_4().into_any_element()
        };
        // So that the last part can come to the top too.
        let below = |window: &mut Window, _: &mut App| {
            let room = window.viewport_size().height * 0.9;
            div().h(room).into_any_element()
        };
        let id = SharedString::from(format!("presents-{}", self.page.read(cx).id));
        let text = RichText::page(id, &self.reader, self.around.clone(), cx)
            .above(above)
            .below(below)
            .width(width)
            .label(title.clone());
        let text = div()
            .id("presented")
            .relative()
            .flex_1()
            .min_h_0()
            // Before the press gets to a macro, which says so.
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                this.reader.read(cx).was_in_macro();
            }))
            .on_click(cx.listener(Self::click))
            .child(Scaled::new(
                scale(window),
                window,
                div().size_full().child(text),
            ))
            .children(self.draw_code(window, cx));
        v_flex()
            .id("presenter")
            .role(Role::Group)
            .aria_label(format!("Presenting {title}"))
            .test_support()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(cx.roles().page)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.pointer = Some(event.position);
                if this.has_light {
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, is_on: &bool, _, cx| {
                if !is_on {
                    this.pointer = None;
                    cx.notify();
                }
            }))
            .child(
                LiveRegion::new("part-said", self.says().1)
                    .absolute()
                    .size_0()
                    .overflow_hidden(),
            )
            .child(text)
            .child(self.controls(window, cx))
            .children(self.light(cx))
    }
}

impl Shell {
    fn present_read_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.read_page(window, cx) {
            Some(page) => self.start_presenting(page, window, cx),
            None => cx.propagate(),
        }
    }

    pub(super) fn start_presenting(
        &mut self,
        page: Entity<PageView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_covered() {
            return;
        }
        if !page.read(cx).can_present(cx) {
            let text = match page.read(cx).is_edited() {
                true => "Close the editor to present this page",
                false => "There is no text to present here",
            };
            return self.say(text.into(), cx);
        }
        let presenter = Presenter::new(page, window, cx);
        presenter.read(cx).focus(cx).focus(window, cx);
        self.presenting = Some(presenter);
        // People look at it, also when the keyboard is in another window.
        if let Some(sync) = &self.sync {
            sync.send(SyncCommand::Focused(true));
        }
        cx.notify();
    }

    pub(crate) fn end_presenting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(presenter) = self.presenting.take() else {
            return;
        };
        let (page, place, was_full) = {
            let it = presenter.read(cx);
            (it.page.clone(), it.place(cx), it.was_full)
        };
        if !was_full && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        Appearance::on_wall(None, window, cx);
        let is_active = window.is_window_active();
        if let Some(sync) = &self.sync {
            sync.send(SyncCommand::Focused(is_active));
        }
        self.window_active(is_active, cx);
        page.update(cx, |page, cx| {
            if let Some(place) = place {
                page.go_to_row(place, cx);
            }
            page.focus(cx).focus(window, cx);
        });
        cx.notify();
    }

    /// Something in what is presented was pressed that goes to this place in Confluence. Whether it
    /// is in the page itself.
    pub(super) fn go_in_presented(
        &self,
        id: u64,
        goal: Option<&Goal>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(presenter) = &self.presenting else {
            return false;
        };
        // An old version or a comment doesn't show here.
        let is_shown = matches!(goal, None | Some(Goal::Heading(_)));
        let is_here = is_shown && presenter.read(cx).page.read(cx).id == id;
        if is_here {
            presenter.update(cx, |it, cx| match goal {
                Some(Goal::Heading(name)) => it.go_to_heading(name, cx),
                _ => it.go(None, cx),
            });
        }
        is_here
    }
}

pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    let pages = shell.shown_pages().into_iter().flatten();
    if !pages.into_iter().any(|it| it.read(cx).can_present(cx)) {
        return Vec::new();
    }
    vec![Command {
        name: "Present this page".into(),
        icon: IconName::Presentation,
        keys: Some("secondary-alt-p"),
        run: Shell::present_read_page,
    }]
}
