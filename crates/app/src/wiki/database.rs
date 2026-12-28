//! A database of Confluence on the screen, in the place of the text of a page: as a table, cards, a
//! board, a calendar or a timeline. Confluence doesn't share the filters of its own views, so the
//! views here are of this computer.

mod board;
mod cards;
pub(super) mod cell;
mod days;
mod entry;
mod export;
mod filters;
mod sums;
mod table;
#[cfg(test)]
mod tests;

use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
    sync::Arc,
};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, Pixels,
    Point, Render, Role, SharedString, Subscription, Task, Window, actions,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        live_region::LiveRegion,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        table::TableState,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    search::fold,
    store::{DbKey, StoreError},
    wiki::{
        Asked, Store, WikiCommand, WikiEvent,
        databases::{
            CantChange, Database, DatabaseCopy, EntryEdit, Layout, LeftOut, Part, Ref, TheirView,
            Value, View, Why, link_in,
        },
        edits::{self, WikiState},
    },
};
use url::Url;

use self::{
    cell::{Data, Drawn, Ways, words},
    entry::Editing,
    filters::Rules,
    table::Rows,
};
use super::{
    actions::{Refusal, plainly},
    copy::WikiCopy,
    keys::Keys,
    links::with_shell,
    page::{PageView, Trouble},
    side::Side,
};
use crate::{
    fields::Help,
    palette::Command,
    shell::{LocalCopy, Shell, thousands},
    shortcuts::{ColumnMenu, CopyRows, EditCell, Group, Place, Shortcut},
    space::views::{Called, Chosen, Views},
    theme::ActiveRoles,
    ui::{Note, notes_below, search_icon},
};

actions!(jirst_database, [OpenEntry, EntryMenu]);

pub const KEYS: Keys = Keys {
    group: Group {
        name: "Databases",
        shortcuts: &[
            Shortcut {
                name: "Open the entry",
                side: Some(Side::Confluence),
                place: Place::Table,
                keys: &["o"],
                action: || Box::new(OpenEntry),
            },
            Shortcut {
                name: "More actions for the entry",
                side: Some(Side::Confluence),
                place: Place::Table,
                keys: &["shift-f10"],
                action: || Box::new(EntryMenu),
            },
        ],
    },
    // The database does them.
    act: |root, _| root,
};

const VIEWS: Called = Called {
    button: "Views",
    all: "Views on this computer",
    name: "Name of this view",
    new: "Save as new view",
    mine: "Only you see these, on this computer. The first one opens first.",
};
const NOT_SHARED: &str = "Its filters aren't shared. Open in browser";
const NOT_OPENED: &str = "Open it once in the browser, then it is here.";
/// The panel is beside the entries from here on, and over them in less.
const ROOM_FOR_PANEL: Pixels = px(720.);
const PANEL: Pixels = px(340.);

/// What is at the right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Panel {
    Entry(String),
    Settings(Section),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Layout,
    Filters,
    Sorts,
    Fields,
}

/// What the copy has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Has {
    /// It is being read, or couldn't be.
    Unread,
    /// Sync didn't ask Confluence yet.
    NotAsked,
    /// Nobody opened it in a browser yet, so Confluence doesn't give what is in it.
    NotOpened,
    Entries,
}

/// What another thread read.
struct Read {
    copy: Option<DatabaseCopy>,
    may: Result<(), CantChange>,
    /// The words of each entry, to search in.
    texts: HashMap<String, String>,
}

pub struct DatabaseView {
    pub id: u64,
    title: SharedString,
    url: Option<Url>,
    trouble: Option<Trouble>,
    copy: WikiCopy,
    jira: LocalCopy,
    /// To read the names of work items on another thread.
    jira_at: (std::path::PathBuf, DbKey),
    has: Has,
    database: Arc<Database>,
    theirs: Vec<TheirView>,
    is_whole: bool,
    edits: Vec<EntryEdit>,
    may: Result<(), CantChange>,
    texts: HashMap<String, String>,
    view: Rc<View>,
    views: Entity<Views<View>>,
    data: Drawn,
    table: Entity<TableState<Rows>>,
    search: Entity<InputState>,
    panel: Option<Panel>,
    panel_focus: FocusHandle,
    editing: Option<Editing>,
    rules: Rules,
    help: Rc<Help>,
    cell_help: Rc<Help>,
    /// The entry that the keyboard is at in every layout that isn't a table, and for a board the
    /// column that it is in.
    cursor: Option<String>,
    cursor_column: usize,
    focus: FocusHandle,
    lists: board::Lists,
    days: days::Days,
    /// The entry that opens as soon as it is there.
    opens_soon: Option<String>,
    /// Entries that Confluence made since: their temporary id with their own.
    made: HashMap<String, String>,
    /// The copy couldn't be read.
    cant_read: bool,
    /// How many changes the copy is still writing. What it has is older than what shows.
    writing: usize,
    loads_again: bool,
    loading: Option<Task<()>>,
    /// Someone pressed "Try again".
    asks: bool,
    /// The chosen cell went by itself, which looks the same as when someone presses Escape.
    clears: bool,
    width: Rc<Cell<Pixels>>,
    media: Entity<super::media::PageMedia>,
    _listening: [Subscription; 4],
}

/// Whether someone has to look at a change.
pub(super) fn needs_you(state: &WikiState) -> bool {
    matches!(
        state,
        WikiState::Refused(_) | WikiState::Unsure | WikiState::Conflict | WikiState::Asks
    )
}

