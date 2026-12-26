//! Which columns "All work" has. Jira keeps them, for the account or for a filter. How wide they
//! are is only known here.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, IntoElement, Role, SharedString, Task, Window,
    base::TestSupportExt,
    component::{
        Disableable, Sizable, WindowExt,
        button::Button,
        checkbox::Checkbox,
        h_flex,
        input::{Input, InputState},
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::Questions,
    jql::{Order, Query},
    model::{RefKind, Reference},
    query::{Columns, ColumnsFrom, JqlWords},
    site_changes::SiteChange,
};
use serde_json::json;

use super::AllWork;
use crate::{edit::ask, theme::ActiveRoles, ui::search_icon, waiting_dialog::WaitingDialog};

/// The setting with the columns that Jira gave last, by filter. Those of the account have an empty
/// name, and those that someone chose for the filter of someone else start with [`OURS`].
const COLUMNS: &str = "app.columns";
const WIDTHS: &str = "app.column_widths";
const MINE: &str = "";
const OURS: &str = "here:";
/// After a question about the columns that failed.
const AGAIN: Duration = Duration::from_secs(30);

/// What Jira shows on a new site, with what to call it until the fields are copied.
const USUAL: [(&str, &str); 11] = [
    ("issuetype", "Work type"),
    ("issuekey", "Key"),
    ("summary", "Summary"),
    ("assignee", "Assignee"),
    ("reporter", "Reporter"),
    ("priority", "Priority"),
    ("status", "Status"),
    ("resolution", "Resolution"),
    ("created", "Created"),
    ("updated", "Updated"),
    ("duedate", "Due date"),
];

/// A field that the site doesn't list, or not yet.
fn usual(id: &str) -> Option<Reference> {
    let (id, name) = USUAL.iter().find(|(it, _)| *it == id)?;
    Some(Reference {
        kind: RefKind::Field,
        id: id.to_string(),
        name: name.to_string(),
        json: json!({"clauseNames": [id]}),
    })
}

/// What Jirst knows of the columns.
#[derive(Default)]
pub(super) struct Known {
    all: HashMap<String, Vec<String>>,
    /// The filters whose columns Jira told since the start, and [`MINE`].
    told: HashSet<String>,
    /// Every field of the site.
    pub fields: Vec<Reference>,
    pub words: JqlWords,
}

/// The order of a query by the ids of the fields, and whether each goes down.
pub(super) fn sorts(query: &Query, id: impl Fn(&str) -> Option<String>) -> Vec<(String, bool)> {
    let order = query.order.iter().filter_map(|order| {
        let id = id(&order.field)?;
        // As Jira does without a direction.
        let goes_down = matches!(
            &*id,
            "created"
                | "updated"
                | "resolutiondate"
                | "duedate"
                | "priority"
                | "status"
                | "issuetype"
        );
        let down = order.descending.unwrap_or(goes_down);
        Some((id, down))
    });
    order.collect()
}

impl Known {
    pub fn field(&self, id: &str) -> Option<Reference> {
        let mut fields = self.fields.iter();
        fields.find(|it| it.id == id).cloned().or_else(|| usual(id))
    }

    /// The other way around from [`sorts`].
    pub fn order(&self, sorts: &[(String, bool)]) -> Vec<Order> {
        let order = sorts.iter().filter_map(|(id, down)| {
            let field = self.field(id)?;
            // The words have quotes where a query needs them.
            let name = self.words.sorts_by(&field)?.trim_matches('"').to_string();
            Some(Order {
                field: name,
                descending: Some(*down),
            })
        });
        order.collect()
    }
}

impl AllWork {
    /// The filter that is open, if it is one of Jira.
    pub(super) fn filter(&self) -> Option<&Reference> {
        let id = self.search.filter()?;
        self.filters.iter().find(|it| it.id == id)
    }

    /// Whether the columns of the open filter are someone else's.
    pub(super) fn is_theirs(&self) -> bool {
        self.filter()
            .is_some_and(|it| it.json["isWritable"] == false)
    }

