//! The versions of a page: a list of them, one of them to read, and what changed between two.
//! Restoring one and deleting one.
//!
//! The number of a version goes down when an older one is deleted, so everything here goes by the
//! moment that it was made. The texts are asked when someone looks at them, and are gone with this
//! view.

use std::{cell::Cell, collections::HashMap, rc::Rc, sync::Arc};

use chrono::{DateTime, TimeDelta, Utc};
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, Pixels,
    Render, Role, ScrollStrategy, SharedString, Task, UniformListScrollHandle, WeakEntity, Window,
    assets::IconName,
    base::{TestSupportExt, actions::Cancel},
    component::{
        ActiveTheme, ElementExt, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        dialog::DialogEntrance,
        form, h_flex,
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px, uniform_list,
};
use jirst_core::{
    edits::is_new,
    store::StoreError,
    wiki::{
        Asked, Kind, Life, Text, Version, WikiAsk,
        calls::versions::{self, Published, Versions},
        editing::CantEdit,
        edits::{DELETE_VERSION, NotNow, RESTORE_VERSION, WikiEdit, WikiState},
    },
};

use super::{
    comparison::{Comparison, Named, between, busy, sentence},
    edit::{NOT_NOW, why_not},
    edit_bar::above_preview,
    page::{PageView, has_text},
};
use crate::{
    palette::Command,
    panel::{
        date_text,
        rich_text::{Reader, RichText},
        time_text, when,
    },
    shell::{Shell, thousands},
    shortcuts,
    theme::{ActiveRoles, inner_ring},
    ui,
};

/// How far back Jirst looks for who made a change, as Confluence does.
const RECENT: TimeDelta = TimeDelta::days(28);
/// Of the list.
const LIST: Pixels = px(280.);
/// With less, the list and the text take turns.
const ROOM_FOR_LIST: Pixels = px(680.);
/// With less, what someone looks at stands below the buttons.
const ROOM_FOR_BAR: Pixels = px(900.);
const ROW: Pixels = px(52.);

type AskRecent =
    dyn Fn(Kind, u64, DateTime<Utc>) -> Result<Vec<(Published, Text)>, Asked> + Send + Sync;
type WithTexts = Rc<Vec<(Published, Arc<Text>)>>;
/// About a version, with the newest one that someone saw.
type Question = fn(WeakEntity<PageView>, (Published, DateTime<Utc>), &mut Window, &mut App);
type AskText = dyn Fn(Kind, u64, Version) -> Result<Option<Text>, Asked> + Send + Sync;

/// These run on another thread. Tests of the screen answer them themselves.
#[derive(Clone)]
pub struct Asks {
    pub list: Arc<dyn Fn(Kind, u64) -> Result<Versions, Asked> + Send + Sync>,
    /// `None` when that version is gone.
    pub text: Arc<AskText>,
    /// The versions since that moment with their texts, the newest first.
    pub recent: Arc<AskRecent>,
}

impl Asks {
    pub fn new(ask: &WikiAsk) -> Asks {
        let [list, text, recent] = [ask.clone(), ask.clone(), ask.clone()];
        Asks {
            list: Arc::new(move |kind, id| list.ask(|it| versions::of(it, kind, id))),
            text: Arc::new(move |kind, id, version| {
                text.ask(|it| versions::text(it, kind, id, version))
            }),
            recent: Arc::new(move |kind, id, from| {
                recent.ask(|it| versions::since(it, kind, id, from))
            }),
        }
    }
}

/// One of the rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Which {
    /// What this person wrote and didn't publish.
    Draft,
    Made(DateTime<Utc>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Text,
    Changes,
}

/// What is on the screen beside the list.
enum Body {
    /// Nothing yet.
    Wait,
    /// There is no version before that one to compare with.
    First,
    Text(Which, Entity<Reader>),
    Changes([Which; 2], Entity<Comparison>),
}

pub struct History {
    page: WeakEntity<PageView>,
    id: u64,
    kind: Kind,
    asks: Option<Asks>,
    /// `None` until Confluence said it.
    list: Option<Versions>,
    /// Why there is no list, or an old one.
    trouble: Option<Asked>,
    draft: Option<Arc<Text>>,
    shown: Option<Which>,
    /// What it is compared with, when someone chose that. Otherwise the one before it.
    other: Option<Which>,
    look: Look,
    /// Of the last comparison, for the next one.
    is_beside: bool,
    body: Body,
    /// What the keyboard goes to in the body that was drawn last.
    drawn: Option<FocusHandle>,
    /// `None` in it for one that is gone.
    texts: HashMap<DateTime<Utc>, Option<Arc<Text>>>,
    /// Why a text didn't come.
    text_trouble: Option<Asked>,
    /// Those of the last weeks, and the newest version when they were asked.
    recent: Option<(DateTime<Utc>, WithTexts)>,
    /// The changes that wait and the version of the page, when the list was asked last.
    heard: (Vec<i64>, Option<Version>),
    /// The number that a link goes to.
    wants: Option<u64>,
    /// In a narrow window either the list or the text shows.
    in_list: bool,
    /// The row that the keyboard is on.
    cursor: usize,
    rows: UniformListScrollHandle,
    list_focus: FocusHandle,
    focus: FocusHandle,
    width: Rc<Cell<Pixels>>,
    _listing: Option<Task<()>>,
    _reading: Option<Task<()>>,
    _finding: Option<Task<()>>,
}

