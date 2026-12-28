//! Comments on words of a page: selecting those, the thread beside them, and the panel with every
//! comment of the page.

use std::{cmp::Reverse, ops::Range};

use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Context, FocusHandle, FontWeight, IntoElement,
    KeyDownEvent, ListAlignment, ListOffset, ListState, Pixels, Role, SharedString, Window,
    actions,
    assets::IconName,
    base::TestSupportExt,
    canvas,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        live_region::LiveRegion,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    div, list, point,
    prelude::*,
    px, size,
};
use jirst_core::{
    adf,
    edits::is_new,
    wiki::{
        comments::{Stand, Thread, Words, letters, with_mark, with_waiting},
        edits::NotNow,
    },
};
use serde_json::Value;

use super::{
    comment_field::Place,
    comments::{NOT_HERE, Talks, comments, counted},
    details::WIDTH,
    keys::Keys,
    make_item,
    page::{PageView, has_text},
    rows::Rows,
    side::Side,
    usual_keys,
};
use crate::{
    palette::Command,
    panel::{
        rich_text::{Commented, Reader},
        when,
    },
    shell::{LocalCopy, Shell},
    shortcuts::{self, Group, Shortcut},
    theme::{ActiveRoles, inner_ring, lifted_shadow},
    ui,
};

/// The mark of the words that someone is writing about.
const NEW: &str = "jirst.new";
/// Settings, for all of Confluence.
const HIDDEN: &str = "app.confluence.comments_hidden";
const ORDER: &str = "app.confluence.comments_order";
/// What is drawn above and below the panel, so that nothing appears late.
const BEYOND_VIEW: Pixels = px(300.);
/// Between the words and the button above them.
const ABOVE: Pixels = px(6.);

actions!(
    comments_on_a_page,
    [
        SelectWords,
        CommentOnWords,
        NextComment,
        PreviousComment,
        NextUnread,
        ShowComments
    ]
);

const SELECT: &str = "Select words with the keyboard";
const PANEL_KEY: &str = "Show or hide the comments";

pub const KEYS: Keys = Keys {
    group: Group {
        name: "Comments on a page",
        shortcuts: &[
            Shortcut {
                name: SELECT,
                side: Some(Side::Confluence),
                place: shortcuts::Place::Main,
                keys: &["f7"],
                action: || Box::new(SelectWords),
            },
            Shortcut {
                name: "Comment on the selected words",
                side: Some(Side::Confluence),
                place: shortcuts::Place::Main,
                keys: &["secondary-alt-c"],
                action: || Box::new(CommentOnWords),
            },
            Shortcut {
                name: "Next comment in the text",
                side: Some(Side::Confluence),
                place: shortcuts::Place::Main,
                keys: &["ctrl-.", "secondary-alt-n"],
                action: || Box::new(NextComment),
            },
            Shortcut {
                name: "Previous comment in the text",
                side: Some(Side::Confluence),
                place: shortcuts::Place::Main,
                keys: &["ctrl-,"],
                action: || Box::new(PreviousComment),
            },
            Shortcut {
                name: "Next new comment",
                side: Some(Side::Confluence),
                place: shortcuts::Place::Main,
                keys: &["secondary-shift-u"],
                action: || Box::new(NextUnread),
            },
            Shortcut {
                name: PANEL_KEY,
                side: Some(Side::Confluence),
                place: shortcuts::Place::Main,
                keys: &["ctrl-]"],
                action: || Box::new(ShowComments),
            },
        ],
    },
    act: |root, cx| {
        root.on_action(cx.listener(|shell, _: &CommentOnWords, window, cx| {
            shell.in_comments(|page, _, cx| page.comment_on_words(cx), window, cx);
        }))
        .on_action(cx.listener(|shell, _: &NextComment, window, cx| {
            shell.in_comments(|page, _, cx| page.step_comment(true, cx), window, cx);
        }))
        .on_action(cx.listener(|shell, _: &PreviousComment, window, cx| {
            shell.in_comments(|page, _, cx| page.step_comment(false, cx), window, cx);
        }))
        .on_action(cx.listener(|shell, _: &SelectWords, window, cx| {
            shell.in_comments(PageView::select_with_keyboard, window, cx);
        }))
        .on_action(cx.listener(|shell, _: &NextUnread, window, cx| {
            shell.in_comments(|page, _, cx| page.next_unread(cx), window, cx);
        }))
        .on_action(cx.listener(|shell, _: &ShowComments, window, cx| {
            shell.in_comments(PageView::toggle_comments, window, cx);
        }))
    },
};

impl Shell {
    pub(super) fn in_comments(
        &mut self,
        act: impl FnOnce(&mut PageView, &mut Window, &mut Context<PageView>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let can: fn(&PageView) -> bool = PageView::can_have_comments;
        let why_not = "Only a page or blog post that you read has comments";
        let run = |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            let Some(page) = shell.read_page(window, cx) else {
                return;
            };
            window.defer(cx, move |window, cx| {
                page.update(cx, |page, cx| act(page, window, cx));
            });
        };
        usual_keys::on_page(self, (can, why_not), run, window, cx);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    All,
    Open,
    Resolved,
    Unread,
    Footer,
}

impl Filter {
    const ALL: [Filter; 5] = [
        Filter::All,
        Filter::Open,
        Filter::Resolved,
        Filter::Unread,
        Filter::Footer,
    ];

    fn name(self) -> &'static str {
        match self {
            Filter::All => "All comments",
            Filter::Open => "Open",
            Filter::Resolved => "Resolved",
            Filter::Unread => "New since your last visit",
            Filter::Footer => "About the whole page",
        }
    }

