//! The main window: sidebar, board area and status bar.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use async_channel::Receiver;
use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FontWeight, IntoElement, Pixels,
    Render, SharedString, Subscription, Task, Window,
    component::{
        Icon, IconName, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        resizable::{h_resizable, resizable_panel},
        scroll::ScrollableElement,
        status_bar::StatusBar,
        tooltip::Tooltip,
        v_flex, v_virtual_list,
    },
    div,
    prelude::*,
    px, size,
};
use jirst_core::{
    model::{RefKind, Reference},
    session::Session,
    store::{Store, StoreError},
    sync::{Command, SyncEvent, SyncHandle, chosen_spaces},
};

use crate::{
    board::{BoardArea, BoardEvent, board_url},
    theme::ActiveRoles,
    ui::{LONG_NAME, chosen, person, section},
};

// Settings the app keeps in the local copy, as JSON lists of board ids.
const STARRED: &str = "app.starred_boards";
/// Newest first. The first one is the open board.
const RECENT: &str = "app.recent_boards";
const RECENT_COUNT: usize = 5;

/// What the main window asks the app to do.
pub enum ShellEvent {
    SignOut,
    SignInAgain,
    ChooseSpaces,
}

/// The local copy, shared by the parts of the main window.
#[derive(Clone)]
pub struct LocalCopy {
    /// Empty once it is closed.
    pub store: Rc<RefCell<Option<Store>>>,
    reader: Reader,
}

/// Lets a background thread read the local copy. Holds whether it is closed.
#[derive(Clone, Default)]
pub struct Reader(Arc<Mutex<bool>>);

impl LocalCopy {
    fn new(store: Store) -> LocalCopy {
        LocalCopy {
            store: Rc::new(RefCell::new(Some(store))),
            reader: Reader::default(),
        }
    }

    pub fn reader(&self) -> Reader {
        self.reader.clone()
    }

    /// Windows can't delete a file that is still open, so this waits for a reader. That only
    /// happens right after the start.
    fn close(&self) {
        *self.reader.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.store.borrow_mut().take();
    }
}

impl Reader {
    /// Gives `None` when the local copy is closed. `read` must close what it opened.
    pub fn read<R>(&self, read: impl FnOnce() -> R) -> Option<R> {
        let is_closed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        (!*is_closed).then(read)
    }
}

pub(crate) struct Board {
    id: String,
    pub(crate) name: SharedString,
    space_id: Option<String>,
    /// Boards of other spaces open in the browser.
    is_software: bool,
}

