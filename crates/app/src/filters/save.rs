//! What someone does with a filter: save it, share it, star it, copy it, give it away or delete it.

use std::rc::Rc;

use gpui_kit::{
    App, ClipboardItem, Context, Entity, SharedString, WeakEntity, Window,
    assets::IconName,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        menu::{PopupMenu, PopupMenuItem},
    },
    prelude::*,
};
use jirst_core::{
    ask::FieldKind,
    edits::Person,
    jql::{Clause, Value as Word, parse},
    model::Reference,
    site_changes::{FilterForm, SiteChange},
};
use serde_json::Value;

use crate::{
    all_work::{Base, Search},
    create_board::Start,
    releases::{
        OFFLINE,
        dialog::{Form, Kind, Row, Values, text},
        done,
    },
    screens::Screen,
    share::{Shared, shares_in},
    shell::Shell,
    theme::ActiveRoles,
    waiting_dialog::WaitingDialog,
};

/// The star of a filter, to press.
pub fn star(id: &str, filter: &Reference, is_offline: bool, cx: &App) -> Button {
    let roles = cx.roles();
    let is_on = filter.json["favourite"] == true;
    let (label, icon) = match is_on {
        true => (
            "Remove star",
            Icon::new(IconName::StarFill).text_color(roles.star),
        ),
        false => (
            "Star this filter",
            Icon::new(IconName::Star).text_color(roles.line_input),
        ),
    };
    Button::new(SharedString::from(format!("{id}-{}", filter.id)))
        .ghost()
        .small()
        .icon(icon)
        .tooltip(if is_offline { OFFLINE } else { label })
        .disabled(is_offline)
        .accessibility_label(format!("{label}: {}", filter.name))
}

fn is_yours(filter: &Reference, me: &str) -> bool {
    filter.json["owner"]["accountId"] == *me
}

pub fn can_change(filter: &Reference) -> bool {
    filter.json["isWritable"] != false
}

/// Whether a query uses this filter. Then what it finds changes with it.
fn uses(clause: &Clause, filter: &Reference) -> bool {
    match clause {
        Clause::And(all) | Clause::Or(all) => all.iter().any(|it| uses(it, filter)),
        Clause::Not(it) => uses(it, filter),
        Clause::Term { field, value, .. } => {
            let names = ["filter", "savedfilter", "request", "searchrequest"];
            names.contains(&&*field.to_lowercase()) && says(value, filter)
        }
        Clause::History { .. } => false,
    }
}

fn says(value: &Word, filter: &Reference) -> bool {
    match value {
        Word::List(all) => all.iter().any(|it| says(it, filter)),
        Word::Word(text) | Word::Quoted(text) => {
            *text == filter.id || text.eq_ignore_ascii_case(&filter.name)
        }
        _ => false,
    }
}

fn form(values: &Values, jql: String) -> FilterForm {
    FilterForm {
        name: text(values, "name"),
        description: text(values, "description"),
        jql,
        viewers: shares_in(values, "viewers"),
        editors: shares_in(values, "editors"),
    }
}

impl Shell {
    fn filter(&self, id: &str) -> Option<Reference> {
        self.filters.iter().find(|it| it.id == id).cloned()
    }

    fn filter_url(&self, id: &str) -> String {
        format!("{}/issues/?filter={id}", self.session().credentials.site)
    }

    fn can_give_away(&self, filter: &Reference) -> bool {
        let is_admin = self.may_on_site().is_some_and(|may| may.administer);
        is_yours(filter, &self.me().id) || is_admin
    }

    /// Reads the filters again, for everything that shows them.
    pub(crate) fn filters_changed(&mut self, cx: &mut Context<Self>) {
        self.filters = self.copy.filters();
        self.rows = self.make_rows();
        self.tell_for_you(cx);
        cx.notify();
        let views = (self.screens.hidden_all_work(), self.screens.filters_page());
        // One of them can be what asked for this, and then it is busy.
        cx.defer(move |cx| {
            if let Some(all_work) = views.0 {
                all_work.update(cx, |it, cx| it.filters_changed(cx));
            }
            if let Some(page) = views.1 {
                page.update(cx, |it, cx| it.read(cx));
            }
        });
    }

