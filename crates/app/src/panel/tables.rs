//! The tables of child items and linked work items: their columns, and changing a field in them.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, IntoElement, Pixels, Point,
    SharedString, Subscription, Window, anchored,
    assets::IconName,
    base::POPUP_PRIORITY,
    component::{
        ActiveTheme, ElementExt, Sizable,
        button::{Button, ButtonVariants},
        menu::{DropdownMenu, PopupMenuItem},
    },
    deferred, div, point,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    ask::{FieldKind, FormField},
    duration::WorkTime,
    edits::{Change, is_new},
    facts::{Facts, Named},
    forms::May,
    jql::Names,
    model::WorkItem,
};
use serde_json::{Value, json};

use super::{Panel, below, children, editing::is_typing, links};
use crate::{
    edit::why,
    fields::{FieldEditor, FieldEvent, FieldPlace, Help, can_edit},
    shell::Shell,
    table::{ItemRow, ItemTable, ItemTableEvent, MOST_COLUMNS, RELATION, Setup, WORK, is_time},
    theme::ActiveRoles,
    ui::Hint,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Which {
    Children,
    Links,
}

pub(super) struct Tables {
    pub children: Entity<ItemTable>,
    pub links: Entity<ItemTable>,
    _listening: [Subscription; 2],
}

/// The rows of a table.
pub(super) type Filled = Vec<ItemRow>;

/// An editor that lies over the panel, at a cell or below a button.
pub(super) struct Over {
    /// The work item it changes. `None` for the columns of a table.
    pub item: Option<u64>,
    pub name: String,
    pub editor: Entity<FieldEditor>,
    at: Bounds<Pixels>,
    /// Where the keyboard was.
    back: Option<FocusHandle>,
    /// How far the panel was scrolled then.
    scroll: Point<Pixels>,
    _listening: Subscription,
}

/// Fields that make no sense in a cell, or that Jirst doesn't keep for every work item.
const NO_COLUMN: [&str; 22] = [
    "aggregateprogress",
    "attachment",
    "comment",
    "description",
    "environment",
    "issuekey",
    "issuelinks",
    "issuerestriction",
    "issuetype",
    "lastViewed",
    "progress",
    "statusCategory",
    "statuscategorychangedate",
    "subtasks",
    "summary",
    "thumbnail",
    "timetracking",
    "votes",
    "watches",
    "worklog",
    "workratio",
    "project",
];
/// Only Jira changes these.
const FIXED: [&str; 5] = [
    "created",
    "creator",
    "resolution",
    "resolutiondate",
    "updated",
];

impl Which {
    fn usual(self) -> Setup {
        match self {
            Which::Children => Setup::of(&[WORK, "priority", "assignee", "status"]),
            // More doesn't fit in a narrow panel.
            Which::Links => Setup::of(&[RELATION, WORK, "status"]),
        }
    }

    fn setting(self, item: &WorkItem) -> String {
        let id = |field: &str| item.fields[field]["id"].as_str().unwrap_or_default();
        let name = match self {
            Which::Children => "children",
            Which::Links => "links",
        };
        format!("app.table.{name}.{}.{}", id("project"), id("issuetype"))
    }

    /// The columns that nobody can take away.
    fn fixed(self) -> &'static [&'static str] {
        match self {
            Which::Children => &[WORK],
            Which::Links => &[RELATION, WORK],
        }
    }
}

impl Panel {
    #[cfg(test)]
    pub fn table(&self, name: &str) -> Option<Entity<ItemTable>> {
        let tables = self.open.as_ref()?.tables.as_ref()?;
        Some(match name.starts_with("Child") {
            true => tables.children.clone(),
            false => tables.links.clone(),
        })
    }

    pub(super) fn work_time(&self) -> WorkTime {
        let store = self.copy.store.borrow();
        let time = store.as_ref().and_then(|store| store.work_time().ok());
        time.unwrap_or_default()
    }

