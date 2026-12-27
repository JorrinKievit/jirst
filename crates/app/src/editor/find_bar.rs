//! Finding words in the text of a page and replacing them, also in expands that are closed.

use std::{collections::HashMap, ops::Range};

use gpui_kit::{
    AppContext, Context, Entity, Focusable, IntoElement, MouseButton, Role, Subscription, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Sizable, ThemeStyled, WindowExt as _,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Escape, Input, InputEvent, InputState},
        live_region::LiveRegion,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::editor::{ATOM, Find, Hit, Selection, Spot};

use super::RichText;
use crate::{message::Notification, theme::ActiveRoles, ui::chosen};

pub struct FindBar {
    words: Entity<InputState>,
    with: Entity<InputState>,
    find: Find,
    pub(super) hits: Vec<Hit>,
    /// The same by block, for drawing them.
    found: HashMap<u64, Vec<Range<usize>>>,
    _typed: [Subscription; 2],
}

impl RichText {
    /// Opens it with the selected words, or goes to it.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        self.close_suggestions();
        let selected = self.selected_words();
        let bar = self.find_bar.get_or_insert_with(|| {
            let input = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| InputState::new(window, cx).placeholder(hint))
            };
            let words = input("Find", window, cx);
            let with = input("Replace with", window, cx);
            let typed = cx.subscribe_in(
                &words,
                window,
                |this, input, event, window, cx| match event {
                    InputEvent::Change => {
                        let words = input.read(cx).value().to_string();
                        this.look_for(|find| find.words = words, window, cx);
                    }
                    InputEvent::PressEnter { shift, .. } => this.go_to_hit(!shift, window, cx),
                    _ => {}
                },
            );
            let enter = cx.subscribe_in(&with, window, |this, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.replace_hit(window, cx);
                }
            });
            FindBar {
                words,
                with,
                find: Find::default(),
                hits: Vec::new(),
                found: HashMap::new(),
                _typed: [typed, enter],
            }
        });
        let input = bar.words.clone();
        if let Some(words) = selected {
            input.update(cx, |it, cx| it.set_value(words.clone(), window, cx));
            self.look_for(|find| find.words = words, window, cx);
        }
        input.update(cx, |it, cx| it.select_all(window, cx));
        input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_bar = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Without what isn't text. More than one line isn't something to look for.
    fn selected_words(&self) -> Option<String> {
        let Selection { anchor, head } = self.editor.selection();
        let range = anchor.at.min(head.at)..anchor.at.max(head.at);
        let text = self.text(head.text).filter(|_| anchor.text == head.text)?;
        let words = text.line.text.get(range)?;
        (!words.is_empty() && !words.contains([ATOM, '\n'])).then(|| words.into())
    }

    /// After every change of the text or of what is looked for.
    pub(super) fn find_again(&mut self) {
        let Some(bar) = &mut self.find_bar else {
            return;
        };
        bar.hits = self.editor.find(&bar.find);
        bar.found.clear();
        for hit in &bar.hits {
            let ranges = bar.found.entry(hit.text).or_default();
            ranges.push(hit.range.clone());
        }
    }

    /// The one that is selected, also when someone went there in the text.
    pub(super) fn hit_here(&self) -> Option<usize> {
        let Selection { anchor, head } = self.editor.selection();
        let range = anchor.at.min(head.at)..anchor.at.max(head.at);
        let is_it = |it: &Hit| it.text == anchor.text && it.range == range;
        let hits = &self.find_bar.as_ref()?.hits;
        hits.iter()
            .position(is_it)
            .filter(|_| anchor.text == head.text)
    }

    fn look_for(
        &mut self,
        change: impl FnOnce(&mut Find),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = &mut self.find_bar else {
            return;
        };
        let was = bar.find.clone();
        change(&mut bar.find);
        if bar.find == was {
            return;
        }
        self.find_again();
        // Someone who types on stays at the same words as long as they fit.
        let Selection { anchor, head } = self.editor.selection();
        let (start, _) = self.in_order(anchor, head);
        self.show_hit(self.hit_from(start), window, cx);
    }

    /// The first one from here on, or the first of all.
    fn hit_from(&self, from: Spot) -> Option<usize> {
        let bar = self.find_bar.as_ref()?;
        let is_after = |hit: &Hit| {
            let start = Spot {
                text: hit.text,
                at: hit.range.start,
            };
            start == from || self.in_order(from, start).0 == from
        };
        let found = bar.hits.partition_point(|hit| !is_after(hit));
        (!bar.hits.is_empty()).then(|| found % bar.hits.len())
    }

    fn show_hit(&mut self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let bar = self.find_bar.as_ref();
        let hit = bar.and_then(|bar| bar.hits.get(at?).cloned());
        if let Some(Hit { text, range }) = hit {
            let place = |at| Spot { text, at };
            // It opens the expands around it.
            self.select(place(range.start), place(range.end), false, window, cx);
        }
        cx.notify();
    }

    pub(super) fn go_to_hit(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Selection { anchor, head } = self.editor.selection();
        let (start, end) = self.in_order(anchor, head);
        let Some(bar) = &self.find_bar else {
            return;
        };
        let count = bar.hits.len();
        let to = match (self.hit_here(), forward) {
            _ if count == 0 => None,
            (Some(at), true) => Some((at + 1) % count),
            (Some(at), false) => Some((at + count - 1) % count),
            (None, true) => self.hit_from(end),
            (None, false) => self.hit_from(start).map(|at| (at + count - 1) % count),
        };
        self.show_hit(to, window, cx);
    }

    /// The one that is selected, and goes on to the next. Without one it only goes to the first.
    fn replace_hit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = &self.find_bar else {
            return;
        };
        let (find, with) = (bar.find.clone(), bar.with.read(cx).value().to_string());
        let Some(hit) = self.hit_here().and_then(|at| bar.hits.get(at)).cloned() else {
            return self.go_to_hit(true, window, cx);
        };
        let done = self.change_page(window, cx, |it| it.replace(&hit, &find, &with));
        self.close_suggestions();
        if done.is_ok() {
            let caret = self.editor.selection().head;
            self.show_hit(self.hit_from(caret), window, cx);
        }
    }

    fn replace_hits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = &self.find_bar else {
            return;
        };
        let (find, with) = (bar.find.clone(), bar.with.read(cx).value().to_string());
        let count = self.change_page(window, cx, |it| it.replace_all(&find, &with));
        self.close_suggestions();
        let said = match count {
            0 => return,
            1 => "Replaced it in 1 place. Undo takes it back.".to_string(),
            count => format!("Replaced it in {count} places. Undo takes it back."),
        };
        window.push_notification(Notification::success(said), cx);
    }

    /// The places in a text with the words.
    pub(super) fn found_in(&self, key: u64) -> Vec<Range<usize>> {
        let bar = self.find_bar.as_ref();
        let found = bar.and_then(|bar| bar.found.get(&key));
        found.cloned().unwrap_or_default()
    }

    /// Over the text, at the top on the right.
    pub(super) fn draw_find(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let bar = self.find_bar.as_ref()?;
        let roles = cx.roles();
        let count = bar.hits.len();
        let says = match (bar.find.words.is_empty(), count, self.hit_here()) {
            (true, ..) => String::new(),
            (_, 0, _) => "Nothing found".into(),
            (_, _, Some(at)) => format!("{} of {count}", at + 1),
            _ => format!("{count} found"),
        };
        let button = |id: &'static str, icon: IconName, name: &'static str| {
            let button = Button::new(id).ghost().small().icon(icon);
            button.accessibility_label(name).tooltip(name)
        };
        let option = |id, icon, name, is_on, cx: &mut Context<Self>| {
            let button = chosen(Button::new(id), is_on, cx);
            let button = button.toggled(is_on).ghost().small().icon(icon);
            button.accessibility_label(name).tooltip(name)
        };
        let case = option(
            "find-case",
            IconName::CaseSensitive,
            "Match upper and lower case",
            bar.find.case,
            cx,
        );
        let case = case.on_click(cx.listener(|this, _, window, cx| {
            this.look_for(|find| find.case = !find.case, window, cx);
        }));
        let whole = option(
            "find-whole",
            IconName::WholeWord,
            "Whole words",
            bar.find.whole,
            cx,
        );
        let whole = whole.on_click(cx.listener(|this, _, window, cx| {
            this.look_for(|find| find.whole = !find.whole, window, cx);
        }));
        let previous = button("find-previous", IconName::ArrowUp, "Previous (Shift+Enter)")
            .disabled(count == 0)
            .on_click(cx.listener(|this, _, window, cx| this.go_to_hit(false, window, cx)));
        let next = button("find-next", IconName::ArrowDown, "Next (Enter)")
            .disabled(count == 0)
            .on_click(cx.listener(|this, _, window, cx| this.go_to_hit(true, window, cx)));
        let close = button("find-close", IconName::X, "Close (Escape)")
            .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx)));
        let replace = Button::new("replace")
            .small()
            .label("Replace")
            .disabled(count == 0)
            .on_click(cx.listener(|this, _, window, cx| this.replace_hit(window, cx)));
        let all = Button::new("replace-all")
            .small()
            .label("Replace all")
            .disabled(count == 0)
            .on_click(cx.listener(|this, _, window, cx| this.replace_hits(window, cx)));
        let says = div()
            .w(px(92.))
            .flex_shrink_0()
            .text_xs()
            .text_color(roles.text_muted)
            .child(LiveRegion::new("find-count", says));
        let field = |input: &Entity<InputState>, name: &'static str| {
            let field = Input::new(input).small().aria_label(name);
            div().flex_1().min_w_0().child(field)
        };
        let first = h_flex()
            .gap_1()
            .child(field(&bar.words, "Find"))
            .child(says)
            .children([previous, next, case, whole, close]);
        let second = h_flex()
            .gap_1()
            .child(field(&bar.with, "Replace with"))
            .child(replace)
            .child(all);
        let bar = v_flex()
            .id("find-bar")
            .role(Role::Search)
            .aria_label("Find and replace")
            .absolute()
            .top(self.free + px(8.))
            .right_4()
            .w(px(420.))
            .max_w_full()
            .p_2()
            .gap_1p5()
            .occlude()
            .popover_style(cx)
            .text_color(roles.text)
            .cursor_default()
            // A press there isn't one in the text.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.close_find(window, cx);
            }))
            .child(first)
            .child(second)
            .test_support();
        Some(bar)
    }
}