/// Reads everything of a database. It can have thousands of entries, so never on the screen.
fn read(
    store: &Store,
    id: u64,
    zone: Tz,
    jira: &(std::path::PathBuf, DbKey),
    now: DateTime<Utc>,
) -> Result<Read, StoreError> {
    let mut copy = store.database(id)?;
    let mut texts = HashMap::new();
    if let Some(database) = copy.as_mut().and_then(|it| it.database.as_mut()) {
        name_work_items(database, jira);
        for entry in &database.entries {
            texts.insert(entry.id.clone(), searched(database, entry, zone));
        }
    }
    Ok(Read {
        copy,
        may: store.can_change_entries(id, now)?,
        texts,
    })
}

/// The copy of Confluence doesn't have the summary of a work item.
fn name_work_items(database: &mut Database, (path, key): &(std::path::PathBuf, DbKey)) {
    let mut keys = std::collections::HashSet::new();
    let values = database.entries.iter().flat_map(|it| it.values.values());
    for value in values {
        let Value::Refs(refs) = value else { continue };
        for it in refs {
            // Another Jira can have the same key.
            if let Ref::WorkItem { key, site: None } = it {
                keys.insert(key.clone());
            }
        }
    }
    if keys.is_empty() {
        return;
    }
    // Without it, the key says enough.
    let Ok(store) = jirst_core::store::Store::open(path, key) else {
        return;
    };
    for key in keys {
        if let Some(title) = crate::panel::title_of_item(&store, &key) {
            database
                .names
                .insert(Ref::WorkItem { key, site: None }, title.text);
        }
    }
}

pub fn computer_zone() -> Option<Tz> {
    iana_time_zone::get_timezone().ok()?.parse().ok()
}

/// The time zone of this computer, because the texts and fields with a time in them use that. The
/// days of a calendar and what a filter finds have to be the same ones.
fn zone_here(jira: &LocalCopy) -> Tz {
    computer_zone().unwrap_or_else(|| {
        let store = jira.store.borrow();
        let zone = store.as_ref().and_then(|it| it.time_zone().ok().flatten());
        zone.unwrap_or(Tz::UTC)
    })
}

fn searched(database: &Database, entry: &jirst_core::wiki::databases::Entry, zone: Tz) -> String {
    let mut all = String::new();
    for field in &database.fields {
        match entry.value(&field.id) {
            Value::Hidden | Value::Empty => {}
            value => {
                all += &words(database, field, value, zone);
                all.push('\n');
            }
        }
    }
    fold(&all)
}

