//! The row with the tabs, or the list of them in the sidebar.

use std::{
    cell::Cell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{
    AnyElement, App, Axis, Bounds, Context, Div, DragMoveEvent, FocusHandle, FontWeight,
    IntoElement, KeyDownEvent, MouseButton, Pixels, Point, Render, Role, ScrollHandle,
    SharedString, Subscription, TextRun, WeakEntity, Window,
    assets::IconName,
    base::{self, TestSupportExt},
    component::{
        ActiveTheme, ElementExt, Icon, Sizable, TITLE_BAR_HEIGHT, TitleBar,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px,
};

use super::{NewTab, ShownTab, TabLook, TabPlace};
use crate::{
    shell::Shell,
    shortcuts::{self, keys_of},
    theme::{ActiveRoles, ring},
    ui::section,
};

/// How wide a tab gets when there is room.
const MOST: f32 = 200.;
/// Everything in a tab but its words: the icon, the cross and the room around them.
const AROUND: f32 = 54.;
/// The least of a name without a key.
const NAME: f32 = 44.;
/// The most of the name of one that is pinned.
const PINNED: f32 = 90.;
/// What one that is pinned doesn't have.
const CROSS: f32 = 16.;
/// The height of a line in the sidebar.
const LINE: f32 = 28.;
/// A button after the tabs.
const BUTTON: f32 = 28.;
/// Between two tabs.
const GAP: f32 = 2.;
/// How long a tab shows that it was open already.
const FLASH: Duration = Duration::from_millis(600);

/// The bar at the top of the window. With `strip`, the tabs are in it.
pub fn title_bar(strip: Option<AnyElement>, cx: &App) -> TitleBar {
    let roles = cx.roles();
    let name = || {
        div()
            .text_xs()
            .text_color(roles.text_muted)
            .child("Jirst")
            .into_any_element()
    };
    TitleBar::new()
        .bg(roles.chrome)
        .border_color(roles.line)
        .child(strip.unwrap_or_else(name))
}

/// How wide the tabs are in this room, when `least` is what each needs. They are as wide as each
/// other, but none gets less than it needs. Without enough room for that, the row scrolls.
fn widths(least: &[f32], room: f32) -> Vec<f32> {
    let mut room = room - GAP * least.len().saturating_sub(1) as f32;
    let mut order: Vec<_> = (0..least.len()).collect();
    order.sort_by(|a, b| least[*b].total_cmp(&least[*a]));
    let mut widths = vec![0.; least.len()];
    // Whoever needs most comes first, and the others share what is left.
    for (done, at) in order.into_iter().enumerate() {
        let share = room / (least.len() - done) as f32;
        widths[at] = share.min(MOST).max(least[at]);
        room -= widths[at];
    }
    widths
}

/// What the pointer carries.
#[derive(Clone)]
struct Held;

impl Render for Held {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // The tab itself goes along.
        div()
    }
}

struct Hand {
    id: u64,
    /// Where someone took it, from its start.
    grip: f32,
    /// How far it is from its own place now.
    off: f32,
    /// Where it was, for Escape.
    from: usize,
    /// Someone pressed Escape, so it doesn't land where it is.
    goes_back: bool,
    _keys: Subscription,
}

/// A tab on its way to its place.
#[derive(Clone, Copy)]
struct Slide {
    from: f32,
    since: Instant,
}

pub struct Strip {
    shell: WeakEntity<Shell>,
    /// `None` when something changed, because finding out reads the local copy.
    tabs: Option<Rc<Vec<ShownTab>>>,
    pub focus: FocusHandle,
    scroll: ScrollHandle,
    /// The room for the tabs in the last frame.
    room: Rc<Cell<Pixels>>,
    /// What came into view last: the tab in front, and in how much room.
    seen: Option<(u64, usize, Pixels)>,
    /// How wide each is while someone closes them one after the other, so the next cross comes
    /// under the pointer.
    kept: Option<HashMap<u64, f32>>,
    /// As they are drawn now, in their order.
    drawn: Vec<(u64, f32)>,
    /// How many of those are pinned.
    pinned: usize,
    hand: Option<Hand>,
    slides: HashMap<u64, Slide>,
    flash: Option<(u64, Instant)>,
    _following: Subscription,
}

impl Strip {
    pub fn new(shell: &gpui_kit::Entity<Shell>, cx: &mut Context<Self>) -> Strip {
        Strip {
            shell: shell.downgrade(),
            tabs: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            room: Rc::default(),
            seen: None,
            kept: None,
            drawn: Vec::new(),
            pinned: 0,
            hand: None,
            slides: HashMap::new(),
            flash: None,
            _following: cx.observe(shell, |this, _, cx| {
                this.tabs = None;
                cx.notify();
            }),
        }
    }

    /// Shows which tab has what someone opens.
    pub fn flash(&mut self, id: u64, cx: &mut Context<Self>) {
        self.flash = Some((id, Instant::now()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH).await;
            let _ = this.update(cx, |this, cx| {
                this.flash.take_if(|it| it.1.elapsed() >= FLASH);
                cx.notify();
            });
        })
        .detach();
    }

    /// Does something with the shell. It asks the strip where the keyboard is, so that has to be done.
    fn tell(
        &self,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = self.shell.clone();
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
        });
    }

    /// The cross. The tab after it takes its place and its width.
    fn close(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let mut kept: HashMap<_, _> = self.drawn.iter().copied().collect();
        let at = self.drawn.iter().position(|it| it.0 == id);
        let next = at.and_then(|at| self.drawn.get(at + 1));
        // At the end, there is no next one to press.
        self.kept = next.map(|next| {
            kept.insert(next.0, kept[&id]);
            kept
        });
        self.tell(
            move |shell, window, cx| shell.close_tab_with(id, window, cx),
            window,
            cx,
        );
    }

    // Dragging.

    fn pick_up(&mut self, id: u64, grip: f32, cx: &mut Context<Self>) {
        let Some(from) = self.drawn.iter().position(|it| it.0 == id) else {
            return;
        };
        self.kept = None;
        let strip = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key == "escape" && cx.has_active_drag() {
                cx.stop_propagation();
                cx.stop_active_drag(window);
                let _ = strip.update(cx, |this, _| {
                    if let Some(hand) = &mut this.hand {
                        hand.goes_back = true;
                    }
                });
                let strip = strip.clone();
                // It ends what listens here.
                cx.defer(move |cx| _ = strip.update(cx, |this, cx| this.put_back(cx)));
            }
        });
        self.hand = Some(Hand {
            id,
            grip,
            off: 0.,
            from,
            goes_back: false,
            _keys: keys,
        });
        cx.notify();
    }

    /// Where each starts in the row.
    fn starts(&self) -> Vec<f32> {
        let mut at = 0.;
        let starts = self.drawn.iter().map(|(_, width)| {
            let start = at;
            at += width + GAP;
            start
        });
        starts.collect()
    }

    /// Follows the pointer. The others make room as soon as the middle of this one passes theirs.
    fn drag(&mut self, to: f32, cx: &mut Context<Self>) {
        let Some(hand) = &self.hand else { return };
        let (id, start) = (hand.id, to - hand.grip);
        let Some(mut at) = self.drawn.iter().position(|it| it.0 == id) else {
            return;
        };
        let was = at;
        let width = self.drawn[at].1;
        let total: f32 = self.drawn.iter().map(|it| it.1 + GAP).sum();
        let start = start.clamp(0., (total - GAP - width).max(0.));
        loop {
            let starts = self.starts();
            let middle = |at: usize| starts[at] + self.drawn[at].1 / 2.;
            let to = if at + 1 < self.drawn.len() && start + width > middle(at + 1) {
                at + 1
            } else if at > 0 && start < middle(at - 1) {
                at - 1
            } else {
                break;
            };
            // Those that are pinned stay together.
            if (to < self.pinned) != (at < self.pinned) {
                break;
            }
            let (other, before) = (self.drawn[to].0, starts[to]);
            self.drawn.swap(at, to);
            let now = self.starts()[at];
            self.slide(other, before - now, cx);
            at = to;
        }
        let off = start - self.starts()[at];
        if let Some(hand) = &mut self.hand {
            hand.off = off;
        }
        if was != at {
            let _ = self
                .shell
                .update(cx, |shell, cx| shell.move_tab(id, at, cx));
        }
        cx.notify();
    }

    /// Has a tab go to its place from this far away, on top of what it still had to go.
    fn slide(&mut self, id: u64, from: f32, cx: &App) {
        if cx.reduce_motion() {
            return;
        }
        let from = from + self.still_off(id, cx);
        let since = Instant::now();
        self.slides.insert(id, Slide { from, since });
    }

    fn still_off(&self, id: u64, cx: &App) -> f32 {
        let motion = cx.theme().motion_tokens();
        self.slides.get(&id).map_or(0., |slide| {
            let time = slide.since.elapsed().as_secs_f32() / motion.duration_normal.as_secs_f32();
            slide.from * (1. - motion.easing_enter.sample(time.min(1.)))
        })
    }

    /// What someone let go.
    fn land(&mut self, cx: &mut Context<Self>) {
        let Some(hand) = self
            .hand
            .take_if(|it| !it.goes_back && !cx.has_active_drag())
        else {
            return;
        };
        self.slide(hand.id, hand.off, cx);
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.remember_window(cx));
        });
    }

    /// Escape puts it back where it was.
    fn put_back(&mut self, cx: &mut Context<Self>) {
        let Some(hand) = self.hand.take() else { return };
        let Some(at) = self.drawn.iter().position(|it| it.0 == hand.id) else {
            return;
        };
        let before: HashMap<_, _> = self
            .drawn
            .iter()
            .map(|it| it.0)
            .zip(self.starts())
            .collect();
        let tab = self.drawn.remove(at);
        self.drawn.insert(hand.from.min(self.drawn.len()), tab);
        let now: Vec<_> = self
            .drawn
            .iter()
            .map(|it| it.0)
            .zip(self.starts())
            .collect();
        for (id, start) in now {
            let off = if id == hand.id { hand.off } else { 0. };
            if before[&id] + off != start {
                self.slide(id, before[&id] + off - start, cx);
            }
        }
        let _ = self
            .shell
            .update(cx, |shell, cx| shell.move_tab(hand.id, hand.from, cx));
        cx.notify();
    }

    // Drawing.

    /// What a tab needs to say which one it is.
    fn least(tab: &ShownTab, window: &Window) -> f32 {
        let text = match &tab.key {
            Some(key) => key,
            None if tab.is_pinned => &tab.name,
            None => return AROUND + NAME,
        };
        let run = TextRun {
            font: gpui_kit::Font {
                weight: FontWeight::MEDIUM,
                ..window.text_style().font()
            },
            ..window.text_style().to_run(text.len())
        };
        let size = window.rem_size() * 0.75;
        let line = window
            .text_system()
            .shape_line(text.clone(), size, &[run], None);
        match tab.is_pinned {
            true => f32::from(line.width).min(PINNED) + AROUND - CROSS,
            false => f32::from(line.width) + AROUND,
        }
    }

    fn tab(
        &self,
        (at, count): (usize, usize),
        tab: &ShownTab,
        (is_front, has_name): (bool, bool),
        is_line: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, roles) = (tab.id, cx.roles());
        let title = tab.title();
        let icon = match &tab.look {
            TabLook::Item(kind) => kind.icon(cx),
            TabLook::Icon(icon) => Icon::new(*icon).size_3p5().text_color(roles.text_muted),
        };
        let is_held = self.hand.as_ref().is_some_and(|it| it.id == id);
        let group = SharedString::from(format!("tab-{id}"));
        let mut label = title.to_string();
        if tab.is_pinned {
            label += ", pinned";
        }
        if tab.has_draft {
            label += ", has text that you didn't send";
        }
        let cross = div()
            .id(SharedString::from(format!("close-tab-{id}")))
            .role(Role::Button)
            .aria_label(format!("Close {title}"))
            .test_support()
            .flex()
            .flex_shrink_0()
            .size_4()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .text_color(roles.text_muted)
            .hover(|it| it.bg(roles.pressed).text_color(roles.text))
            // Without it, the press would bring the tab in front first.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.close(id, window, cx);
            }))
            .when(!is_front, |it| {
                it.invisible().group_hover(group.clone(), |it| it.visible())
            })
            .child(Icon::new(IconName::X).size_3());
        // A press is enough, so it is there before the finger is up again. The tab itself only hears
        // the whole click. The cross is above this.
        let press = div().absolute().inset_0().on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                this.tell(
                    move |shell, window, cx| shell.go_to_tab_with(id, window, cx),
                    window,
                    cx,
                );
            }),
        );
        // In the place of the cross, which comes over it under the pointer.
        let dot = tab.has_draft.then(|| {
            div()
                .absolute()
                .map(|it| match tab.is_pinned {
                    true => it.right(px(3.)).top(px(3.)),
                    false => it.right(px(9.)),
                })
                .size(px(6.))
                .rounded_full()
                .bg(roles.accent_text)
                .group_hover(group.clone(), |it| it.invisible())
        });
        let words = h_flex()
            .flex_1()
            .min_w_0()
            .gap_1p5()
            .line_height(px(18.))
            .children(tab.key.clone().map(|key| {
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .child(key)
            }))
            .children(has_name.then(|| div().min_w_0().truncate().child(tab.name.clone())));
        let keys = keys_of(&super::GoToOpenTab(at + 1), true).filter(|_| at < 8);
        let shell = self.shell.upgrade();
        let has_menu = shell.is_some_and(|it| it.read(cx).editing.is_floating());
        let is_flashing = self.flash.is_some_and(|it| it.0 == id);
        let strip = cx.weak_entity();
        base::Tab::new(SharedString::from(format!("window-tab-{id}")))
            .accessibility_label(label)
            .selected(is_front)
            .set_position(at + 1, count)
            .group(group)
            // It would cover the menu of the tab.
            .when(!has_menu, |it| {
                it.tooltip(move |window, cx| {
                    let keys =
                        keys.map(|it| gpui_kit::component::kbd::Kbd::label(shortcuts::spoken(it)));
                    let tooltip = Tooltip::new(title.clone());
                    tooltip.key_binding(keys).build(window, cx)
                })
            })
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.close(id, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui_kit::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let at = event.position;
                    this.tell(
                        move |shell, window, cx| shell.tab_menu(id, at, window, cx),
                        window,
                        cx,
                    );
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.tell(
                    move |shell, window, cx| shell.go_to_tab_with(id, window, cx),
                    window,
                    cx,
                );
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "delete" {
                    cx.stop_propagation();
                    this.tell(
                        move |shell, window, cx| shell.close_tab_with(id, window, cx),
                        window,
                        cx,
                    );
                }
            }))
            .on_drag(Held, move |held, grip, _, cx| {
                let grip = if is_line { grip.y } else { grip.x };
                let _ = strip.update(cx, |this, cx| this.pick_up(id, f32::from(grip), cx));
                cx.new(|_| held.clone())
            })
            .relative()
            .size_full()
            .justify_start()
            .gap_1p5()
            .pl_2()
            .pr_1()
            .text_xs()
            .rounded(cx.theme().radius)
            .border_1()
            .map(|it| match is_front {
                true => it
                    .bg(roles.raised)
                    .border_color(roles.line_input)
                    .text_color(roles.text),
                false => it
                    .text_color(roles.text_muted)
                    .hover(|it| it.bg(roles.hover).text_color(roles.text)),
            })
            .when(is_held, |it| it.bg(roles.raised_hover))
            .when(is_flashing, |it| it.border_color(roles.accent_text))
            .focus_visible(|it| {
                it.bg(roles.raised)
                    .shadow(vec![ring(roles.accent_text, 2.)])
            })
            .child(icon.flex_shrink_0())
            .child(words)
            .child(press)
            .map(|it| match (tab.is_pinned, is_line) {
                (false, _) => it.child(cross),
                // In the sidebar all are as wide as each other, so nothing else says it.
                (true, true) => it.child(Icon::new(IconName::Pin).size_3().mr_1()),
                (true, false) => it,
            })
            .children(dot)
            .into_any_element()
    }

    fn new_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("new-tab")
            .ghost()
            .xsmall()
            .icon(IconName::Plus)
            .tooltip_with_action("New tab", &NewTab, None)
            .accessibility_label("New tab")
            .on_click(cx.listener(|this, _, window, cx| {
                this.tell(
                    move |shell, window, cx| shell.new_tab(window, cx),
                    window,
                    cx,
                );
            }))
    }

    /// Every tab in a menu, for when they don't fit.
    fn all_button(&self, tabs: &[ShownTab], front: usize) -> impl IntoElement + use<> {
        let lines = tabs.iter().enumerate();
        let lines = lines.map(|(at, tab)| (tab.id, tab.title(), at == front));
        let lines: Vec<_> = lines.collect();
        let shell = self.shell.clone();
        Button::new("all-tabs")
            .ghost()
            .xsmall()
            .icon(IconName::ChevronDown)
            .tooltip("All tabs")
            .accessibility_label(format!("All {} tabs", lines.len()))
            .dropdown_menu(move |menu, _, _| {
                let menu = menu.max_h(px(480.)).max_w(px(420.)).scrollable(true);
                lines.iter().fold(menu, |menu, (id, title, is_front)| {
                    let (shell, id) = (shell.clone(), *id);
                    let line = PopupMenuItem::new(title.clone()).checked(*is_front);
                    menu.item(line.on_click(move |_, window, cx| {
                        let shell = shell.clone();
                        // The menu gives the keyboard back first.
                        window.defer(cx, move |window, cx| {
                            let _ = shell.update(cx, |it, cx| it.go_to_tab_with(id, window, cx));
                        });
                    }))
                })
            })
    }

    /// Follows the drag, wherever the pointer is.
    fn follows(&self, list: base::Tabs, is_line: bool, cx: &mut Context<Self>) -> base::Tabs {
        let scroll = self.scroll.clone();
        list.on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<Held>, _, cx| {
                let to: Point<Pixels> =
                    event.event.position - event.bounds.origin - scroll.offset();
                this.drag(f32::from(if is_line { to.y } else { to.x }), cx);
            }),
        )
    }
}