    /// In the place of the list when there is nothing in it.
    fn nothing(self, talks: &Talks) -> &'static str {
        match self {
            _ if !talks.is_known => NOT_HERE,
            Filter::All if !talks.may_write => "No comments yet",
            Filter::All => "No comments yet. Select words in the text to comment on them.",
            Filter::Open => "No open comments",
            Filter::Resolved => "No resolved comments",
            Filter::Unread if talks.since.is_none() => "This is the first time that you are here",
            Filter::Unread => "Nobody commented since your last visit",
            Filter::Footer => "No comments about the whole page",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Order {
    OnPage,
    Newest,
    Oldest,
}

impl Order {
    const ALL: [Order; 3] = [Order::OnPage, Order::Newest, Order::Oldest];

    fn name(self) -> &'static str {
        match self {
            Order::OnPage => "As on the page",
            Order::Newest => "Newest first",
            Order::Oldest => "Oldest first",
        }
    }

    /// For the setting.
    fn id(self) -> &'static str {
        match self {
            Order::OnPage => "page",
            Order::Newest => "newest",
            Order::Oldest => "oldest",
        }
    }
}

/// Every comment of the page.
pub struct Panel {
    pub focus: FocusHandle,
    list: ListState,
    rows: Rows,
    /// The first comments of the threads in the list, in its order.
    shown: Vec<u64>,
    filter: Filter,
    order: Order,
}

fn setting(copy: &LocalCopy, name: &str) -> Option<String> {
    copy.store.borrow().as_ref()?.setting(name).ok().flatten()
}

fn place_of(thread: &Thread) -> Option<&Range<usize>> {
    match &thread.stand {
        Stand::Open(it) | Stand::Resolved(Some(it)) => Some(it),
        _ => None,
    }
}

/// What is about all of the page, or lost its words, comes after the text.
fn in_order_of_page(thread: &Thread) -> (bool, bool, Option<usize>) {
    let place = place_of(thread);
    (
        place.is_none(),
        thread.stand == Stand::Footer,
        place.map(|it| it.start),
    )
}

fn is_resolved(thread: &Thread) -> bool {
    matches!(thread.stand, Stand::Resolved(_))
}

impl PageView {
    /// Only pages and blog posts have them. They are about the page as it is now, so not beside its
    /// editor or its old versions.
    pub fn can_have_comments(&self) -> bool {
        let content = self.about.as_ref().map(|it| &it.content);
        let is_read = self.editor.is_none() && self.history.is_none();
        content.is_some_and(|it| has_text(it.kind)) && is_read
    }

    /// Whether the thread stands beside its words.
    pub(super) fn shows_card(&self, cx: &App) -> bool {
        let talks = &self.talks;
        let has_any = talks.new_words(cx).is_some() || self.open_talk().is_some();
        self.can_have_comments()
            && talks.panel.is_none()
            && !self.shows_details()
            && self.has_room_for_details()
            && has_any
    }

    fn open_talk(&self) -> Option<&Thread> {
        self.talks.thread(self.talks.open?)
    }

    /// Something else is in the place of the list of headings.
    pub(super) fn has_comments_beside(&self, cx: &App) -> bool {
        self.can_have_comments() && self.talks.panel.is_some() || self.shows_card(cx)
    }

    /// The panel or the card went away with the keyboard in it.
    pub(super) fn has_lost_comments(&self, window: &Window, cx: &App) -> bool {
        let panel = self.talks.panel.as_ref();
        let panel = panel.filter(|_| !self.can_have_comments());
        panel.is_some_and(|it| it.focus.contains_focused(window, cx))
            || !self.shows_card(cx) && self.talks.card.contains_focused(window, cx)
    }

    /// The open thread comes in the panel when the window is too narrow for it beside its words.
    /// That can also be so later. Then the keyboard goes there, when someone wants that.
    pub(super) fn make_room_for_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Before the first frame nobody knows how wide it is.
        if self.width.get() <= px(0.) || !self.can_have_comments() {
            return;
        }
        let has_thread = self.open_talk().is_some() || self.talks.new_words(cx).is_some();
        let has_place = self.talks.panel.is_some() || self.has_room_for_details();
        if self.talks.wants_place && has_thread && !has_place {
            self.open_comments(cx);
        }
        self.talks.wants_place = self.shows_card(cx);
        if std::mem::take(&mut self.talks.focuses_thread) {
            let focus = match (&self.talks.panel, self.talks.open) {
                (Some(panel), Some(open)) => {
                    let at = panel.shown.iter().position(|it| *it == open);
                    let row = at.and_then(|at| panel.rows.focus(at));
                    row.unwrap_or(&panel.focus).clone()
                }
                (Some(panel), None) => panel.focus.clone(),
                _ => self.talks.card.clone(),
            };
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
    }

    /// After the threads, the fields or what is open changed.
    pub(super) fn talks_changed(&mut self, cx: &mut Context<Self>) {
        if self.open_talk().is_none() && self.talks.open.is_some_and(|it| !is_new(it)) {
            self.talks.open = None;
        }
        self.talks.is_hidden = setting(&self.jira, HIDDEN).as_deref() == Some("true");
        let is_hidden = self.talks.is_hidden;
        let mut marks = std::collections::HashMap::new();
        for it in &self.talks.all {
            let is_open = self.talks.open == Some(it.first.comment.id);
            let about = it.first.comment.about.as_ref();
            if let (Stand::Open(_), Some(about)) = (&it.stand, about) {
                let how = match (is_open, is_hidden) {
                    (true, _) => Commented::Open,
                    (false, true) => Commented::Not,
                    (false, false) => Commented::Shown,
                };
                marks.insert(about.mark.clone(), how);
            }
        }
        marks.insert(NEW.into(), Commented::Open);
        *self.talks.marks.borrow_mut() = marks;
        self.fit_comments(cx);
        self.show_marks(cx);
        cx.notify();
    }

    /// The marks that the text itself doesn't have: of comments that wait, and of a new one.
    fn own_marks(&self, doc: &Value, cx: &App) -> Vec<(String, Range<usize>)> {
        let mut all = Vec::new();
        // Their places are those in the newest text.
        if !self.has_newer() {
            for it in &self.talks.all {
                if let (Stand::Open(range), Some(about)) = (&it.stand, &it.first.comment.about)
                    && is_new(it.first.comment.id)
                {
                    all.push((about.mark.clone(), range.clone()));
                }
            }
        }
        if let Some(field) = self.talks.new_words(cx)
            && let Place::Words(words) = &field.read(cx).place
        {
            all.extend(words.letters(doc).map(|it| (NEW.to_string(), it)));
        }
        all
    }