    /// Where the columns on screen come from.
    fn columns_from(&self) -> String {
        let Some(id) = self.search.filter() else {
            return MINE.into();
        };
        let ours = format!("{OURS}{id}");
        match () {
            () if self.is_theirs() && self.columns.all.contains_key(&ours) => ours,
            () if self.columns.all.contains_key(id) => id.into(),
            () => MINE.into(),
        }
    }

    fn column_ids(&self) -> Vec<String> {
        let ids = self.columns.all.get(&self.columns_from()).cloned();
        let ids = ids.filter(|ids| !ids.is_empty());
        ids.unwrap_or_else(|| USUAL.iter().map(|(id, _)| id.to_string()).collect())
    }

    /// Reads what was chosen here before.
    pub(super) fn read_columns(&mut self, cx: &mut Context<Self>) {
        let store = self.copy.store.borrow();
        let Some(store) = store.as_ref() else { return };
        let setting = |name| store.setting(name).ok().flatten();
        let all = setting(COLUMNS).and_then(|all| serde_json::from_str(&all).ok());
        self.columns.all = all.unwrap_or_default();
        let widths = setting(WIDTHS).and_then(|all| serde_json::from_str(&all).ok());
        let widths: HashMap<String, f32> = widths.unwrap_or_default();
        self.table
            .update(cx, |table, cx| table.set_widths(widths, cx));
    }

    /// Puts the columns in the table.
    pub(super) fn show_columns(&mut self, cx: &mut Context<Self>) {
        let ids = self.column_ids().into_iter();
        let fields: Vec<_> = ids.filter_map(|id| self.columns.field(&id)).collect();
        let sortable = fields.iter().filter(|field| {
            // These are the ones that Jira has a word for.
            self.columns.words.sorts_by(field).is_some()
        });
        let sortable = sortable.map(|field| field.id.clone()).collect();
        let fixed = self.why_fixed(cx);
        self.table.update(cx, |table, cx| {
            table.set_columns(fields, sortable, fixed, cx)
        });
    }

    /// Why nobody can change the columns now. Those of someone else's filter are only here.
    pub(super) fn why_fixed(&self, cx: &App) -> Option<SharedString> {
        if self.is_theirs() {
            return None;
        }
        if self.is_offline(cx) {
            return Some("Changing columns needs a connection".into());
        }
        // What was saved here can be old, and a change sends the whole list.
        let from = self.search.filter().unwrap_or(MINE);
        (!self.columns.told.contains(from))
            .then(|| "Jira hasn't told yet which columns these are".into())
    }

    /// Asks Jira for the columns of the open search, until there is an answer. Waits while a change
    /// is on its way, because the answer could be from before it.
    pub(super) fn ask_columns(&mut self, cx: &mut Context<Self>) {
        if self.sending > 0 {
            self.asks_after = true;
            return;
        }
        let filter = self.search.filter().map(String::from);
        self.asking_columns = cx.spawn(async move |this, cx| {
            loop {
                let of = filter.clone();
                let columns = move |jira: &dyn Questions| jira.columns(of.as_deref());
                let asking = this.update(cx, |this, cx| ask(this.questions(cx), columns, cx));
                let Ok(asking) = asking else { return };
                if let Ok(columns) = asking.await {
                    let _ = this.update(cx, |this, cx| this.told_columns(filter, columns, cx));
                    return;
                }
                // The last ones stay, and can't be changed.
                cx.background_executor().timer(AGAIN).await;
            }
        });
    }

    fn told_columns(&mut self, of: Option<String>, columns: Columns, cx: &mut Context<Self>) {
        let known = &mut self.columns;
        match columns.from {
            ColumnsFrom::Filter(id) => _ = known.all.insert(id, columns.fields),
            ColumnsFrom::Mine => {
                // The filter has none of its own any more.
                of.as_ref().map(|id| known.all.remove(id));
                known.all.insert(MINE.into(), columns.fields);
                known.told.insert(MINE.into());
            }
        }
        known.told.extend(of);
        self.save_columns();
        self.show_columns(cx);
    }