/// One line of the sidebar.
#[derive(Clone)]
pub(crate) enum Row {
    Section(&'static str),
    Space(SharedString),
    Board {
        /// Keeps ids apart when a board is listed twice.
        section: &'static str,
        /// Its place in `Shell::boards`.
        index: usize,
    },
}

impl Row {
    /// Headings are taller. The extra room is above them, so they belong to what follows.
    fn height(&self) -> Pixels {
        match self {
            Row::Section(_) => px(40.),
            Row::Space(_) => px(38.),
            Row::Board { .. } => px(28.),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Status {
    Starting,
    Copying {
        done: u64,
        total: u64,
    },
    /// After an update of Jirst.
    PreparingSearch,
    /// Someone asked for it, and there is no answer yet.
    Syncing,
    Synced {
        at: DateTime<Utc>,
    },
    Offline,
    Waiting {
        until: DateTime<Utc>,
    },
    SignInNeeded,
    Failed {
        reason: String,
    },
}

impl Status {
    fn text(&self, now: DateTime<Utc>) -> String {
        match self {
            Status::Starting => "Connecting to Jira".into(),
            Status::Copying { done, total } => {
                let (done, total) = (thousands(*done), thousands(*total));
                format!("Copying {done} of {total} work items")
            }
            Status::PreparingSearch => "Preparing search".into(),
            Status::Syncing => "Syncing…".into(),
            Status::Synced { at } => format!("Synced {}", ago(*at, now)),
            Status::Offline => "Offline. Showing what's stored.".into(),
            Status::Waiting { until } => {
                let seconds = (*until - now).as_seconds_f32().ceil().max(0.0);
                format!("Jira asked us to wait {seconds} s")
            }
            Status::SignInNeeded => "Sign in again to keep syncing".into(),
            Status::Failed { reason } => format!("Sync failed: {reason}"),
        }
    }
}

/// Such as "just now" or "4 min ago".
pub fn ago(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    match (now - at).num_minutes() {
        ..1 => "just now".into(),
        minutes @ 1..60 => format!("{minutes} min ago"),
        minutes => match minutes / 60 {
            hours @ ..24 => format!("{hours} h ago"),
            24..48 => "1 day ago".into(),
            hours => format!("{} days ago", hours / 24),
        },
    }
}

/// `1200` as `1,200`.
pub fn thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

pub struct Shell {
    session: Session,
    copy: LocalCopy,
    board_area: Entity<BoardArea>,
    sync: Option<SyncHandle>,
    spaces: Vec<Reference>,
    pub(crate) boards: Vec<Board>,
    starred: Vec<String>,
    /// As stored: newest first.
    recent: Vec<String>,
    /// The same boards in the order on screen. Opening one of them again doesn't move it.
    shown_recent: Vec<String>,
    current: Option<String>,
    rows: Vec<Row>,
    /// Ids of the spaces the local copy is limited to, if it is.
    chosen_spaces: Option<Vec<String>>,
    status: Status,
    /// What the status bar shows now, to redraw only when it changes.
    status_text: String,
    scroll: VirtualListScrollHandle,
    _tasks: [Task<()>; 2],
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<ShellEvent> for Shell {}

impl Shell {
    pub fn new(
        session: Session,
        store: Store,
        sync: Option<SyncHandle>,
        events: Receiver<SyncEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Shell {
        let listening = cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this.update(cx, |this, cx| this.on_sync(event, cx)).is_err() {
                    return;
                }
            }
        });
        let ticking = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |this, cx| this.refresh_status(cx)).is_err() {
                    return;
                }
            }
        });
        let focus = cx.observe_window_activation(window, |this, window, _| {
            if let Some(sync) = &this.sync {
                sync.send(Command::Focused(window.is_window_active()));
            }
        });
        let (starred, recent) = (ids(&store, STARRED), ids(&store, RECENT));
        let copy = LocalCopy::new(store);
        let board_area = cx.new(|cx| BoardArea::new(&session, copy.clone(), window, cx));
        let watching = cx.subscribe(&board_area, |this, _, event, _| match event {
            BoardEvent::Watch(board) => {
                if let Some(sync) = &this.sync {
                    sync.open_board(board.clone());
                }
            }
            // For the work item panel.
            BoardEvent::Selected(_) => {}
        });
        // Closing the window drops everything in it, with what someone was still typing.
        let quitting = cx.on_release(|shell, cx| shell.save_queries(cx));
        let mut shell = Shell {
            session,
            starred,
            shown_recent: recent.clone(),
            recent,
            copy,
            board_area,
            sync,
            spaces: Vec::new(),
            boards: Vec::new(),
            current: None,
            rows: Vec::new(),
            chosen_spaces: None,
            status: Status::Starting,
            status_text: Status::Starting.text(Utc::now()),
            scroll: VirtualListScrollHandle::new(),
            _tasks: [listening, ticking],
            _subscriptions: [focus, watching, quitting],
        };
        shell.load();
        let last = shell.recent.first();
        shell.current = last.filter(|id| shell.board(id).is_some()).cloned();
        shell.show_board(cx);
        shell
    }

    /// Closes the local copy and gives back sync, so the caller can wait until it stops.
    pub fn close(&mut self, cx: &mut App) -> Option<SyncHandle> {
        self.save_queries(cx);
        self.copy.close();
        let sync = self.sync.take();
        if let Some(sync) = &sync {
            sync.send(Command::Stop);
        }
        sync
    }

    fn save_queries(&self, cx: &mut App) {
        self.board_area
            .update(cx, |board_area, cx| board_area.save_queries(cx));
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn spaces(&self) -> &[Reference] {
        &self.spaces
    }

    #[cfg(test)]
    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }

    #[cfg(test)]
    pub fn board_area(&self) -> &Entity<BoardArea> {
        &self.board_area
    }

    /// Has the board area show the current board.
    fn show_board(&self, cx: &mut Context<Self>) {
        self.board_area.update(cx, |area, cx| match &self.current {
            Some(id) => area.open(id, cx),
            None => area.close(cx),
        });
    }

    pub fn current_board(&self) -> Option<&str> {
        self.current.as_deref()
    }

    #[cfg(test)]
    pub fn chosen_spaces(&self) -> Option<&[String]> {
        self.chosen_spaces.as_deref()
    }

    /// Opens a board here, or in the browser when Jirst can't show it.
    pub fn open_board(&mut self, board_id: &str, cx: &mut Context<Self>) {
        let Some(board) = self.board(board_id) else {
            return;
        };
        if !board.is_software {
            cx.open_url(&board_url(&self.session.credentials.site, board_id));
            return;
        }
        self.recent.retain(|id| id != board_id);
        self.recent.insert(0, board_id.into());
        self.recent.truncate(RECENT_COUNT);
        if !self.shown_recent.iter().any(|id| id == board_id) {
            self.shown_recent.insert(0, board_id.into());
            self.shown_recent.retain(|id| self.recent.contains(id));
        }
        self.current = Some(board_id.into());
        self.show_board(cx);
        self.save(RECENT, cx);
    }

    fn star(&mut self, board_id: &str, cx: &mut Context<Self>) {
        match self.starred.iter().position(|id| id == board_id) {
            Some(index) => drop(self.starred.remove(index)),
            None => self.starred.push(board_id.into()),
        }
        self.save(STARRED, cx);
    }

    /// Does something that can add or remove rows, and keeps the clicked row in its place.
    /// Otherwise the next click lands on another board.
    fn keep_in_place(&mut self, section: &str, board_id: &str, act: impl FnOnce(&mut Self)) {
        let top = |shell: &Self| {
            let index = shell.rows.iter().position(|row| match row {
                Row::Board { section: at, index } => {
                    *at == section && shell.boards[*index].id == board_id
                }
                _ => false,
            })?;
            Some(shell.rows[..index].iter().map(Row::height).sum::<Pixels>())
        };
        let before = top(self);
        act(self);
        if let (Some(before), Some(after)) = (before, top(self)) {
            let mut offset = self.scroll.offset();
            offset.y -= after - before;
            self.scroll.set_offset(offset);
        }
    }

    /// In these states sync ignores the question.
    fn can_sync(&self) -> bool {
        !matches!(self.status, Status::Waiting { .. } | Status::SignInNeeded)
    }

    fn sync_now(&mut self, cx: &mut Context<Self>) {
        if !self.can_sync() {
            return;
        }
        if let Some(sync) = &self.sync {
            sync.send(Command::Now);
        }
        self.status = Status::Syncing;
        self.refresh_status(cx);
    }

    fn save(&mut self, setting: &str, cx: &mut Context<Self>) {
        let ids = if setting == STARRED {
            &self.starred
        } else {
            &self.recent
        };
        let ids = serde_json::json!(ids).to_string();
        let saved = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.set_setting(setting, &ids),
            None => Ok(()),
        };
        if let Err(error) = saved {
            self.status = Status::Failed {
                reason: error.to_string(),
            };
        }
        self.rows = self.make_rows();
        cx.notify();
    }

    fn board(&self, id: &str) -> Option<&Board> {
        self.boards.iter().find(|board| board.id == id)
    }

    /// Reads spaces and boards from the local copy.
    fn load(&mut self) {
        if let Err(error) = self.try_load() {
            self.status = Status::Failed {
                reason: error.to_string(),
            };
        }
    }

    fn try_load(&mut self) -> Result<(), StoreError> {
        let copy = self.copy.clone();
        let store = copy.store.borrow();
        let Some(store) = store.as_ref() else {
            return Ok(());
        };
        self.chosen_spaces = chosen_spaces(store)?;
        self.spaces = store.references(RefKind::Space)?;
        let boards = store.references(RefKind::Board)?;
        let types: HashMap<&str, &str> = self
            .spaces
            .iter()
            .filter_map(|space| Some((&*space.id, space.json["projectTypeKey"].as_str()?)))
            .collect();
        self.boards = boards
            .into_iter()
            .map(|board| {
                let location = &board.json["location"];
                let space_id = location["projectId"].as_u64().map(|id| id.to_string());
                let space_type = location["projectTypeKey"].as_str().or_else(|| {
                    let space_id = space_id.as_deref()?;
                    types.get(space_id).copied()
                });
                Board {
                    // Boards outside a space are always software boards.
                    is_software: space_type.is_none_or(|kind| kind == "software"),
                    id: board.id,
                    name: board.name.into(),
                    space_id,
                }
            })
            .collect();
        if self
            .current
            .as_deref()
            .is_some_and(|id| self.board(id).is_none())
        {
            self.current = None;
        }
        self.rows = self.make_rows();
        Ok(())
    }

    fn make_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let places: HashMap<&str, usize> = self
            .boards
            .iter()
            .enumerate()
            .map(|(index, board)| (&*board.id, index))
            .collect();
        for (title, section, ids) in [
            ("Starred", "starred", &self.starred),
            ("Recent", "recent", &self.shown_recent),
        ] {
            let mut boards: Vec<usize> = ids
                .iter()
                .filter_map(|id| places.get(&**id).copied())
                .collect();
            if section == "starred" {
                boards.sort();
            }
            if !boards.is_empty() {
                rows.push(Row::Section(title));
                rows.extend(
                    boards
                        .into_iter()
                        .map(|index| Row::Board { section, index }),
                );
            }
        }

        let mut per_space: HashMap<Option<&str>, Vec<Row>> = HashMap::new();
        let known: HashSet<&str> = self.spaces.iter().map(|space| &*space.id).collect();
        for (index, board) in self.boards.iter().enumerate() {
            let space = board.space_id.as_deref().filter(|id| known.contains(id));
            let row = Row::Board {
                section: "spaces",
                index,
            };
            per_space.entry(space).or_default().push(row);
        }
        rows.push(Row::Section("Spaces"));
        // The others hold no work items here, so their boards would be empty.
        let copied = |space: &&Reference| match &self.chosen_spaces {
            Some(chosen) => chosen.contains(&space.id),
            None => true,
        };
        for space in self.spaces.iter().filter(copied) {
            rows.push(Row::Space(space.name.clone().into()));
            rows.extend(per_space.remove(&Some(&*space.id)).unwrap_or_default());
        }
        if let Some(others) = per_space.remove(&None) {
            rows.push(Row::Space("Other boards".into()));
            rows.extend(others);
        }
        rows
    }

    fn on_sync(&mut self, event: SyncEvent, cx: &mut Context<Self>) {
        self.board_area
            .update(cx, |area, cx| area.on_sync(&event, cx));
        self.status = match event {
            SyncEvent::ReferencesChanged => {
                self.load();
                self.show_board(cx);
                cx.notify();
                return self.refresh_status(cx);
            }
            // Only the board area shows these.
            SyncEvent::WorkItemsChanged { .. }
            | SyncEvent::BoardChanged { .. }
            | SyncEvent::BoardFailed { .. } => return,
            SyncEvent::ChooseSpaces => return cx.emit(ShellEvent::ChooseSpaces),
            SyncEvent::Progress { done, total } => Status::Copying { done, total },
            SyncEvent::PreparingSearch => Status::PreparingSearch,
            // Sync does it before it connects.
            SyncEvent::SearchReady => Status::Starting,
            SyncEvent::Synced { at } => Status::Synced { at },
            SyncEvent::Waiting { until } => Status::Waiting { until },
            SyncEvent::Offline => Status::Offline,
            SyncEvent::SignInNeeded => Status::SignInNeeded,
            SyncEvent::Failed { reason } => Status::Failed { reason },
        };
        self.refresh_status(cx);
    }

    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        let text = self.status.text(Utc::now());
        if text != self.status_text {
            self.status_text = text;
            cx.notify();
        }
    }

    fn row(&self, row: Row, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let line = h_flex().w_full().h(row.height()).px_2();
        match row {
            Row::Section(name) => line
                .items_end()
                .pb_1()
                .px_4()
                .child(section(name, cx))
                .into_any_element(),
            Row::Space(name) => line
                .items_end()
                .pb_0p5()
                .px_4()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .id(name.clone())
                .when(name.len() >= LONG_NAME, |line| {
                    let name = name.clone();
                    line.tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                })
                .child(div().truncate().child(name))
                .into_any_element(),
            Row::Board { section, index } => {
                let board = &self.boards[index];
                let id = &board.id;
                let starred = self.starred.contains(id);
                let (to_open, to_star) = (id.clone(), id.clone());
                let row_id = SharedString::from(format!("row-{section}-{id}"));
                let is_open = self.current_board() == Some(id);
                let open = Button::new(SharedString::from(format!("board-{section}-{id}")))
                    .ghost()
                    .small()
                    .flex_1()
                    .min_w_0()
                    .justify_start()
                    .accessibility_label(board.name.clone())
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .line_height(px(20.))
                                    .child(board.name.clone()),
                            )
                            .when(!board.is_software, |name| {
                                name.child(Icon::new(IconName::ExternalLink).xsmall())
                            }),
                    )
                    .map(|open| match board.is_software {
                        true if board.name.len() < LONG_NAME => open,
                        true => open.tooltip(board.name.clone()),
                        false => open.tooltip(format!("{}, opens in the browser", board.name)),
                    })
                    .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                        // The second click of a double-click belongs to the first.
                        if click.click_count() == 1 {
                            this.keep_in_place(section, &to_open, |this| {
                                this.open_board(&to_open, cx)
                            });
                        }
                    }));
                let label = if starred {
                    "Remove star"
                } else {
                    "Star this board"
                };
                let icon = if starred {
                    Icon::new(IconName::StarFill).text_color(roles.star)
                } else {
                    Icon::new(IconName::Star).text_color(roles.line_input)
                };
                let star = Button::new(SharedString::from(format!("star-{section}-{id}")))
                    .ghost()
                    .small()
                    .icon(icon)
                    .tooltip(label)
                    .accessibility_label(format!("{label}: {}", board.name))
                    .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                        if click.click_count() == 1 {
                            this.keep_in_place(section, &to_star, |this| this.star(&to_star, cx));
                        }
                    }));
                line.id(row_id)
                    .when(section == "spaces", |line| line.pl_4())
                    .gap_1()
                    .child(chosen(open, is_open, cx))
                    .child(star)
                    .into_any_element()
            }
        }
    }

    fn sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let roles = cx.roles();
        let (this, that) = (cx.weak_entity(), cx.weak_entity());
        let name = SharedString::from(self.session.account.display_name.clone());
        let can_sync = self.can_sync();
        let account = Button::new("account")
            .ghost()
            .w_full()
            .px_2()
            .accessibility_label(name.clone())
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(person(Some(name.clone()), cx))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .line_height(px(20.))
                            .child(name.clone()),
                    )
                    .child(Icon::new(IconName::ChevronDown).xsmall().flex_shrink_0()),
            )
            .when(name.len() >= LONG_NAME, |account| account.tooltip(name))
            .dropdown_menu(move |menu, _, _| {
                let (this, that) = (this.clone(), that.clone());
                let sync_now = PopupMenuItem::new("Sync now").disabled(!can_sync);
                menu.item(sync_now.on_click(move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| this.sync_now(cx));
                }))
                .separator()
                .item(PopupMenuItem::new("Sign out").on_click(move |_, _, cx| {
                    let _ = that.update(cx, |_, cx| cx.emit(ShellEvent::SignOut));
                }))
            });
        let sizes = self.rows.iter().map(|row| size(px(0.), row.height()));
        let list = v_virtual_list(
            cx.entity(),
            "sidebar",
            Rc::new(sizes.collect()),
            |this, range: Range<usize>, _, cx| {
                let rows = this.rows[range].to_vec();
                rows.into_iter()
                    .map(|row| this.row(row, cx))
                    .collect::<Vec<_>>()
            },
        );
        v_flex()
            .size_full()
            .bg(roles.chrome)
            // Not a flex box: in one, the menu button would grow with a long name.
            .child(div().py_2().px_2().child(account))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(list.size_full().track_scroll(&self.scroll))
                    .vertical_scrollbar(&self.scroll),
            )
    }

    fn main_area(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let roles = cx.roles();
        let board = self.current_board().and_then(|id| self.board(id));
        let area = v_flex().size_full().bg(roles.page);
        match board {
            Some(board) => area
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .h(px(48.))
                        .px_4()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child({
                            let name = board.name.clone();
                            div()
                                .id("board-title")
                                .truncate()
                                .child(name.clone())
                                .tooltip(move |window, cx| {
                                    Tooltip::new(name.clone()).build(window, cx)
                                })
                        }),
                )
                .child(div().flex_1().min_h_0().child(self.board_area.clone())),
            None => {
                let (title, text) = self.nothing_open();
                let header = EmptyHeader::new()
                    .title(EmptyTitle::new().child(title))
                    .description(EmptyDescription::new().child(text));
                area.child(Empty::new().header(header))
            }
        }
    }

    /// Title and text for when no board is open.
    fn nothing_open(&self) -> (&'static str, &'static str) {
        if !self.boards.is_empty() {
            return (
                "No board open",
                "Choose one on the left. Jirst opens it again next time.",
            );
        }
        match self.status {
            Status::Starting
            | Status::Copying { .. }
            | Status::PreparingSearch
            | Status::Syncing => (
                "Getting your boards from Jira",
                "They show up on the left in a moment.",
            ),
            Status::Synced { .. } => (
                "No boards on this site",
                "Boards that you can see in Jira show up here by themselves.",
            ),
            _ => (
                "No boards yet",
                "They show up here as soon as Jirst can sync.",
            ),
        }
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let again = Button::new("sign-in-again")
            .link()
            .xsmall()
            .label(self.status_text.clone())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ShellEvent::SignInAgain)));
        let retry = Button::new("sync-again")
            .link()
            .xsmall()
            .label("Try again")
            .on_click(cx.listener(|this, _, _, cx| this.sync_now(cx)));
        let limited = self.chosen_spaces.as_ref().map(|ids| match ids.len() {
            1 => "Only 1 space is copied".to_string(),
            count => format!("Only {count} spaces are copied"),
        });
        let problem = !matches!(
            self.status,
            Status::Starting
                | Status::Copying { .. }
                | Status::PreparingSearch
                | Status::Syncing
                | Status::Synced { .. }
        );
        let warning = Icon::new(IconName::TriangleAlert)
            .xsmall()
            .text_color(cx.roles().warning);
        StatusBar::new()
            .px_4()
            .when(problem, |bar| bar.left(warning))
            .map(|bar| match self.status {
                Status::SignInNeeded => bar.left(again),
                Status::Offline | Status::Failed { .. } => {
                    bar.left(div().child(self.status_text.clone())).left(retry)
                }
                _ => bar.left(div().child(self.status_text.clone())),
            })
            .when_some(limited, |bar, limited| bar.right(div().child(limited)))
    }
}

