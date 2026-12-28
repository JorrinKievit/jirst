//! The open space in the sidebar, with its content tree.

use std::{
    collections::{BTreeSet, HashMap},
    ops::Range,
    rc::Rc,
    time::Duration,
};

use chrono::Utc;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, Context, DragMoveEvent, Entity, ExternalPaths, FocusHandle,
    Focusable, FontWeight, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    Pixels, Point, Render, Role, ScrollStrategy, SharedString, Size, Subscription, Task,
    WeakEntity, Window, anchored,
    assets::IconName,
    base::{POPUP_PRIORITY, TestSupportExt},
    component::{
        ActiveTheme, Disableable, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Escape, Input, InputEvent, InputState, MoveDown},
        live_region::LiveRegion,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        tooltip::Tooltip,
        v_flex, v_virtual_list,
    },
    deferred, div, point,
    prelude::*,
    px, size,
};
use jirst_core::{
    edits::is_new,
    search::fold,
    site::SiteUrl,
    store::StoreError,
    wiki::{
        self, Kind, Life, Node, Space, Store, WikiCommand, WikiEvent, links::link_to, macros::Reach,
    },
};

use super::{
    actions::{self, Target},
    copy::WikiCopy,
    create::{self, Below, What},
    drafts::untitled,
    hover::{self, About},
    links::{How, look_of, with_shell},
    page::{Where, has_text},
    screens::WikiScreen,
    space,
    space_shortcuts::{Shortcut, Shortcuts},
    tree::{Filter, Key, Look, Order, Row, Shows, Step, Tree, about, count, letters, lock, title},
    tree_drag::{
        self, DeleteRow, Drag, Held, MoveRowDown, MoveRowIn, MoveRowOut, MoveRowUp, RenameRow,
        Renaming,
    },
};
use crate::{
    message::Notification,
    new_files,
    palette::Command,
    screens::Screen,
    shell::{LocalCopy, Shell, thousands},
    shortcuts::{CONTENT_TREE, LIST, SELECTED},
    theme::{ActiveRoles, left_behind, ring, seen, unseen},
    ui::{self, Hint, LONG_NAME, search_icon},
    wiki::side::Side,
    window_tabs::{InTab, opens::*},
};

pub(super) const ROW: Pixels = px(28.);
/// How much further to the right a row is than what it is in.
pub(super) const STEP: Pixels = px(12.);
/// From here on rows don't go further to the right, or there is no room left for the title.
const DEEPEST: usize = 8;
/// What a row needs next to its indent: the arrow, the icon, some of the title and "…".
const BESIDE: Pixels = px(180.);
/// How long letters belong to the same title.
const TYPING: Duration = Duration::from_secs(1);
/// The setting with the id of the space that was open last.
const SPACE: &str = "app.confluence.space";
/// With the id of a space behind it, the setting with its [`Look`].
const LOOK: &str = "app.confluence.tree.";

/// Something in the menu of a row. A feature adds a line to [`ROW_ACTIONS`].
pub struct RowAction {
    pub name: &'static str,
    pub icon: IconName,
    /// Whether it makes sense for this content.
    pub is_there: fn(&TreeView, &Node) -> bool,
    pub run: fn(&mut TreeView, u64, &mut Window, &mut Context<TreeView>),
}

pub const ROW_ACTIONS: &[RowAction] = &[
    RowAction {
        name: "Open",
        icon: IconName::FileText,
        is_there: |_, _| true,
        run: |tree, id, window, cx| tree.open_row(Key::Content(id), How::Here, window, cx),
    },
    RowAction {
        name: "Open in a tab",
        icon: IconName::AppWindow,
        is_there: |_, _| true,
        run: |tree, id, window, cx| {
            tree.open_row(Key::Content(id), How::Tab(InTab::Behind), window, cx);
        },
    },
    RowAction {
        name: "Open in side panel",
        icon: IconName::PanelRight,
        is_there: |tree, _| tree.docs.is_none(),
        run: |tree, id, window, cx| tree.open_row(Key::Content(id), How::Side, window, cx),
    },
    RowAction {
        name: "Open behind side panel",
        icon: IconName::CopyPlus,
        is_there: |tree, _| tree.docs.is_none(),
        run: |tree, id, window, cx| tree.open_row(Key::Content(id), How::Behind, window, cx),
    },
    RowAction {
        name: "Edit",
        icon: IconName::Pencil,
        is_there: |_, node| has_text(node.kind),
        run: |tree, id, window, cx| tree.edit(id, window, cx),
    },
    RowAction {
        name: "Create below",
        icon: IconName::Plus,
        is_there: |tree, node| tree.may_make_below(node),
        run: |tree, id, window, cx| {
            let key = match tree.tree.is_home(id) {
                true => Key::Overview,
                false => Key::Content(id),
            };
            tree.create_below(key, window, cx);
        },
    },
    RowAction {
        name: "Delete draft",
        icon: IconName::Trash,
        is_there: |_, node| is_new(node.id) && has_text(node.kind) && node.status == Life::Draft,
        run: |tree, id, window, cx| {
            tree.in_shell(window, cx, move |shell, _, cx| {
                shell.delete_new_draft(id, cx)
            });
        },
    },
    RowAction {
        name: "Add to shortcuts",
        icon: IconName::Bookmark,
        is_there: |tree, node| !tree.shortcuts.has(node.id),
        run: |tree, id, _, cx| _ = tree.add_shortcut(Shortcut::Content(id), cx),
    },
    RowAction {
        name: "Remove from shortcuts",
        icon: IconName::Bookmark,
        is_there: |tree, node| tree.shortcuts.has(node.id),
        run: |tree, id, window, cx| tree.remove_content_shortcut(id, window, cx),
    },
    RowAction {
        name: "Copy link",
        icon: IconName::Link,
        is_there: |tree, node| tree.address(node).is_some(),
        run: |tree, id, window, cx| {
            let Some(url) = tree.tree.node(id).and_then(|it| tree.address(it)) else {
                return;
            };
            tree.in_shell(window, cx, move |shell, _, cx| {
                shell.copy_text(url, "Copied the link".into(), cx);
            });
        },
    },
    RowAction {
        name: "Open in browser",
        icon: IconName::ExternalLink,
        is_there: |tree, node| tree.address(node).is_some(),
        run: |tree, id, _, cx| {
            if let Some(url) = tree.tree.node(id).and_then(|it| tree.address(it)) {
                cx.open_url(&url);
            }
        },
    },
];

/// What the main screen is about, as far as the tree has something to do with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Nothing,
    /// Something of this space that has no row.
    Space(u64),
    Overview(u64),
    Blog(u64),
    Content(u64),
}

impl Shown {
    fn of(screen: Option<&WikiScreen>) -> Shown {
        let id = |id: &str| id.parse().ok();
        let shown = match screen {
            Some(WikiScreen::Space { space }) => id(space).map(Shown::Overview),
            Some(WikiScreen::Blog { space }) => id(space).map(Shown::Blog),
            Some(
                WikiScreen::Content { id: content, .. }
                | WikiScreen::PageFiles { id: content }
                | WikiScreen::PageTasks { id: content },
            ) => id(content).map(Shown::Content),
            Some(
                WikiScreen::SpaceSettings { space }
                | WikiScreen::Trash { space }
                | WikiScreen::SpaceFiles { space }
                | WikiScreen::SpaceTasks { space }
                | WikiScreen::Manage { space }
                | WikiScreen::Templates { space: Some(space) }
                | WikiScreen::Labels {
                    space: Some(space), ..
                },
            ) => id(space).map(Shown::Space),
            _ => None,
        };
        shown.unwrap_or(Shown::Nothing)
    }
}

/// What the copy has about a space.
struct Read {
    space: Space,
    tree: wiki::Tree,
    visits: Vec<u64>,
    is_copied: bool,
}

impl Read {
    /// `None` when the space isn't in the copy.
    fn new(store: &Store, space: u64) -> Result<Option<Read>, StoreError> {
        let Some(space) = store.space(space)? else {
            return Ok(None);
        };
        Ok(Some(Read {
            tree: store.tree(space.id)?,
            visits: store.visits()?.into_iter().map(|it| it.0).collect(),
            is_copied: store.is_copied()?,
            space,
        }))
    }
}

/// The card about the row that the pointer rests on.
struct Card {
    about: About,
    at: Point<Pixels>,
}