    /// The text as it is on the screen.
    pub(super) fn with_marks(&mut self, doc: &Value, cx: &App) -> Value {
        let own = self.own_marks(doc, cx);
        let new = own.iter().find(|it| it.0 == NEW);
        let shown = match self.has_newer() {
            true => doc.clone(),
            false => with_waiting(doc, &self.talks.all),
        };
        let shown = match new {
            Some((mark, range)) => with_mark(&shown, range, mark),
            None => shown,
        };
        self.shown_marks = own;
        shown
    }

    fn show_marks(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.text.as_ref().map(|it| it.doc.clone()) else {
            return;
        };
        if self.own_marks(&text, cx) == self.shown_marks {
            return;
        }
        let marked = self.with_marks(&text, cx);
        let blocks = self.blocks_of(&marked).into();
        self.reader.update(cx, |reader, cx| reader.show(blocks, cx));
    }

    /// Someone pressed words with these comments. A press on words with several goes on to the next.
    pub(super) fn open_marks(&mut self, marks: &[String], cx: &mut Context<Self>) {
        let of = |mark: &String| {
            let mut all = self.talks.all.iter();
            let found = all.find(|it| {
                let about = it.first.comment.about.as_ref();
                about.is_some_and(|it| it.mark == *mark) && matches!(it.stand, Stand::Open(_))
            });
            found.map(|it| it.first.comment.id)
        };
        let all: Vec<u64> = marks.iter().filter_map(of).collect();
        if all.is_empty() && marks.iter().any(|it| it == NEW) {
            let field = self.talks.new_words(cx);
            if let Some(place) = field.map(|it| it.read(cx).place.clone()) {
                self.write_words(place, cx);
            }
            return;
        }
        let now = all.iter().position(|it| Some(*it) == self.talks.open);
        let next = now.map_or(0, |at| (at + 1) % all.len());
        let Some(next) = all.get(next) else {
            return;
        };
        self.talks.forget_found();
        self.open_thread(*next, false, cx);
        self.talks.focuses_thread = true;
    }

    /// Shows the field for a comment on words, with the keyboard in it.
    fn write_words(&mut self, place: Place, cx: &mut Context<Self>) {
        self.talks.open = None;
        self.details = None;
        self.talks.wants_place = true;
        self.write_at(place, cx);
        self.talks_changed(cx);
    }

    /// Shows a thread on words: beside them, or in the panel.
    pub(super) fn open_thread(&mut self, first: u64, scrolls: bool, cx: &mut Context<Self>) {
        self.talks.open = Some(first);
        let Some(thread) = self.talks.thread(first) else {
            return;
        };
        let is_in_text = matches!(thread.stand, Stand::Open(_));
        let mark = thread.first.comment.about.as_ref();
        let mark = mark.map(|it| it.mark.clone()).filter(|_| is_in_text);
        if !is_in_text && self.talks.panel.is_none() {
            self.open_comments(cx);
        }
        self.details = None;
        self.talks.wants_place = true;
        if let Some(panel) = &mut self.talks.panel
            && !panel.shown.contains(&first)
        {
            panel.filter = Filter::All;
        }
        self.talks_changed(cx);
        self.show_in_panel(first);
        if let Some(mark) = mark.filter(|_| scrolls) {
            self.reader
                .update(cx, |reader, cx| reader.scroll_to_comment(&mark, cx));
        }
        cx.notify();
    }