/// Stars and recent boards are a convenience, so a damaged list counts as empty.
fn ids(store: &Store, setting: &str) -> Vec<String> {
    let ids = store.setting(setting).ok().flatten();
    ids.and_then(|ids| serde_json::from_str(&ids).ok())
        .unwrap_or_default()
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.boards.is_empty() {
            window.on_next_frame(|_, _| crate::print_start_time());
        }
        let sidebar = resizable_panel()
            .size(px(260.))
            .size_range(px(180.)..px(480.));
        let panels = h_resizable("shell")
            .child(sidebar.child(self.sidebar(cx)))
            .child(resizable_panel().child(self.main_area(cx)));
        v_flex()
            .size_full()
            .child(div().flex_1().min_h_0().child(panels))
            .child(self.status_bar(cx))
    }
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Duration, Utc};
    use gpui_kit::{Entity, TestAppContext, test::TestWindowExt};
    use jirst_core::{model::Reference, sync::SyncEvent};

    use super::*;
    use crate::testing::{TestApp, board, space};

    fn site() -> Vec<Reference> {
        vec![
            space("1", "AB", "Alpha"),
            space("2", "CD", "Beta"),
            board("10", "Alpha board", Some(1), "software"),
            board("11", "Bugs", Some(1), "software"),
            board("20", "Beta board", Some(2), "software"),
            board("30", "Someone's board", None, ""),
            board("40", "Marketing", Some(2), "business"),
        ]
    }

    /// The sidebar as text: sections and spaces, with their boards indented.
    fn sidebar(app: &mut TestApp) -> Vec<String> {
        let shell = app.shell();
        app.cx.read(|cx| {
            let rows = shell.read(cx).rows().iter().map(|row| match row {
                Row::Section(name) => name.to_uppercase(),
                Row::Space(name) => name.to_string(),
                Row::Board { index, .. } => format!("  {}", shell.read(cx).boards[*index].name),
            });
            rows.collect()
        })
    }

    fn current(app: &mut TestApp) -> Option<String> {
        let shell = app.shell();
        app.cx
            .read(|cx| shell.read(cx).current_board().map(String::from))
    }

    fn open(app: &mut TestApp, ids: &[&str]) {
        let shell: Entity<Shell> = app.shell();
        for id in ids {
            shell.update(app.cx, |shell, cx| shell.open_board(id, cx));
        }
    }

    #[gpui_kit::test]
    fn boards_are_listed_under_their_space(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        let expected = [
            "SPACES",
            "Alpha",
            "  Alpha board",
            "  Bugs",
            "Beta",
            "  Beta board",
            "  Marketing",
            "Other boards",
            "  Someone's board",
        ];
        assert_eq!(sidebar(&mut app), expected);
    }

    #[gpui_kit::test]
    fn starred_boards_come_first_and_stay(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        app.click("star-spaces-11");
        for _ in 0..2 {
            let sidebar = sidebar(&mut app);
            let expected = [
                "STARRED",
                "  Bugs",
                "SPACES",
                "Alpha",
                "  Alpha board",
                "  Bugs",
            ];
            assert_eq!(sidebar[..6], expected);
            app.restart();
        }
        app.click("star-starred-11");
        assert_eq!(sidebar(&mut app)[0], "SPACES");
    }

    #[gpui_kit::test]
    fn opens_on_the_last_board(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        assert_eq!(current(&mut app), None);
        app.click("board-spaces-10");
        app.click("board-spaces-20");
        assert_eq!(current(&mut app).as_deref(), Some("20"));
        app.restart();
        assert_eq!(current(&mut app).as_deref(), Some("20"));
    }

    #[gpui_kit::test]
    fn last_board_was_deleted(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        open(&mut app, &["10", "20"]);
        let shell = app.shell();
        shell.update(app.cx, |shell, _| {
            let mut store = shell.copy.store.borrow_mut();
            let store = store.as_mut().unwrap();
            let boards = site()
                .into_iter()
                .filter(|r| r.kind == RefKind::Board && r.id != "20");
            let boards: Vec<_> = boards.collect();
            store.replace_references(RefKind::Board, &boards).unwrap();
        });
        app.sync_says(SyncEvent::ReferencesChanged);
        assert_eq!(current(&mut app), None);
        assert_eq!(
            sidebar(&mut app)[..3],
            ["RECENT", "  Alpha board", "SPACES"]
        );
        app.restart();
        assert_eq!(current(&mut app), None);
    }

    #[gpui_kit::test]
    fn recent_shows_the_last_five(cx: &mut TestAppContext) {
        let mut all = vec![space("1", "AB", "Alpha")];
        all.extend(
            (1..=7).map(|id| board(&id.to_string(), &format!("B{id}"), Some(1), "software")),
        );
        let mut app = TestApp::signed_in(cx, all);
        open(&mut app, &["1", "2", "3", "4", "5", "6", "3", "3"]);
        // B3 was listed already. It moves up at the next start, not under the pointer.
        let expected = ["RECENT", "  B6", "  B5", "  B4", "  B3", "  B2", "SPACES"];
        assert_eq!(sidebar(&mut app)[..7], expected);
        app.restart();
        let expected = ["RECENT", "  B3", "  B6", "  B5", "  B4", "  B2", "SPACES"];
        assert_eq!(sidebar(&mut app)[..7], expected);
    }

    #[gpui_kit::test]
    fn clicked_row_stays_under_the_pointer(cx: &mut TestAppContext) {
        let mut all = vec![space("1", "AB", "Alpha")];
        all.extend(
            (1..=99).map(|id| board(&id.to_string(), &format!("B{id:02}"), Some(1), "software")),
        );
        let mut app = TestApp::signed_in(cx, all);
        let top = |app: &mut TestApp, id: &'static str| {
            app.window(|window, _| window.find(id).bounds().origin.y)
        };
        let before = top(&mut app, "board-spaces-9");
        app.click("board-spaces-9");
        assert_eq!(top(&mut app, "board-spaces-9"), before);
        app.click("star-spaces-9");
        assert_eq!(top(&mut app, "board-spaces-9"), before);
        app.click("star-spaces-9");
        assert_eq!(top(&mut app, "board-spaces-9"), before);

        // The second click of a double-click must not undo the first.
        app.window(|window, cx| window.double_click("star-spaces-9", cx));
        app.settle();
        assert_eq!(sidebar(&mut app)[..2], ["STARRED", "  B09"]);
    }

    #[gpui_kit::test]
    fn only_chosen_spaces_are_listed(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        let shell = app.shell();
        shell.update(app.cx, |shell, _| {
            let mut store = shell.copy.store.borrow_mut();
            let store = store.as_mut().unwrap();
            jirst_core::sync::choose_spaces(store, &["AB".into()]).unwrap();
        });
        app.sync_says(SyncEvent::ReferencesChanged);
        let expected = [
            "SPACES",
            "Alpha",
            "  Alpha board",
            "  Bugs",
            "Other boards",
            "  Someone's board",
        ];
        assert_eq!(sidebar(&mut app), expected);
    }

    #[gpui_kit::test]
    fn business_board_opens_the_browser(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        app.click("board-spaces-40");
        let expected = "https://example.atlassian.net/secure/RapidView.jspa?rapidView=40";
        assert_eq!(app.cx.opened_url().as_deref(), Some(expected));
        assert_eq!(current(&mut app), None);
        assert_eq!(sidebar(&mut app)[0], "SPACES");
    }

    #[test]
    fn status_bar_texts() {
        let now: DateTime<Utc> = "2026-01-05T10:00:00Z".parse().unwrap();
        let ago = |minutes| Status::Synced {
            at: now - Duration::minutes(minutes),
        };
        let waiting = Status::Waiting {
            until: now + Duration::seconds(30),
        };
        let failed = Status::Failed {
            reason: "Jira refused this (400)".into(),
        };
        for (status, text) in [
            (
                Status::Copying {
                    done: 1200,
                    total: 8393,
                },
                "Copying 1,200 of 8,393 work items",
            ),
            (Status::PreparingSearch, "Preparing search"),
            (ago(0), "Synced just now"),
            (ago(4), "Synced 4 min ago"),
            (ago(180), "Synced 3 h ago"),
            (ago(24 * 60), "Synced 1 day ago"),
            (ago(72 * 60), "Synced 3 days ago"),
            (Status::Offline, "Offline. Showing what's stored."),
            (waiting, "Jira asked us to wait 30 s"),
            (Status::SignInNeeded, "Sign in again to keep syncing"),
            (failed, "Sync failed: Jira refused this (400)"),
        ] {
            assert_eq!(status.text(now), text);
        }
    }

    #[gpui_kit::test]
    fn empty_board_area_says_what_to_do(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, vec![]);
        let title = |app: &mut TestApp| {
            let shell = app.shell();
            app.cx.read(|cx| shell.read(cx).nothing_open().0)
        };
        assert_eq!(title(&mut app), "Getting your boards from Jira");
        app.sync_says(SyncEvent::Offline);
        assert_eq!(title(&mut app), "No boards yet");
        app.sync_says(SyncEvent::Synced { at: Utc::now() });
        assert_eq!(title(&mut app), "No boards on this site");
        let mut app = TestApp::signed_in(app.cx, site());
        assert_eq!(title(&mut app), "No board open");
    }

    #[gpui_kit::test]
    fn long_account_name_stays_in_the_sidebar(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        app.window(|window, _| {
            let account = window.find("account").bounds();
            let star = window.find("star-spaces-10").bounds();
            assert!(account.right() <= star.right(), "{account:?} {star:?}");
        });
    }

    #[gpui_kit::test]
    fn sync_events_show_in_the_status_bar(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_in(cx, site());
        for (event, status) in [
            (SyncEvent::PreparingSearch, Status::PreparingSearch),
            (SyncEvent::SearchReady, Status::Starting),
        ] {
            app.sync_says(event);
            let shell = app.shell();
            app.cx.read(|cx| assert_eq!(shell.read(cx).status, status));
        }
        app.sync_says(SyncEvent::Progress { done: 5, total: 10 });
        let shell = app.shell();
        app.cx.read(|cx| {
            assert_eq!(
                shell.read(cx).status,
                Status::Copying { done: 5, total: 10 }
            )
        });
        for event in [
            SyncEvent::Offline,
            SyncEvent::Failed {
                reason: "Jira refused this (400)".into(),
            },
        ] {
            app.sync_says(event);
            app.click("sync-again");
            app.cx
                .read(|cx| assert_eq!(shell.read(cx).status_text, "Syncing…"));
        }
        app.sync_says(SyncEvent::SignInNeeded);
        // The menu may have been open already, with "Sync now" still in it.
        shell.update(app.cx, |shell, cx| shell.sync_now(cx));
        app.click("sign-in-again");
        app.window(|window, _| {
            assert!(window.try_find("token").is_some());
            assert!(window.try_find("site").is_none());
        });
        // A wrong token must not close the dialog, or its message is never seen.
        app.window(|window, cx| {
            window.click("token", cx);
            window.input("wrong", cx);
            window.press("enter", cx);
        });
        app.settle();
        app.window(|window, cx| {
            // Coming back from the browser starts with a click next to the dialog.
            window.click("board-spaces-20", cx);
        });
        // Longer than it takes to close.
        app.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        app.settle();
        app.window(|window, _| assert!(window.try_find("token").is_some()));
    }
}