pub struct TreeView {
    pub(super) shell: WeakEntity<Shell>,
    window: AnyWindowHandle,
    pub(super) site: SiteUrl,
    pub(super) copy: WikiCopy,
    /// Has the settings.
    local: LocalCopy,
    space: Option<Space>,
    pub(super) tree: Tree,
    pub(super) look: Look,
    /// Whether that is what someone chose, as far as Jirst can read it.
    knows_look: bool,
    pub(super) shortcuts: Shortcuts,
    pub(super) rows: Vec<Row>,
    sizes: Rc<Vec<Size<Pixels>>>,
    /// Whether everything is there after the first sign-in.
    is_copied: bool,
    trouble: Option<SharedString>,
    /// That is only about "My visits", and another order works.
    lacks_visits: bool,
    shown: Shown,
    /// It is in the tab "Docs" of a space in Jira, which always shows this space.
    docs: Option<u64>,
    /// It is on the main screen, and the tree doesn't have it yet.
    waits_for: Option<u64>,
    /// The same for a whole space.
    waits_for_space: Option<u64>,
    /// Someone made this, so its row comes into view when it is there.
    pub(super) shows_soon: Option<u64>,
    /// What Confluence made, with the id from before that. For as long as the rows have the old one.
    made: Vec<(u64, u64)>,
    search: Entity<InputState>,
    pub(super) filter: Option<Filter>,
    /// What is wrong with the words in the search.
    wrong: Option<SharedString>,
    /// The row that the keyboard is on.
    pub(super) cursor: Option<Key>,
    /// The row that the pointer is on.
    pointed: Option<Key>,
    /// The letters that someone typed to go to a title.
    typed: String,
    forgets: Task<()>,
    /// The setting for the card.
    has_cards: bool,
    card: Option<Card>,
    is_on_card: bool,
    card_soon: Task<()>,
    reading: Option<Task<()>>,
    /// Something changed again while reading.
    reads_again: bool,
    pub(super) scroll: VirtualListScrollHandle,
    /// Of the rows.
    focus: FocusHandle,
    /// Stars by space, as someone wants them and the copy doesn't have them yet.
    stars: HashMap<u64, bool>,
    /// They are saved one after the other, so that the last click counts.
    is_saving_star: bool,
    /// Around all of it.
    whole: FocusHandle,
    /// The rows had the keyboard when someone went to another window.
    left_window: bool,
    /// The rows that someone selected to do something with together.
    pub(super) marked: BTreeSet<u64>,
    /// Where that started.
    pub(super) anchor: Option<Key>,
    pub(super) drag: Option<Drag>,
    pub(super) renaming: Option<Renaming>,
    /// What takes Confluence a while.
    busy: Vec<SharedString>,
    /// The key went down and not up yet.
    pub(super) holds_delete: bool,
    _heard: [Subscription; 3],
}