    fn setup(&self, which: Which) -> Setup {
        let Some(content) = self.content() else {
            return which.usual();
        };
        let store = self.copy.store.borrow();
        let saved = store
            .as_ref()
            .and_then(|it| it.setting(&which.setting(&content.item)).ok()?);
        let saved = saved.and_then(|json| serde_json::from_str::<Setup>(&json).ok());
        let is_whole =
            |it: &Setup| (which.fixed().iter()).all(|id| it.columns.iter().any(|it| it == id));
        saved.filter(is_whole).unwrap_or_else(|| which.usual())
    }

    fn set_up(&mut self, which: Which, setup: &Setup, cx: &mut Context<Self>) {
        let Some(content) = self.content() else {
            return;
        };
        // It holds only texts and numbers.
        let json = serde_json::to_string(setup).unwrap_or_default();
        self.remember(&which.setting(&content.item), &json);
        cx.notify();
    }

    /// Says for each row what can be changed in it. Without a form nobody knows yet, and then a
    /// click asks Jira.
    pub(super) fn with_rights(
        &self,
        rows: Vec<(ItemRow, Option<&Facts>)>,
        names: &Names,
    ) -> Filled {
        let store = self.copy.store.borrow();
        let Some(store) = store.as_ref() else {
            return rows.into_iter().map(|(row, _)| row).collect();
        };
        let mut known: HashMap<(String, String, bool), Rc<HashSet<String>>> = HashMap::new();
        let id = |item: &Facts, field: &str| {
            let it = item.first(field);
            it.map(|it| it.id.to_string()).unwrap_or_default()
        };
        let columns = self.fields.as_deref().unwrap_or_default();
        let rows = rows.into_iter().map(|(mut row, here)| {
            let Some(item) = here else { return row };
            let about = (id(item, "project"), id(item, "issuetype"), is_new(item.id));
            let can = known.entry(about.clone()).or_insert_with(|| {
                let may = store.may(&about.0).ok().flatten();
                let may = may.unwrap_or_else(May::everything);
                let is_subtask = names.work_type(&about.1).is_some_and(|it| it.is_subtask);
                let form = self.newest_form(store, &about.0, &about.1, about.2);
                let mut can: HashSet<String> = match form {
                    Some(form) => {
                        let fields = form.fields.iter().filter(|it| fits(it, is_subtask));
                        fields.map(|it| it.id.clone()).collect()
                    }
                    None if may.edit => {
                        let all = columns.iter().map(|it| it.id.clone());
                        all.filter(|it| !FIXED.contains(&&**it) && !is_time(it))
                            .collect()
                    }
                    None => HashSet::new(),
                };
                for (field, is_on) in [("status", may.transition), ("assignee", may.assign)] {
                    match is_on {
                        true => drop(can.insert(field.into())),
                        false => drop(can.remove(field)),
                    }
                }
                Rc::new(can)
            });
            row.can = can.clone();
            row
        });
        rows.collect()
    }