impl History {
    fn new(
        page: &PageView,
        (this, kind): (WeakEntity<PageView>, Kind),
        wants: Option<u64>,
        cx: &mut Context<Self>,
    ) -> History {
        let mut texts = HashMap::new();
        // What is published is here already. Without it Confluence is asked.
        let id = page.id;
        let text = page.copy.read(|store| store.text(id));
        if let Some(text) = text.ok().flatten().flatten()
            && let Some(version) = text.version
        {
            texts.insert(version.at, Some(Arc::new(text)));
        }
        let mut history = History {
            page: this,
            id,
            kind,
            asks: page.version_asks.borrow().clone(),
            list: None,
            trouble: None,
            draft: None,
            shown: None,
            other: None,
            look: Look::Text,
            is_beside: false,
            body: Body::Wait,
            drawn: None,
            texts,
            text_trouble: None,
            recent: None,
            heard: heard(page),
            wants,
            in_list: wants.is_none(),
            cursor: 0,
            rows: UniformListScrollHandle::new(),
            list_focus: cx.focus_handle().tab_stop(true),
            focus: cx.focus_handle(),
            width: Rc::default(),
            _listing: None,
            _reading: None,
            _finding: None,
        };
        history.read_draft(page);
        history.refresh(cx);
        history
    }

    fn read_draft(&mut self, page: &PageView) {
        let id = self.id;
        self.draft = page.draft.and_then(|_| {
            let layers = page.copy.read(|store| store.layers(id)).ok()??;
            let last = layers.into_iter().next_back()?;
            Some(Arc::new(last.text))
        });
    }

    pub fn focus(&self, cx: &App) -> FocusHandle {
        match &self.body {
            _ if self.shows_list() => self.list_focus.clone(),
            Body::Text(_, reader) => reader.focus_handle(cx),
            Body::Changes(_, it) => it.focus_handle(cx),
            Body::Wait | Body::First => self.list_focus.clone(),
        }
    }

    pub fn comparison(&self) -> Option<Entity<Comparison>> {
        match &self.body {
            Body::Changes(_, it) => Some(it.clone()),
            _ => None,
        }
    }