impl Focusable for TreeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TreeView {
    fn new(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> Entity<TreeView> {
        let (this, copy, local) = (
            cx.weak_entity(),
            shell.wiki.copy.clone(),
            shell.copy.clone(),
        );
        let site = shell.session().credentials.site.clone();
        cx.new(|cx| {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search by title"));
            let typing = cx.subscribe(&search, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.look_for(cx);
                }
            });
            let focus = cx.focus_handle().tab_stop(true);
            // Someone can have scrolled away from the row.
            // The same news comes when the window is left and comes back, and then nothing moves.
            let left = cx.on_blur(&focus, window, |this: &mut Self, window, _| {
                this.left_window = !window.is_window_active();
            });
            let focused = cx.on_focus(&focus, window, |this: &mut Self, window, cx| {
                // The key can have gone up in a question.
                this.holds_delete = false;
                if std::mem::take(&mut this.left_window) {
                    return;
                }
                if window.last_input_was_keyboard() && !this.rows.is_empty() {
                    let at = this.at_cursor();
                    this.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
                    cx.notify();
                }
            });
            TreeView {
                shell: this,
                window: window.window_handle(),
                site,
                copy,
                local,
                space: None,
                tree: Tree::default(),
                look: Look::default(),
                knows_look: true,
                shortcuts: Shortcuts::new(cx),
                rows: Vec::new(),
                sizes: Rc::default(),
                is_copied: false,
                trouble: None,
                lacks_visits: false,
                shown: Shown::Nothing,
                docs: None,
                waits_for: None,
                waits_for_space: None,
                shows_soon: None,
                made: Vec::new(),
                search,
                filter: None,
                wrong: None,
                cursor: None,
                pointed: None,
                typed: String::new(),
                forgets: Task::ready(()),
                has_cards: true,
                card: None,
                is_on_card: false,
                card_soon: Task::ready(()),
                reading: None,
                reads_again: false,
                scroll: VirtualListScrollHandle::new(),
                focus,
                whole: cx.focus_handle(),
                left_window: false,
                stars: HashMap::new(),
                is_saving_star: false,
                marked: BTreeSet::new(),
                anchor: None,
                drag: None,
                renaming: None,
                busy: Vec::new(),
                holds_delete: false,
                _heard: [typing, left, focused],
            }
        })
    }

    pub fn space(&self) -> Option<u64> {
        self.space.as_ref().map(|it| it.id)
    }

    pub fn open_space(&self) -> Option<&Space> {
        self.space.as_ref()
    }

    /// Brings the row of something new into view, as soon as it is there.
    pub fn show_soon(&mut self, id: u64, cx: &mut Context<Self>) {
        self.shows_soon = Some(id);
        self.show_new(cx);
    }

    fn show_new(&mut self, cx: &mut Context<Self>) {
        let new = self.shows_soon.take_if(|id| self.tree.node(*id).is_some());
        let Some(id) = new else { return };
        self.change(|tree, look| tree.reveal(id, look), None, cx);
        if let Some(at) = place(&self.rows, Key::Content(id)) {
            self.go_to(at, cx);
        }
    }

    /// Everything here that is about the old id is about the new one.
    fn take_made(&mut self) {
        let made = self
            .made
            .extract_if(.., |(_, id)| self.tree.node(*id).is_some());
        let made: Vec<_> = made.collect();
        for (was, id) in made {
            if self.look.open.remove(&was) {
                self.look.open.insert(id);
                self.save_look();
            }
            if self.marked.remove(&was) {
                self.marked.insert(id);
            }
            let keys = [&mut self.cursor, &mut self.pointed, &mut self.anchor];
            for key in keys.into_iter().flatten() {
                if *key == Key::Content(was) {
                    *key = Key::Content(id);
                }
            }
            for row in &mut self.rows {
                if row.key == Key::Content(was) {
                    row.key = Key::Content(id);
                }
            }
        }
    }

    /// Whether it is in the tree of this space.
    pub fn has_content(&self, id: u64) -> bool {
        self.tree.node(id).is_some()
    }

    #[cfg(test)]
    pub fn emoji_of(&self, id: u64) -> Option<String> {
        self.tree.node(id)?.emoji.clone()
    }

    pub fn order(&self) -> Order {
        self.look.order
    }

    #[cfg(test)]
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    #[cfg(test)]
    pub fn cursor(&self) -> Option<Key> {
        self.cursor
    }

    #[cfg(test)]
    pub fn has_cards(&self) -> bool {
        self.has_cards
    }

    #[cfg(test)]
    pub fn scroll_to_top(&mut self, cx: &mut Context<Self>) {
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    pub(super) fn in_shell(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    ) {
        let shell = self.shell.clone();
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
        });
    }

    // The star.

    /// `None` when Jirst doesn't know it yet.
    fn is_starred(&self) -> Option<bool> {
        self.star_of(self.space.as_ref()?)
    }

    /// The same for any space, as the copy has it.
    pub fn star_of(&self, space: &Space) -> Option<bool> {
        let starred = space.starred?;
        Some(self.stars.get(&space.id).copied().unwrap_or(starred))
    }

    pub fn star(&mut self, space: u64, on: bool, cx: &mut Context<Self>) {
        self.stars.insert(space, on);
        self.save_stars(cx);
        cx.notify();
    }

    pub fn press_star(&mut self, cx: &mut Context<Self>) {
        if let (Some(id), Some(is_starred)) = (self.space(), self.is_starred()) {
            self.star(id, !is_starred, cx);
        }
    }

    fn save_stars(&mut self, cx: &mut Context<Self>) {
        if self.is_saving_star {
            return;
        }
        let Some((id, on)) = self.stars.iter().next().map(|it| (*it.0, *it.1)) else {
            return;
        };
        self.is_saving_star = true;
        let (mut away, shell) = (self.copy.away(), self.shell.clone());
        // It can wait for sync, which can be writing.
        let saved =
            cx.background_spawn(async move { away.with(|it| it.star_space(id, on, Utc::now())) });
        cx.spawn(async move |this, cx| {
            let is_saved = matches!(saved.await, Ok(Ok(_)));
            let _ = this.update(cx, |this, cx| {
                this.is_saving_star = false;
                // What is on its way can still have the old star. The news of this one reads again.
                (this.reading, this.reads_again) = (None, false);
                if !is_saved || this.stars.get(&id) == Some(&on) {
                    this.stars.remove(&id);
                    if let Some(space) = this.space.as_mut().filter(|it| is_saved && it.id == id) {
                        space.starred = Some(on);
                    }
                }
                this.save_stars(cx);
                cx.notify();
            });
            let _ = shell.update(cx, |shell, cx| match is_saved {
                true => shell.space_is_starred(cx),
                false => {
                    let said = "Jirst couldn't save the star. Try again.";
                    shell.notify(Notification::error(said), cx);
                }
            });
        })
        .detach();
    }

    // Reading.

    /// It comes in the docs of a space in Jira, or goes back to the sidebar.
    fn be_in_docs(&mut self, docs: Option<u64>, cx: &mut Context<Self>) {
        let was = std::mem::replace(&mut self.docs, docs);
        if was.is_some() == docs.is_some() {
            return;
        }
        if docs.is_none() {
            // The sidebar has the space that someone had open there.
            match self.last_space() {
                Ok(Some(space)) => self.show_space(space, cx),
                Ok(None) => {}
                Err(error) => self.fail(&error, cx),
            }
        }
        self.arrange(cx);
    }

    /// Another screen opened.
    fn follow(&mut self, shown: Shown, cx: &mut Context<Self>) {
        self.shown = shown;
        (self.waits_for, self.waits_for_space) = (None, None);
        self.hide_card();
        let space = match shown {
            Shown::Nothing => Ok(None),
            Shown::Space(id) | Shown::Overview(id) | Shown::Blog(id) => Ok(Some(id)),
            Shown::Content(id) => self.copy.read(|store| store.content(id)).map(|content| {
                let content = content.flatten();
                if let Some(content) = content.as_ref().filter(|it| it.kind == Kind::Blog) {
                    self.shown = Shown::Blog(content.space);
                }
                self.waits_for = content.is_none().then_some(id);
                content.map(|it| it.space)
            }),
        };
        match space.map(|space| self.docs.or(space)) {
            Ok(Some(space)) => {
                self.show_space(space, cx);
                // Only what someone opened is remembered, and not what Jirst chose. The docs of a
                // space in Jira have a setting of their own.
                if self.space() == Some(space) && self.docs.is_none() {
                    self.save(SPACE, &space.to_string());
                }
            }
            Ok(None) => match self.space() {
                Some(space) => self.show_space(space, cx),
                None => self.show_last(cx),
            },
            Err(error) => return self.fail(&error, cx),
        }
        if let Shown::Content(id) = self.shown {
            self.tree.visited(id);
            self.reveal(id, cx);
            // The copy has it, and what the tree was made of doesn't yet.
            if self.space.is_some() && self.waits_for.is_none() && self.tree.node(id).is_none() {
                self.waits_for = Some(id);
                if self.reading.is_none() {
                    self.read_again(cx);
                }
            }
        }
    }

    fn show_last(&mut self, cx: &mut Context<Self>) {
        if self.docs.is_some() {
            // The tab asks for another one.
            return cx.notify();
        }
        match self.last_space() {
            Ok(Some(space)) => self.show_space(space, cx),
            Ok(None) => {
                self.trouble = None;
                cx.notify();
            }
            Err(error) => self.fail(&error, cx),
        }
    }

    pub fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.whole.contains_focused(window, cx)
    }

    /// It isn't on the screen any more.
    pub fn leave(&mut self) {
        self.pointed = None;
        self.hide_card();
    }

    pub fn show_cards(&mut self, has_cards: bool, cx: &mut Context<Self>) {
        self.has_cards = has_cards;
        self.hide_card();
        cx.notify();
    }

    fn stop_searching_soon(&self, cx: &mut Context<Self>) {
        let (window, this) = (self.window, cx.weak_entity());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| this.stop_searching(window, cx))
            });
        });
    }

    pub(super) fn stop_searching(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search.read(cx).value().is_empty() {
            self.search
                .update(cx, |it, cx| it.set_value("", window, cx));
            // That sends no news of its own.
            self.look_for(cx);
        }
    }

    /// Puts the keyboard in "Search by title".
    pub fn search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |it, cx| it.focus(window, cx));
    }

    /// The one that someone had open last, or else the first with a star, or else the first by name.
    fn last_space(&self) -> Result<Option<u64>, StoreError> {
        let last = self.setting(SPACE).ok().flatten();
        let last = last.and_then(|it| it.parse().ok());
        let all = self.copy.read(Store::spaces)?.unwrap_or_default();
        if last.is_some_and(|last| all.iter().any(|it| it.id == last)) {
            return Ok(last);
        }
        let there = all.into_iter().filter(|it| !it.archived);
        let first =
            there.min_by_key(|it| (it.starred != Some(true), it.personal, fold(&it.name), it.id));
        Ok(first.map(|it| it.id))
    }

    pub(super) fn setting(&self, name: &str) -> Result<Option<String>, StoreError> {
        let store = self.local.store.borrow();
        store.as_ref().map_or(Ok(None), |it| it.setting(name))
    }

    /// Tells whether it could. Without how the tree looks, only the next start is different.
    pub(super) fn save(&self, name: &str, value: &str) -> bool {
        let mut store = self.local.store.borrow_mut();
        let store = store.as_mut();
        store.is_some_and(|it| it.set_setting(name, value).is_ok())
    }

    fn show_space(&mut self, id: u64, cx: &mut Context<Self>) {
        let is_other = self.space() != Some(id);
        if !is_other && self.trouble.is_none() {
            return;
        }
        match self.copy.read(|store| Read::new(store, id)) {
            Ok(Some(Some(read))) => {
                // What is on its way is older, or about the space before.
                (self.reading, self.reads_again) = (None, false);
                if is_other {
                    let look = self.setting(&format!("{LOOK}{id}"));
                    // What someone had open isn't overwritten when Jirst can't read it.
                    let look = match look {
                        Ok(None) => Some(Look::default()),
                        Ok(Some(json)) => serde_json::from_str(&json).ok(),
                        Err(_) => None,
                    };
                    self.knows_look = look.is_some();
                    self.look = look.unwrap_or_default();
                    // The words are about the space before.
                    (self.filter, self.wrong) = (None, None);
                    self.stop_searching_soon(cx);
                    (self.cursor, self.pointed) = (None, None);
                    (self.drag, self.renaming) = (None, None);
                    self.unmark(cx);
                    self.rows.clear();
                    self.scroll.set_offset(point(px(0.), px(0.)));
                    let shell = self.shell.clone();
                    // The main window can be busy with this now.
                    cx.defer(move |cx| {
                        let _ = shell.update(cx, |shell, _| shell.watch_space(id));
                    });
                }
                self.take(read, cx);
                if is_other {
                    self.read_shortcuts(id, cx);
                }
            }
            // A page can say that it is in a space that isn't here yet.
            Ok(_) => {
                self.waits_for_space = Some(id);
                cx.notify();
            }
            Err(error) => {
                if is_other {
                    // The one before isn't what someone opened.
                    self.space = None;
                    self.tree = Tree::default();
                    self.arrange(cx);
                }
                self.fail(&error, cx);
            }
        }
    }

    fn fail(&mut self, error: &StoreError, cx: &mut Context<Self>) {
        self.trouble = Some(error.to_string().into());
        cx.notify();
    }

    fn take(&mut self, read: Read, cx: &mut Context<Self>) {
        (self.trouble, self.lacks_visits) = (None, false);
        self.is_copied = read.is_copied;
        self.has_cards = hover::is_on(&self.local);
        self.tree = Tree::new(read.tree, read.space.home, read.visits);
        self.space = Some(read.space);
        self.take_made();
        self.arrange(cx);
        self.look_what_is_busy();
        if let Some(id) = self.waits_for.filter(|id| self.tree.node(*id).is_some()) {
            self.waits_for = None;
            self.reveal(id, cx);
        }
        self.show_new(cx);
    }

    /// What is being read is older than what comes.
    pub(super) fn forget_reading(&mut self) {
        (self.reading, self.reads_again) = (None, false);
    }

    /// Reads the open space again, on another thread.
    pub(super) fn read_again(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.space() else {
            return self.follow(self.shown, cx);
        };
        if self.reading.is_some() {
            self.reads_again = true;
            return;
        }
        let read = self.copy.read_soon(move |store| Read::new(store, id), cx);
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                match read {
                    Ok(Some(Some(mut read))) => {
                        // What someone opens doesn't move a list that they look at.
                        read.visits = this.tree.visits().to_vec();
                        this.take(read, cx);
                    }
                    // The space went, or this person lost it.
                    Ok(Some(None)) => {
                        this.space = None;
                        this.tree = Tree::default();
                        this.arrange(cx);
                        this.show_last(cx);
                        // It can come back, and it is still on the main screen.
                        if this.shown != Shown::Nothing {
                            this.waits_for_space = Some(id);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => this.fail(&error, cx),
                }
                if std::mem::take(&mut this.reads_again) {
                    this.read_again(cx);
                }
            });
        }));
    }

    fn look_what_is_busy(&mut self) {
        // Without an answer nothing changes on the screen.
        if let Ok(Some(all)) = self.copy.read(Store::long_tasks) {
            self.busy = all.iter().map(tree_drag::progress).collect();
        }
    }

    /// News from sync.
    pub(super) fn hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        if let WikiEvent::Made { was, id } = event {
            self.made.push((*was, *id));
            if self.shown == Shown::Content(*was) {
                self.shown = Shown::Content(*id);
            }
            for waits in [&mut self.waits_for, &mut self.shows_soon]
                .into_iter()
                .flatten()
            {
                if *waits == *was {
                    *waits = *id;
                }
            }
        }
        if *event == WikiEvent::Edits {
            self.look_what_is_busy();
            cx.notify();
        }
        // They can be about any space.
        if matches!(
            event,
            WikiEvent::Tree(_)
                | WikiEvent::Changed(_)
                | WikiEvent::Gone(_)
                | WikiEvent::Spaces
                | WikiEvent::Made { .. }
                | WikiEvent::Progress { .. }
                | WikiEvent::Unreadable { .. }
        ) {
            self.name_shortcuts(cx);
        }
        let is_space = match event {
            WikiEvent::Tree(space) => self.waits_for_space == Some(*space),
            WikiEvent::Spaces => self.waits_for_space.is_some(),
            _ => false,
        };
        if is_space {
            self.follow(self.shown, cx);
        }
        let is_news = match event {
            WikiEvent::Tree(space) => self.space().is_none_or(|it| it == *space),
            WikiEvent::Changed(all) => {
                if self.waits_for.is_some_and(|id| all.contains(&id)) {
                    return self.follow(self.shown, cx);
                }
                // Such as a star that Confluence refused.
                self.space().is_some_and(|id| all.contains(&id))
            }
            // One that Confluence refused is back where it was.
            WikiEvent::Edits | WikiEvent::Spaces => true,
            // The first copy can end without a change in this space.
            WikiEvent::Progress { .. } => self.space.is_some() && !self.is_copied,
            _ => false,
        };
        if is_news {
            // Its star can be another one.
            if let Some(card) = &mut self.card {
                let id = card.about.id();
                let about = self.copy.read(|store| About::read(store, id));
                if let Ok(Some(Some(about))) = about {
                    card.about = about;
                    cx.notify();
                }
            }
            self.read_again(cx);
        }
    }

    // What shows.

    /// Works out the rows. The one that someone is at stays where it is on the screen.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        self.arrange_around(None, cx);
    }

    /// The same, with this row in its place instead.
    fn arrange_around(&mut self, hold: Option<Key>, cx: &mut Context<Self>) {
        let mut rows = self.tree.rows(&self.look, self.filter.as_ref());
        if self.docs.is_some() {
            // Jira shows no blog there, and an overview that this person can't see opens nothing.
            let has_home = self.content_of(Key::Overview).is_some();
            rows.retain(|it| it.key != Key::Blog && (has_home || it.key != Key::Overview));
            count(&mut rows);
        }
        let old = std::mem::replace(&mut self.rows, rows);
        self.keep_marks_in_view();
        let first = self.first_in_view();
        let at_pointer = self.pointed.and_then(|key| place(&old, key));
        let at_cursor = self.cursor.and_then(|key| place(&old, key));
        let in_view = first..first + self.rows_in_view();
        let at_cursor = at_cursor.filter(|at| in_view.contains(at));
        // When that one went, the next that is still there.
        let over = self.drag.as_ref().and_then(|it| it.over);
        let over = over.map(|it| match it.shows {
            Shows::Into(key) | Shows::Above(key) | Shows::Below(key, _) => key,
        });
        // Below something in the hand nothing moves away from the pointer.
        let held = hold.or(over).and_then(|key| place(&old, key));
        let from = held
            .or(at_pointer)
            .or(at_cursor)
            .unwrap_or(first)
            .min(old.len());
        let now = old[from..].iter().zip(from..);
        let mut now = now.filter_map(|(row, was)| Some((was, place(&self.rows, row.key)?)));
        if let Some((was, is)) = now.next().filter(|(was, is)| was != is) {
            let mut offset = self.scroll.offset();
            offset.y += ROW * (was as f32 - is as f32);
            offset.y = offset.y.min(px(0.));
            self.scroll.set_offset(offset);
        }
        // The keyboard goes to what took the place of its row.
        if let Some(key) = self.cursor
            && place(&self.rows, key).is_none()
        {
            let was = place(&old, key).unwrap_or(0);
            let below = old[was.min(old.len())..].iter().map(|it| it.key);
            let mut below = below.filter(|key| place(&self.rows, *key).is_some());
            self.cursor = below.next().or_else(|| self.rows.last().map(|it| it.key));
        }
        if self
            .pointed
            .is_some_and(|key| place(&self.rows, key).is_none())
        {
            self.pointed = None;
            self.hide_card();
        }
        // The pointer can be on the card itself.
        let about = self.card.as_ref().map(|it| it.about.id());
        if about.is_some_and(|id| self.tree.node(id).is_none()) {
            self.hide_card();
        }
        if self.sizes.len() != self.rows.len() {
            self.sizes = Rc::new(vec![size(px(0.), ROW); self.rows.len()]);
        }
        cx.notify();
    }

    fn first_in_view(&self) -> usize {
        (-self.scroll.offset().y / ROW).max(0.) as usize
    }

    fn rows_in_view(&self) -> usize {
        (self.scroll.bounds().size.height / ROW).ceil() as usize
    }

    pub(super) fn save_look(&self) {
        let Some(space) = self.space().filter(|_| self.knows_look) else {
            return;
        };
        if let Ok(json) = serde_json::to_string(&self.look) {
            self.save(&format!("{LOOK}{space}"), &json);
        }
    }

    /// Changes how the tree looks, and remembers that.
    fn change(
        &mut self,
        act: impl FnOnce(&Tree, &mut Look),
        hold: Option<Key>,
        cx: &mut Context<Self>,
    ) {
        let before = self.look.clone();
        act(&self.tree, &mut self.look);
        if self.look != before {
            self.save_look();
            self.arrange_around(hold, cx);
        }
    }

    /// Shows the row of this content, with what is above it open.
    pub fn reveal(&mut self, id: u64, cx: &mut Context<Self>) {
        self.change(|tree, look| tree.reveal(id, look), None, cx);
        // Something that was opened just now can have a new place in "My visits".
        self.arrange(cx);
        let key = self.shown_row().unwrap_or(Key::Content(id));
        if let Some(at) = place(&self.rows, key) {
            self.cursor = Some(key);
            self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    /// The row of what is on the main screen.
    fn shown_row(&self) -> Option<Key> {
        match self.shown {
            Shown::Nothing | Shown::Space(_) => None,
            Shown::Overview(id) => (self.space() == Some(id)).then_some(Key::Overview),
            Shown::Blog(id) => (self.space() == Some(id)).then_some(Key::Blog),
            // In a list without levels it has a row of its own.
            Shown::Content(id) if self.tree.is_home(id) && self.filter.is_none() => {
                match self.look.order {
                    Order::Tree => Some(Key::Overview),
                    _ => Some(Key::Content(id)),
                }
            }
            Shown::Content(id) => Some(Key::Content(id)),
        }
    }

    pub fn set_order(&mut self, order: Order, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.lacks_visits) {
            self.trouble = None;
        }
        if order == Order::Visits {
            let visits = match self.copy.read(Store::visits) {
                Ok(visits) => visits.unwrap_or_default(),
                Err(error) => {
                    self.lacks_visits = self.trouble.is_none();
                    return self.fail(&error, cx);
                }
            };
            self.tree
                .set_visits(visits.into_iter().map(|it| it.0).collect());
            if let Shown::Content(id) = self.shown {
                self.tree.visited(id);
            }
        }
        self.pointed = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.look.order = order;
        self.save_look();
        self.arrange(cx);
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.show_open_row();
    }

    fn show_open_row(&mut self) {
        let at = self.shown_row().and_then(|key| place(&self.rows, key));
        if let Some(at) = at {
            self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    /// The words in the search changed.
    fn look_for(&mut self, cx: &mut Context<Self>) {
        let text = self.search.read(cx).value();
        let had_filter = self.filter.is_some();
        (self.filter, self.wrong) = match Filter::new(&text) {
            Ok(filter) => (filter, None),
            Err(error) => (None, Some(error.message.into())),
        };
        self.hide_card();
        (self.pointed, self.cursor) = (None, None);
        self.arrange(cx);
        self.scroll.set_offset(point(px(0.), px(0.)));
        if had_filter && self.filter.is_none() {
            self.show_open_row();
        }
    }

    // The keyboard.

    pub(super) fn set_open(&mut self, key: Key, is_open: bool, cx: &mut Context<Self>) {
        // While searching, everything that was found is open.
        if self.filter.is_some() {
            return;
        }
        let act = |_: &Tree, look: &mut Look| match key {
            Key::Content(id) if is_open => drop(look.open.insert(id)),
            Key::Content(id) => drop(look.open.remove(&id)),
            Key::Other => look.hides_other = !is_open,
            Key::Archived => look.shows_archived = is_open,
            Key::Overview | Key::Blog => {}
        };
        self.change(act, Some(key), cx);
    }

    pub(super) fn go_to(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(at) else { return };
        self.cursor = Some(row.key);
        self.hide_card();
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// The place of the row that the keyboard is on. Without one it is what is on the screen.
    pub(super) fn at_cursor(&self) -> usize {
        let key = self.cursor.or_else(|| self.shown_row());
        key.and_then(|key| place(&self.rows, key)).unwrap_or(0)
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, held) = (&*event.keystroke.key, event.keystroke.modifiers);
        let is_plain = !(held.control || held.alt || held.platform);
        // The field for another title has them.
        if self.renaming.is_some() && !self.focus.is_focused(window) {
            return;
        }
        if key == "space" && held.control && !held.alt && !self.rows.is_empty() {
            self.mark(self.rows[self.at_cursor()].key, cx);
            return cx.stop_propagation();
        }
        if self.rows.is_empty() || !(is_plain || key == "enter") {
            return;
        }
        // From here on it is about the row with the keyboard. The next move of the pointer counts again.
        self.leave();
        let (at, last) = (self.at_cursor(), self.rows.len() - 1);
        let row = self.rows[at];
        let page = self.rows_in_view().saturating_sub(1).max(1);
        match key {
            "f10" if held.shift => return self.open_menu_with_key(row.key, window, cx),
            "menu" => self.open_menu_with_key(row.key, window, cx),
            "up" if held.shift => self.mark_to(self.rows[at.saturating_sub(1)].key, cx),
            "down" if held.shift => self.mark_to(self.rows[(at + 1).min(last)].key, cx),
            "up" => self.go_to(at.saturating_sub(1), cx),
            "down" => self.go_to((at + 1).min(last), cx),
            "escape" if !self.marked.is_empty() => self.unmark(cx),
            "pageup" => self.go_to(at.saturating_sub(page), cx),
            "pagedown" => self.go_to((at + page).min(last), cx),
            "home" => self.go_to(0, cx),
            "end" => self.go_to(last, cx),
            "right" => match row.is_open {
                Some(false) => {
                    self.go_to(at, cx);
                    self.set_open(row.key, true, cx);
                }
                Some(true) => self.go_to(at + 1, cx),
                None => {}
            },
            "left" => {
                let above = self.rows[..at].iter().rposition(|it| it.level < row.level);
                match row.is_open {
                    Some(true) if self.filter.is_none() => {
                        self.go_to(at, cx);
                        self.set_open(row.key, false, cx);
                    }
                    _ => self.go_to(above.unwrap_or(at), cx),
                }
            }
            "enter" => self.open_row(row.key, How::of(held, cx), window, cx),
            "space" if self.typed.is_empty() => self.open_row(row.key, How::Here, window, cx),
            _ => {
                let typed = event.keystroke.key_char.as_deref().unwrap_or(match key {
                    "space" => " ",
                    key if key.chars().count() == 1 => key,
                    _ => return,
                });
                if typed.chars().any(char::is_control) {
                    return;
                }
                self.jump(typed.to_string(), cx);
            }
        }
        cx.stop_propagation();
    }

    /// Goes to the next title that starts with what someone types.
    fn jump(&mut self, letters: String, cx: &mut Context<Self>) {
        self.typed.push_str(&fold(&letters));
        self.forgets = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING).await;
            let _ = this.update(cx, |this, _| this.typed.clear());
        });
        // The same letter again goes to the next one.
        let mut each = self.typed.chars();
        let first = each.next();
        let is_same = each.clone().count() > 0 && each.all(|it| Some(it) == first);
        let start = match is_same {
            true => first.map(String::from).unwrap_or_default(),
            false => self.typed.clone(),
        };
        let from = self.at_cursor() + usize::from(start.chars().count() == 1);
        let count = self.rows.len();
        let mut places = (0..count).map(|step| (from + step) % count);
        let found = places.find(|at| fold(self.name_of(self.rows[*at].key)).starts_with(&*start));
        if let Some(at) = found {
            self.go_to(at, cx);
        }
    }

    fn name_of(&self, key: Key) -> &str {
        match key {
            Key::Overview => "Overview",
            Key::Blog => "Blog",
            Key::Other => "Other content",
            Key::Archived => "Archived",
            Key::Content(id) => self.tree.node(id).map_or("", title),
        }
    }

    // What someone does with a row.

    /// The content that a row is about. The overview is content too, when this person can see it.
    pub(super) fn content_of(&self, key: Key) -> Option<u64> {
        let id = match key {
            Key::Content(id) => id,
            Key::Overview => self.space.as_ref()?.home?,
            _ => return None,
        };
        self.tree.node(id).map(|it| it.id)
    }

    /// Only content goes beside the open screen.
    fn open_row(&mut self, key: Key, how: How, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = Some(key);
        self.hide_card();
        cx.notify();
        let how = match (self.docs, how) {
            (Some(_), How::Side | How::Behind) => How::Here,
            _ => how,
        };
        if let Some(id) = self.content_of(key).filter(|_| how != How::Here) {
            return self.in_shell(window, cx, move |shell, window, cx| {
                shell.open_content(id, None, how, Where::Main, window, cx);
            });
        }
        let Some(space) = self.space() else { return };
        let space = space.to_string();
        let screen = match key {
            Key::Overview => WikiScreen::Space { space },
            Key::Blog => WikiScreen::Blog { space },
            Key::Content(id) => WikiScreen::Content {
                id: id.to_string(),
                comment: None,
                version: None,
            },
            Key::Other | Key::Archived => {
                let row = place(&self.rows, key).and_then(|at| self.rows[at].is_open);
                return self.set_open(key, row == Some(false), cx);
            }
        };
        self.in_shell(window, cx, move |shell, window, cx| {
            let go = |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                shell.go(Screen::Wiki(screen), window, cx);
            };
            shell.go_how(how, window, cx, go);
        });
    }

    fn edit(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_card();
        self.in_shell(window, cx, move |shell, window, cx| {
            shell.edit_content(id, window, cx);
        });
    }

    fn address(&self, node: &Node) -> Option<String> {
        let space = self.space.as_ref()?;
        let content = self.copy.read(|store| store.content(node.id)).ok()??;
        let url = link_to(&self.site, &space.key, &content?, None, None)?;
        Some(url.into())
    }

    /// What someone may do there is only looked up after a press.
    fn may_make_below(&self, node: &Node) -> bool {
        let space = self.space.as_ref();
        let is_there = matches!(node.status, Life::Current | Life::Draft);
        is_there && space.is_some_and(|it| it.may_make(Kind::Page))
    }

    fn new_post(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(space) = self.space.clone() else {
            return;
        };
        let below = Below {
            space,
            parent: None,
        };
        self.in_shell(window, cx, move |shell, window, cx| {
            shell.create_content(What::BlogPost, Some(below), window, cx);
        });
    }

    /// Where something new goes below this row. Without a place it says why.
    fn place_below(&self, key: Key, cx: &mut Context<Self>) -> Option<Below> {
        let space = self.space.clone()?;
        let id = self.content_of(key).filter(|id| space.home != Some(*id));
        let content = id.map(|id| self.copy.read(|store| store.content(id)));
        let content = content.and_then(|it| it.ok()?.flatten());
        if content.as_ref().is_some_and(|it| !it.may_make_below()) {
            let shell = self.shell.clone();
            cx.defer(move |cx| {
                let text = "Confluence doesn't let you make something below this";
                let _ = shell.update(cx, |shell, cx| shell.say(text.into(), cx));
            });
            return None;
        }
        let parent = content.map(|it| (it.id, untitled(&it.title)));
        Some(Below { space, parent })
    }

    /// Someone dropped files on this row, or next to the rows. They become pages below it.
    pub(super) fn import_below(
        &mut self,
        key: Key,
        files: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(below) = self.place_below(key, cx) else {
            return;
        };
        let paths = files.paths().to_vec();
        self.in_shell(window, cx, move |shell, window, cx| {
            shell.import_files(paths, Some(below), window, cx);
        });
    }

    /// Opens the menu that makes something below this row.
    fn create_below(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.below_row(key) else {
            return;
        };
        self.cursor = Some(key);
        self.hide_card();
        // The menu gives the keyboard back to what had it.
        self.focus.focus(window, cx);
        let Some(below) = self.place_below(key, cx) else {
            return;
        };
        self.in_shell(window, cx, move |shell, window, cx| {
            shell.open_create_menu(below, at, window, cx);
        });
        cx.notify();
    }

    fn open_menu_with_key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.below_row(key) {
            self.open_menu(key, at, window, cx);
        }
    }

    /// Where the menu of this row goes, which comes into view.
    fn below_row(&mut self, key: Key) -> Option<Point<Pixels>> {
        let at = place(&self.rows, key)?;
        let list = self.scroll.bounds();
        // The menu needs the place of the row now, and not after the next frame.
        let mut offset = self.scroll.offset();
        let top = ROW * at as f32;
        let lowest = (list.size.height - top - ROW).min(px(0.));
        offset.y = offset.y.max(-top).min(lowest.max(-top));
        self.scroll.set_offset(offset);
        let below = list.top() + self.scroll.offset().y + ROW * (at + 1) as f32;
        Some(point(list.left() + px(24.), below))
    }

    fn open_menu(
        &mut self,
        key: Key,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.content_of(key) else {
            return;
        };
        self.cursor = Some(key);
        self.hide_card();
        // The menu gives the keyboard back to what had it.
        self.focus.focus(window, cx);
        let ids = self.about(id);
        if ids.len() > 1 {
            let label = format!("Actions for {} items", ids.len());
            let this = &*self;
            let menu = PopupMenu::build(window, cx, |menu, _, _| {
                let menu = menu.accessibility_label(label).min_w(px(180.));
                this.menu_of(ids, menu)
            });
            self.in_shell(window, cx, move |shell, window, cx| {
                shell.open_menu_at(at, menu, window, cx);
            });
            return cx.notify();
        }
        // It is about this row only.
        self.unmark(cx);
        let Some(node) = self.tree.node(id) else {
            return;
        };
        let label = format!("Actions for {}", self.name_of(key));
        let actions = ROW_ACTIONS.iter().filter(|it| (it.is_there)(self, node));
        let actions: Vec<&RowAction> = actions.collect();
        let (this, shell) = (cx.weak_entity(), self.shell.clone());
        let target = self.copy.read(|store| Target::read(store, id));
        let target = target.ok().flatten().flatten();
        let is_offline = shell.upgrade().is_some_and(|it| it.read(cx).is_offline());
        let room = window.viewport_size().height * 0.8;
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            let menu = menu.accessibility_label(label).min_w(px(180.));
            let menu = menu.max_h(room).scrollable(true);
            let menu = actions.into_iter().fold(menu, |menu, action| {
                let this = this.clone();
                let item = PopupMenuItem::new(action.name).icon(action.icon);
                menu.item(item.on_click(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| (action.run)(this, id, window, cx));
                }))
            });
            match &target {
                Some(target) => actions::items(menu.separator(), target, is_offline, &shell),
                None => menu,
            }
        });
        self.in_shell(window, cx, move |shell, window, cx| {
            shell.open_menu_at(at, menu, window, cx);
        });
        cx.notify();
    }

    // The card.

    fn hide_card(&mut self) {
        self.card = None;
        self.is_on_card = false;
        self.card_soon = Task::ready(());
    }

    fn point_at(&mut self, key: Key, is_over: bool, cx: &mut Context<Self>) {
        if !is_over {
            if self.pointed == Some(key) {
                self.pointed = None;
                self.close_card_soon(cx);
                cx.notify();
            }
            return;
        }
        if self.drag.is_some() || self.renaming.is_some() {
            return;
        }
        self.pointed = Some(key);
        cx.notify();
        // From one row to the next the card goes along.
        let after = match self.card.is_some() {
            true => Duration::ZERO,
            false => hover::AFTER,
        };
        self.card_soon = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |this, cx| this.show_card(key, cx));
        });
    }

    fn close_card_soon(&mut self, cx: &mut Context<Self>) {
        self.card_soon = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(hover::STAYS).await;
            let _ = this.update(cx, |this, cx| {
                if this.pointed.is_none() && !this.is_on_card {
                    this.hide_card();
                    cx.notify();
                }
            });
        });
    }

    fn show_card(&mut self, key: Key, cx: &mut Context<Self>) {
        let about = match key {
            Key::Content(id) if self.has_cards => self.copy.read(|store| About::read(store, id)),
            _ => Ok(None),
        };
        // Without an answer there is no card, and the row still has its title.
        let about = about.ok().flatten().flatten();
        let list = self.scroll.bounds();
        self.card = about.zip(place(&self.rows, key)).map(|(about, at)| {
            let top = list.top() + self.scroll.offset().y + ROW * at as f32;
            Card {
                about,
                at: point(list.right() + px(4.), top),
            }
        });
        cx.notify();
    }

    // Drawing.

    fn row(&self, at: usize, has_keyboard: bool, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let row = self.rows[at];
        let key = row.key;
        let node = match key {
            Key::Content(id) => self.tree.node(id),
            _ => None,
        };
        let name = SharedString::from(self.name_of(key).to_string());
        let is_open = self.shown_row() == Some(key);
        let has_ring = has_keyboard && at == self.at_cursor();
        let icon = match key {
            Key::Overview => IconName::BookOpen,
            Key::Blog => IconName::Newspaper,
            Key::Other => IconName::EyeOff,
            Key::Archived => IconName::Archive,
            Key::Content(_) => node.map_or(IconName::FileText, |it| look_of(it.kind, it.live).0),
        };
        let emoji = node.and_then(|it| letters(it.emoji.as_deref()?));
        let icon = match emoji {
            Some(emoji) => div().text_sm().child(emoji).into_any_element(),
            None => Icon::new(icon)
                .small()
                .text_color(roles.text_muted)
                .into_any_element(),
        };
        // While searching, everything that was found is open.
        let opens = row.is_open.filter(|_| self.filter.is_none());
        let fold = opens.map(|is_open| {
            let (icon, word) = match is_open {
                true => (IconName::ChevronDown, "Close"),
                false => (IconName::ChevronRight, "Open"),
            };
            Button::new(id_of("fold", key))
                .ghost()
                .xsmall()
                .size_5()
                .px_0()
                .icon(Icon::new(icon).xsmall().text_color(roles.text_muted))
                .tab_stop(false)
                .accessibility_label(format!("{word} what is in {name}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.cursor = Some(key);
                    this.focus.focus(window, cx);
                    this.set_open(key, !is_open, cx);
                }))
        });
        let is_draft = node.is_some_and(|it| it.status == Life::Draft);
        let draft = is_draft.then(|| {
            div()
                .flex_shrink_0()
                .px_1()
                .rounded(cx.theme().radius_tokens().sm)
                .bg(roles.sunken)
                .text_xs()
                .text_color(roles.text_muted)
                .child("Draft")
        });
        let locked = node.and_then(|it| lock(it.lock)).map(|why| {
            div()
                .id("lock")
                .flex_shrink_0()
                .child(
                    Icon::new(IconName::Lock)
                        .xsmall()
                        .text_color(roles.text_muted),
                )
                .tooltip(move |window, cx| Tooltip::new(why).build(window, cx))
        });
        let more = self.content_of(key).map(|_| {
            let more = Button::new(id_of("more", key))
                .ghost()
                .xsmall()
                .icon(IconName::Ellipsis)
                .tab_stop(false)
                .tooltip("More actions")
                .accessibility_label(format!("More actions for {name}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_menu_with_key(key, window, cx);
                }));
            unseen(div().flex_shrink_0().child(more)).group_hover("content-row", seen)
        });
        let below = match key {
            Key::Overview => self.content_of(key).and_then(|id| self.tree.node(id)),
            _ => node,
        };
        let is_blog = key == Key::Blog;
        let may_create = match is_blog {
            true => self
                .space
                .as_ref()
                .is_some_and(|it| it.may_make(Kind::Blog)),
            false => below.is_some_and(|it| self.may_make_below(it)),
        };
        // Only under the pointer, because it takes room from the title.
        let create = (may_create && self.pointed == Some(key)).then(|| {
            let (hint, label) = match is_blog {
                true => ("New blog post", "New blog post".into()),
                false => ("Create below this", format!("Create below {name}")),
            };
            let create = Button::new(id_of("create", key))
                .ghost()
                .xsmall()
                .icon(IconName::Plus)
                .tab_stop(false)
                .tooltip(hint)
                .accessibility_label(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    match is_blog {
                        true => this.new_post(window, cx),
                        false => this.create_below(key, window, cx),
                    }
                }));
            div().flex_shrink_0().child(create)
        });
        let mut label = match node {
            Some(node) => about(node, look_of(node.kind, node.live).1),
            None => name.to_string(),
        };
        let (place, count) = row.place;
        label += &format!(", level {}, {place} of {count}", row.level + 1);
        if self.filter.is_some() && row.is_on_the_way {
            label += ", not a match";
        }
        label += match opens {
            Some(true) => ", open",
            Some(false) => ", closed",
            None => "",
        };
        let is_marked = node.is_some_and(|it| self.marked.contains(&it.id));
        if is_marked {
            label += ", selected";
        }
        let (is_held, is_goal) = (self.is_held(key), self.drops_into(key));
        let field = self.name_field(key, cx);
        // The card has the whole title. Deep down even a short one can be cut off.
        let has_tooltip = !self.has_cards && node.is_some();
        // A press on a part such as "Archived" does nothing then.
        let is_still = self.filter.is_some() && matches!(key, Key::Other | Key::Archived);
        let is_hit = self.filter.is_some() && !row.is_on_the_way && node.is_some();
        let whole = name.clone();
        let line = h_flex()
            .size_full()
            .gap_1()
            .pl(indent(row.level, self.scroll.bounds().size.width))
            .pr_1()
            .rounded(cx.theme().radius)
            .text_sm()
            .map(|line| match is_open || is_marked || is_goal {
                true => line.bg(roles.selected).text_color(roles.accent_text),
                false => line,
            })
            .map(|line| match () {
                // Also when it is open, or it looks like something that was found.
                () if row.is_on_the_way => line.text_color(roles.text_muted),
                () if is_hit => line.font_weight(FontWeight::MEDIUM),
                () => line,
            })
            .when(!is_open && !is_still && !is_marked, |line| {
                line.hover(|line| line.bg(roles.hover))
            })
            .when(has_ring, |line| {
                line.shadow(vec![ring(roles.accent_text, 2.)])
                    .when(!is_open, |line| line.bg(roles.chrome))
            })
            .when(is_goal, |line| {
                line.shadow(vec![ring(roles.accent_text, 2.)])
            })
            .child(h_flex().w_5().flex_shrink_0().children(fold))
            .child(h_flex().w_5().flex_shrink_0().justify_center().child(icon))
            .child(match field {
                Some(field) => field,
                None => div()
                    .id("title")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .line_height(px(20.))
                    .child(name)
                    .when(has_tooltip, |title| {
                        title.tooltip(move |window, cx| {
                            Tooltip::new(whole.clone()).build(window, cx)
                        })
                    })
                    .into_any_element(),
            })
            .children(draft)
            .children(locked)
            .children(create)
            .children(more);
        let this = cx.weak_entity();
        // What is selected has more than a colour, also when it is open.
        let bar = is_marked.then(|| {
            let bar = div().absolute().left(px(4.)).top(px(5.)).bottom(px(5.));
            bar.w(px(2.)).rounded_full().bg(roles.accent_text)
        });
        div()
            .id(id_of("tree-row", key))
            .relative()
            .when(is_held, left_behind)
            .role(Role::TreeItem)
            .aria_label(label)
            .aria_selected(is_open || is_marked)
            .when(has_ring, |line| line.aria_active_descendant())
            .test_support()
            .group("content-row")
            .w_full()
            .h(ROW)
            .px_2()
            // Between two rows the rings and colours stay apart.
            .py(px(1.))
            .on_hover(cx.listener(move |this, is_over: &bool, _, cx| {
                this.point_at(key, *is_over, cx);
            }))
            .on_open(
                cx.listener(move |this, click: &gpui_kit::ClickEvent, window, cx| {
                    this.focus.focus(window, cx);
                    let keys = click.modifiers();
                    if keys.shift {
                        return match keys.secondary(cx) {
                            true => this.mark(key, cx),
                            false => this.mark_to(key, cx),
                        };
                    }
                    this.unmark(cx);
                    // The second click of a double-click belongs to the first.
                    if click.click_count() == 1 {
                        this.open_row(key, How::of(click.modifiers(), cx), window, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, press: &MouseDownEvent, window, cx| {
                    this.open_menu(key, press.position, window, cx);
                }),
            )
            .when(node.is_some() && self.renaming.is_none(), |row| {
                row.on_drag(Held(key), move |held, at, _, cx| {
                    let key = held.0;
                    let name = this.update(cx, |this, cx| this.pick_up(key, cx));
                    TreeView::carry(at, name.unwrap_or_default(), cx)
                })
            })
            .when(matches!(key, Key::Overview | Key::Content(_)), |row| {
                let goal = roles.selected;
                row.drag_over::<ExternalPaths>(move |row, _, _, _| row.bg(goal))
                    .on_drop(cx.listener(move |this, files: &ExternalPaths, window, cx| {
                        this.import_below(key, files, window, cx);
                    }))
            })
            .child(line)
            .children(bar)
            .children(self.drop_line(key, cx))
            .into_any_element()
    }

    /// The name of the space, and what can be done with it.
    fn head(&self, space: &Space, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let name = SharedString::from(space.name.clone());
        let open = Button::new("open-space")
            .ghost()
            .small()
            .flex_1()
            .min_w_0()
            .justify_start()
            .accessibility_label(format!("{name}, space"))
            .when(name.len() >= LONG_NAME, |open| open.tooltip(name.clone()))
            .child(
                // Full width, or the button puts a short name in its middle.
                h_flex().w_full().child(
                    div()
                        .min_w_0()
                        .truncate()
                        .line_height(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name.clone()),
                ),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_row(Key::Overview, How::Here, window, cx);
            }));
        let is_starred = self.is_starred();
        let star = ui::star(
            "star-space".into(),
            "space",
            &name,
            is_starred == Some(true),
            cx,
        )
        // Until Jirst knows it, a click could do the opposite.
        .disabled(is_starred.is_none())
        .on_click(cx.listener(|this, _, _, cx| this.press_star(cx)));
        let (in_dialog, in_docs) = (cx.weak_entity(), self.docs.is_some());
        let (shell, about) = (
            self.shell.clone(),
            space::About {
                id: space.id,
                open: None,
                is_starred,
                url: space::address(&self.site, &space.key),
            },
        );
        let more = Button::new("space-menu")
            .ghost()
            .small()
            .icon(IconName::Ellipsis)
            .accessibility_label(format!("More actions for the space {name}"))
            .hint("More actions")
            .dropdown_menu(move |menu, _, _| {
                let in_dialog = in_dialog.clone();
                type Act = fn(&mut Shell, &mut Window, &mut Context<Shell>);
                let docs: [(&str, IconName, Act); 2] = [
                    (
                        "Choose another space",
                        IconName::BookOpen,
                        Shell::choose_other_docs,
                    ),
                    (
                        "Open in Confluence",
                        IconName::Repeat,
                        Shell::docs_to_confluence,
                    ),
                ];
                let menu =
                    docs.into_iter()
                        .filter(|_| in_docs)
                        .fold(menu, |menu, (name, icon, act)| {
                            let (item, shell) =
                                (PopupMenuItem::new(name).icon(icon), shell.clone());
                            menu.item(item.on_click(move |_, window, cx| {
                                with_shell(&shell, act, window, cx);
                            }))
                        });
                let add = PopupMenuItem::new("Add a shortcut").icon(IconName::Bookmark);
                let menu = menu.item(add.on_click(move |_, window, cx| {
                    let _ = in_dialog.update(cx, |this, cx| this.edit_shortcut(None, window, cx));
                }));
                space::menu(menu, &about, &shell)
            });
        let make = space.may_make(Kind::Page).then(|| {
            let below = Below {
                space: space.clone(),
                parent: None,
            };
            create::plus("create-in-space", below, self.shell.clone())
        });
        h_flex()
            .px_2()
            .gap_1()
            .child(open)
            .children(make)
            .child(star)
            .child(more)
    }

    /// The search and the orders.
    fn tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let search = Input::new(&self.search)
            .id("search-tree")
            .aria_label("Search by title")
            .small()
            .cleanable(true)
            .prefix(search_icon(cx));
        let (order, this) = (self.look.order, cx.weak_entity());
        let orders = Button::new("tree-order")
            .ghost()
            .small()
            .icon(icon_of(order))
            .accessibility_label(format!("Order: {}", order.name()))
            .hint(format!("Order: {}", order.name()))
            .dropdown_menu(move |menu, _, _| {
                Order::ALL.into_iter().fold(menu, |menu, it| {
                    let this = this.clone();
                    let item = PopupMenuItem::new(it.name()).checked(it == order);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| this.set_order(it, cx));
                    }))
                })
            });
        h_flex()
            .px_2()
            .gap_1()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                        cx.stop_propagation();
                        // To the first that was found, and not what is above it.
                        let hit = this.rows.iter().position(|it| !it.is_on_the_way);
                        this.focus.focus(window, cx);
                        this.go_to(hit.unwrap_or(0), cx);
                    }))
                    .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                        cx.stop_propagation();
                        match this.search.read(cx).value().is_empty() {
                            true => this.focus.focus(window, cx),
                            false => this.stop_searching(window, cx),
                        }
                    }))
                    .child(search),
            )
            .child(orders)
    }

    /// Why there are no rows, or nothing between them.
    fn note(&self) -> Option<SharedString> {
        if let Some(wrong) = &self.wrong {
            return Some(wrong.clone());
        }
        let has_content = |row: &Row| !matches!(row.key, Key::Overview | Key::Blog);
        if self.rows.iter().any(has_content) {
            return None;
        }
        Some(match (self.filter.is_some(), self.look.order) {
            (true, _) if !self.is_copied => {
                "Nothing found so far. Jirst is still copying Confluence.".into()
            }
            (true, _) => "No title in this space has these words.".into(),
            (false, _) if !self.is_copied => "Jirst is still copying Confluence.".into(),
            (false, Order::Visits) => "What you open in this space shows up here.".into(),
            _ => "There are no other pages in this space that you can see.".into(),
        })
    }

    /// For a screen reader: what went wrong, and what a search found.
    pub fn heard(&self) -> SharedString {
        if let Some(trouble) = self.trouble_text() {
            return trouble;
        }
        if let Some(wrong) = &self.wrong {
            return wrong.clone();
        }
        if self.filter.is_none() {
            return SharedString::default();
        }
        let hits = self
            .rows
            .iter()
            .filter(|it| matches!(it.key, Key::Content(_)) && !it.is_on_the_way);
        match hits.count() {
            0 => self.note().unwrap_or_default(),
            count if self.is_copied => format!("{} found", thousands(count as u64)).into(),
            count => format!("{} found so far", thousands(count as u64)).into(),
        }
    }

    fn trouble_text(&self) -> Option<SharedString> {
        let why = self.trouble.as_ref()?;
        Some(format!("Jirst can't read this space: {why}").into())
    }
}