    pub(super) fn close_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.talks.open.map(|it| self.focus_of_thread(it, cx));
        self.talks.open = None;
        self.talks_changed(cx);
        match (&self.talks.panel, focus) {
            (Some(_), Some(focus)) => focus.focus(window, cx),
            _ => self.focus(cx).focus(window, cx),
        }
    }

    /// A thread can be gone from the text now: resolved or deleted.
    /// The keyboard was put on what has it, before that.
    pub(super) fn left_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stands = |it: &Thread| matches!(it.stand, Stand::Open(_) | Stand::NotKnown);
        if self.talks.panel.is_some() || self.open_talk().is_some_and(stands) {
            return;
        }
        self.talks.open = None;
        self.talks_changed(cx);
        if self.talks.card.is_focused(window) {
            self.focus(cx).focus(window, cx);
        }
    }

    fn step_comment(&mut self, is_next: bool, cx: &mut Context<Self>) {
        let all = self.talks.in_text.clone();
        if all.is_empty() {
            return self.say("Nobody commented on words of this page", cx);
        }
        let now = self
            .talks
            .open
            .and_then(|open| all.iter().position(|it| *it == open));
        let to = match (now, is_next) {
            (None, true) => 0,
            (None, false) => all.len() - 1,
            (Some(at), true) => (at + 1) % all.len(),
            (Some(at), false) => (at + all.len() - 1) % all.len(),
        };
        self.talks.forget_found();
        self.open_thread(all[to], true, cx);
        self.talks.focuses_thread = true;
    }

    /// Goes to the next comment of someone else since the last visit, in the order of the page.
    fn next_unread(&mut self, cx: &mut Context<Self>) {
        let is_new =
            |it: &&Thread| comments(it).any(|it| self.talks.is_unread(&it.comment, &self.me));
        let mut all: Vec<&Thread> = self.talks.all.iter().filter(is_new).collect();
        // As in the panel.
        all.sort_by_key(|it| in_order_of_page(it));
        let all: Vec<u64> = all.iter().map(|it| it.first.comment.id).collect();
        let now = self
            .talks
            .open
            .and_then(|open| all.iter().position(|it| *it == open));
        let next = now.map_or(0, |at| (at + 1) % all.len());
        let Some(next) = all.get(next) else {
            return self.say(Filter::Unread.nothing(&self.talks), cx);
        };
        self.talks.forget_found();
        self.open_thread(*next, true, cx);
        self.talks.focuses_thread = true;
    }

    /// A caret in the text, to select words with. Pressed again, it goes away.
    fn select_with_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let keys = shortcuts::spoken("secondary-alt-c");
        let text = match Reader::turn_caret(&self.reader, window, cx) {
            None => "There is no text in view to select".into(),
            Some(false) => return,
            Some(true) if self.talks.may_write => {
                format!("Shift and the arrows select words, {keys} comments on them. Esc stops.")
            }
            Some(true) => "Shift and the arrows select words. Esc stops.".into(),
        };
        self.say(text, cx);
    }

    /// "Comment" on what is selected.
    pub(super) fn comment_on_words(&mut self, cx: &mut Context<Self>) {
        if !self.talks.may_write {
            return self.say(NotNow::NoComments.to_string(), cx);
        }
        if let Some(field) = self.talks.new_words(cx).cloned() {
            let place = field.read(cx).place.clone();
            if field.read(cx).is_changed(cx) {
                self.write_words(place, cx);
                return self.say("Save or cancel this comment first", cx);
            }
            self.talks.fields.retain(|it| *it != field);
        }
        let selected = self.reader.read(cx).selected_letters(cx);
        let (Some(selected), Some(text)) = (selected, &self.text) else {
            return self.say(NotNow::NoWords.to_string(), cx);
        };
        // Better no comment than one on other words.
        if selected.all != letters(&text.doc) {
            return self.say(
                "Jirst can't tell where these words are in this page. Comment on them in the browser",
                cx,
            );
        }
        let words = selected.range.and_then(|it| Words::select(&text.doc, it));
        let Some(words) = words else {
            return self.say(NotNow::NoWords.to_string(), cx);
        };
        self.write_words(Place::Words(Box::new(words)), cx);
    }

    // The panel.

    fn open_comments(&mut self, cx: &mut Context<Self>) {
        if self.talks.panel.is_some() {
            return;
        }
        self.details = None;
        let order = setting(&self.jira, ORDER);
        let mut orders = Order::ALL.into_iter();
        self.talks.panel = Some(Panel {
            focus: cx.focus_handle().tab_stop(true),
            list: ListState::new(0, ListAlignment::Top, BEYOND_VIEW),
            rows: Rows::default(),
            shown: Vec::new(),
            filter: Filter::All,
            order: orders
                .find(|it| Some(it.id()) == order.as_deref())
                .unwrap_or(Order::OnPage),
        });
        self.talks_changed(cx);
        if let Some(open) = self.talks.open {
            self.show_in_panel(open);
        }
    }

    pub fn toggle_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.talks.panel.take().is_some() {
            if !self.has_room_for_details() {
                self.talks.open = None;
            }
            self.talks_changed(cx);
            return self.talks.panel_button.focus(window, cx);
        }
        self.open_comments(cx);
        if let Some(panel) = &self.talks.panel {
            panel.focus.focus(window, cx);
        }
    }

    /// Which threads are in the list, and in what order.
    fn fit_comments(&mut self, cx: &mut Context<Self>) {
        let Some(mut panel) = self.talks.panel.take() else {
            return;
        };
        let mut all: Vec<&Thread> = self.talks.all.iter().collect();
        all.retain(|it| match panel.filter {
            Filter::All => true,
            Filter::Open => !is_resolved(it),
            Filter::Resolved => is_resolved(it),
            Filter::Unread => comments(it).any(|it| self.talks.is_unread(&it.comment, &self.me)),
            Filter::Footer => it.stand == Stand::Footer,
        });
        let last = |it: &Thread| comments(it).map(|it| it.comment.at).max();
        match panel.order {
            Order::OnPage => all.sort_by_key(|it| in_order_of_page(it)),
            Order::Newest => all.sort_by_key(|it| Reverse(last(it))),
            Order::Oldest => all.sort_by_key(|it| it.first.comment.at),
        }
        let shown: Vec<u64> = all.iter().map(|it| it.first.comment.id).collect();
        let top = panel.list.logical_scroll_top();
        if shown == panel.shown {
            // One can be higher now.
            panel.list.remeasure_items(0..shown.len());
        } else {
            let at = panel.shown.get(top.item_ix);
            let at = at.and_then(|at| shown.iter().position(|it| it == at));
            panel.list.reset(shown.len());
            panel.list.scroll_to(ListOffset {
                item_ix: at.unwrap_or(top.item_ix.min(shown.len().saturating_sub(1))),
                offset_in_item: if at.is_some() {
                    top.offset_in_item
                } else {
                    px(0.)
                },
            });
        }
        let keys = shown.iter().map(|it| it.to_string().into());
        let gone = panel.rows.fit(keys, cx);
        panel.shown = shown;
        self.talks.lost.extend(gone);
        self.talks.panel = Some(panel);
    }

    fn show_in_panel(&self, first: u64) {
        if let Some(panel) = &self.talks.panel
            && let Some(at) = panel.shown.iter().position(|it| *it == first)
        {
            // One that is in view stays where someone pressed it.
            if panel.list.bounds_for_item(at).is_some() {
                return panel.list.scroll_to_reveal_item(at);
            }
            panel.list.scroll_to(ListOffset {
                item_ix: at,
                offset_in_item: px(0.),
            });
        }
    }

    #[cfg(test)]
    pub(super) fn first_in_panel(&self) -> Option<u64> {
        let panel = self.talks.panel.as_ref()?;
        let at = panel.list.logical_scroll_top().item_ix;
        panel.shown.get(at).copied()
    }

    #[cfg(test)]
    pub(super) fn scroll_panel(&self, at: usize) {
        let panel = self.talks.panel.as_ref().unwrap();
        panel.list.scroll_to(ListOffset {
            item_ix: at,
            offset_in_item: px(0.),
        });
    }

    fn show_top(&self) {
        if let Some(panel) = &self.talks.panel {
            panel.list.scroll_to(ListOffset::default());
        }
    }

    fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.talks.panel {
            panel.filter = filter;
        }
        self.talks_changed(cx);
        self.show_top();
    }

    fn set_order(&mut self, order: Order, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.talks.panel {
            panel.order = order;
        }
        self.talks_changed(cx);
        self.show_top();
        self.shell_later(move |shell, cx| shell.set(ORDER, order.id(), cx), cx);
    }

    fn toggle_colours(&self, cx: &mut Context<Self>) {
        let to = (!self.talks.is_hidden).to_string();
        self.shell_later(
            move |shell, cx| {
                shell.set(HIDDEN, &to, cx);
                for page in shell.wiki_pages() {
                    page.update(cx, |page, cx| page.talks_changed(cx));
                }
            },
            cx,
        );
    }

    fn press_in_comments(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        if event.keystroke.key == "escape" {
            self.toggle_comments(window, cx);
            return cx.stop_propagation();
        }
        let Some(panel) = &mut self.talks.panel else {
            return;
        };
        if panel.rows.press(event, window, cx) {
            panel.list.scroll_to_reveal_item(panel.rows.at());
            return cx.notify();
        }
        if !panel.focus.is_focused(window) {
            return;
        }
        let screen = panel.list.viewport_bounds().size.height * 0.9;
        match event.keystroke.key.as_str() {
            "down" => panel.list.scroll_by(px(40.)),
            "up" => panel.list.scroll_by(px(-40.)),
            "pagedown" => panel.list.scroll_by(screen),
            "pageup" => panel.list.scroll_by(-screen),
            "home" => panel.list.scroll_to(ListOffset::default()),
            "end" => panel.list.scroll_to_end(),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The words that a thread is about, with a line in the colour that they have in the text.
    fn words_of(&self, thread: &Thread, cx: &App) -> Option<AnyElement> {
        let words = thread.first.comment.about.as_ref()?.words.trim();
        let words = (!words.is_empty()).then(|| quote(words.to_string().into(), cx));
        let note = match &thread.stand {
            Stand::Lost => Some("These words aren't on the page any more"),
            Stand::NotKnown => Some("Jirst doesn't have the text with these words yet"),
            _ => None,
        };
        let note = note.map(|text| {
            let line = div().id("words-gone").role(Role::Note).aria_label(text);
            line.test_support()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(text)
        });
        Some(
            v_flex()
                .gap_1()
                .children(words)
                .children(note)
                .into_any_element(),
        )
    }

    /// The comments of a thread, with "Resolve" for all of it.
    fn thread(&self, place: &'static str, thread: &Thread, cx: &mut Context<Self>) -> AnyElement {
        let first = thread.first.comment.id;
        let lines: Vec<_> = comments(thread)
            .map(|it| self.comment(place, thread, it, cx))
            .collect();
        let resolved = is_resolved(thread);
        let about = thread.first.comment.about.as_ref();
        let by = about.filter(|_| resolved).map(|it| {
            let name = it
                .by
                .as_deref()
                .and_then(|by| self.talks.names.get(by).cloned());
            let who = match it.by.as_deref() == Some(&self.me) {
                true => "You".into(),
                false => name.unwrap_or_else(|| "Someone".into()),
            };
            let when = it.at.map(|at| when(at, chrono::Utc::now()));
            let text = format!("{who} resolved this {}", when.unwrap_or_default());
            div()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(text.trim_end().to_string())
        });
        // Confluence only knows it of comments on words, and takes it from whoever may comment.
        let can = self.talks.may_write && about.is_some_and(|it| !it.mark.is_empty());
        let name = self.talks.name_of(&thread.first.comment, &self.me);
        let resolve = can.then(|| {
            let (label, icon) = match resolved {
                true => ("Reopen", IconName::RefreshCw),
                false => ("Resolve", IconName::Check),
            };
            Button::new(SharedString::from(format!("{place}-resolve-{first}")))
                .small()
                .icon(icon)
                .label(label)
                .accessibility_label(format!("{label} the conversation of {name}"))
                .on_click(cx.listener(move |page, _, window, cx| {
                    page.resolve(first, !resolved, window, cx);
                }))
        });
        v_flex()
            .gap_3()
            .children(lines)
            .children(by)
            .children(resolve.map(|it| h_flex().child(it)))
            .into_any_element()
    }
}

fn quote(words: SharedString, cx: &App) -> AnyElement {
    let roles = cx.roles();
    div()
        .min_w_0()
        .pl_2()
        .border_l_2()
        .border_color(roles.comment)
        .text_xs()
        .text_color(roles.text_muted)
        .line_clamp(2)
        .text_ellipsis()
        .child(words)
        .into_any_element()
}

/// Draws something over its parent, in a place that is only known once the text is drawn. `place`
/// gets the room there is and the size of what comes in it.
fn placed(
    draw: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> Option<AnyElement> + 'static,
    place: impl FnOnce(Bounds<Pixels>, gpui_kit::Size<Pixels>, &App) -> gpui_kit::Point<Pixels>
    + 'static,
) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let mut drawn = draw(bounds, window, cx)?;
            let room = size(
                AvailableSpace::Definite(bounds.size.width),
                AvailableSpace::MaxContent,
            );
            let size = drawn.layout_as_root(room, window, cx);
            let at = place(bounds, size, cx);
            drawn.prepaint_at(at, window, cx);
            Some(drawn)
        },
        |_, drawn, window, cx| {
            if let Some(mut drawn) = drawn {
                drawn.paint(window, cx);
            }
        },
    )
    .absolute()
    .inset_0()
}