impl DatabaseView {
    pub fn new(page: &PageView, window: &mut Window, cx: &mut Context<PageView>) -> Entity<Self> {
        let (id, place) = (page.id, page.place);
        let (shell, copy, jira) = (page.shell.clone(), page.copy.clone(), page.jira.clone());
        let (site, media) = (page.site.clone(), page.media.clone());
        let jira_at = page.jira_at.clone();
        let zone = zone_here(&jira);
        cx.new(|cx| {
            let views: Views<View> =
                Views::new("database", &id.to_string(), jira.clone()).called(VIEWS);
            let view = Rc::new(match views.first() {
                Some(first) => first.clone(),
                None => last_view(&jira, id).unwrap_or_default(),
            });
            let views = cx.new(|_| views);
            views.update(cx, |it, cx| it.set_now((*view).clone(), cx));
            let data = Rc::new(Data {
                database: Arc::default(),
                shown: Default::default(),
                zone,
                stopped: HashMap::new(),
                ways: Ways {
                    shell,
                    owner: cx.weak_entity(),
                    site,
                    place,
                },
            });
            let rows = Rows {
                owner: cx.weak_entity(),
                data: data.clone(),
                view: view.clone(),
                may_change: false,
                editing: None,
                open: None,
                chosen: None,
                is_other: false,
                chosen_at: Rc::default(),
            };
            let table = Self::new_table(rows, window, cx);
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search entries"));
            let help = Help::for_texts(&jira);
            let cell_help = Rc::new(Help {
                is_cell: true,
                ..Help::for_texts(&jira)
            });
            let listening = [
                cx.subscribe_in(&table, window, Self::on_table),
                // Scrolling it moves what is below its columns.
                cx.observe(&table, |_, _, cx| cx.notify()),
                cx.subscribe(
                    &views,
                    |this: &mut Self, _, Chosen(view): &Chosen<View>, cx| {
                        let view = view.clone();
                        this.rules.forget();
                        this.uncover(cx);
                        this.change_view(|it| *it = view, cx);
                    },
                ),
                cx.subscribe(&search, |this: &mut Self, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.uncover(cx);
                        this.apply(cx);
                    }
                }),
            ];
            let mut this = DatabaseView {
                id,
                title: "Database".into(),
                url: None,
                trouble: None,
                copy,
                jira,
                jira_at,
                has: Has::Unread,
                database: Arc::default(),
                theirs: Vec::new(),
                is_whole: true,
                edits: Vec::new(),
                may: Err(CantChange::NoFields),
                texts: HashMap::new(),
                view,
                views,
                data,
                table,
                search,
                panel: None,
                panel_focus: cx.focus_handle(),
                editing: None,
                rules: Rules::default(),
                help: Rc::new(help),
                cell_help,
                cursor: None,
                cursor_column: 0,
                focus: cx.focus_handle(),
                lists: board::Lists::default(),
                days: days::Days::default(),
                opens_soon: None,
                made: HashMap::new(),
                cant_read: false,
                writing: 0,
                loads_again: false,
                loading: None,
                asks: false,
                clears: false,
                width: Rc::default(),
                media,
                _listening: listening,
            };
            // Someone who goes elsewhere in the middle of a word keeps what they typed.
            cx.on_release(|this, cx| {
                let shell = this.data.ways.shell.clone();
                if let Some(wrong) = this.wrong(cx) {
                    let shell = shell.clone();
                    cx.defer(move |cx| {
                        let said = entry::not_saved(&wrong);
                        let _ = shell.update(cx, |shell, cx| shell.say(said, cx));
                    });
                }
                if let Some((id, change)) = this.take_change(cx) {
                    cx.defer(move |cx| {
                        let _ = shell.update(cx, |shell, cx| {
                            let act = move |store: &mut Store, now| {
                                entry::said(store.change_entries(id, &[change], now))
                            };
                            shell.change_around(id, act, cx).detach();
                        });
                    });
                }
            })
            .detach();
            this.load(cx);
            this
        })
    }

    pub fn focus(&self, cx: &App) -> FocusHandle {
        let has_rows = self.has == Has::Entries && !self.data.shown.entries.is_empty();
        match has_rows && self.view.layout == Layout::Table {
            true => self.table.focus_handle(cx),
            false => self.focus.clone(),
        }
    }

    /// What the page around it knows.
    pub fn follow(
        &mut self,
        title: Option<SharedString>,
        url: Option<Url>,
        trouble: Option<Trouble>,
        cx: &mut Context<Self>,
    ) {
        let title = title.unwrap_or_else(|| "Database".into());
        if self.title != title || self.url != url || self.trouble != trouble {
            self.asks &= trouble.is_none() || self.trouble == trouble;
            (self.title, self.url, self.trouble) = (title, url, trouble);
            self.show_theirs(cx);
            cx.notify();
        }
    }

    pub fn has_entries(&self) -> bool {
        self.has == Has::Entries
    }

    /// The entries aren't here yet, and nothing says that they don't come.
    pub fn is_coming(&self) -> bool {
        matches!(self.has, Has::Unread | Has::NotAsked) && !self.cant_read && self.trouble.is_none()
    }

    /// Opens an entry that a link goes to. `false` while it isn't here.
    pub fn go_to(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let is_here = self.data.entry(id).is_some();
        if is_here {
            self.opens_soon = Some(id.into());
            cx.notify();
        }
        is_here
    }

    pub fn hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        match event {
            WikiEvent::Changed(ids) if ids.contains(&self.id) => {
                self.asks = false;
                self.load(cx);
            }
            WikiEvent::CantOpen(id, _) if *id == self.id => {
                self.asks = false;
                cx.notify();
            }
            WikiEvent::Edits | WikiEvent::People => self.load(cx),
            WikiEvent::MadeEntry { database, was, id } if *database == self.id => {
                self.is_made(was, id);
                self.load(cx);
            }
            _ => {}
        }
    }

    /// Confluence has a new entry now. Everything that had its temporary id gets the real one.
    fn is_made(&mut self, was: &str, id: &str) {
        let renew = |it: &mut String| {
            if it == was {
                *it = id.into();
            }
        };
        if let Some(Panel::Entry(it)) = &mut self.panel {
            renew(it);
        }
        if let Some(it) = &mut self.editing {
            renew(&mut it.entry);
        }
        self.cursor.iter_mut().for_each(renew);
        self.opens_soon.iter_mut().for_each(renew);
        self.made.insert(was.into(), id.into());
    }

    /// A menu or a drag from before can still have the temporary id.
    pub(super) fn id_now(&self, id: &str) -> String {
        let id = self.made.get(id).map_or(id, |it| it);
        id.into()
    }

    /// Reads it again, away from the screen.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        if self.writing > 0 {
            self.loads_again = true;
            return;
        }
        let (id, zone, jira) = (self.id, self.data.zone, self.jira_at.clone());
        let reading = self
            .copy
            .read_soon(move |store| read(store, id, zone, &jira, Utc::now()), cx);
        self.loading = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = None;
                // What shows stays when it can't be read now.
                this.cant_read = read.is_err();
                if let Ok(Some(read)) = read {
                    this.take(read, cx);
                }
                cx.notify();
            });
        }));
    }

    fn take(&mut self, read: Read, cx: &mut Context<Self>) {
        self.may = read.may;
        self.texts = read.texts;
        let Some(copy) = read.copy else {
            self.has = Has::NotAsked;
            return;
        };
        self.theirs = copy.views;
        self.show_theirs(cx);
        (self.is_whole, self.edits) = (copy.is_whole, copy.edits);
        (self.has, self.database) = match copy.database {
            None => (Has::NotOpened, Arc::default()),
            Some(database) => (Has::Entries, Arc::new(database)),
        };
        self.apply(cx);
    }

    /// Works out what shows. Never while drawing.
    fn apply(&mut self, cx: &mut Context<Self>) {
        let words = fold(self.search.read(cx).value().trim());
        let has = |id: &str| self.texts.get(id).is_some_and(|it| it.contains(&words));
        let shown = match words.is_empty() {
            true => self.view.apply(&self.database, self.data.zone),
            // The sums are of what shows.
            false => {
                let mut found = (*self.database).clone();
                found.entries.retain(|it| has(&it.id));
                self.view.apply(&found, self.data.zone)
            }
        };
        let stopped = self.edits.iter().filter(|it| needs_you(&it.state));
        let stopped = stopped
            .filter_map(|it| Some(((it.entry.clone(), it.field.clone()?), it.edit)))
            .collect();
        self.data = Rc::new(Data {
            database: self.database.clone(),
            shown,
            zone: self.data.zone,
            stopped,
            ways: self.data.ways.clone(),
        });
        self.sort_out_layout();
        self.show_rows(cx);
        cx.notify();
    }

    /// Changes how someone sees it.
    pub(super) fn change_view(&mut self, act: impl FnOnce(&mut View), cx: &mut Context<Self>) {
        let mut view = (*self.view).clone();
        act(&mut view);
        if view == *self.view {
            return;
        }
        if view.layout != self.view.layout {
            self.finish(cx);
        }
        if let Ok(json) = serde_json::to_string(&view)
            && let Some(store) = self.jira.store.borrow_mut().as_mut()
        {
            // Without it, only the next time is different.
            let _ = store.set_setting(&setting(self.id), &json);
        }
        self.view = Rc::new(view.clone());
        self.views.update(cx, |it, cx| it.set_now(view, cx));
        self.apply(cx);
    }

    /// Confluence's own views, which only open in the browser.
    fn show_theirs(&mut self, cx: &mut Context<Self>) {
        let theirs = self.theirs.iter().filter_map(|it| {
            let url = link_in(self.url.as_ref()?, None, Some(&it.id));
            Some((it.name.clone().into(), url.to_string().into()))
        });
        let theirs = theirs.collect();
        self.views.update(cx, |it, cx| {
            it.set_elsewhere(NOT_SHARED, theirs, cx);
        });
    }

    /// Puts a value in what shows, before the copy has it.
    fn put_value(&mut self, entry: &str, field: &str, to: Value, cx: &mut Context<Self>) {
        let mut database = (*self.database).clone();
        let Some(at) = database.entries.iter().position(|it| it.id == entry) else {
            return;
        };
        let mut new = (*database.entries[at]).clone();
        new.values.insert(field.into(), to);
        let text = searched(&database, &new, self.data.zone);
        self.texts.insert(entry.into(), text);
        database.entries[at] = Arc::new(new);
        self.database = Arc::new(database);
        self.apply(cx);
    }

    /// Changes the copy, and has Confluence hear it.
    fn write<T: Send + 'static>(
        &mut self,
        act: impl FnOnce(&mut Store, DateTime<Utc>) -> Result<T, Refusal> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.writing += 1;
        // It started before this, so it would show the old value.
        self.loading = None;
        let (id, shell, this) = (self.id, self.data.ways.shell.clone(), cx.weak_entity());
        // The main window can be busy with what asked for this.
        cx.defer(move |cx| {
            let done = shell.update(cx, |shell, cx| shell.change_around(id, act, cx));
            let Ok(done) = done else { return };
            cx.spawn(async move |cx| {
                let done = done.await;
                let _ = this.update(cx, |this, cx| {
                    this.writing -= 1;
                    match done {
                        Ok(it) => then(this, it, cx),
                        Err(why) => this.say(why.to_string(), cx),
                    }
                    if this.writing == 0 {
                        this.loads_again = false;
                        this.load(cx);
                    }
                });
            })
            .detach();
        });
    }

    fn in_shell(
        &self,
        act: impl FnOnce(&mut Shell, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let shell = self.data.ways.shell.clone();
        cx.defer(move |cx| _ = shell.update(cx, act));
    }

    fn say(&self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        self.in_shell(move |shell, cx| shell.say(text, cx), cx);
    }

    fn copy_text(&self, text: String, said: &'static str, cx: &mut Context<Self>) {
        self.in_shell(move |shell, cx| shell.copy_text(text, said.into(), cx), cx);
    }

    fn menu_at(
        &self,
        at: Point<Pixels>,
        menu: Entity<PopupMenu>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        with_shell(
            &self.data.ways.shell,
            move |shell, window, cx| shell.open_menu_at(at, menu, window, cx),
            window,
            cx,
        );
    }

    fn ask_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asks = true;
        let id = self.id;
        // The button goes.
        self.focus.focus(window, cx);
        self.in_shell(
            move |shell, _| {
                if let Some(sync) = shell.sync.as_ref().and_then(|it| it.wiki()) {
                    sync.look(WikiCommand::Open(id));
                }
            },
            cx,
        );
        cx.notify();
    }

    /// Someone wants to see other entries, so a panel that covers them goes.
    fn uncover(&mut self, cx: &mut Context<Self>) {
        if self.panel.is_some() && self.is_narrow() && self.finish(cx) {
            self.panel = None;
            self.show_rows(cx);
            cx.notify();
        }
    }

    /// For Escape from anywhere on the page. `false` when there is no panel.
    pub fn close_open(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let is_open = self.panel.is_some() && self.has == Has::Entries;
        if is_open {
            self.close_panel(window, cx);
        }
        is_open
    }

    fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.finish(cx) {
            return;
        }
        let had_keyboard = self.panel_focus.contains_focused(window, cx);
        self.panel = None;
        self.show_rows(cx);
        if had_keyboard {
            self.focus(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn open_section(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.finish(cx) {
            return;
        }
        let new = Some(Panel::Settings(section));
        if self.panel == new {
            return;
        }
        self.panel = new;
        self.show_rows(cx);
        // Nothing else is left on the screen when it covers the entries, and Escape has to work.
        if window.last_input_was_keyboard() || self.is_narrow() {
            self.panel_focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Someone presses the button of what is open already.
    fn toggle_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        match self.panel == Some(Panel::Settings(section)) {
            true => self.close_panel(window, cx),
            false => self.open_section(section, window, cx),
        }
    }

    // How it looks.

    /// The first line of the panel, which stays.
    fn panel_top(
        &self,
        id: &'static str,
        title: SharedString,
        more: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let close = Button::new("close-panel")
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip("Close")
            .accessibility_label("Close panel")
            .on_click(cx.listener(|this, _, window, cx| this.close_panel(window, cx)));
        h_flex()
            .flex_shrink_0()
            .pl_4()
            .pr_2()
            .pt_2()
            .pb_2()
            .gap_1()
            .child(
                div()
                    .id(id)
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(title.clone())
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(crate::ui::name("panel-title", title)),
            )
            .children(more)
            .child(close)
            .into_any_element()
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let section = |it| self.panel == Some(Panel::Settings(it));
        let count = |what: &str, count: usize| match count {
            0 => what.to_string(),
            count => format!("{what} ({count})"),
        };
        let tool = |id, icon, label: String, of: Section, on: bool, cx: &mut Context<Self>| {
            table::tool(id, icon, label, on || section(of), cx).on_click(
                cx.listener(move |this, _, window, cx| this.toggle_section(of, window, cx)),
            )
        };
        let rules = filters::rules_in(&self.view.filters);
        let (sorts, hidden) = (self.view.sorts.len(), self.view.hidden.len());
        let fields = match hidden {
            0 => "Fields".into(),
            hidden => format!("Fields ({hidden} hidden)"),
        };
        let layout = {
            let (this, now) = (cx.weak_entity(), self.view.layout);
            let (icon, label) = look_of(now);
            Button::new("layout")
                .ghost()
                .small()
                .icon(icon)
                .label(label)
                .dropdown_caret(true)
                .accessibility_label(format!("Layout: {label}"))
                .dropdown_menu(move |menu, _, _| {
                    let menu = LAYOUTS.iter().fold(menu, |menu, layout| {
                        let (this, layout) = (this.clone(), *layout);
                        let item = PopupMenuItem::new(look_of(layout).1).checked(layout == now);
                        menu.item(item.on_click(move |_, _, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.uncover(cx);
                                this.change_view(|view| view.layout = layout, cx);
                            });
                        }))
                    });
                    let this = this.clone();
                    let options = PopupMenuItem::new("Options…");
                    menu.separator()
                        .item(options.on_click(move |_, window, cx| {
                            let this = this.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = this.update(cx, |this, cx| {
                                    this.open_section(Section::Layout, window, cx);
                                });
                            });
                        }))
                })
        };
        let search = Input::new(&self.search)
            .id("search-entries")
            .small()
            .aria_label("Search entries")
            .cleanable(true)
            .prefix(search_icon(cx));
        let add = self.may.is_ok().then(|| {
            Button::new("add-entry")
                .small()
                .icon(IconName::Plus)
                .label("Add entry")
                .on_click(cx.listener(|this, _, _, cx| this.add_entry(BTreeMap::new(), cx)))
        });
        h_flex()
            .id("database-tools")
            .role(Role::Toolbar)
            .aria_label("Database")
            .test_support()
            .flex_shrink_0()
            .flex_wrap()
            .px_3()
            .py_1p5()
            .gap_1()
            .child(self.views.clone())
            .child(layout)
            .child(tool(
                "open-filters",
                IconName::Funnel,
                count("Filter", rules),
                Section::Filters,
                rules > 0,
                cx,
            ))
            .child(tool(
                "open-sorts",
                IconName::ArrowDownWideNarrow,
                count("Sort", sorts),
                Section::Sorts,
                sorts > 0,
                cx,
            ))
            .child(tool(
                "open-fields",
                IconName::Eye,
                fields,
                Section::Fields,
                hidden > 0,
                cx,
            ))
            // These go to the next line together.
            .child(
                h_flex()
                    .flex_grow(1.)
                    .flex_shrink_0()
                    .justify_end()
                    .gap_1()
                    .child(div().w(px(180.)).flex_shrink_0().child(search))
                    .child(self.export_button(cx))
                    .children(add),
            )
            .into_any_element()
    }

    /// How many show, for the line below them and for a screen reader.
    fn count_text(&self) -> String {
        let (shown, all) = (
            self.data.shown.entries.len(),
            self.data.database.entries.len(),
        );
        let entries = if all == 1 { "entry" } else { "entries" };
        match shown == all {
            true => format!("{} {entries}", thousands(all as u64)),
            false => format!(
                "{} of {} {entries}",
                thousands(shown as u64),
                thousands(all as u64)
            ),
        }
    }

    fn notes(&self, cx: &mut Context<Self>) -> Vec<Note> {
        let shown = &self.data.shown;
        let note = |text: String, detail: &str, is_problem| Note {
            text: text.into(),
            detail: SharedString::from(detail.to_string()),
            is_problem,
            button: None,
        };
        let mut all = vec![note(self.count_text(), "", false)];
        if !self.data.database.has_fields {
            all.push(note(
                "The names of the fields come by themselves".into(),
                "Confluence gives them a while after the entries. Until then they are numbered.",
                false,
            ));
        }
        for it in &shown.left_out {
            all.push(note(
                left_out(it),
                "The rest of the view still works.",
                true,
            ));
        }
        let entries = |count: usize| match count {
            1 => "1 entry".to_string(),
            count => format!("{} entries", thousands(count as u64)),
        };
        if shown.unsure > 0 {
            all.push(note(
                format!("{} may be missing", entries(shown.unsure)),
                "Confluence doesn't give everything that the filters need for these.",
                true,
            ));
        }
        if shown.unread > 0 {
            all.push(note(
                format!("Jirst can't read {}", entries(shown.unread)),
                "They aren't in the calculations either. Open the database in the browser to see \
                 them.",
                true,
            ));
        }
        if self.data.database.unread_fields > 0 {
            all.push(note(
                "Jirst can't read every field".into(),
                "Open the database in the browser to see them all.",
                true,
            ));
        }
        if !self.is_whole {
            all.push(note(
                "Someone was changing this while Jirst read it".into(),
                "An entry that is gone can still be here until the next time.",
                false,
            ));
        }
        if let Err(why @ (CantChange::NotOnThisSite | CantChange::NotAllowed)) = self.may {
            all.push(note(why.to_string(), "", false));
        }
        all.extend(self.notes_of_layout(cx));
        all
    }

    /// A line with what to do about a change that Confluence didn't take.
    fn answer(&self, edit: &EntryEdit, text: String, cx: &mut Context<Self>) -> AnyElement {
        let id = edit.edit;
        let roles = cx.roles();
        let (again, undo) = match edit.state {
            WikiState::Conflict => ("Use mine", "Use theirs"),
            WikiState::Unsure => ("Look again", "Undo"),
            _ => ("Try again", "Undo"),
        };
        let on = |act: fn(&mut Store, i64) -> Result<(), Refusal>| {
            cx.listener(move |this: &mut Self, _, window: &mut Window, cx| {
                // The buttons go with the line.
                match this.panel_focus.contains_focused(window, cx) {
                    true => this.panel_focus.focus(window, cx),
                    false => this.focus(cx).focus(window, cx),
                }
                this.write(move |store, _| act(store, id), |_, (), _| {}, cx);
            })
        };
        let again = Button::new(("entry-again", id as u64))
            .small()
            .label(again)
            .on_click(on(|store, id| plainly(store.retry(id).map(Ok))));
        let undo = Button::new(("entry-back", id as u64))
            .ghost()
            .small()
            .label(undo)
            .on_click(on(|store, id| plainly(store.drop_edit(id))));
        h_flex()
            .id(("entry-stopped", id as u64))
            .role(Role::Note)
            .aria_label(text.clone())
            .test_support()
            .flex_shrink_0()
            .pl_3()
            .pr_1p5()
            .py_1p5()
            .gap_2()
            .flex_wrap()
            .rounded(cx.theme().radius)
            .bg(roles.warning_tint)
            .text_sm()
            .child(
                Icon::new(IconName::TriangleAlert)
                    .size_4()
                    .flex_shrink_0()
                    .text_color(roles.warning),
            )
            .child(div().flex_1().min_w(px(160.)).child(text))
            .child(h_flex().gap_2().child(undo).child(again))
            .into_any_element()
    }

    /// Changes that need someone. The panel says more about each.
    fn stopped(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let stopped: Vec<_> = self
            .edits
            .iter()
            .filter(|it| needs_you(&it.state))
            .collect();
        // A new entry has no cell to say it at.
        let new = stopped.iter().filter(|it| it.field.is_none());
        let mut seen = std::collections::HashSet::new();
        let new: Vec<_> = new
            .filter(|it| seen.insert(it.edit))
            .map(|it| {
                let title = self.data.entry(&it.entry).map(|it| self.data.title(it));
                let title = title.unwrap_or_else(|| "A new entry".into());
                let text = match &it.state {
                    WikiState::Refused(why) => format!("{title} didn't arrive: {why}"),
                    _ => format!("Confluence didn't say whether it got {title}"),
                };
                self.answer(it, text, cx)
            })
            .collect();
        // The panel shows what goes with an entry and a field that are still there.
        let database = &self.data.database;
        let field_of = |it: &EntryEdit| {
            let mut fields = database.fields.iter();
            fields.find(|has| Some(&has.id) == it.field.as_ref())
        };
        let is_here =
            |it: &&&EntryEdit| self.data.entry(&it.entry).is_some() && field_of(it).is_some();
        let cells = stopped.iter().filter(|it| it.field.is_some());
        let (cells, lost): (Vec<&&EntryEdit>, Vec<_>) = cells.partition(is_here);
        let lost = lost.into_iter().filter(|it| seen.insert(it.edit));
        let lost: Vec<_> = lost
            .map(|it| {
                let field = field_of(it).map_or("a field that is gone", |it| &*it.name);
                let title = self.data.entry(&it.entry).map(|it| self.data.title(it));
                let is_gone = matches!(it.state, WikiState::Refused(edits::Why::EntryGone));
                let title = title.unwrap_or_else(|| match is_gone {
                    true => "an entry that is gone".into(),
                    false => "an entry that Jirst can't show".into(),
                });
                let what = format!("change of {field} on {title}");
                let text = match &it.state {
                    WikiState::Refused(why) => format!("Your {what} didn't arrive: {why}"),
                    WikiState::Conflict | WikiState::Asks => format!("Your {what} waits for you"),
                    _ => format!("Confluence didn't say whether it got your {what}"),
                };
                self.answer(it, text, cx)
            })
            .collect();
        let cells = cells.first().map(|first| {
            let text = match cells.len() {
                1 => "1 change needs you".to_string(),
                count => format!("{count} changes need you"),
            };
            let id = first.entry.clone();
            h_flex()
                .id("changes-stopped")
                .role(Role::Note)
                .aria_label(text.clone())
                .test_support()
                .pl_3()
                .pr_1p5()
                .py_1()
                .gap_2()
                .rounded(cx.theme().radius)
                .bg(cx.roles().warning_tint)
                .text_sm()
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .size_4()
                        .text_color(cx.roles().warning),
                )
                .child(div().flex_1().child(text))
                .child(Button::new("show-stopped").small().label("Show").on_click(
                    cx.listener(move |this, _, window, cx| this.open_entry(&id, window, cx)),
                ))
        });
        if new.is_empty() && lost.is_empty() && cells.is_none() {
            return None;
        }
        // Many can stop at once, and the entries keep their room.
        let all = v_flex().id("stopped").flex_shrink_0().px_3().pb_1p5();
        let all = all.gap_1p5().max_h(px(180.)).overflow_y_scroll();
        let all = all.children(cells).children(new).children(lost);
        Some(all.into_any_element())
    }

    /// Why there are no entries, with what to do about it.
    fn nothing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let in_browser = |id: &'static str, label: &'static str| {
            let url = self.url.clone().map(String::from);
            Button::new(id)
                .small()
                .icon(IconName::ExternalLink)
                .label(label)
                .on_click(move |_, _, cx| {
                    if let Some(url) = &url {
                        cx.open_url(url);
                    }
                })
        };
        let again = || {
            Button::new("ask-database-again")
                .ghost()
                .small()
                .label("Try again")
                .loading(self.asks)
                .on_click(cx.listener(|this, _, window, cx| this.ask_again(window, cx)))
        };
        let (title, text, buttons): (SharedString, SharedString, Vec<Button>) = match self.has {
            Has::Entries if self.data.database.entries.is_empty() => {
                let text = match self.data.shown.unread {
                    0 => "What someone adds in Confluence comes here by itself.",
                    _ => "There are some that this version of Jirst can't read.",
                };
                let add = self.may.is_ok().then(|| {
                    let add = Button::new("add-first").small().label("Add entry");
                    add.on_click(cx.listener(|this, _, _, cx| {
                        this.add_entry(BTreeMap::new(), cx);
                    }))
                });
                (
                    "No entries yet".into(),
                    text.into(),
                    add.into_iter().collect(),
                )
            }
            Has::Entries if self.data.shown.entries.is_empty() => {
                let clear = Button::new("show-all").small().label("Show all entries");
                let clear = clear.on_click(cx.listener(|this, _, window, cx| {
                    this.search
                        .update(cx, |it, cx| it.set_value("", window, cx));
                    this.rules.forget();
                    this.change_view(|view| view.filters = Default::default(), cx);
                    this.apply(cx);
                    this.focus(cx).focus(window, cx);
                }));
                let text = "The filters or the search leave none.";
                ("No entries here".into(), text.into(), vec![clear])
            }
            Has::Entries => return None,
            Has::NotOpened => (
                "Nobody opened this database yet".into(),
                NOT_OPENED.into(),
                vec![in_browser("open-in-browser", "Open in browser"), again()],
            ),
            _ if self.cant_read || self.trouble == Some(Trouble::Unread) => (
                "Jirst can't read its copy of this database".into(),
                "The database is still in Confluence.".into(),
                vec![in_browser("open-in-browser", "Open in browser"), again()],
            ),
            _ if self.trouble == Some(Trouble::Asked(Asked::SignIn)) => (
                "Sign in again to get this database".into(),
                "Atlassian didn't accept this email and token.".into(),
                Vec::new(),
            ),
            _ if self.trouble == Some(Trouble::Asked(Asked::Offline)) => (
                "This database isn't on this computer yet".into(),
                "Jirst gets it as soon as there is a connection.".into(),
                vec![again()],
            ),
            _ if self.trouble.is_some() => (
                "Jirst can't get this database".into(),
                "Confluence didn't give it. Jirst tries again by itself.".into(),
                vec![in_browser("open-in-browser", "Open in browser"), again()],
            ),
            Has::Unread | Has::NotAsked => (
                "Getting the entries…".into(),
                "The first time takes a moment.".into(),
                Vec::new(),
            ),
        };
        let header = EmptyHeader::new()
            .title(EmptyTitle::new().child(title.clone()))
            .description(EmptyDescription::new().child(text.clone()));
        let empty = Empty::new().header(header);
        let empty = match buttons.is_empty() {
            true => empty,
            false => empty.content(
                EmptyContent::new().child(h_flex().justify_center().gap_2().children(buttons)),
            ),
        };
        let nothing = div()
            .id("no-entries")
            .role(Role::Status)
            .aria_label(title)
            .aria_description(text)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .child(empty);
        Some(nothing.into_any_element())
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.view.layout {
            Layout::Table => self.draw_table(window, cx),
            Layout::Cards => self.draw_cards(window, cx),
            Layout::Board => self.draw_board(window, cx),
            Layout::Calendar => self.draw_calendar(window, cx),
            Layout::Timeline => self.draw_timeline(window, cx),
        }
    }

    pub(super) fn is_narrow(&self) -> bool {
        self.width.get() < ROOM_FOR_PANEL
    }
}