/// How far a row is to the right. A narrow list keeps room for the title.
pub(super) fn indent(level: usize, width: Pixels) -> Pixels {
    let most = STEP * DEEPEST as f32;
    let room = match width > px(0.) {
        true => (width - BESIDE).max(STEP * 2.),
        // Before the first frame.
        false => most,
    };
    (STEP * level as f32).min(room).min(most)
}

pub(super) fn place(rows: &[Row], key: Key) -> Option<usize> {
    rows.iter().position(|it| it.key == key)
}

fn id_of(what: &str, key: Key) -> SharedString {
    match key {
        Key::Overview => format!("{what}-overview"),
        Key::Blog => format!("{what}-blog"),
        Key::Other => format!("{what}-other"),
        Key::Archived => format!("{what}-archived"),
        Key::Content(id) => format!("{what}-{id}"),
    }
    .into()
}

impl Render for TreeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            // Or the next thing that someone drags dims it again.
            self.shortcuts.moving = None;
        }
        self.aim(window, cx);
        let roles = cx.roles();
        let said = |text: SharedString| {
            div()
                .id("tree-note")
                .role(Role::Note)
                .aria_label(text.clone())
                .test_support()
                .px_4()
                .py_2()
                .text_sm()
                .text_color(roles.text_muted)
                .child(text)
        };
        let all = v_flex()
            .size_full()
            .pt_2()
            .gap_1()
            .border_t_1()
            .border_color(roles.line)
            .track_focus(&self.whole);
        let heard = LiveRegion::new("tree-heard", self.heard());
        let heard = div().absolute().size_0().overflow_hidden().child(heard);
        let all = all.relative().child(heard);
        let trouble = self.trouble_text().map(|text| {
            let again = Button::new("read-tree-again")
                .small()
                .label("Try again")
                .on_click(cx.listener(|this, _, _, cx| this.follow(this.shown, cx)));
            v_flex()
                .child(said(text))
                .child(h_flex().px_4().pb_2().child(again))
        });
        let Some(space) = self.space.clone() else {
            let text = "Your spaces show up here when Jirst has copied them.";
            let said = match trouble {
                Some(trouble) => trouble.into_any_element(),
                None => said(text.into()).into_any_element(),
            };
            return all.child(said).into_any_element();
        };
        let list = v_virtual_list(
            cx.entity(),
            "tree-rows",
            self.sizes.clone(),
            |this, range: Range<usize>, window, cx| {
                let has_keyboard =
                    this.focus.is_focused(window) && window.last_input_was_keyboard();
                let range = range.start..range.end.min(this.rows.len());
                range
                    .map(|at| this.row(at, has_keyboard, cx))
                    .collect::<Vec<_>>()
            },
        );
        let list = div()
            .id("content-tree")
            .role(Role::Tree)
            .aria_label(format!("Content of {}", space.name))
            .key_context(&*match self.marked.is_empty() {
                true => format!("{LIST} {CONTENT_TREE}"),
                false => format!("{LIST} {CONTENT_TREE} {SELECTED}"),
            })
            .test_support()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|this, _: &RenameRow, window, cx| this.rename_row(window, cx)))
            .on_key_up(cx.listener(|this, _: &KeyUpEvent, _, _| this.holds_delete = false))
            .on_action(cx.listener(|this, _: &DeleteRow, window, cx| this.delete_row(window, cx)))
            .on_action(cx.listener(|this, _: &MoveRowUp, window, cx| {
                this.step(Step::Up, window, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveRowDown, window, cx| {
                this.step(Step::Down, window, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveRowIn, window, cx| {
                this.step(Step::In, window, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveRowOut, window, cx| {
                this.step(Step::Out, window, cx);
            }))
            .on_drag_move(cx.listener(|_, _: &DragMoveEvent<Held>, _, cx| cx.notify()))
            .on_drop(cx.listener(|this, _: &Held, window, cx| this.drop_here(window, cx)))
            .on_drag_move(|drag: &DragMoveEvent<ExternalPaths>, window, cx| {
                new_files::follow(drag, window, cx);
            })
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| {
                this.import_below(Key::Overview, files, window, cx);
            }))
            .on_scroll(cx.listener(|this, _, _, cx| {
                this.hide_card();
                cx.notify();
            }))
            .flex_1()
            .min_h_0()
            .child(list.size_full().track_scroll(&self.scroll))
            .vertical_scrollbar(&self.scroll);
        let card = self.card.as_ref().map(|card| {
            let over = cx.listener(|this: &mut Self, is_over: &bool, _, cx| {
                this.is_on_card = *is_over;
                if !is_over {
                    this.close_card_soon(cx);
                }
            });
            let id = card.about.id();
            let edit = self.tree.node(id).filter(|it| has_text(it.kind)).map(|_| {
                Button::new("card-edit")
                    .xsmall()
                    .icon(IconName::Pencil)
                    .label("Edit")
                    .on_click(cx.listener(move |this, _, window, cx| this.edit(id, window, cx)))
            });
            let star = card.about.is_starred().map(|is_starred| {
                let kind = self.tree.node(id).map(|it| look_of(it.kind, it.live).1);
                let kind = kind.unwrap_or("Page").to_lowercase();
                let star = ui::star(
                    "card-star".into(),
                    &kind,
                    card.about.title(),
                    is_starred,
                    cx,
                );
                star.xsmall()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.in_shell(window, cx, move |shell, _, cx| {
                            shell.press_content_star(id, cx);
                        });
                    }))
            });
            let buttons = edit.into_iter().chain(star).collect();
            let place = anchored()
                .position(card.at)
                .snap_to_window_with_margin(px(8.))
                .child(
                    div()
                        .id("content-card-area")
                        // Here and not on the card, or the card keeps the pointer from this.
                        .occlude()
                        .on_hover(over)
                        .child(hover::card(&card.about, buttons, cx)),
                );
            deferred(place).with_priority(POPUP_PRIORITY)
        });
        let note = self.note().filter(|_| trouble.is_none());
        // At the bottom, so no row moves when it goes.
        let is_partial = !self.is_copied && note.is_none() && trouble.is_none();
        let partial = is_partial.then(|| said("Still copying. More can come.".into()));
        let busy: Vec<_> = self.busy.iter().cloned().map(&said).collect();
        let busy = (!busy.is_empty()).then(|| div().id("long-tasks").test_support().children(busy));
        all.child(self.head(&space, cx))
            .children(self.shortcut_section(window, cx))
            .child(self.tools(cx))
            .children(note.map(&said))
            .child(list)
            .children(trouble)
            .children(partial)
            .children(busy)
            .children(card)
            .into_any_element()
    }
}