/// The button above the words that someone selected.
pub fn on_selection(page: &PageView, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let talks = &page.talks;
    // With an unfinished comment, "Comment" goes back to that and says so.
    if !page.can_have_comments() {
        return None;
    }
    let may_write = talks.may_write;
    let (this, reader) = (cx.weak_entity(), page.reader.clone());
    let words = reader.clone();
    let draw = move |view: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
        let at = reader.read(cx).selected_at(cx)?;
        if at.bottom() < view.top() || at.top() > view.bottom() {
            return None;
        }
        let make = make_item::button(&this);
        let comment = may_write.then(|| {
            let keys = shortcuts::spoken("secondary-alt-c");
            Button::new("comment-on-words")
                .small()
                .icon(IconName::MessageSquare)
                .label("Comment")
                .tooltip(format!("Comment on these words ({keys})"))
                .on_click(move |_, _, cx| {
                    let _ = this.update(cx, |page, cx| page.comment_on_words(cx));
                })
        });
        let button = h_flex()
            .gap_1()
            .occlude()
            .rounded(cx.theme().radius)
            .bg(cx.roles().menu)
            .shadow(lifted_shadow(cx))
            .keep_text_selection("keeps-selection")
            .children(comment)
            .child(make);
        Some(h_flex().child(button).into_any_element())
    };
    let place = move |view: Bounds<Pixels>, size: gpui_kit::Size<Pixels>, cx: &App| {
        let at = words.read(cx).selected_at(cx).unwrap_or_default();
        let above = at.top() - size.height - ABOVE;
        // Below the first line when there is no room above it.
        let top = if above < view.top() {
            at.bottom() + ABOVE
        } else {
            above
        };
        let left = at.left().min(view.right() - px(280.)).max(view.left());
        point(left, top)
    };
    Some(placed(draw, place).into_any_element())
}