impl Render for Strip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(shell) = self.shell.upgrade() else {
            return div().into_any_element();
        };
        let (tabs, front, place) = {
            let shell = shell.read(cx);
            let place = shell.shown_place();
            let tabs = self.tabs.take();
            let tabs = tabs.unwrap_or_else(|| Rc::new(shell.shown_tabs(cx)));
            (tabs, shell.screens.window.front(), place)
        };
        self.tabs = Some(tabs.clone());
        self.land(cx);
        let is_line = place == Some(TabPlace::Sidebar);
        let count = tabs.len();
        self.pinned = tabs.iter().take_while(|it| it.is_pinned).count();
        let room = f32::from(self.room.get());
        let least: Vec<_> = tabs.iter().map(|it| Self::least(it, window)).collect();
        let needs = least.iter().sum::<f32>() + GAP * count.saturating_sub(1) as f32;
        let is_full = !is_line && needs > room - BUTTON;
        let for_tabs = room - BUTTON * if is_full { 2. } else { 1. };
        let mut wide = match is_line {
            true => vec![LINE; count],
            false => {
                // Those that are pinned don't grow.
                let (first, others) = least.split_at(self.pinned);
                let taken = first.iter().map(|it| it + GAP).sum::<f32>();
                [first, &widths(others, for_tabs - taken)].concat()
            }
        };
        if let Some(kept) = &self.kept {
            let ids = tabs.iter().map(|it| it.id);
            for (width, id) in wide.iter_mut().zip(ids) {
                *width = kept.get(&id).copied().unwrap_or(*width);
            }
        }
        self.drawn = tabs
            .iter()
            .map(|it| it.id)
            .zip(wide.iter().copied())
            .collect();
        self.slides
            .retain(|_, it| it.since.elapsed() < Duration::from_secs(1));
        let moving = self.slides.keys().copied().collect::<Vec<_>>();
        if moving.iter().any(|id| self.still_off(*id, cx).abs() > 0.1) {
            window.request_animation_frame();
        }
        // The one in front can be out of view when it comes there or when there is less room.
        let now = tabs.get(front).map(|it| (it.id, count, self.room.get()));
        if self.seen != now && self.hand.is_none() {
            self.seen = now;
            self.scroll.scroll_to_item(front);
        }
        let drawn = tabs.iter().enumerate().map(|(at, tab)| {
            let off = match &self.hand {
                Some(hand) if hand.id == tab.id => hand.off,
                _ => self.still_off(tab.id, cx),
            };
            // Three dots alone say nothing.
            let has_name = is_line || tab.key.is_none() || wide[at] > least[at] + NAME;
            let one = self.tab((at, count), tab, (at == front, has_name), is_line, cx);
            let around: Div = div().flex_shrink_0().relative();
            let around = match is_line {
                true => around.w_full().h(px(LINE)).top(px(off)),
                false => around.w(px(wide[at])).h_full().left(px(off)),
            };
            around.child(one)
        });
        let drawn: Vec<_> = drawn.collect();
        let list = base::Tabs::new("window-tabs")
            .aria_label("Tabs of the window")
            .axis(if is_line {
                Axis::Vertical
            } else {
                Axis::Horizontal
            })
            .flex()
            .gap(px(GAP))
            .track_scroll(&self.scroll)
            .children(drawn);
        let list = self.follows(list, is_line, cx);
        let (seen, strip) = (self.room.clone(), cx.weak_entity());
        let measure = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            if seen.replace(bounds.size.width) != bounds.size.width {
                let strip = strip.clone();
                window.on_next_frame(move |_, cx| {
                    let _ = strip.update(cx, |_, cx| cx.notify());
                });
            }
        };
        let root = div()
            .id("tab-strip")
            .test_support()
            .track_focus(&self.focus)
            .key_context(shortcuts::TABS)
            // A press would take the keyboard, and then nobody knows where it was in the tab. In the
            // title bar it would also move the window.
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .on_hover(cx.listener(|this, is_over: &bool, _, cx| {
                if !is_over && this.kept.take().is_some() {
                    cx.notify();
                }
            }));
        if is_line {
            let head = h_flex()
                .h(px(LINE))
                .pl_2()
                .justify_between()
                .child(section("Open", cx))
                .child(self.new_button(cx));
            let list = list
                .flex_col()
                .max_h(px((LINE + GAP) * 8.))
                .overflow_y_scroll();
            let list = v_flex().child(head).child(list);
            return root
                .flex_shrink_0()
                .px_2()
                .py_1()
                .border_t_1()
                .border_color(cx.roles().line)
                .child(list)
                .into_any_element();
        }
        let all = is_full.then(|| self.all_button(&tabs, front));
        let list = list.h_full().min_w_0().overflow_x_scroll();
        // The title bar is as wide as what is in it, and that can be more than the window. This takes no
        // room by itself.
        let row = h_flex()
            .absolute()
            .inset_0()
            // On Windows, everything that isn't in front of the title bar moves the window.
            .child(div().h_full().min_w_0().occlude().child(list))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .occlude()
                    .children(all)
                    .child(self.new_button(cx)),
            );
        root.relative()
            .flex_1()
            .min_w_0()
            .h(TITLE_BAR_HEIGHT - px(8.))
            .on_prepaint(measure)
            .child(row)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::widths;

    #[test]
    fn tabs_share_the_room() {
        // With enough room they don't grow on.
        assert_eq!(widths(&[90., 90.], 1000.), [200., 200.]);
        // Without it they are as wide as each other, and what needs more gets that.
        assert_eq!(widths(&[90., 90.], 242.), [120., 120.]);
        assert_eq!(widths(&[90., 150.], 252.), [100., 150.]);
        // Nothing gets less than it needs.
        assert_eq!(widths(&[90., 90., 90.], 100.), [90., 90., 90.]);
        assert!(widths(&[], 100.).is_empty());
    }
}