    fn save_columns(&self) {
        let all = json!(self.columns.all).to_string();
        self.set(COLUMNS, all);
    }

    pub(super) fn save_widths(&self, cx: &mut Context<Self>) {
        let widths = json!(self.table.read(cx).widths(cx)).to_string();
        self.set(WIDTHS, widths);
    }

    /// Someone put the columns of the table in another order, or took one away. They show at once,
    /// and go back when Jira refuses.
    pub(super) fn columns_changed(&mut self, cx: &mut Context<Self>) {
        let fields = self.table.read(cx).fields(cx).iter();
        let mut now: Vec<String> = fields.map(|it| it.id.clone()).collect();
        // An older answer doesn't undo this.
        self.asking_columns = Task::ready(());
        // The table can't show a field that isn't copied yet, but Jira keeps it.
        for (at, id) in self.column_ids().into_iter().enumerate() {
            if self.columns.field(&id).is_none() {
                now.insert(at.min(now.len()), id);
            }
        }
        let from = match (self.search.filter(), self.is_theirs()) {
            (Some(id), true) => format!("{OURS}{id}"),
            // It gets its own columns, also when it showed the defaults until now.
            (Some(id), false) => id.into(),
            (None, _) => MINE.into(),
        };
        let was = self.columns.all.insert(from.clone(), now.clone());
        if from.starts_with(OURS) {
            return self.save_columns();
        }
        let change = change(&from, Some(now.clone()));
        let questions = self.questions(cx);
        // One after the other, so the last one wins.
        let before = std::mem::replace(&mut self.sending_columns, Task::ready(()));
        self.sending += 1;
        self.sending_columns = cx.spawn(async move |this, cx| {
            before.await;
            let sending = cx.background_spawn(async move {
                let offline = jirst_core::site_changes::ChangeError::Offline;
                questions.ok_or(offline)?.change(&change)
            });
            let answer = sending.await;
            let _ = this.update(cx, |this, cx| {
                this.sending -= 1;
                // What Jira refused can have been built on something else that it refused.
                let asks = std::mem::take(&mut this.asks_after) || answer.is_err();
                if asks {
                    this.ask_columns(cx);
                }
                cx.notify();
                let Err(error) = answer else {
                    return this.save_columns();
                };
                // Someone can have moved another one since.
                if this.columns.all.get(&from) == Some(&now) {
                    match was {
                        Some(was) => _ = this.columns.all.insert(from, was),
                        None => _ = this.columns.all.remove(&from),
                    }
                    this.show_columns(cx);
                }
                let text = format!("The columns are as they were. {error}");
                let _ = this.shell.update(cx, |shell, cx| shell.say(text, cx));
            });
        });
    }