/// The other orders, and the search.
pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    const ORDERS: [fn(&mut Shell, &mut Window, &mut Context<Shell>); 4] = [
        |shell, window, cx| shell.order_tree(Order::Tree, window, cx),
        |shell, window, cx| shell.order_tree(Order::Visits, window, cx),
        |shell, window, cx| shell.order_tree(Order::Changed, window, cx),
        |shell, window, cx| shell.order_tree(Order::Title, window, cx),
    ];
    let tree = shell.wiki.tree.as_ref().map(|it| it.read(cx));
    let tree = tree.filter(|it| shell.has_tree_here() && it.space.is_some());
    let Some(tree) = tree else { return Vec::new() };
    let orders = Order::ALL.into_iter().zip(ORDERS);
    let orders = orders.filter(|(order, _)| *order != tree.order());
    let orders = orders.map(|(order, run)| Command {
        name: format!("Order content by: {}", order.name()).into(),
        icon: icon_of(order),
        keys: None,
        run,
    });
    let search = Command {
        name: "Search by title in this space".into(),
        icon: IconName::Search,
        keys: None,
        run: |shell, window, cx| {
            shell.with_tree(window, cx, |tree, window, cx| tree.search(window, cx));
        },
    };
    let star = tree.is_starred().map(|is_starred| Command {
        name: match is_starred {
            true => "Remove star from this space".into(),
            false => "Star this space".into(),
        },
        icon: IconName::Star,
        keys: None,
        run: |shell, window, cx| shell.with_tree(window, cx, |tree, _, cx| tree.press_star(cx)),
    });
    [search].into_iter().chain(star).chain(orders).collect()
}