    /// The keyboard goes from one text to the next one that takes its place.
    fn hand_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = match &self.body {
            Body::Text(_, reader) => reader.focus_handle(cx),
            Body::Changes(_, it) => it.focus_handle(cx),
            // The one before it had the keyboard, and the next one takes it from there.
            Body::Wait | Body::First => return,
        };
        let old = self.drawn.replace(now.clone());
        // The shell gives it to what is around a text that went away.
        let had = old.is_some_and(|it| it != now && it.is_focused(window));
        if had || self.focus.is_focused(window) {
            let to = match had && !(self.is_narrow() && self.shows_list()) {
                true => now,
                false => self.focus(cx),
            };
            window.defer(cx, move |window, cx| to.focus(window, cx));
        }
    }

    // The list.

    fn all(&self) -> &[Published] {
        self.list.as_ref().map_or(&[], |it| &it.all)
    }

    fn newest(&self) -> Option<DateTime<Utc>> {
        Some(self.all().first()?.version.at)
    }

    fn row_count(&self) -> usize {
        self.all().len() + usize::from(self.draft.is_some())
    }

    pub(super) fn at_row(&self, row: usize) -> Option<Which> {
        match (row, &self.draft) {
            (0, Some(_)) => Some(Which::Draft),
            (row, draft) => {
                let it = self.all().get(row - usize::from(draft.is_some()))?;
                Some(Which::Made(it.version.at))
            }
        }
    }

    fn row_of(&self, which: Which) -> Option<usize> {
        let above = usize::from(self.draft.is_some());
        match which {
            Which::Draft => self.draft.as_ref().map(|_| 0),
            Which::Made(at) => {
                let row = self.all().iter().position(|it| it.version.at == at)?;
                Some(row + above)
            }
        }
    }

    fn made(&self, which: Which) -> Option<&Published> {
        let Which::Made(at) = which else { return None };
        self.all().iter().find(|it| it.version.at == at)
    }

    fn name_of(&self, which: Which) -> SharedString {
        match (which, self.made(which)) {
            (Which::Draft, _) => "your draft".into(),
            (_, Some(it)) => format!("version {}", it.version.number).into(),
            (_, None) => "a deleted version".into(),
        }
    }

    fn person(&self, it: &Published) -> SharedString {
        let names = self.list.as_ref().map(|it| &it.names);
        let name = names.zip(it.by.as_ref()).and_then(|(all, by)| all.get(by));
        name.map_or("Someone".into(), |it| it.clone().into())
    }

    /// Asks Confluence which versions there are.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(asks) = self.asks.clone() else {
            self.trouble = Some(Asked::Offline);
            return cx.notify();
        };
        let (kind, id) = (self.kind, self.id);
        let asking = cx.background_spawn(async move { (asks.list)(kind, id) });
        self._listing = Some(cx.spawn(async move |this, cx| {
            let answer = asking.await;
            let _ = this.update(cx, |this: &mut History, cx| {
                this._listing = None;
                match answer {
                    Ok(list) => this.take_list(list, cx),
                    Err(why) => this.trouble = Some(why),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn take_list(&mut self, mut list: Versions, cx: &mut Context<Self>) {
        if let Some(page) = self.page.upgrade() {
            list.names
                .extend(page.read(cx).copy.names_of(&list.accounts));
        }
        let on = self.at_row(self.cursor);
        let is_first = self.list.is_none();
        self.trouble = None;
        self.list = Some(list);
        let has = |this: &History, which: Option<Which>| {
            which.is_some_and(|it| this.row_of(it).is_some())
        };
        if let Some(number) = self.wants.take() {
            let it = self.all().iter().find(|it| it.version.number == number);
            let it = it.map(|it| Which::Made(it.version.at));
            if it.is_none() {
                self.say(format!("Version {number} isn't there any more"), cx);
                self.in_list = true;
            }
            self.shown = it;
        }
        if !has(self, self.shown) {
            if self.shown.is_some() {
                self.say("That version is gone", cx);
            }
            (self.shown, self.other) = (self.at_row(0), None);
        }
        if self.other.is_some() && !has(self, self.other) {
            self.other = None;
        }
        // The keyboard stays on its version when others come and go.
        let on = if is_first {
            self.shown
        } else {
            on.or(self.shown)
        };
        self.cursor = on.and_then(|it| self.row_of(it)).unwrap_or(0);
        if is_first {
            self.rows
                .scroll_to_item(self.cursor, ScrollStrategy::Center);
        }
        self.draw_body(cx);
    }

    /// The page has news: another version, or an edit that is done.
    fn hear(&mut self, page: &PageView, cx: &mut Context<Self>) {
        let old = self.draft.take();
        self.read_draft(page);
        let has_new_draft = old != self.draft;
        if has_new_draft && old.is_some() != self.draft.is_some() {
            // The rows below it moved.
            let on = self.cursor as isize + if old.is_some() { -1 } else { 1 };
            self.cursor = on.max(0) as usize;
        }
        let uses_draft = [self.shown, self.compared()].contains(&Some(Which::Draft));
        if has_new_draft && uses_draft {
            // It can be published or thrown away by now.
            if self.draft.is_none() {
                (self.shown, self.other) = (self.at_row(0), None);
            }
            self.clear_body(cx);
            self.draw_body(cx);
        }
        self.cursor = self.cursor.min(self.row_count().saturating_sub(1));
        let heard = heard(page);
        if self.heard != heard {
            self.heard = heard;
            self.refresh(cx);
        }
        cx.notify();
    }

    // What shows beside it.

    /// The one that `shown` is compared with.
    fn compared(&self) -> Option<Which> {
        let shown = self.shown?;
        let chosen = self.other.filter(|it| *it != shown);
        chosen.or_else(|| self.at_row(self.row_of(shown)? + 1))
    }

    pub fn open(&mut self, which: Which, window: &mut Window, cx: &mut Context<Self>) {
        (self.shown, self.other) = (Some(which), None);
        self.show_body(window, cx);
    }

    /// What changed between that one and the one that shows.
    pub fn compare_with(&mut self, which: Which, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown != Some(which) {
            self.other = Some(which);
        }
        self.look = Look::Changes;
        self.show_body(window, cx);
    }

    fn show_body(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.shown.and_then(|it| self.row_of(it)) {
            self.cursor = row;
        }
        let was_narrow = std::mem::take(&mut self.in_list) && self.is_narrow();
        self.draw_body(cx);
        if was_narrow {
            // The list that had it is gone.
            self.focus(cx).focus(window, cx);
        }
    }

    fn show_as(&mut self, look: Look, cx: &mut Context<Self>) {
        self.look = look;
        self.draw_body(cx);
    }

    fn text(&self, which: Which) -> Option<Option<Arc<Text>>> {
        match which {
            Which::Draft => Some(self.draft.clone()),
            Which::Made(at) => self.texts.get(&at).cloned(),
        }
    }

    fn clear_body(&mut self, cx: &App) {
        if let Body::Changes(_, it) = &self.body {
            self.is_beside = it.read(cx).is_beside;
        }
        self.body = Body::Wait;
    }

    /// Makes what has to show, or asks for the text that it needs first.
    fn draw_body(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(shown) = self.shown else { return };
        let other = self.compared().filter(|_| self.look == Look::Changes);
        let pair = other.map(|other| match self.row_of(other) > self.row_of(shown) {
            true => [other, shown],
            false => [shown, other],
        });
        // Numbers can have moved.
        if let (Body::Changes(at, it), Some(pair)) = (&self.body, pair)
            && *at == pair
        {
            let names = pair.map(|it| self.name_of(it));
            return it.update(cx, |it, cx| it.rename(names, cx));
        }
        if let (Body::Text(at, _), Look::Text) = (&self.body, self.look)
            && *at == shown
        {
            return;
        }
        self.clear_body(cx);
        self.text_trouble = None;
        if self.look == Look::Changes && pair.is_none() {
            self.body = Body::First;
            return;
        }
        let needed = pair.map_or(vec![shown], |it| it.to_vec());
        if let Some(missing) = needed.iter().find(|it| self.text(**it).is_none()) {
            return self.ask_text(*missing, cx);
        }
        let texts: Option<Vec<_>> = needed.iter().map(|it| self.text(*it).flatten()).collect();
        let (Some(texts), Some(page)) = (texts, self.page.upgrade()) else {
            // The words for one that is gone are in the place of the text.
            return;
        };
        let page = page.read(cx);
        let macros = page.macros.clone();
        match pair {
            None => {
                let blocks = page.blocks_of(&texts[0].doc).into();
                // A table of contents is about the text that shows.
                macros.set_text(Some(&texts[0].doc), cx);
                let reader = cx.new(|cx| Reader::new(blocks, cx));
                self.body = Body::Text(shown, reader);
            }
            Some(pair) => {
                let named = |at: usize| Named {
                    name: self.name_of(pair[at]),
                    text: texts[at].clone(),
                };
                let sides = [named(0), named(1)];
                let comparing = page.comparing();
                let it = comparing(sides, cx);
                let is_beside = self.is_beside;
                it.update(cx, |it, _| it.is_beside = is_beside);
                self.body = Body::Changes(pair, it);
                self.find_who(cx);
            }
        }
    }

    fn ask_text(&mut self, which: Which, cx: &mut Context<Self>) {
        let (Some(asks), Some(it)) = (self.asks.clone(), self.made(which)) else {
            self.text_trouble = Some(Asked::Offline);
            return;
        };
        let (kind, id, version) = (self.kind, self.id, it.version);
        let asking = cx.background_spawn(async move { (asks.text)(kind, id, version) });
        // Whoever chooses another one meanwhile doesn't wait for this.
        self._reading = Some(cx.spawn(async move |this, cx| {
            let answer = asking.await;
            let _ = this.update(cx, |this: &mut History, cx| {
                match answer {
                    Ok(text) => {
                        this.texts.insert(version.at, text.map(Arc::new));
                        this.draw_body(cx);
                    }
                    Err(why) => this.text_trouble = Some(why),
                }
                cx.notify();
            });
        }));
    }

    /// Who made the changes on the screen. Without an answer nobody is named.
    fn find_who(&mut self, cx: &mut Context<Self>) {
        let Body::Changes(pair, comparison) = &self.body else {
            return;
        };
        let at = pair.map(|it| match it {
            Which::Draft => None,
            Which::Made(at) => Some(at),
        });
        let newest = self.newest();
        if let Some((when, recent)) = &self.recent
            && Some(*when) == newest
        {
            let names = self.list.iter().flat_map(|it| &it.names);
            let names = names.map(|(id, name)| (id.clone(), name.clone().into()));
            let between = between(recent, self.all(), at[0], at[1], names.collect());
            return comparison.update(cx, |it, cx| it.take_recent(between, cx));
        }
        let (Some(asks), Some(newest)) = (self.asks.clone(), newest) else {
            return;
        };
        let (kind, id, from) = (self.kind, self.id, Utc::now() - RECENT);
        let asking = cx.background_spawn(async move { (asks.recent)(kind, id, from) });
        self._finding = Some(cx.spawn(async move |this, cx| {
            let answer = asking.await;
            let _ = this.update(cx, |this: &mut History, cx| {
                let Ok(all) = answer else { return };
                let all = all.into_iter().map(|(made, text)| (made, Arc::new(text)));
                let all: Vec<_> = all.collect();
                for (made, text) in &all {
                    this.texts.insert(made.version.at, Some(text.clone()));
                }
                this.recent = Some((newest, Rc::new(all)));
                // With a newer list this is asked again when someone compares again.
                if this.newest() == Some(newest) {
                    this.find_who(cx);
                }
            });
        }));
    }

    /// In a narrow window. Without a list the column says why.
    fn shows_list(&self) -> bool {
        self.in_list || self.list.is_none()
    }

    fn is_narrow(&self) -> bool {
        self.width.get() < ROOM_FOR_LIST
    }

    fn say(&self, text: impl Into<String>, cx: &mut Context<Self>) {
        let (page, text) = (self.page.clone(), text.into());
        cx.defer(move |cx| _ = page.update(cx, |page, cx| page.say(text, cx)));
    }

    fn in_page(
        &self,
        act: impl FnOnce(&mut PageView, &mut Window, &mut Context<PageView>) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let page = self.page.clone();
        window.defer(cx, move |window, cx| {
            let _ = page.update(cx, |page, cx| act(page, window, cx));
        });
    }

    fn press(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The buttons in it have keys of their own.
        if !self.list_focus.is_focused(window) {
            return;
        }
        let key = &event.keystroke;
        let is_compare = key.modifiers.shift && !key.modifiers.control && !key.modifiers.alt;
        if key.modifiers.modified() && !(is_compare && key.key == "enter") {
            return;
        }
        let Some(last) = self.row_count().checked_sub(1) else {
            return;
        };
        let page = (self.rows_in_view() - 1).max(1);
        self.cursor = match key.key.as_str() {
            "down" => (self.cursor + 1).min(last),
            "up" => self.cursor.saturating_sub(1),
            "pagedown" => (self.cursor + page).min(last),
            "pageup" => self.cursor.saturating_sub(page),
            "home" => 0,
            "end" => last,
            "enter" | "space" => {
                if let Some(which) = self.at_row(self.cursor) {
                    match is_compare {
                        true => self.compare_with(which, window, cx),
                        false => self.open(which, window, cx),
                    }
                }
                return cx.stop_propagation();
            }
            _ => return,
        };
        self.rows
            .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }

    fn rows_in_view(&self) -> usize {
        let high = self.rows.0.borrow().base_handle.bounds().size.height;
        ((high / ROW) as usize).max(1)
    }

    fn row(&self, row: usize, has_ring: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(which) = self.at_row(row) else {
            return div().into_any_element();
        };
        let roles = cx.roles();
        let is_shown = self.shown == Some(which);
        let is_other = self.look == Look::Changes && self.compared() == Some(which);
        let (name, about, said) = match self.made(which) {
            None => {
                let about = "Only you see it".to_string();
                ("Your draft".to_string(), about, "Your draft".to_string())
            }
            Some(it) => {
                let (number, who) = (it.version.number, self.person(it));
                let mut about = when(it.version.at, Utc::now());
                let mut said = format!("Version {number} by {who}, {}", time_text(it.version.at));
                if self.newest() == Some(it.version.at) {
                    about = format!("Current, {about}");
                    said += ", current";
                }
                let going = self.page.upgrade().and_then(|page| {
                    let edits = &page.read(cx).version_edits;
                    let mut edits = edits.iter().filter(|it| it.step == DELETE_VERSION);
                    let edit = edits
                        .find(|edit| edit.version().is_some_and(|gone| gone.at == it.version.at))?;
                    Some(word_of(edit).0)
                });
                if let Some(word) = going {
                    about = format!("{word}, {about}");
                    said += &format!(", {word}");
                }
                let comment = it.comment.trim();
                if !comment.is_empty() {
                    about = format!("{about} · {comment}");
                    said = format!("{said}. {comment}");
                }
                (format!("{number}  {who}"), about, said)
            }
        };
        let said = match is_other {
            true => format!("{said}. Compared"),
            false => said,
        };
        let is_here = has_ring && self.cursor == row;
        let compare = Button::new(("compare-with", row))
            .ghost()
            .xsmall()
            .icon(IconName::GitCompare)
            .tab_stop(false)
            .accessibility_label(format!("Compare with {}", self.name_of(which)))
            .tooltip("Compare with the one that shows (Shift+Enter)")
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.compare_with(which, window, cx);
            }));
        let bar = div().absolute().left_0().top_2().bottom_2().w(px(2.));
        let line = h_flex()
            .id(("history-row", row))
            .role(Role::ListBoxOption)
            .aria_label(said)
            .aria_selected(is_shown)
            .aria_position_in_set(row)
            .when(is_here, |it| it.aria_active_descendant())
            .test_support()
            .relative()
            .size_full()
            .pl_3()
            .pr_1()
            .gap_1()
            .rounded(cx.theme().radius)
            .cursor_pointer()
            .hover(|it| it.bg(roles.hover))
            .when(is_shown, |it| {
                it.bg(roles.selected).child(bar.bg(roles.accent_text))
            })
            .when(is_here, |it| {
                it.shadow(vec![inner_ring(roles.accent_text, 2.)])
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .child(ui::name("history-name", name))
                    .child(
                        div()
                            .text_xs()
                            .text_color(roles.text_muted)
                            .child(ui::name("history-about", about)),
                    ),
            )
            // Not only a colour says which two are compared.
            .when(is_other, |it| {
                let mark = div().flex_none().text_xs().text_color(roles.text_muted);
                it.child(mark.child("Compared"))
            })
            .when(!is_shown && !is_other, |it| it.child(compare))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.list_focus.focus(window, cx);
                this.open(which, window, cx);
            }));
        div().h(ROW).py_px().px_2().child(line).into_any_element()
    }

    /// The column with all of them.
    fn column(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let has_ring = self.list_focus.is_focused(window) && window.last_input_was_keyboard();
        let count = self.row_count();
        let title = div()
            .id("history-title")
            .role(Role::Heading)
            .aria_level(2)
            .aria_label("Version history")
            .test_support()
            .flex_1()
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .child("Version history");
        let close = Button::new("close-history")
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip("Back to the page")
            .accessibility_label("Close the version history")
            .on_click(cx.listener(|this, _, window, cx| {
                this.in_page(PageView::close_history, window, cx);
            }));
        let again = |cx: &mut Context<Self>| {
            Button::new("ask-versions-again")
                .small()
                .label("Try again")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.trouble = None;
                    // The button is gone now.
                    this.list_focus.focus(window, cx);
                    this.refresh(cx);
                }))
        };
        let body = match (&self.list, &self.trouble) {
            (None, Some(why)) => sentence("no-versions", format!("{why}."), cx)
                .child(again(cx))
                .into_any_element(),
            (None, None) => busy("asking-versions", "Asking Confluence").into_any_element(),
            _ => {
                let rows = cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let rows = range.map(|row| this.row(row, has_ring, cx));
                    rows.collect::<Vec<_>>()
                });
                let rows = uniform_list("history-rows", count, rows);
                div()
                    .flex_1()
                    .min_h_0()
                    .child(rows.size_full().track_scroll(&self.rows))
                    .vertical_scrollbar(&self.rows)
                    .into_any_element()
            }
        };
        let is_part = self.list.as_ref().is_some_and(|it| !it.is_whole);
        let part = is_part.then(|| {
            let count = thousands(self.all().len() as u64);
            let text = format!("The last {count}. Older ones are in the browser.");
            div()
                .p_3()
                .text_xs()
                .text_color(roles.text_muted)
                .child(text)
        });
        // An old list is better than none, but it says so.
        let old = self.trouble.as_ref().filter(|_| self.list.is_some());
        let old = old.map(|why| {
            let text = format!("{why}. There can be newer versions.");
            sentence("old-versions", text, cx).p_3().child(again(cx))
        });
        v_flex()
            .h_full()
            .flex_none()
            .map(|it| match self.is_narrow() {
                true => it.w_full(),
                false => it.w(LIST).border_r_1().border_color(roles.line),
            })
            .child(
                h_flex()
                    .flex_none()
                    .h_10()
                    .pl_4()
                    .pr_2()
                    .child(title)
                    .child(close),
            )
            .child(
                v_flex()
                    .id("history-list")
                    .role(match self.list {
                        Some(_) => Role::ListBox,
                        None => Role::Group,
                    })
                    .aria_label("Versions")
                    .when(self.list.is_some(), |it| it.aria_size_of_set(count))
                    .test_support()
                    .track_focus(&self.list_focus)
                    .key_context(shortcuts::LIST)
                    .on_key_down(cx.listener(Self::press))
                    .flex_1()
                    .min_h_0()
                    .child(body),
            )
            .children(old)
            .children(part)
            .into_any_element()
    }

    /// What someone looks at, and what they can do with it.
    fn bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.shown?;
        let roles = cx.roles();
        let made = self.made(shown).cloned();
        let is_current = made.as_ref().map(|it| it.version.at) == self.newest();
        let mut words = match &made {
            None => "This is your draft. Only you see it".to_string(),
            Some(it) => {
                let (number, who) = (it.version.number, self.person(it));
                let start = match is_current {
                    true => format!("Version {number} is what everyone reads now"),
                    false => format!("You are looking at version {number}"),
                };
                format!("{start} · {who}, {}", time_text(it.version.at))
            }
        };
        if let Some(comment) = made.as_ref().map(|it| it.comment.trim())
            && !comment.is_empty()
        {
            words += &format!(" · {comment}");
        }
        let back = self.is_narrow().then(|| {
            Button::new("all-versions")
                .ghost()
                .small()
                .icon(IconName::ChevronLeft)
                .label("All versions")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.in_list = true;
                    this.list_focus.focus(window, cx);
                    cx.notify();
                }))
        });
        let look = |id: &'static str, label: &'static str, look: Look| {
            let is_on = self.look == look;
            ui::chosen(Button::new(id).small(), is_on, cx)
                .label(label)
                .toggled(is_on)
                .on_click(cx.listener(move |this, _, _, cx| this.show_as(look, cx)))
        };
        let looks = h_flex()
            .gap_1()
            .child(look("look-text", "Text", Look::Text))
            .child(look("look-changes", "Changes", Look::Changes));
        let old = made.filter(|_| !is_current).map(|it| {
            let (restores, deletes) = (it.clone(), it);
            let number = restores.version.number;
            let restore = Button::new("restore-version")
                .small()
                .label("Restore this version")
                .accessibility_label(format!("Restore version {number}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.ask(ask_restore, &restores, window, cx);
                }));
            let delete = Button::new("delete-version")
                .ghost()
                .small()
                .icon(IconName::Trash)
                .tooltip("Delete this version")
                .accessibility_label(format!("Delete version {number}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.ask(ask_delete, &deletes, window, cx);
                }));
            [restore, delete]
        });
        let bar = h_flex()
            .id("history-bar")
            .role(Role::Status)
            .aria_label(words.clone())
            .test_support()
            .flex_none()
            .flex_wrap()
            .min_h_10()
            .px_3()
            .py_1()
            .gap_x_2()
            .gap_y_1()
            .border_b_1()
            .border_color(roles.line)
            .bg(roles.sunken)
            .text_sm()
            .children(back)
            .map(|it| {
                let says = div().min_w_0().child(ui::name("history-says", words));
                let old = old.into_iter().flatten();
                match self.width.get() < ROOM_FOR_BAR {
                    // The buttons need all of a line there.
                    true => it.child(looks).children(old).child(says.w_full()),
                    false => it.child(says.flex_1()).child(looks).children(old),
                }
            });
        Some(bar.into_any_element())
    }

    /// Opens a question about a version, or says why it can't change.
    fn ask(&self, ask: Question, it: &Published, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(page), Some(seen)) = (self.page.upgrade(), self.newest()) else {
            return;
        };
        let can = page.read(cx).copy.read(|store| store.can_edit(self.id));
        // Confluence knows the others itself: those are about the editor of Jirst.
        if let Ok(Some(Err(why @ (CantEdit::ReadOnly | CantEdit::Archived | CantEdit::Trashed)))) =
            can
        {
            return self.say(why_not(why), cx);
        }
        ask(self.page.clone(), (it.clone(), seen), window, cx);
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let is_gone = |it: Option<Which>| it.is_some_and(|it| self.text(it) == Some(None));
        match &self.body {
            Body::Changes(_, it) => it.clone().into_any_element(),
            Body::First => {
                let is_whole = self.list.as_ref().is_none_or(|it| it.is_whole);
                let text = match is_whole {
                    true => "This is the first version, so there is nothing before it.",
                    false => "The version before this one is only in the browser.",
                };
                sentence("first-version", text, cx).into_any_element()
            }
            Body::Text(which, reader) => {
                let page = self.page.upgrade();
                let around = page.map(|it| it.read(cx).around.clone());
                let title = self.text(*which).flatten().map(|it| it.title.clone());
                let id = SharedString::from(format!("old-text-{:?}", which));
                let text = RichText::page(id, reader, around.unwrap_or_default(), cx);
                let text = text.label(self.name_of(*which)).above(above_preview(title));
                text.into_any_element()
            }
            Body::Wait if self.text_trouble.is_some() => {
                let why = self.text_trouble.as_ref().map(ToString::to_string);
                let text = format!("{}.", why.unwrap_or_default());
                let again = Button::new("ask-text-again")
                    .small()
                    .label("Try again")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.list_focus.focus(window, cx);
                        this.draw_body(cx);
                    }));
                sentence("no-version-text", text, cx)
                    .child(again)
                    .into_any_element()
            }
            Body::Wait if is_gone(self.shown) || is_gone(self.compared()) => {
                sentence("version-gone", "Someone deleted this version.", cx).into_any_element()
            }
            // Without a list the column says why.
            Body::Wait if self.shown.is_none() => div().into_any_element(),
            Body::Wait => busy("asking-text", "Asking Confluence").into_any_element(),
        }
    }
}