    /// The dialog to choose columns in.
    pub(super) fn configure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut all: Vec<Reference> = self.columns.fields.clone();
        all.retain(|it| it.json["navigable"] != false);
        for id in self.column_ids() {
            if !all.iter().any(|it| it.id == id) {
                all.extend(self.columns.field(&id));
            }
        }
        all.sort_by_cached_key(|it| it.name.to_lowercase());
        let chosen = self.column_ids();
        let filter = self.search.filter().map(String::from);
        let for_filter = self.columns_from() != MINE || self.is_theirs();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search fields"));
        let mine = self.columns.all.get(MINE).cloned();
        let mine = mine.filter(|_| self.columns.told.contains(MINE));
        let now = Chosen::new(chosen);
        // A filter without its own columns starts with what it shows now.
        let other = match for_filter {
            true => mine.map(Chosen::new),
            false => Some(now.clone()),
        };
        let choice = cx.new(|cx| {
            cx.observe(&search, |_, _, cx| cx.notify()).detach();
            Choice {
                all,
                now,
                other,
                filter: filter.map(|id| (id, for_filter)),
                is_theirs: self.is_theirs(),
                search: search.clone(),
            }
        });
        let this = cx.weak_entity();
        let (content, pressed, changed) = (choice.clone(), choice.clone(), choice.clone());
        let restoring = this.clone();
        let dialog = cx.new(|cx| {
            cx.observe(&choice, |_, _, cx| cx.notify()).detach();
            WaitingDialog::new(
                self.shell.clone(),
                "Configure columns",
                "Save",
                move |dialog, _, cx| draw(&content, &restoring, dialog, cx),
                move |dialog, window, cx| {
                    let (from, ids) = {
                        let choice = pressed.read(cx);
                        (choice.from(), choice.now.ids.clone())
                    };
                    if ids.is_empty() {
                        let text = "Choose at least one column";
                        return dialog.set_wrong("columns", Some(text.into()), cx);
                    }
                    save(&this, from, Some(ids), dialog, window, cx);
                },
                cx,
            )
            .field("columns", search.focus_handle(cx))
            .changed_when(move |cx| {
                let choice = changed.read(cx);
                choice.now.ids != choice.now.was
            })
        });
        WaitingDialog::open(&dialog, window, cx);
    }

    fn columns_are(&mut self, from: String, ids: Option<Vec<String>>, cx: &mut Context<Self>) {
        match ids {
            Some(ids) => _ = self.columns.all.insert(from, ids),
            None => _ = self.columns.all.remove(&from),
        }
        self.save_columns();
        self.show_columns(cx);
        // After "Restore defaults" only Jira knows them.
        self.ask_columns(cx);
    }
}

/// `None` goes back to the defaults.
fn change(from: &str, ids: Option<Vec<String>>) -> SiteChange {
    match from {
        MINE => SiteChange::MyColumns(ids.unwrap_or_default()),
        id => SiteChange::FilterColumns {
            id: id.into(),
            columns: ids,
        },
    }
}

fn save(
    all_work: &gpui_kit::WeakEntity<AllWork>,
    from: String,
    ids: Option<Vec<String>>,
    dialog: &mut WaitingDialog,
    window: &mut Window,
    cx: &mut Context<WaitingDialog>,
) {
    let all_work = all_work.clone();
    if from.starts_with(OURS) {
        window.close_dialog(cx);
        let _ = all_work.update(cx, |it, cx| it.columns_are(from, ids, cx));
        return;
    }
    let change = change(&from, ids.clone());
    let done = move |_: &mut crate::shell::Shell,
                     _: Option<String>,
                     _: &mut Window,
                     cx: &mut Context<crate::shell::Shell>| {
        // It asks the shell what it can ask.
        cx.defer(move |cx| {
            let _ = all_work.update(cx, |it, cx| it.columns_are(from, ids, cx));
        });
    };
    dialog.send(change, done, window, cx);
}

/// The columns of a filter or of the person.
#[derive(Clone)]
struct Chosen {
    was: Vec<String>,
    ids: Vec<String>,
}

impl Chosen {
    fn new(ids: Vec<String>) -> Chosen {
        Chosen {
            was: ids.clone(),
            ids,
        }
    }
}

/// What someone chooses in the dialog.
struct Choice {
    /// By name.
    all: Vec<Reference>,
    now: Chosen,
    /// Those of the button that isn't chosen. `None` while they aren't known.
    other: Option<Chosen>,
    /// The open filter, and whether this is about its columns and not about the person's own.
    filter: Option<(String, bool)>,
    is_theirs: bool,
    search: Entity<InputState>,
}

impl Choice {
    fn from(&self) -> String {
        match &self.filter {
            Some((id, true)) if self.is_theirs => format!("{OURS}{id}"),
            Some((id, true)) => id.clone(),
            _ => MINE.into(),
        }
    }

    fn flip(&mut self, id: &str) {
        let ids = &mut self.now.ids;
        match ids.iter().position(|it| it == id) {
            Some(at) => _ = ids.remove(at),
            None => ids.push(id.into()),
        }
    }
}