fn icon_of(order: Order) -> IconName {
    match order {
        Order::Tree => IconName::ListTree,
        Order::Visits => IconName::Clock,
        Order::Changed => IconName::Pencil,
        Order::Title => IconName::ArrowDownWideNarrow,
    }
}

impl Shell {
    fn order_tree(&mut self, order: Order, window: &mut Window, cx: &mut Context<Self>) {
        self.with_tree(window, cx, move |tree, _, cx| tree.set_order(order, cx));
    }

    /// Shows the sidebar when it is hidden, and does something with the tree in it.
    pub(super) fn with_tree(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut TreeView, &mut Window, &mut Context<TreeView>) + 'static,
    ) {
        if self.open_docs().is_some() {
            self.show_docs_tree(window, cx);
        } else if !self.shows_sidebar() {
            self.toggle_sidebar(window, cx);
        }
        let Some(tree) = self.wiki.tree.clone() else {
            return;
        };
        // After the palette gave the keyboard back.
        window.defer(cx, move |window, cx| {
            tree.update(cx, |tree, cx| act(tree, window, cx));
        });
    }

    /// Has the tree show the space and the row of the open screen.
    pub(crate) fn follow_in_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let docs = self.follow_docs(cx);
        if docs.is_none() && self.screens.side() != Side::Confluence {
            return;
        }
        let tree = match &self.wiki.tree {
            Some(tree) => tree.clone(),
            None => {
                let tree = TreeView::new(self, window, cx);
                self.wiki.tree.insert(tree).clone()
            }
        };
        let shown = match docs {
            Some((_, Some(id))) => Shown::Content(id),
            Some((space, None)) => Shown::Space(space),
            None => Shown::of(self.screens.wiki()),
        };
        tree.update(cx, |tree, cx| {
            tree.be_in_docs(docs.map(|it| it.0), cx);
            tree.follow(shown, cx);
        });
    }

    /// The copy has another star, so sync sends it, and the screens show it.
    fn space_is_starred(&mut self, cx: &mut Context<Self>) {
        self.send_wiki_edits(cx);
        self.on_wiki(WikiEvent::Spaces, cx);
    }

    /// What moved in it comes sooner than in the others.
    fn watch_space(&self, space: u64) {
        if let Some(sync) = self.sync.as_ref().and_then(|it| it.wiki()) {
            sync.look(WikiCommand::Watch(space));
        }
    }

    pub(crate) fn tell_tree(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        if let Some(tree) = &self.wiki.tree {
            tree.update(cx, |tree, cx| tree.hear(event, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_for_the_title() {
        assert_eq!(indent(2, px(480.)), px(24.));
        assert_eq!(indent(30, px(480.)), px(96.));
        for width in [180., 260.] {
            assert!(px(width) - indent(30, px(width)) >= px(150.));
        }
        assert_eq!(indent(1, px(180.)), px(12.), "levels still differ");
    }
}