impl Render for History {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_narrow = self.is_narrow();
        self.hand_over(window, cx);
        let column = (!is_narrow || self.shows_list()).then(|| self.column(window, cx));
        let content = (!is_narrow || !self.shows_list()).then(|| {
            v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .children(self.bar(cx))
                .child(div().flex_1().min_h_0().child(self.body(cx)))
        });
        let (width, this) = (self.width.clone(), cx.weak_entity());
        h_flex()
            .id("history")
            .role(Role::Group)
            .aria_label("Version history")
            .test_support()
            .track_focus(&self.focus)
            .key_context(shortcuts::HISTORY)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    this.in_page(PageView::close_history, window, cx);
                    cx.stop_propagation();
                }
            }))
            .size_full()
            .items_start()
            .on_prepaint(move |bounds, window, _| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
            })
            .children(column)
            .children(content)
    }
}

// On the page.

impl PageView {
    fn has_history(&self) -> bool {
        let content = self.about.as_ref().map(|it| &it.content);
        content.is_some_and(|it| has_text(it.kind) && it.status != Life::Draft && !is_new(self.id))
    }

    pub fn offers_history(&self) -> bool {
        self.has_history() && self.editor.is_none()
    }

    /// Opens the list, on a version when a link goes to one.
    pub fn open_history(
        &mut self,
        version: Option<u64>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(about) = self.about.as_ref().filter(|_| self.offers_history()) else {
            return self.say("This has no version history", cx);
        };
        let this = (cx.weak_entity(), about.content.kind);
        let history = cx.new(|cx| History::new(self, this, version, cx));
        if let Some(window) = window {
            let focus = history.read(cx).list_focus.clone();
            focus.focus(window, cx);
        }
        self.history = Some(history);
        cx.notify();
    }