fn draw(
    choice: &Entity<Choice>,
    all_work: &gpui_kit::WeakEntity<AllWork>,
    dialog: &WaitingDialog,
    cx: &mut Context<WaitingDialog>,
) -> AnyElement {
    let is_locked = dialog.is_locked();
    let it = choice.read(cx);
    let typed = it.search.read(cx).value().to_lowercase();
    let muted = cx.roles().text_muted;
    let whose = it.filter.as_ref().map(|(_, for_filter)| {
        let on = *for_filter;
        let button = |id: &'static str, label: &'static str, for_filter: bool| {
            let choice = choice.clone();
            // Only one of them is saved, so a change to the other one can't be left behind.
            let is_changed = it.now.ids != it.now.was;
            let why_not = match on == for_filter {
                true => None,
                false if is_changed => Some("Save or undo your changes first"),
                false if it.other.is_none() => Some("Jira hasn't told yet which columns you have"),
                false => None,
            };
            let button = Button::new(id).small().label(label);
            let button = button.disabled(is_locked || why_not.is_some());
            let button = button.when_some(why_not, |button, why| button.tooltip(why));
            crate::ui::chosen(button, on == for_filter, cx).on_click(move |_, _, cx| {
                choice.update(cx, |it, cx| {
                    if let Some((_, now)) = &mut it.filter
                        && *now != for_filter
                        && let Some(other) = &mut it.other
                    {
                        *now = for_filter;
                        std::mem::swap(&mut it.now, other);
                        cx.notify();
                    }
                });
            })
        };
        h_flex()
            .gap_1()
            .child(button("columns-filter", "This filter", true))
            .child(button("columns-mine", "My defaults", false))
    });
    let about = match &it.filter {
        Some((_, true)) if it.is_theirs => "This filter is someone else's, so only you see these.",
        Some((_, true)) => "Everyone who opens this filter gets these columns.",
        _ => "You get these for every search and filter without columns of its own.",
    };
    // Those that were chosen come first, in their order. A row stays there when its tick goes.
    let chosen = it.now.was.iter();
    let chosen = chosen.filter_map(|id| it.all.iter().find(|field| field.id == *id));
    let others = it
        .all
        .iter()
        .filter(|field| !it.now.was.contains(&field.id));
    let fits = |field: &&Reference| field.name.to_lowercase().contains(&typed);
    let rows = chosen.chain(others).filter(fits).map(|field| {
        let (choice, id) = (choice.clone(), field.id.clone());
        Checkbox::new(SharedString::from(format!("choose-{}", field.id)))
            .label(field.name.clone())
            .checked(it.now.ids.contains(&field.id))
            .disabled(is_locked)
            .on_change(move |_, _, cx| {
                choice.update(cx, |choice, cx| {
                    choice.flip(&id);
                    cx.notify();
                });
            })
    });
    let rows: Vec<_> = rows.collect();
    let is_empty = rows.is_empty();
    let list = v_flex()
        .id("choose-columns")
        .role(Role::Group)
        .aria_label("Columns")
        .h(px(300.))
        .gap_2()
        .py_1()
        .children(rows)
        .when(is_empty, |list| {
            list.child(
                div()
                    .text_color(muted)
                    .child("No field has this in its name"),
            )
        })
        .test_support()
        .overflow_y_scrollbar();
    let wrong = dialog
        .wrong("columns")
        .map(|text| crate::ui::problem(text, cx));
    let (from, all_work) = (it.from(), all_work.clone());
    let restore = Button::new("restore-columns")
        .small()
        .label("Restore defaults")
        .disabled(is_locked)
        .on_click(cx.listener(move |dialog, _, window, cx| {
            save(&all_work, from.clone(), None, dialog, window, cx);
        }));
    v_flex()
        .gap_3()
        .text_sm()
        .children(whose)
        .child(div().text_color(muted).child(about))
        .child(
            Input::new(&it.search)
                .aria_label("Search fields")
                .prefix(search_icon(cx))
                .disabled(is_locked),
        )
        .child(list)
        .children(wrong)
        .child(h_flex().child(restore))
        .into_any_element()
}