/// The open thread, or the field for a new one, beside its words.
pub fn card(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    if !page.shows_card(cx) {
        return None;
    }
    let mark = match page.open_talk() {
        Some(it) => it.first.comment.about.as_ref()?.mark.clone(),
        None => NEW.into(),
    };
    let (this, reader) = (cx.entity(), page.reader.clone());
    let draw = move |room: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        this.update(cx, |page, cx| {
            card_inside(page, room.size.height, window, cx)
        })
    };
    let kept = page.talks.card_at.clone();
    let place = move |room: Bounds<Pixels>, size: gpui_kit::Size<Pixels>, cx: &App| {
        // Its words can be far out of view, and then it stays at that end.
        let top = reader.read(cx).top_of_comment(&mark);
        let top = top.map(|it| it - room.top()).unwrap_or(kept.get());
        kept.set(top);
        let lowest = (room.size.height - size.height - px(8.)).max(px(8.));
        point(room.left(), room.top() + top.max(px(8.)).min(lowest))
    };
    let column = div()
        .relative()
        .w(WIDTH)
        .flex_shrink_0()
        .h_full()
        .child(placed(draw, place));
    Some(column.into_any_element())
}

fn icon_button(id: &'static str, icon: IconName, name: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .xsmall()
        .icon(icon)
        .tooltip(name)
        .accessibility_label(name)
}

fn card_inside(
    page: &PageView,
    room: Pixels,
    window: &mut Window,
    cx: &mut Context<PageView>,
) -> Option<AnyElement> {
    let roles = cx.roles();
    let has_keyboard = page.talks.card.is_focused(window) && window.last_input_was_keyboard();
    let new = page.talks.new_words(cx).cloned();
    let thread = page.open_talk();
    let (label, inside) = match (thread, new) {
        (Some(it), _) => {
            let words = it.first.comment.about.as_ref().map_or("", |it| &it.words);
            (format!("Comments on: {words}"), page.thread("card", it, cx))
        }
        (None, Some(field)) => ("New comment".to_string(), page.words_field(&field, cx)),
        (None, None) => return None,
    };
    let count = page.talks.in_text.len();
    let steps = (thread.is_some() && count > 1).then(|| {
        let step = |id, icon, name, is_next| {
            icon_button(id, icon, name)
                .on_click(cx.listener(move |page, _, _, cx| page.step_comment(is_next, cx)))
        };
        h_flex()
            .child(step(
                "previous-comment",
                IconName::ChevronUp,
                "Previous comment in the text",
                false,
            ))
            .child(step(
                "next-comment",
                IconName::ChevronDown,
                "Next comment in the text",
                true,
            ))
    });
    // A new one has "Cancel".
    let close = thread.is_some().then(|| {
        icon_button("close-thread", IconName::X, "Close")
            .on_click(cx.listener(|page, _, window, cx| page.close_thread(window, cx)))
    });
    let top = thread.is_some().then(|| {
        h_flex()
            .flex_shrink_0()
            .justify_end()
            .pt_1()
            .px_1()
            .children(steps)
            .children(close)
    });
    let mut shadow = Vec::new();
    if has_keyboard {
        shadow.push(inner_ring(roles.accent_text, 2.));
    }
    let card = v_flex()
        .id("comment-card")
        .role(Role::Complementary)
        .aria_label(label)
        .test_support()
        .key_context(shortcuts::DETAILS)
        .track_focus(&page.talks.card)
        .on_key_down(cx.listener(|page, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                cx.stop_propagation();
                page.close_thread(window, cx);
            }
        }))
        .w(WIDTH - px(12.))
        .max_h(room - px(16.))
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(roles.line)
        .bg(roles.raised)
        .shadow(shadow)
        .children(top)
        .child(
            v_flex()
                .id("comment-card-inside")
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&page.talks.card_scroll)
                .p_3()
                .when(thread.is_some(), |it| it.pt_0())
                .child(inside),
        );
    Some(card.into_any_element())
}

/// In the row above the page.
pub fn button(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    if !page.can_have_comments() {
        return None;
    }
    let is_on = page.talks.panel.is_some();
    let count = page.talks.all.iter().filter(|it| !is_resolved(it)).count();
    let button = ui::chosen(Button::new("page-comments").small(), is_on, cx)
        .icon(IconName::MessageSquare)
        .tooltip("Comments")
        .when(count > 0 && !page.is_tight(), |it| {
            it.label(count.to_string())
        })
        .accessibility_label(match count {
            0 => "Comments".to_string(),
            _ => format!("Comments, {count} open"),
        })
        .toggled(is_on)
        .track_focus(&page.talks.panel_button)
        .on_click(cx.listener(|page, _, window, cx| page.toggle_comments(window, cx)));
    Some(button.into_any_element())
}

pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    let pages: Vec<_> = shell.shown_pages().into_iter().flatten().collect();
    let pages: Vec<_> = pages
        .iter()
        .map(|it| it.read(cx))
        .filter(|it| it.can_have_comments())
        .collect();
    if pages.is_empty() {
        return Vec::new();
    }
    let is_on = pages.iter().any(|it| it.talks.panel.is_some());
    let mut all = vec![Command {
        name: match is_on {
            true => "Show or hide comments of this page",
            false => "Show comments of this page",
        }
        .into(),
        icon: IconName::MessageSquare,
        keys: Some(PANEL_KEY),
        run: |shell, window, cx| shell.in_comments(PageView::toggle_comments, window, cx),
    }];
    all.push(Command {
        name: SELECT.into(),
        icon: IconName::TextCursorInput,
        keys: Some(SELECT),
        run: |shell, window, cx| {
            shell.in_comments(PageView::select_with_keyboard, window, cx);
        },
    });
    let can_write =
        |it: &&PageView| it.talks.may_write && it.reader.read(cx).selection(cx).is_some();
    if pages.iter().any(can_write) {
        all.push(Command {
            name: "Comment on the selected words".into(),
            icon: IconName::MessageSquare,
            keys: Some("secondary-alt-c"),
            run: |shell, window, cx| {
                shell.in_comments(|page, _, cx| page.comment_on_words(cx), window, cx);
            },
        });
    }
    if pages.iter().any(|it| !it.talks.in_text.is_empty()) {
        all.push(Command {
            name: "Next comment in the text".into(),
            icon: IconName::ChevronDown,
            keys: Some("secondary-alt-n"),
            run: |shell, window, cx| {
                shell.in_comments(|page, _, cx| page.step_comment(true, cx), window, cx);
            },
        });
        all.push(Command {
            name: "Show or hide the colours of comments".into(),
            icon: IconName::Eye,
            keys: None,
            run: |shell, window, cx| {
                shell.in_comments(|page, _, cx| page.toggle_colours(cx), window, cx);
            },
        });
    }
    all
}

/// All comments of the page. `is_over` when it lies on the text.
pub fn panel(
    page: &PageView,
    is_over: bool,
    window: &mut Window,
    cx: &mut Context<PageView>,
) -> Option<AnyElement> {
    let panel = page
        .talks
        .panel
        .as_ref()
        .filter(|_| page.can_have_comments())?;
    let roles = cx.roles();
    let has_keyboard = panel.focus.is_focused(window) && window.last_input_was_keyboard();
    let this = cx.weak_entity();
    let (filter, order) = (panel.filter, panel.order);
    let filters = icon_button("filter-comments", IconName::Funnel, "Which comments show");
    let filters = ui::chosen(filters, filter != Filter::All, cx)
        .accessibility_label(format!("Which comments show: {}", filter.name()))
        .dropdown_menu({
            let this = this.clone();
            move |menu: PopupMenu, _, _| {
                Filter::ALL.into_iter().fold(menu, |menu, it| {
                    let this = this.clone();
                    let line = PopupMenuItem::new(it.name()).checked(it == filter);
                    menu.item(line.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |page, cx| page.set_filter(it, cx));
                    }))
                })
            }
        });
    let orders = icon_button(
        "order-comments",
        IconName::ArrowDownWideNarrow,
        "The order of the comments",
    )
    .accessibility_label(format!("The order of the comments: {}", order.name()))
    .dropdown_menu(move |menu: PopupMenu, _, _| {
        Order::ALL.into_iter().fold(menu, |menu, it| {
            let this = this.clone();
            let line = PopupMenuItem::new(it.name()).checked(it == order);
            menu.item(line.on_click(move |_, _, cx| {
                let _ = this.update(cx, |page, cx| page.set_order(it, cx));
            }))
        })
    });
    let (icon, tip) = match page.talks.is_hidden {
        true => (IconName::EyeOff, "Show the colours in the text"),
        false => (IconName::Eye, "Hide the colours in the text"),
    };
    let colours = icon_button("comment-colours", icon, tip)
        .on_click(cx.listener(|page, _, _, cx| page.toggle_colours(cx)));
    let close = icon_button("close-comments", IconName::X, "Close")
        .accessibility_label("Close comments")
        .on_click(cx.listener(|page, _, window, cx| page.toggle_comments(window, cx)));
    let top = h_flex()
        .flex_shrink_0()
        .pl_4()
        .pr_2()
        .pt_3()
        .pb_1()
        .child(
            div()
                .id("comments-panel-title")
                .role(Role::Heading)
                .aria_level(2)
                .aria_label("Comments")
                .test_support()
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Comments"),
        )
        .child(filters)
        .child(orders)
        .child(colours)
        .child(close);
    let (count, all) = (panel.shown.len(), page.talks.all.len());
    let said = match (filter, count) {
        (_, 0) => filter.nothing(&page.talks).to_string(),
        (Filter::All, _) => String::new(),
        _ => format!("{}: {count} of {all}", filter.name()),
    };
    let said = (!said.is_empty()).then(|| {
        div()
            .px_4()
            .py_1()
            .text_sm()
            .text_color(roles.text_muted)
            .child(LiveRegion::new("comments-shown", said))
    });
    let new = page.talks.new_words(cx).cloned().map(|field| {
        let words = match &field.read(cx).place {
            Place::Words(it) => Some(quote(it.words.clone().into(), cx)),
            _ => None,
        };
        let field = page.words_field(&field, cx);
        v_flex()
            .flex_shrink_0()
            .px_4()
            .py_2()
            .gap_2()
            .children(words)
            .child(field)
    });
    let this = cx.entity();
    let rows = list(panel.list.clone(), move |at, window, cx| {
        this.update(cx, |page, cx| {
            panel_row(page, at, window, cx).unwrap_or_else(|| div().into_any_element())
        })
    });
    let mut shadow = Vec::new();
    if has_keyboard {
        shadow.push(inner_ring(roles.accent_text, 2.));
    }
    if is_over {
        shadow.extend(lifted_shadow(cx));
    }
    let drawn = v_flex()
        .id("comments-panel")
        .role(Role::Complementary)
        .aria_label(format!(
            "Comments of this page, {}",
            counted(all, "conversation", "conversations")
        ))
        .test_support()
        .key_context(shortcuts::DETAILS)
        .track_focus(&panel.focus)
        .on_key_down(cx.listener(PageView::press_in_comments))
        .w(WIDTH)
        .max_w_full()
        .flex_shrink_0()
        .h_full()
        .border_l_1()
        .border_color(roles.line)
        .when(is_over, |it| {
            let it = it.absolute().top_0().right_0().occlude();
            it.bg(roles.raised)
        })
        .shadow(shadow)
        .child(top)
        .children(said)
        .children(new)
        .child(
            div()
                .id("all-comments")
                .role(Role::List)
                .aria_label("All comments of this page")
                .test_support()
                .flex_1()
                .min_h_0()
                .px_2()
                .child(rows.size_full()),
        )
        .vertical_scrollbar(&panel.list);
    Some(drawn.into_any_element())
}