    /// Whether "All work" shows this filter now.
    pub(crate) fn is_filter_open(&self, id: &str, cx: &App) -> bool {
        let open = self.screens.all_work();
        open.is_some_and(|it| it.read(cx).open_filter() == Some(id))
    }

    /// Opens a filter in "All work".
    pub(crate) fn open_filter(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(filter) = self.filter(id) else {
            return;
        };
        self.go(Screen::AllWork, window, cx);
        let Some(all_work) = self.screens.all_work() else {
            return;
        };
        let search = Search {
            jql: filter.json["jql"].as_str().unwrap_or_default().into(),
            base: Some(Base::Filter(filter.id)),
        };
        // It asks the shell things while it opens.
        window.defer(cx, move |window, cx| {
            all_work.update(cx, |it, cx| it.search(search, window, cx));
        });
    }

    /// Shows the star at once. It goes back when Jira refuses.
    pub(crate) fn star_filter(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(filter) = self.filter(id).filter(|_| !self.is_offline()) else {
            return;
        };
        let on = filter.json["favourite"] != true;
        self.star_presses += 1;
        let press = self.star_presses;
        let id = filter.id.clone();
        self.copy.starring.borrow_mut().insert(id.clone(), on);
        self.filters_changed(cx);
        let title = match on {
            true => format!("Star {}", filter.name),
            false => format!("Remove the star of {}", filter.name),
        };
        let before = std::mem::replace(&mut self.sending_stars, gpui_kit::Task::ready(()));
        self.sending_stars = cx.spawn(async move |this, cx| {
            // One after the other, so the last one wins.
            before.await;
            let change = SiteChange::StarFilter { id: id.clone(), on };
            let sending = this.update(cx, |shell, cx| shell.change_site(title, change, cx));
            let Ok(sending) = sending else { return };
            sending.await;
            let _ = this.update(cx, |shell, cx| {
                // Someone can have pressed one again since. Then it ends with that one.
                if shell.star_presses == press {
                    shell.copy.starring.borrow_mut().clear();
                }
                shell.filters_changed(cx);
            });
        });
    }

    fn filter_rows(&self, name: &str, description: &str, filter: Option<&Reference>) -> Vec<Row> {
        let mut rows = vec![
            Row::line("name", "Name", name),
            Row {
                required: false,
                kind: Kind::Text,
                ..Row::line("description", "Description", description)
            },
        ];
        rows.extend(self.sharing_rows(Shared {
            what: "filter",
            json: filter.map(|it| &it.json),
            url: filter.map(|it| self.filter_url(&it.id)).unwrap_or_default(),
            warns: None,
        }));
        rows
    }

    /// Saves a query as a new filter, and opens that with `opens`.
    pub(crate) fn create_filter(
        &mut self,
        title: &'static str,
        (name, description, jql): (&str, &str, String),
        opens: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form_of = Form {
            title: title.into(),
            // The first word, as in the other dialogs.
            button: title.split(' ').next().unwrap_or(title),
            is_danger: false,
            about: None,
            rows: self.filter_rows(name, description, None),
        };
        let make = move |values: &Values| SiteChange::CreateFilter(form(values, jql.clone()));
        let made = move |shell: &mut Shell,
                         id: Option<String>,
                         values: &Values,
                         window: &mut Window,
                         cx: &mut Context<Shell>| {
            shell.filters_changed(cx);
            shell.notify(done(format!("Saved {}", text(values, "name"))), cx);
            if let Some(id) = id.filter(|_| opens) {
                shell.open_filter(&id, window, cx);
            }
        };
        self.ask("", form_of, make, made, window, cx);
    }

    pub(crate) fn copy_filter(
        &mut self,
        filter: &Reference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let jql = filter.json["jql"].as_str().unwrap_or_default().to_string();
        let name = format!("Copy of {}", filter.name);
        let description = filter.json["description"].as_str().unwrap_or_default();
        self.create_filter("Copy filter", (&name, description, jql), false, window, cx);
    }

