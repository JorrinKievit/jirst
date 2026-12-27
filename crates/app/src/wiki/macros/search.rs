//! A box in a page that searches the copy while someone types.

use std::{cell::Cell, collections::HashSet, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::{
    Anchor, AnyElement, Bounds, Context, Entity, MouseButton, MouseDownEvent, Pixels, Role,
    ScrollHandle, SharedString, Subscription, Task, Window, anchored,
    base::{
        POPUP_PRIORITY, TestSupportExt,
        input::{Enter, Escape, MoveDown, MoveUp},
        layer_priority,
    },
    component::{
        ActiveTheme, ElementExt, Icon, Sizable, ThemeStyled, h_flex,
        input::{Input, InputEvent, InputState},
        live_region::LiveRegion,
        v_flex,
    },
    deferred, div, point,
    prelude::*,
    px,
};
use jirst_core::{
    adf::Block,
    wiki::macros::{self, Out, Pages, Row, SearchBox, Within},
};

use super::{MacroView, UNREAD};
use crate::{
    theme::ActiveRoles,
    ui::{enter_bar, name, search_icon},
    wiki::links::{How, look_of},
};

/// After the last key.
const REST: Duration = Duration::from_millis(100);
const HIGHEST: Pixels = px(320.);
/// Between the box and the results.
const GAP: Pixels = px(4.);
/// How much of a text shows below a title, in letters.
const LONGEST: usize = 160;

/// What is searched.
#[derive(Clone)]
pub enum Among {
    Box(SearchBox),
    These(Arc<HashSet<u64>>),
}

pub struct SearchPart {
    input: Entity<InputState>,
    found: Option<Found>,
    /// The result that Enter opens.
    cursor: usize,
    scroll: ScrollHandle,
    is_open: bool,
    /// Enter came before the answer, so the first result opens when it is there.
    opens: bool,
    among: Rc<Among>,
    /// A newer question takes the place of the last one, so an old answer never comes in.
    asking: Option<Task<()>>,
    /// Where the box and the results are.
    at: Rc<Cell<Bounds<Pixels>>>,
    results_at: Rc<Cell<Bounds<Pixels>>>,
    _typing: Subscription,
}

enum Found {
    Pages(Pages),
    Problem(SharedString),
}

/// The first words of a text, on one line.
fn start(blocks: &[Block]) -> Option<String> {
    let words = super::words(blocks);
    if words.is_empty() {
        return None;
    }
    let mut start: String = words.chars().take(LONGEST).collect();
    if start.len() < words.len() {
        start.push('…');
    }
    Some(start)
}

impl MacroView {
    pub(super) fn draw_search(
        &mut self,
        it: &SearchBox,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = match (&it.under, &it.space) {
            (Some((_, title)), _) => format!("Search below {title}"),
            (_, Some((_, name))) => format!("Search in {name}"),
            _ => "Search".into(),
        };
        self.search_box(it, label.into(), Among::Box(it.clone()), window, cx)
    }

    pub(super) fn search_box(
        &mut self,
        look: &SearchBox,
        label: SharedString,
        among: Among,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.search.is_none() {
            let words = look.placeholder.clone();
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(words));
            let typing =
                cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
                    InputEvent::Change => this.look(window, cx),
                    InputEvent::Blur => this.close_results(cx),
                    _ => {}
                });
            self.search = Some(SearchPart {
                input,
                found: None,
                cursor: 0,
                scroll: ScrollHandle::new(),
                is_open: false,
                opens: false,
                among: Rc::new(among.clone()),
                asking: None,
                at: Rc::default(),
                results_at: Rc::default(),
                _typing: typing,
            });
        }
        let popup = self.results(window, cx);
        let Some(part) = &mut self.search else {
            return div().into_any_element();
        };
        // The tree or the choices can be others by now.
        part.among = Rc::new(among);
        let (at, this) = (part.at.clone(), cx.weak_entity());
        let input = Input::new(&part.input)
            .prefix(search_icon(cx))
            .cleanable(true)
            .aria_label(label)
            .map(|it| if look.large { it.large() } else { it.small() });
        div()
            .id("macro-search")
            .test_support()
            .relative()
            .w_full()
            .max_w(px(if look.large { 560. } else { 360. }))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| this.step(-1, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| this.step(1, window, cx)))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                let part = this.search.as_ref();
                if part.is_some_and(|it| it.is_open || it.asking.is_some()) {
                    cx.stop_propagation();
                    this.close_results(cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                cx.stop_propagation();
                let Some(part) = &mut this.search else { return };
                // What shows is of the words before.
                if part.asking.is_some() {
                    part.opens = true;
                    return;
                }
                if !part.is_open {
                    return this.step(0, window, cx);
                }
                let row = part.row(part.cursor).map(|it| it.address.clone());
                if let Some(address) = row {
                    this.open_result(address, How::Here, window, cx);
                }
            }))
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                // The results are outside the box.
                let is_result =
                    |it: &SearchPart| it.is_open && it.results_at.get().contains(&event.position);
                if !this.search.as_ref().is_some_and(is_result) {
                    this.close_results(cx);
                }
            }))
            .on_prepaint(move |bounds, _, cx| {
                // The results go along, one frame later.
                if at.replace(bounds) != bounds {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .child(input)
            .children(popup)
            .into_any_element()
    }

    /// Also when they are still on their way.
    fn close_results(&mut self, cx: &mut Context<Self>) {
        if let Some(part) = &mut self.search {
            (part.is_open, part.opens, part.asking) = (false, false, None);
            cx.notify();
        }
    }

    /// Nothing of it stays, because something in it can be gone.
    pub(super) fn forget_results(&mut self) {
        if let Some(part) = &mut self.search {
            (part.found, part.is_open, part.opens, part.asking) = (None, false, false, None);
        }
    }

    /// Moves to another result, and shows them again when they were closed.
    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(part) = &mut self.search else { return };
        cx.stop_propagation();
        if !part.is_open {
            part.is_open = part.found.is_some();
            if !part.is_open {
                self.look(window, cx);
            }
            return cx.notify();
        }
        let count = match &part.found {
            Some(Found::Pages(it)) => it.rows.len(),
            _ => 0,
        };
        let to = part.cursor.saturating_add_signed(by);
        part.cursor = to.min(count.saturating_sub(1));
        part.scroll.scroll_to_item(part.cursor);
        cx.notify();
    }

    fn open_result(
        &mut self,
        address: String,
        how: How,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(part) = &mut self.search {
            part.is_open = false;
        }
        self.open_row(&address.into(), how, window, cx);
        cx.notify();
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let job = self.works.read(cx).job();
        let Some(part) = &mut self.search else { return };
        let typed = part.input.read(cx).value().to_string();
        if typed.trim().is_empty() {
            self.forget_results();
            return cx.notify();
        }
        let among = Among::clone(&part.among);
        part.opens = false;
        part.asking = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let work = cx.background_spawn(async move {
                job.ask(|around| {
                    let within = match &among {
                        Among::Box(it) => Within::Box(it),
                        Among::These(ids) => Within::These(ids),
                    };
                    macros::search(&within, &typed, around)
                })
            });
            let found = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(part) = &mut this.search else { return };
                part.found = Some(match found {
                    Ok(Some(Out::Pages(it))) => Found::Pages(it),
                    Ok(Some(Out::Problem(why))) => Found::Problem(why.into()),
                    _ => Found::Problem(UNREAD.into()),
                });
                (part.cursor, part.is_open, part.asking) = (0, true, None);
                let first = part.row(0).map(|it| it.address.clone());
                if let Some(first) = first.filter(|_| std::mem::take(&mut part.opens)) {
                    this.open_result(first, How::Here, window, cx);
                }
                cx.notify();
            });
        }));
    }

    /// Over the text below it, so nothing moves.
    fn results(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let part = self.search.as_ref().filter(|it| it.is_open)?;
        let roles = cx.roles();
        let muted = roles.text_muted;
        let note = |text: SharedString| {
            let text = div().px_2().py_1().text_xs().text_color(muted).child(text);
            text.into_any_element()
        };
        let (rows, notes, said) = match part.found.as_ref()? {
            Found::Problem(why) => (Vec::new(), vec![note(why.clone())], why.clone()),
            Found::Pages(pages) => {
                let rows = pages.rows.iter().enumerate();
                let rows = rows.map(|(at, row)| self.result(at, row, at == part.cursor, cx));
                let mut notes = Vec::new();
                if pages.rows.is_empty() {
                    notes.push(note(pages.empty.into()));
                }
                if pages.more {
                    notes.push(note("There are more. Type more words to find them.".into()));
                }
                notes.extend(pages.gaps.map(|it| note(it.into())));
                let said = match pages.rows.len() {
                    0 => pages.empty.into(),
                    1 => "1 result".into(),
                    count => format!("{count} results").into(),
                };
                (rows.collect(), notes, said)
            }
        };
        // On the side with the most room.
        let (at, all) = (part.at.get(), window.viewport_size().height);
        let room = (all - at.bottom()).max(at.top()) - GAP * 2.;
        let results_at = part.results_at.clone();
        let list = v_flex()
            .id("macro-results")
            .role(Role::ListBox)
            .aria_label("Results")
            .occlude()
            .popover_style(cx)
            .test_support()
            .w(at.size.width)
            .max_h(room.min(HIGHEST))
            .p_1()
            .text_sm()
            .overflow_y_scroll()
            .track_scroll(&part.scroll)
            // The focus stays in the box.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .children(rows)
            .children(notes)
            .child(
                div()
                    .h_0()
                    .overflow_hidden()
                    .child(LiveRegion::new("results-said", said)),
            )
            .on_prepaint(move |bounds, _, _| results_at.set(bounds));
        let list = anchored()
            .attach(at, Anchor::BottomLeft)
            .offset(point(px(0.), GAP))
            .child(list);
        let list = deferred(list).with_priority(layer_priority(POPUP_PRIORITY) + 1);
        Some(list.into_any_element())
    }

    fn result(&self, at: usize, row: &Row, is_chosen: bool, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let (icon, kind) = look_of(row.kind, row.live);
        let address = row.address.clone();
        let below = row.space.clone().or_else(|| start(row.preview.as_deref()?));
        let below = below.map(|it| {
            let line = div().text_xs().text_color(roles.text_muted);
            line.child(name("result-about", it))
        });
        let label = format!("{}, {}", row.title, kind.to_lowercase());
        h_flex()
            .id(("macro-result", at))
            .role(Role::ListBoxOption)
            .aria_label(label)
            .aria_selected(is_chosen)
            .test_support()
            .relative()
            .items_start()
            .gap_2()
            .px_2()
            .py_1()
            .flex_shrink_0()
            .rounded(cx.theme().radius_tokens().sm)
            .cursor_pointer()
            .when(is_chosen, |row| {
                let bar = enter_bar(cx).left(px(2.));
                row.bg(roles.selected).aria_active_descendant().child(bar)
            })
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if let Some(part) = this.search.as_mut().filter(|it| it.cursor != at) {
                    part.cursor = at;
                    cx.notify();
                }
            }))
            .child(
                Icon::new(icon)
                    .size_3p5()
                    .mt_1()
                    .flex_shrink_0()
                    .text_color(roles.text_muted),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .child(name("result-title", row.title.clone()))
                    .children(below),
            )
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    let how = How::of(event.modifiers(), cx);
                    this.open_result(address.clone(), how, window, cx);
                }),
            )
            .into_any_element()
    }
}

impl SearchPart {
    fn row(&self, at: usize) -> Option<&Row> {
        match self.found.as_ref()? {
            Found::Pages(it) => it.rows.get(at),
            Found::Problem(_) => None,
        }
    }
}