    /// Back to the page as it is now.
    pub fn close_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leave_history(cx) {
            self.focus(cx).focus(window, cx);
        }
    }

    /// The same without the keyboard, for who goes somewhere else.
    pub(super) fn leave_history(&mut self, cx: &mut Context<Self>) -> bool {
        let is_open = self.history.take().is_some();
        if is_open {
            self.macros_of_page(cx);
            cx.notify();
        }
        is_open
    }

    pub fn toggle_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.history {
            Some(_) => self.close_history(window, cx),
            None => self.open_history(None, Some(window), cx),
        }
    }

    /// The comparison on the screen: of two versions, or in the editor.
    pub fn comparison(&self, cx: &App) -> Option<Entity<Comparison>> {
        match (&self.editor, &self.history) {
            (Some(editor), _) => editor.read(cx).comparison(),
            (None, Some(history)) => history.read(cx).comparison(),
            _ => None,
        }
    }

    /// Two texts of this page next to each other or in one.
    pub fn comparing(&self) -> impl FnOnce([Named; 2], &mut App) -> Entity<Comparison> + use<> {
        let (around, page) = (self.around_still.clone(), self.address_of(self.id));
        let site = self.site.clone();
        move |sides, cx| cx.new(|cx| Comparison::new(sides, around, (page, site), cx))
    }

    pub(super) fn history_hears(&mut self, cx: &mut Context<Self>) {
        if let Some(history) = self.history.clone() {
            history.update(cx, |it, cx| it.hear(self, cx));
        }
    }

    fn change_versions(
        &mut self,
        act: impl FnOnce(&mut jirst_core::wiki::Store) -> Result<Result<(), NotNow>, StoreError>
        + Send
        + 'static,
        cx: &mut Context<Self>,
    ) {
        let changing = self.copy.write(act, cx);
        let shell = self.shell.clone();
        cx.spawn(async move |page, cx| {
            let done = changing.await;
            // Also when the page is gone from the screen by then.
            let _ = shell.update(cx, |shell, cx| shell.send_wiki_edits(cx));
            let _ = page.update(cx, |page, cx| {
                match done {
                    Some(Ok(Ok(()))) => {}
                    Some(Ok(Err(why))) => page.say(why.to_string(), cx),
                    _ => page.say(NOT_NOW, cx),
                }
                page.read(cx);
            });
        })
        .detach();
    }

    fn restore(
        &mut self,
        (it, seen): (Version, DateTime<Utc>),
        comment: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.id;
        self.close_history(window, cx);
        self.change_versions(
            move |store| {
                let done = store.restore_version(id, it, (seen, &comment), Utc::now())?;
                Ok(done.map(|_| ()))
            },
            cx,
        );
    }

    fn delete_version(
        &mut self,
        (it, seen): (Published, DateTime<Utc>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.id;
        self.focus(cx).focus(window, cx);
        self.change_versions(
            move |store| {
                let done = store.delete_version(id, &it, seen, Utc::now())?;
                Ok(done.map(|_| ()))
            },
            cx,
        );
    }

    /// What can be done about a version that isn't restored or deleted yet.
    fn ask_about_version(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = waits_most(&self.version_edits).cloned() else {
            return;
        };
        let page = cx.weak_entity();
        let is_restore = edit.step == RESTORE_VERSION;
        let title = match (word_of(&edit).1, is_restore) {
            (false, true) => "Restoring a version",
            (false, false) => "Deleting a version",
            (true, true) => "This version isn't restored",
            (true, false) => "This version isn't deleted",
        };
        let text = match &edit.state {
            WikiState::Refused(why) => format!("{why}."),
            WikiState::Unsure => {
                "Confluence didn't say whether it did this. Trying again looks first.".into()
            }
            _ => "Confluence doesn't have it yet. Jirst sends it as soon as it can.".into(),
        };
        let can_retry = word_of(&edit).1;
        window.defer(cx, move |window, cx| {
            window.open_dialog(cx, move |dialog, _, cx| {
                let act = |act: fn(&mut jirst_core::wiki::Store, i64) -> Done| {
                    let (page, id) = (page.clone(), edit.id);
                    move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                        window.close_dialog(cx);
                        let _ = page.update(cx, |page, cx| {
                            page.focus(cx).focus(window, cx);
                            page.change_versions(move |store| act(store, id), cx);
                        });
                    }
                };
                let stop = Button::new("stop-version")
                    .label(match is_restore {
                        true => "Don't restore it",
                        false => "Don't delete it",
                    })
                    .on_click(act(|store, id| store.drop_edit(id)));
                let again = can_retry.then(|| {
                    Button::new("retry-version")
                        .primary()
                        .label("Try again")
                        .on_click(act(|store, id| store.retry(id).map(Ok)))
                });
                let says = div()
                    .id("version-says")
                    .role(Role::Note)
                    .aria_label(text.clone())
                    .test_support()
                    .text_sm()
                    .child(text.clone());
                let buttons = h_flex().justify_end().gap_2().child(stop).children(again);
                dialog
                    .bg(cx.roles().menu)
                    .title(title)
                    .w(px(440.))
                    .entrance(DialogEntrance::None)
                    .child(v_flex().gap_4().child(says).child(buttons))
            });
        });
    }
}