    /// Its name, description and who can see it.
    pub(crate) fn edit_filter(
        &mut self,
        filter: &Reference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = FilterForm::of(&filter.json);
        let form_of = Form {
            title: format!("Edit {}", filter.name),
            button: "Save",
            is_danger: false,
            about: None,
            rows: self.filter_rows(&from.name, &from.description, Some(filter)),
        };
        let id = filter.id.clone();
        let make = move |values: &Values| SiteChange::EditFilter {
            id: id.clone(),
            from: from.clone(),
            to: form(values, from.jql.clone()),
        };
        let saved = |shell: &mut Shell, _, _: &Values, _: &mut Window, cx: &mut Context<_>| {
            shell.filters_changed(cx);
        };
        self.ask("", form_of, make, saved, window, cx);
    }

    /// Gives a filter another query. `was` is the one that someone started from. There is nothing
    /// to fill in, so the dialog opens only when Jira says something. Until then someone has to
    /// keep it.
    pub(crate) fn save_query(
        &mut self,
        filter: &Reference,
        was: String,
        jql: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<WaitingDialog> {
        let from = FilterForm {
            jql: was,
            ..FilterForm::of(&filter.json)
        };
        let to = FilterForm {
            jql: jql.clone(),
            ..from.clone()
        };
        let id = filter.id.clone();
        // What someone else saved, when that is what they want.
        let theirs = Rc::new(std::cell::RefCell::new(None::<String>));
        let filled = theirs.clone();
        let press = move |dialog: &mut WaitingDialog, window: &mut Window, cx: &mut Context<_>| {
            let mut to = to.clone();
            let is_theirs = theirs.borrow().is_some();
            if let Some(jql) = theirs.borrow().clone() {
                to.jql = jql;
            }
            let (id, from, jql) = (id.clone(), from.clone(), to.jql.clone());
            let saved_id = id.clone();
            let change = SiteChange::EditFilter { id, from, to };
            let saved =
                move |shell: &mut Shell, _, window: &mut Window, cx: &mut Context<Shell>| {
                    shell.filters_changed(cx);
                    if let Some(all_work) = shell.screens.hidden_all_work() {
                        window.defer(cx, move |window, cx| {
                            all_work.update(cx, |it, cx| {
                                it.saved(&saved_id, jql, is_theirs, window, cx)
                            });
                        });
                    }
                };
            dialog.send(change, saved, window, cx);
        };
        let (shell, title) = (cx.weak_entity(), format!("Save {}", filter.name));
        let content = |_: &WaitingDialog, _: &Window, _: &mut Context<_>| {
            gpui_kit::div()
                .text_sm()
                .child("Everyone who uses this filter gets the new query.")
                .into_any_element()
        };
        let dialog = cx.new(|cx| {
            WaitingDialog::new(shell, title, "Save", content, press, cx).fill(
                move |theirs, _, _| {
                    *filled.borrow_mut() = theirs["jql"].as_str().map(String::from);
                },
            )
        });
        let to_press = dialog.clone();
        // It asks the shell for Jira, and that is busy now.
        window.defer(cx, move |window, cx| {
            to_press.update(cx, |dialog, cx| dialog.press(window, cx));
        });
        dialog
    }

    fn give_filter(&mut self, filter: &Reference, window: &mut Window, cx: &mut Context<Self>) {
        let owner = filter.json["owner"]["displayName"].as_str();
        let about = owner.map(|it| {
            format!("{it} owns it now. After this, you only see it if it's shared with you.")
        });
        let form = Form {
            title: format!("Change the owner of {}", filter.name),
            button: "Change owner",
            is_danger: false,
            about,
            rows: vec![Row {
                kind: Kind::Field(FieldKind::Person),
                value: Value::Null,
                ..Row::line("owner", "New owner", "")
            }],
        };
        let id = filter.id.clone();
        let make = move |values: &Values| {
            let to = values.get("owner").and_then(Person::of);
            SiteChange::GiveFilter {
                id: id.clone(),
                to: to.map(|it| it.id).unwrap_or_default(),
            }
        };
        let name = filter.name.clone();
        let given = move |shell: &mut Shell,
                          _,
                          values: &Values,
                          _: &mut Window,
                          cx: &mut Context<Shell>| {
            shell.filters_changed(cx);
            let to = values.get("owner").and_then(Person::of);
            let to = to.map(|it| it.name).unwrap_or_default();
            shell.notify(done(format!("{to} owns {name} now")), cx);
        };
        self.ask("", form, make, given, window, cx);
    }

    /// What on this computer stops working without a filter.
    fn users_of(&self, filter: &Reference) -> Vec<String> {
        let store = self.copy.store.borrow();
        let Some(store) = store.as_ref() else {
            return Vec::new();
        };
        let mut users = Vec::new();
        for board in &self.boards {
            let settings = store.board_settings(&board.id).ok().flatten();
            if settings.is_some_and(|it| it.filter_id.as_deref() == Some(&*filter.id)) {
                // The board can have another one by now, so that is for Jira to say.
                let name = &board.name;
                users.push(format!(
                    "The board {name} uses this filter, and then Jira refuses to delete it."
                ));
            }
            let view = store.board_view(&board.id).unwrap_or_default();
            let in_lanes = view.queries.iter().any(|it| {
                let query = parse(&it.jql).ok().and_then(|it| it.clause);
                query.is_some_and(|clause| uses(&clause, filter))
            });
            if in_lanes {
                let text = format!("Swimlanes of the board {} use this filter.", board.name);
                users.push(text);
            }
        }
        users
    }

    pub(crate) fn delete_filter(
        &mut self,
        filter: &Reference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut about = self.users_of(filter);
        about.push("Its work items stay. This can't be undone.".into());
        let form = Form {
            title: format!("Delete {}", filter.name),
            button: "Delete",
            is_danger: true,
            about: Some(about.join(" ")),
            rows: Vec::new(),
        };
        let (id, name) = (filter.id.clone(), filter.name.clone());
        let make = move |_: &Values| SiteChange::DeleteFilter { id: id.clone() };
        let gone =
            move |shell: &mut Shell, _, _: &Values, _: &mut Window, cx: &mut Context<Shell>| {
                shell.filters_changed(cx);
                shell.notify(done(format!("Deleted {name}")), cx);
            };
        self.ask("", form, make, gone, window, cx);
    }
}

type Act = fn(&mut Shell, &Reference, &mut Window, &mut Context<Shell>);

/// What can be done with a filter, on the page Filters and in "All work".
pub fn filter_menu(
    menu: PopupMenu,
    shell: &WeakEntity<Shell>,
    filter: &Reference,
    cx: &App,
) -> PopupMenu {
    let Some(this) = shell.upgrade() else {
        return menu;
    };
    let this = this.read(cx);
    let is_offline = this.is_offline();
    let mut acts: Vec<(&'static str, Act)> = Vec::new();
    if can_change(filter) {
        acts.push(("Edit details…", Shell::edit_filter));
    }
    acts.push(("Copy…", Shell::copy_filter));
    acts.push(("Create board…", |shell, filter, window, cx| {
        shell.create_board(Start::Filter(filter.id.clone()), window, cx);
    }));
    let mut last: Vec<(&'static str, Act)> = Vec::new();
    if this.can_give_away(filter) {
        acts.push(("Change owner…", Shell::give_filter));
        last.push(("Delete…", Shell::delete_filter));
    }
    let item = |(label, act): (&'static str, Act)| {
        let (shell, filter) = (shell.clone(), filter.clone());
        let item = PopupMenuItem::new(label).disabled(is_offline);
        item.on_click(move |_, window, cx| {
            let _ = shell.update(cx, |shell, cx| act(shell, &filter, window, cx));
        })
    };
    let url = this.filter_url(&filter.id);
    let subscriptions = format!(
        "{}/secure/ViewSubscriptions.jspa?filterId={}",
        this.session().credentials.site,
        filter.id
    );
    let copy = {
        let (shell, url) = (shell.clone(), url.clone());
        PopupMenuItem::new("Copy link").on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
            let _ = shell.update(cx, |shell, cx| {
                shell.notify(done("Copied the link".into()), cx)
            });
        })
    };
    let browse = |label: &'static str, url: String| {
        PopupMenuItem::new(label).on_click(move |_, _, cx| cx.open_url(&url))
    };
    let menu = menu.when(is_offline, |menu| menu.label(OFFLINE));
    let menu = acts.into_iter().map(item).fold(menu, PopupMenu::item);
    let menu = menu
        .separator()
        .item(copy)
        .item(browse("Open in browser", url))
        .item(browse("Subscriptions in browser", subscriptions));
    match last.is_empty() {
        true => menu,
        false => last
            .into_iter()
            .map(item)
            .fold(menu.separator(), PopupMenu::item),
    }
}