    /// Puts what changed in the tables, just before they are drawn.
    pub(super) fn fill_tables(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        if !std::mem::take(&mut open.is_stale) || open.content.is_none() {
            return;
        }
        if open.tables.is_none() {
            let mut table = |name: &'static str, which: Which| {
                let table = cx.new(|cx| ItemTable::new(name, window, cx));
                let listening =
                    cx.subscribe_in(&table, window, move |this, _, event, window, cx| {
                        this.in_table(which, event, window, cx);
                    });
                (table, listening)
            };
            let (children, on_children) = table("Child items table", Which::Children);
            let (links, on_links) = table("Linked work items table", Which::Links);
            open.tables = Some(Tables {
                children,
                links,
                _listening: [on_children, on_links],
            });
        }
        for which in [Which::Children, Which::Links] {
            let setup = self.setup(which);
            let Some(open) = &self.open else { return };
            let rows = match which {
                Which::Children => children::rows(self, open.view.id, &setup, cx),
                Which::Links => {
                    let links = open.content.as_ref().map_or(&[][..], |it| &it.links);
                    links::rows(self, links, &setup, cx)
                }
            };
            let titles = self.titles(&setup);
            let table = open.tables.as_ref().map(|it| match which {
                Which::Children => it.children.clone(),
                Which::Links => it.links.clone(),
            });
            if let Some((table, rows)) = table.zip(rows) {
                table.update(cx, |table, cx| table.show(setup, titles, rows, cx));
            }
        }
    }

    /// What the columns are called.
    fn titles(&self, setup: &Setup) -> HashMap<String, SharedString> {
        let fields = self.fields.as_deref().unwrap_or_default();
        let title = |id: &String| {
            let title = match &**id {
                WORK => "Work".to_string(),
                RELATION => "Relation".into(),
                id => match fields.iter().find(|it| it.id == id) {
                    Some(field) => field.name.clone(),
                    None => {
                        let mut name = id.to_string();
                        name[..1].make_ascii_uppercase();
                        name
                    }
                },
            };
            (id.clone(), title.into())
        };
        setup.columns.iter().map(title).collect()
    }

    fn in_table(
        &mut self,
        which: Which,
        event: &ItemTableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ItemTableEvent::Open(key) => self.open_by_key(key, window, cx),
            ItemTableEvent::SetUp(setup) => self.set_up(which, setup, cx),
            ItemTableEvent::Remove(link) => {
                let (shell, item, link) = (self.shell.clone(), self.item(), link.clone());
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        if let Some(item) = item {
                            shell.ask_unlink(item, &link, window, cx);
                        }
                    });
                });
            }
            ItemTableEvent::Edit { item, field, at } => match &**field {
                "status" => self.choose_in(*item, *at, Shell::choose_status, window, cx),
                "assignee" => self.choose_in(*item, *at, Shell::choose_assignee, window, cx),
                field => self.edit_cell(*item, field, *at, window, cx),
            },
        }
    }

    fn choose_in(
        &mut self,
        item: u64,
        at: Bounds<Pixels>,
        choose: fn(&mut Shell, u64, &mut Window, &mut Context<Shell>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // An older click that still waits for Jira doesn't open anything over this.
        if let Some(open) = &mut self.open {
            open.going = None;
        }
        let shell = self.shell.clone();
        let at = at.bottom_left() + point(px(0.), px(4.));
        // The shell reads the panel again.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                shell.choose_at(at, choose, item, window, cx)
            });
        });
    }

    /// Opens the editor of a field of another work item, over its cell.
    fn edit_cell(
        &mut self,
        item: u64,
        field: &str,
        at: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish(cx);
        let found = {
            let store = self.copy.store.borrow();
            store.as_ref().and_then(|store| {
                let item = store.work_item(&store.key_of(item).ok()??).ok()??;
                let form = self.form_of(store, &item);
                Some((item, form))
            })
        };
        let Some((it, form)) = found else { return };
        if let Some(form) = form {
            let form = form.fields.iter().find(|it| it.id == field).cloned();
            return match form {
                Some(form) => self.open_over(&it, &form, at, window, cx),
                None => self.tell("You can't change this field here".into(), cx),
            };
        }
        let Some(about) = crate::fields::FormOf::of(&it) else {
            return;
        };
        let asking = self.ask(move |questions| questions.edit_form(item), cx);
        let field = field.to_string();
        let going = cx.spawn_in(window, async move |this, cx| {
            let answer = asking.await;
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(fields) => {
                    this.learn_form(about, fields);
                    let Some(open) = &mut this.open else { return };
                    open.is_stale = true;
                    // Someone can be typing somewhere else by now.
                    let is_busy = open.over.is_some() || open.fields.in_place.is_some();
                    if !is_busy && !is_typing(window) {
                        this.edit_cell(item, &field, at, window, cx);
                    }
                }
                Err(ApiError::Offline) => this.tell(super::editing::OFFLINE.into(), cx),
                Err(error) => this.tell(why(&error).into(), cx),
            });
        });
        // Not when someone went elsewhere, or pressed another cell, in the meantime.
        if let Some(open) = &mut self.open {
            open.going = Some(going);
        }
    }

    fn open_over(
        &mut self,
        item: &WorkItem,
        form: &FormField,
        at: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.editor_for(item, form, None, window, cx) {
            self.put_over(Some(item.id), form.name.clone(), editor, at, window, cx);
        }
    }

    fn put_over(
        &mut self,
        item: Option<u64>,
        name: String,
        editor: Entity<FieldEditor>,
        at: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let back = window.focused(cx);
        let listening = cx.subscribe_in(&editor, window, |this, editor, event, window, cx| {
            if matches!(event, FieldEvent::Changed) {
                return;
            }
            let is_it = |over: &mut Over| over.editor == *editor;
            let over = this.open.as_mut().and_then(|it| it.over.take_if(is_it));
            let Some(over) = over else { return };
            if let (FieldEvent::Save(_), Some(item)) = (event, over.item)
                && let Some(change) = editor.read(cx).change(cx)
            {
                this.save(item, change, cx);
            }
            if editor.focus_handle(cx).contains_focused(window, cx) {
                let back = over.back.as_ref().unwrap_or(&this.focus);
                back.focus(window, cx);
            }
            cx.notify();
        });
        if let Some(open) = &mut self.open {
            open.over = Some(Over {
                back,
                item,
                name,
                editor,
                at,
                scroll: open.scroll.offset(),
                _listening: listening,
            });
        }
        cx.notify();
    }

    /// What lies over the panel. It goes along when the panel scrolls.
    pub(super) fn drawn_over(&self, cx: &App) -> Option<AnyElement> {
        let open = self.open.as_ref()?;
        let over = open.over.as_ref()?;
        let at = over.at.origin + (open.scroll.offset() - over.scroll);
        let editor = div()
            .occlude()
            .w(over.at.size.width.max(px(240.)))
            .rounded(cx.theme().radius)
            .bg(cx.roles().raised)
            .child(over.editor.clone());
        let place = anchored()
            .position(at)
            .snap_to_window_with_margin(px(8.))
            .child(editor);
        // What the editor opens itself goes above it.
        let place = deferred(place).with_priority(POPUP_PRIORITY - 1);
        Some(place.into_any_element())
    }

    /// The button that chooses the columns of a table.
    pub(super) fn columns_button(&self, which: Which, cx: &mut Context<Self>) -> AnyElement {
        let id = match which {
            Which::Children => "child-columns",
            Which::Links => "link-columns",
        };
        let at = self.columns_at[which as usize].clone();
        let place = at.clone();
        let button = Button::new(id)
            .ghost()
            .xsmall()
            .icon(IconName::Columns2)
            .accessibility_label("Columns and order");
        let (panel, setup) = (cx.weak_entity(), self.setup(which));
        let titles = self.titles(&setup);
        let button = button
            .hint("Columns and order")
            .dropdown_menu(move |menu, _, _| {
                let (this, at) = (panel.clone(), at.clone());
                let choose =
                    PopupMenuItem::new("Choose columns…").on_click(move |_, window, cx| {
                        let (this, at) = (this.clone(), below(&at));
                        // The menu gives the keyboard back first.
                        window.defer(cx, move |window, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.choose_columns(which, at, window, cx);
                            });
                        });
                    });
                let menu = menu.item(choose).separator().label("Sort by");
                setup.columns.iter().fold(menu, |menu, field| {
                    let now = setup.sort.as_ref().filter(|(by, _)| by == field);
                    let now = now.map(|(_, down)| *down);
                    let name = match now {
                        Some(false) => format!("{}, up", titles[field]),
                        Some(true) => format!("{}, down", titles[field]),
                        None => titles[field].to_string(),
                    };
                    // Up, down, and then as Jira has them.
                    let next = match now {
                        None => Some((field.clone(), false)),
                        Some(false) => Some((field.clone(), true)),
                        Some(true) => None,
                    };
                    let this = panel.clone();
                    let item = PopupMenuItem::new(name).checked(now.is_some());
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            let tables = this.open.as_ref().and_then(|it| it.tables.as_ref());
                            let table = tables.map(|it| match which {
                                Which::Children => it.children.clone(),
                                Which::Links => it.links.clone(),
                            });
                            if let Some(table) = table {
                                table.update(cx, |table, cx| table.sort(next.clone(), cx));
                            }
                        });
                    }))
                })
            });
        div()
            .on_prepaint(move |bounds, _, _| place.set(bounds))
            .child(button)
            .into_any_element()
    }

    fn choose_columns(
        &mut self,
        which: Which,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish(cx);
        let mut all: Vec<Named> = {
            let fields = self.fields.as_deref().unwrap_or_default().iter();
            let fields = fields.filter(|it| {
                let custom = it.json["schema"]["custom"].as_str().unwrap_or_default();
                !NO_COLUMN.contains(&&*it.id)
                    && !custom.ends_with("textarea")
                    && !custom.ends_with("lexo-rank")
            });
            let named = fields.map(|it| Named {
                id: it.id.as_str().into(),
                name: it.name.as_str().into(),
            });
            named.collect()
        };
        all.sort_by_cached_key(|it| it.name.to_lowercase());
        let setup = self.setup(which);
        let titles = self.titles(&setup);
        let chosen = setup.columns.iter();
        let chosen = chosen.filter(|it| !which.fixed().contains(&&***it));
        let chosen: Vec<Value> = chosen
            .map(|id| json!({"id": id, "name": titles[id].as_str()}))
            .collect();
        let field = FormField {
            id: "columns".into(),
            name: "Columns".into(),
            required: false,
            kind: FieldKind::Choices(all),
            default: None,
            operations: Vec::new(),
        };
        let place = FieldPlace {
            space: String::new(),
            space_key: String::new(),
            item: None,
            is_subtask: false,
            in_panel: true,
            estimate_of: None,
            help: Rc::new(Help::default()),
        };
        let value = Value::Array(chosen);
        let editor = cx.new(|cx| FieldEditor::new(&field, &value, place, window, cx));
        let saving = cx.subscribe(&editor, move |this, editor, event, cx| {
            if let FieldEvent::Save(_) = event
                && let Ok(Value::Array(chosen)) = editor.read(cx).value(cx)
            {
                let chosen = chosen.iter().filter_map(|it| it["id"].as_str());
                this.columns_chosen(which, chosen.map(String::from).collect(), cx);
            }
        });
        // At the right end, so it stays inside the panel.
        let width = px(260.);
        let at = Bounds {
            origin: point(at.x - width, at.y),
            size: gpui_kit::size(width, px(32.)),
        };
        self.put_over(None, "Columns".into(), editor, at, window, cx);
        if let Some(open) = &mut self.open {
            open.choosing = Some(saving);
        }
    }

    /// The ones that were there keep their place, and new ones come last.
    fn columns_chosen(&mut self, which: Which, chosen: Vec<String>, cx: &mut Context<Self>) {
        let mut setup = self.setup(which);
        let is_kept = |id: &String| which.fixed().contains(&&**id) || chosen.contains(id);
        setup.columns.retain(is_kept);
        for id in &chosen {
            if !setup.columns.contains(id) {
                setup.columns.push(id.clone());
            }
        }
        if setup.columns.len() > MOST_COLUMNS {
            setup.columns.truncate(MOST_COLUMNS);
            let text = format!(
                "A table has at most {MOST_COLUMNS} columns, so the last ones are left out"
            );
            self.tell(text.into(), cx);
        }
        let columns = &setup.columns;
        setup.sort = setup.sort.filter(|(id, _)| columns.contains(id));
        self.set_up(which, &setup, cx);
        if let Some(open) = &mut self.open {
            open.is_stale = true;
        }
    }

    /// Ends what lies over the panel. Gives what someone changed there, or why that is wrong.
    pub(super) fn take_over(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(u64, String, Result<Change, String>)> {
        let over = self.open.as_mut()?.over.take()?;
        let item = over.item?;
        if let Err(wrong) = over.editor.update(cx, |editor, cx| editor.end(cx)) {
            return Some((item, over.name, Err(wrong)));
        }
        let change = over.editor.read(cx).change(cx)?;
        Some((item, over.name, Ok(change)))
    }
}

/// Whether a field can be changed in a cell. Time tracking can't, as in Jira.
fn fits(field: &FormField, is_subtask: bool) -> bool {
    can_edit(&field.kind, is_subtask) && field.kind != FieldKind::LongText && !is_time(&field.id)
}