type Done = Result<Result<(), NotNow>, StoreError>;

/// What makes the list old when it changes.
fn heard(page: &PageView) -> (Vec<i64>, Option<Version>) {
    let edits = page.version_edits.iter().map(|it| it.id).collect();
    let version = page.about.as_ref().and_then(|it| it.content.version);
    // Its number goes down when someone deletes an older one.
    (edits, version)
}

/// The first one that someone has to do something about, because it holds up the others.
fn waits_most(edits: &[WikiEdit]) -> Option<&WikiEdit> {
    let needs_me = edits.iter().find(|it| word_of(it).1);
    needs_me.or_else(|| edits.first())
}

/// In a word, and whether someone has to do something.
fn word_of(edit: &WikiEdit) -> (&'static str, bool) {
    let is_restore = edit.step == RESTORE_VERSION;
    match (&edit.state, is_restore) {
        (WikiState::Waiting | WikiState::Sending, true) => ("Restoring", false),
        (WikiState::Waiting | WikiState::Sending, false) => ("Deleting", false),
        (WikiState::Unsure, _) => ("Not sure it arrived", true),
        (_, true) => ("Not restored", true),
        (_, false) => ("Not deleted", true),
    }
}

/// How restoring or deleting one is getting on. It stands in the row that is always there.
pub fn waiting(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let (word, needs_me) = word_of(waits_most(&page.version_edits)?);
    let icon = Icon::new(match needs_me {
        true => IconName::TriangleAlert,
        false => IconName::RefreshCw,
    });
    let button = Button::new("version-state")
        .ghost()
        .small()
        .icon(icon.when(needs_me, |it| it.text_color(cx.roles().warning)))
        .when(!page.is_tight(), |it| it.label(word))
        .accessibility_label(word)
        .tooltip(match needs_me {
            true => "See what this version needs",
            false => "Confluence doesn't have it yet",
        })
        .on_click(cx.listener(|page, _, window, cx| page.ask_about_version(window, cx)));
    Some(button.into_any_element())
}