pub(super) const LAYOUTS: [Layout; 5] = [
    Layout::Table,
    Layout::Cards,
    Layout::Board,
    Layout::Calendar,
    Layout::Timeline,
];

pub(super) fn look_of(layout: Layout) -> (IconName, &'static str) {
    match layout {
        Layout::Table => (IconName::Table, "Table"),
        Layout::Cards => (IconName::LayoutGrid, "Cards"),
        Layout::Board => (IconName::Columns2, "Board"),
        Layout::Calendar => (IconName::Calendar, "Calendar"),
        Layout::Timeline => (IconName::ChartGantt, "Timeline"),
    }
}

fn setting(id: u64) -> String {
    format!("app.database.{id}")
}

/// How this person saw it last.
fn last_view(jira: &LocalCopy, id: u64) -> Option<View> {
    let store = jira.store.borrow();
    let view = store.as_ref()?.setting(&setting(id)).ok()??;
    serde_json::from_str(&view).ok()
}

fn left_out(it: &LeftOut) -> String {
    let part = match it.part {
        Part::Filter => "The filter on",
        Part::Sort => "Sorting by",
        Part::Sum => "The calculation of",
        Part::Cover => "The picture from",
        Part::Group => "Grouping by",
    };
    let why = match it.why {
        Why::Gone => "that field is gone",
        Why::Unknown => "Jirst can't find that field",
        Why::Kind => "that field has another type now",
    };
    format!("{part} {} doesn't work: {why}", it.field)
}