/// One thread in the panel. The open one has all of its comments below it.
fn panel_row(
    page: &PageView,
    at: usize,
    _: &mut Window,
    cx: &mut Context<PageView>,
) -> Option<AnyElement> {
    let panel = page.talks.panel.as_ref()?;
    let first = *panel.shown.get(at)?;
    let thread = page.talks.thread(first)?;
    let roles = cx.roles();
    let is_footer = thread.stand == Stand::Footer;
    let is_open = page.talks.open == Some(first) && !is_footer;
    let comment = &thread.first.comment;
    let author = page.talks.name_of(comment, &page.me);
    let text = SharedString::from(adf::plain(&comment.doc));
    let replies = thread.replies.len();
    let replies = (replies > 0).then(|| counted(replies, "reply", "replies"));
    let is_new = comments(thread).any(|it| page.talks.is_unread(&it.comment, &page.me));
    let is_unsent = page.talks.fields.iter().any(|field| {
        let field = field.read(cx);
        let about = field.place.comment();
        about.is_some_and(|id| comments(thread).any(|it| it.comment.id == id))
            && field.is_changed(cx)
    });
    let marks = [
        is_unsent.then_some("Not sent yet"),
        is_resolved(thread).then_some("Resolved"),
        is_new.then_some("New"),
    ];
    let marks: Vec<_> = marks.into_iter().flatten().collect();
    let words = comment.about.as_ref().map(|it| it.words.trim().to_string());
    let words = words.filter(|it| !it.is_empty());
    let mut label = match &words {
        Some(words) => format!("Comment by {author} on: {words}. {text}"),
        None => format!("Comment by {author}. {text}"),
    };
    for it in replies
        .iter()
        .map(String::as_str)
        .chain(marks.iter().copied())
    {
        label += &format!(". {it}");
    }
    let summary = (!is_open).then(|| {
        let line = h_flex()
            .gap_2()
            .text_xs()
            .text_color(roles.text_muted)
            .child(
                div()
                    .min_w_0()
                    .text_sm()
                    .text_color(roles.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(author),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .child(when(comment.at, chrono::Utc::now())),
            );
        let below = marks.iter().map(|it| it.to_string()).chain(replies);
        let below = below.collect::<Vec<_>>().join(" · ");
        v_flex()
            .w_full()
            .min_w_0()
            .gap_0p5()
            .child(line)
            .child(
                div()
                    .min_w_0()
                    .text_sm()
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(text),
            )
            .children(
                (!below.is_empty())
                    .then(|| div().text_xs().text_color(roles.text_muted).child(below)),
            )
    });
    let about = page.words_of(thread, cx).unwrap_or_else(|| {
        let about = h_flex()
            .gap_1()
            .text_xs()
            .text_color(roles.text_muted)
            .child(Icon::new(IconName::File).size_3())
            .child("About the whole page");
        about.into_any_element()
    });
    let row = Button::new(("thread", first))
        .ghost()
        .w_full()
        .h_auto()
        .p_2()
        .justify_start()
        .accessibility_label(label)
        .when(!is_footer, |it| it.toggled(is_open))
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .child(about)
                .children(summary),
        )
        .on_click(cx.listener(move |page, _, window, cx| {
            if is_footer {
                // Without room beside the text, the panel lies over that.
                if !page.has_room_for_details() {
                    (page.talks.panel, page.talks.open) = (None, None);
                    page.talks_changed(cx);
                    page.focus(cx).focus(window, cx);
                }
                page.go_to_comment(first, cx);
            } else if is_open {
                page.close_thread(window, cx);
            } else {
                page.talks.forget_found();
                page.open_thread(first, true, cx);
            }
        }));
    let row = panel.rows.button(at, row);
    let inside = is_open.then(|| div().px_2().pb_3().child(page.thread("panel", thread, cx)));
    let drawn = v_flex()
        .id(("thread-row", first))
        .role(Role::ListItem)
        .w_full()
        .pb_1()
        .child(
            v_flex()
                .rounded(cx.theme().radius)
                .when(is_open, |it| it.bg(roles.sunken))
                .child(row)
                .children(inside),
        );
    Some(drawn.into_any_element())
}

/// The panel beside the text.
pub fn column(
    page: &PageView,
    window: &mut Window,
    cx: &mut Context<PageView>,
) -> Option<AnyElement> {
    let has_room = page.has_room_for_details();
    has_room.then(|| panel(page, false, window, cx))?
}