/// In the row above the page.
pub fn button(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let is_on = page.history.is_some();
    // At the side there is no room, and the palette and the details have it.
    if !page.offers_history() || page.is_tight() && !is_on {
        return None;
    }
    let button = ui::chosen(Button::new("page-history").small(), is_on, cx)
        .icon(IconName::RotateCcwClock)
        .tooltip("Version history")
        .accessibility_label("Version history")
        .toggled(is_on)
        .on_click(cx.listener(|page, _, window, cx| page.toggle_history(window, cx)));
    Some(button.into_any_element())
}

pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    let pages: Vec<_> = shell.shown_pages().into_iter().flatten().collect();
    if !pages.iter().any(|it| it.read(cx).offers_history()) {
        return Vec::new();
    }
    vec![Command {
        name: "Version history of this page".into(),
        icon: IconName::RotateCcwClock,
        keys: None,
        run: |shell, window, cx| {
            let page = shell.read_page(window, cx);
            if let Some(page) = page.filter(|it| it.read(cx).offers_history()) {
                page.update(cx, |page, cx| page.open_history(None, Some(window), cx));
            }
        },
    }]
}

// Questions.

struct RestoreForm {
    page: WeakEntity<PageView>,
    version: Version,
    /// The newest one when this person asked.
    seen: DateTime<Utc>,
    comment: Entity<InputState>,
}