impl Render for DatabaseView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(id) = self.opens_soon.take_if(|id| self.data.entry(id).is_some()) {
            cx.defer_in(window, move |this, window, cx| {
                this.open_entry(&id, window, cx);
                this.panel_focus.focus(window, cx);
            });
        }
        // What had the keyboard isn't drawn any more, such as after the first entry came.
        let focus = self.focus(cx);
        let table = self.table.focus_handle(cx);
        let other = if focus == table {
            self.focus.clone()
        } else {
            table
        };
        let had_panel = self.panel.is_none() && self.panel_focus.is_focused(window);
        if other.is_focused(window) || had_panel {
            focus.focus(window, cx);
        }
        // Without a chosen cell its arrows do nothing. With the mouse, the press chooses one.
        let has_none = self.table.read(cx).delegate().chosen.is_none();
        if has_none
            && window.last_input_was_keyboard()
            && !self.data.shown.entries.is_empty()
            && self.table.focus_handle(cx).is_focused(window)
        {
            self.go(0, 1, cx);
        }
        let nothing = self.nothing(cx);
        let has_entries = self.has == Has::Entries;
        let panel = self.panel.clone().filter(|_| has_entries);
        let is_covered = panel.is_some() && self.is_narrow();
        let body = match nothing {
            Some(nothing) => nothing,
            None => self.body(window, cx),
        };
        let panel = panel.map(|panel| {
            let drawn = match &panel {
                Panel::Entry(id) => self.entry_panel(id, window, cx),
                Panel::Settings(section) => self.settings(*section, window, cx),
            };
            let label = match &panel {
                Panel::Entry(_) => "Entry",
                Panel::Settings(_) => "View",
            };
            div()
                .id("database-panel")
                .role(Role::Region)
                .aria_label(label)
                .test_support()
                .track_focus(&self.panel_focus)
                // Escape closes this, and nothing else.
                .key_context("PageDetails")
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.close_panel(window, cx);
                    }
                }))
                .flex_shrink_0()
                .h_full()
                .map(|it| match is_covered {
                    true => it.w_full(),
                    false => it.w(PANEL).border_l_1().border_color(cx.roles().line),
                })
                .bg(cx.roles().page)
                .child(drawn)
        });
        let tools = has_entries.then(|| self.toolbar(cx));
        let stopped = self.stopped(cx);
        let notes = has_entries.then(|| self.notes(cx));
        let notes = notes.and_then(|it| notes_below(it, cx));
        let heard = match has_entries {
            true => self.count_text(),
            false => String::new(),
        };
        let (width, this) = (self.width.clone(), cx.weak_entity());
        v_flex()
            .id("database")
            .test_support()
            .size_full()
            .min_h_0()
            .on_prepaint(move |bounds, window, _| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
            })
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(|this, _: &EditCell, window, cx| {
                let rows = this.table.read(cx).delegate();
                if let Some((row, column)) = rows.chosen.filter(|_| !rows.is_other) {
                    this.press_cell(row, column, true, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenEntry, window, cx| {
                let row = this.table.read(cx).delegate().chosen.map(|it| it.0);
                let entry = row.and_then(|it| this.data.shown.entries.get(it)).cloned();
                if let Some(entry) = entry {
                    this.open_entry(&entry.id, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &EntryMenu, window, cx| {
                let chosen = this.table.read(cx).delegate().chosen;
                if let Some(((row, column), at)) = chosen.zip(this.spot(cx)) {
                    this.open_menu_of(row, column, at, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ColumnMenu, window, cx| {
                this.open_column_menu(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyRows, _, cx| this.copy_cell(cx)))
            .child(
                LiveRegion::new("entries-heard", heard)
                    .absolute()
                    .size_0()
                    .overflow_hidden(),
            )
            .children(tools)
            .children(stopped)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .when(!is_covered, |it| {
                        it.child(div().flex_1().min_w_0().h_full().child(body))
                    })
                    .children(panel),
            )
            .children(notes)
    }
}

/// What the palette can do with the database that someone looks at.
pub fn commands(shell: &Shell, cx: &App) -> Vec<Command> {
    let pages = shell.shown_pages().into_iter().flatten();
    let mut databases = pages.filter_map(|it| it.read(cx).database.clone());
    let Some(database) = databases.find(|it| it.read(cx).has == Has::Entries) else {
        return Vec::new();
    };
    type Act = fn(&mut DatabaseView, &mut Window, &mut Context<DatabaseView>);
    /// On the page that someone reads, or else the only database that shows.
    fn on(shell: &mut Shell, act: Act, window: &mut Window, cx: &mut Context<Shell>) {
        let read = shell.read_page(window, cx);
        let pages = read
            .into_iter()
            .chain(shell.shown_pages().into_iter().flatten());
        let database = pages
            .filter_map(|it| it.read(cx).database.clone())
            .find(|it| it.read(cx).has == Has::Entries);
        if let Some(database) = database {
            database.update(cx, |it, cx| act(it, window, cx));
        }
    }
    let mut all = vec![
        Command {
            name: "Filter this database".into(),
            icon: IconName::Funnel,
            keys: None,
            run: |shell, window, cx| {
                on(
                    shell,
                    |it, window, cx| it.open_section(Section::Filters, window, cx),
                    window,
                    cx,
                );
            },
        },
        Command {
            name: "Search in this database".into(),
            icon: IconName::Search,
            keys: None,
            run: |shell, window, cx| {
                on(
                    shell,
                    |it, window, cx| it.search.update(cx, |it, cx| it.focus(window, cx)),
                    window,
                    cx,
                );
            },
        },
        Command {
            name: "Copy this database as a table".into(),
            icon: IconName::Copy,
            keys: None,
            run: |shell, window, cx| on(shell, |it, _, cx| it.copy_all(cx), window, cx),
        },
        Command {
            name: "Export this database to CSV".into(),
            icon: IconName::Download,
            keys: None,
            run: |shell, window, cx| {
                on(
                    shell,
                    |it, window, cx| it.export(export::Kind::Csv, false, window, cx),
                    window,
                    cx,
                );
            },
        },
    ];
    if database.read(cx).may.is_ok() {
        all.push(Command {
            name: "Add an entry to this database".into(),
            icon: IconName::Plus,
            keys: None,
            run: |shell, window, cx| {
                on(
                    shell,
                    |it, _, cx| it.add_entry(BTreeMap::new(), cx),
                    window,
                    cx,
                );
            },
        });
    }
    all
}