fn ask_restore(
    page: WeakEntity<PageView>,
    (it, seen): (Published, DateTime<Utc>),
    window: &mut Window,
    cx: &mut App,
) {
    window.defer(cx, move |window, cx| {
        let Version { number, at } = it.version;
        let words = format!("Restored version {number} from {}", date_text(at));
        let comment = cx.new(|cx| InputState::new(window, cx).default_value(words));
        let form = cx.new(|cx: &mut Context<RestoreForm>| {
            let pressed = |this: &mut RestoreForm,
                           _: &Entity<InputState>,
                           event: &InputEvent,
                           window: &mut Window,
                           cx: &mut Context<RestoreForm>| {
                if let InputEvent::PressEnter { .. } = event {
                    this.restore(window, cx);
                }
            };
            cx.subscribe_in(&comment, window, pressed).detach();
            RestoreForm {
                page,
                version: it.version,
                seen,
                comment: comment.clone(),
            }
        });
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog
                .bg(cx.roles().menu)
                .title(format!("Restore version {number}?"))
                .w(px(440.))
                .entrance(DialogEntrance::None)
                .child(form.clone())
        });
        window.defer(cx, move |window, cx| {
            comment.focus_handle(cx).focus(window, cx);
            // Typing takes its place.
            comment.update(cx, |it, cx| it.select_all(window, cx));
        });
    });
}

impl RestoreForm {
    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (page, version) = (self.page.clone(), (self.version, self.seen));
        let comment = self.comment.read(cx).value().to_string();
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| {
            let _ = page.update(cx, |page, cx| page.restore(version, comment, window, cx));
        });
    }
}

impl Render for RestoreForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = "Its text and title become a new version. All versions stay in the history.";
        let field = form::field()
            .label("Comment")
            .child(Input::new(&self.comment).aria_label("Comment"));
        let restore = Button::new("restore-now")
            .primary()
            .label("Restore")
            .on_click(cx.listener(|this, _, window, cx| this.restore(window, cx)));
        let cancel = Button::new("cancel")
            .label("Cancel")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
        v_flex()
            .gap_4()
            .child(div().text_sm().child(text))
            .child(form::v_form().child(field))
            .child(h_flex().justify_end().gap_2().child(cancel).child(restore))
    }
}

fn ask_delete(
    page: WeakEntity<PageView>,
    (it, seen): (Published, DateTime<Utc>),
    window: &mut Window,
    cx: &mut App,
) {
    let number = it.version.number;
    window.defer(cx, move |window, cx| {
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let (page, it) = (page.clone(), it.clone());
            dialog
                .bg(cx.roles().menu)
                .entrance(DialogEntrance::None)
                .title(format!("Delete version {number}?"))
                .description(
                    "Nobody can bring it back. Newer versions get a lower number, so links to \
                     them go to another one.",
                )
                .ok_text("Delete")
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    let (page, it) = (page.clone(), it.clone());
                    window.defer(cx, move |window, cx| {
                        let _ =
                            page.update(cx, |page, cx| page.delete_version((it, seen), window, cx));
                    });
                    true
                })
        });
    });
}
