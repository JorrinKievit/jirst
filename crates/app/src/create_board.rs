//! Making a board, from a filter or from spaces, and deleting one.

#[cfg(test)]
mod tests;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, IntoElement, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable, h_flex,
        live_region::LiveRegion,
        radio::{Radio, RadioGroup},
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    ask::FieldKind,
    facts::Named,
    jql::parse,
    model::Reference,
    site_changes::{BoardForm, BoardFrom, SiteChange, filter_name, query_for},
};
use serde_json::{Value, json};

use crate::{
    fields::{FieldEditor, FieldEvent},
    releases::{
        dialog::{Filled, Form, Kind, Row, Values, chosen, field_place, listen, text},
        done,
    },
    shell::Shell,
    theme::ActiveRoles,
    waiting_dialog::WaitingDialog,
};

/// What a new board starts with.
pub enum Start {
    /// The space of the open screen, if it has one.
    Here,
    Space(String),
    Filter(String),
}

fn value(it: &Named) -> Value {
    json!({"id": &*it.id, "name": &*it.name})
}

fn named(it: &Reference) -> Named {
    Named {
        id: it.id.as_str().into(),
        name: it.name.as_str().into(),
    }
}

/// The place of a board that is under nobody's space.
fn yourself() -> Named {
    Named {
        id: "".into(),
        name: "Only under your name".into(),
    }
}

fn is_software(space: &Reference) -> bool {
    space.json["projectTypeKey"] == "software"
}

fn is_team_managed(space: &Reference) -> bool {
    space.json["simplified"] == true
}

/// Ids of what was chosen in a list.
fn ids(value: &Value) -> Vec<String> {
    let all = value.as_array().into_iter().flatten();
    all.filter_map(|it| Some(it["id"].as_str()?.into()))
        .collect()
}

/// A board from spaces that someone tried to make.
struct Tried {
    name: String,
    spaces: Vec<String>,
    /// The filter that it was sent with, which an earlier try had made.
    filter: Option<String>,
}

/// The fields. What isn't on screen keeps what someone chose.
struct Fields {
    name: Filled,
    spaces: Filled,
    filter: Filled,
    place: Filled,
    is_scrum: Cell<bool>,
    from_filter: Cell<bool>,
    /// What `from_filter` was at first.
    started_from_filter: bool,
    /// Every space that the board can be about.
    copied: Vec<Reference>,
    /// Whether someone said where the board goes.
    is_placed: Cell<bool>,
    filters: Vec<Reference>,
    may_share: bool,
    /// The last try. Jira can have the filter of that one, and not the board.
    tried: RefCell<Option<Tried>>,
}

impl Fields {
    /// In the order on screen.
    fn shown(&self) -> [&Filled; 3] {
        let from = match self.from_filter.get() {
            true => &self.filter,
            false => &self.spaces,
        };
        [&self.name, from, &self.place]
    }

    fn is_changed(&self, cx: &App) -> bool {
        let all = [&self.name, &self.spaces, &self.filter, &self.place];
        self.is_scrum.get()
            || self.from_filter.get() != self.started_from_filter
            || all.into_iter().any(|it| it.is_changed(cx))
    }

    /// What someone has to know about the filter that they chose.
    fn about_filter(&self, shell: Option<&Shell>, cx: &App) -> Vec<SharedString> {
        let chosen = self.filter.peek(cx);
        let id = chosen["id"].as_str();
        let Some(filter) = self.filters.iter().find(|it| Some(&*it.id) == id) else {
            return Vec::new();
        };
        let json = &filter.json;
        let mut notes = Vec::new();
        let lists = ["sharePermissions", "editPermissions"];
        if lists.iter().all(|list| !json[*list][0].is_object()) {
            notes.push("Only you will see this board, because the filter is private".into());
        }
        let query = parse(json["jql"].as_str().unwrap_or_default()).ok();
        let names = shell.and_then(|shell| shell.board_area.read(cx).names());
        let is_ranked = query.zip(names).map(|(it, names)| it.is_by_rank(names));
        if is_ranked == Some(false) {
            notes.push(
                "Work items on this board can't be put in another order, because the filter \
                 isn't ordered by rank"
                    .into(),
            );
        }
        notes
    }

    fn draw(
        &self,
        this: &Rc<Fields>,
        dialog: &WaitingDialog,
        window: &Window,
        cx: &mut Context<WaitingDialog>,
    ) -> AnyElement {
        let is_locked = dialog.is_locked();
        let kinds = choice(
            "Board type",
            [
                "Kanban, for work that keeps coming in",
                "Scrum, for work in sprints",
            ],
            self.is_scrum.get(),
            is_locked,
            this,
            |this| &this.is_scrum,
            cx,
        );
        let from = choice(
            "What it shows",
            ["Everything in one or more spaces", "What a filter finds"],
            self.from_filter.get(),
            is_locked,
            this,
            |this| &this.from_filter,
            cx,
        );
        let [name, chosen, place] = self.shown();
        let about = match self.from_filter.get() {
            true => {
                let shell = dialog.shell();
                self.about_filter(shell.as_ref().map(|it| it.read(cx)), cx)
            }
            false => vec![self.about_spaces(cx)],
        };
        // They come after a choice, away from where the keyboard is.
        let is_yours = self.place.peek(cx)["id"] == "";
        let elsewhere = is_yours.then(|| SharedString::from("You find it under Other boards"));
        let all: Vec<_> = about.iter().chain(&elsewhere).cloned().collect();
        let heard = LiveRegion::new("board-notes", all.join(". "));
        let below: Vec<_> = about.into_iter().map(|it| note(it, cx)).collect();
        let place_note = elsewhere.map(|it| note(it, cx));
        let from = v_flex().gap_3().child(from).child(
            v_flex()
                .gap_2()
                .child(chosen.draw(dialog, window, cx))
                .children(below),
        );
        let place = v_flex()
            .gap_2()
            .child(place.draw(dialog, window, cx))
            .children(place_note);
        v_flex()
            .relative()
            .gap_4()
            .child(name.draw(dialog, window, cx))
            .child(kinds)
            .child(from)
            .child(place)
            .child(div().absolute().size_0().overflow_hidden().child(heard))
            .into_any_element()
    }

    /// Jirst makes the filter that a board can't do without.
    fn about_spaces(&self, cx: &App) -> SharedString {
        if !self.may_share {
            return "Only you will see this board. Jirst makes a filter for it, and Jira doesn't \
                    let you share that"
                .into();
        }
        let chosen = ids(&self.spaces.peek(cx));
        let mut copied = self.copied.iter();
        // As in Jira, such a space has one board of its own.
        let team = copied.find(|it| is_team_managed(it) && chosen.contains(&it.id));
        match team {
            Some(space) => format!(
                "{} is team-managed, so this board needs a filter. Jirst makes one, shared with \
                 the spaces you choose",
                space.name
            )
            .into(),
            None => "Jirst also makes a filter, shared with the spaces you choose".into(),
        }
    }

    /// Puts the board under the first space that was chosen, until someone says where it goes.
    fn follow_spaces(&self, window: &mut Window, cx: &mut App) {
        if self.is_placed.get() {
            return;
        }
        let chosen = ids(&self.spaces.peek(cx));
        let first = chosen.iter().find_map(|id| {
            let mut software = self.copied.iter().filter(|it| is_software(it));
            software.find(|it| it.id == *id)
        });
        let to = first.map_or_else(|| value(&yourself()), |it| value(&named(it)));
        self.place.set(&to, window, cx);
    }

    fn form(&self, shell: Option<&Shell>, values: &Values) -> BoardForm {
        let name = text(values, "name");
        let from = match self.from_filter.get() {
            true => BoardFrom::Filter(chosen(values, "filter").unwrap_or_default()),
            false => {
                let ids = values.get("spaces").map(ids).unwrap_or_default();
                let last = self.tried.take().filter(|it| it.spaces == ids);
                let filter = last.and_then(|last| {
                    let shell = shell?;
                    let is_there = |id: &String| shell.copy.filters().iter().any(|it| it.id == *id);
                    let made = || shell.filter_made_for(&last.name, &ids, &self.filters);
                    last.filter.clone().filter(is_there).or_else(made)
                });
                self.tried.replace(Some(Tried {
                    name: name.clone(),
                    spaces: ids.clone(),
                    filter: filter.clone(),
                }));
                BoardFrom::Spaces { ids, filter }
            }
        };
        BoardForm {
            name,
            scrum: self.is_scrum.get(),
            from,
            space: chosen(values, "place"),
        }
    }
}

/// Two choices below their name. The second one is on when the cell is.
fn choice(
    label: &'static str,
    choices: [&'static str; 2],
    is_second: bool,
    is_locked: bool,
    fields: &Rc<Fields>,
    cell: fn(&Fields) -> &Cell<bool>,
    cx: &mut Context<WaitingDialog>,
) -> impl IntoElement + use<> {
    let fields = fields.clone();
    let group = RadioGroup::vertical(label)
        .children(choices.map(|it| Radio::new(it).label(it)))
        .selected_index(Some(usize::from(is_second)))
        .disabled(is_locked)
        .on_change(cx.listener(move |_, at: &usize, _, cx| {
            cell(&fields).set(*at == 1);
            cx.notify();
        }));
    v_flex()
        .id(SharedString::from(format!("{label} choices")))
        .role(Role::Group)
        .aria_label(label)
        .gap_2()
        .text_sm()
        // As the names of the other fields.
        .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
        .child(group)
}

fn note(text: SharedString, cx: &App) -> AnyElement {
    h_flex()
        .id(text.clone())
        .role(Role::Note)
        .aria_label(text.clone())
        .test_support()
        .items_start()
        .gap_2()
        .text_sm()
        .text_color(cx.roles().text_muted)
        .child(Icon::new(IconName::Info).small().mt_1().flex_shrink_0())
        .child(div().flex_1().min_w_0().child(text))
        .into_any_element()
}

impl Shell {
    /// The filter that an earlier try made for a board that Jira then refused. `before` were there
    /// when the dialog opened, so they belong to something else.
    fn filter_made_for(
        &self,
        board: &str,
        spaces: &[String],
        before: &[Reference],
    ) -> Option<String> {
        let (name, jql, me) = (filter_name(board), query_for(spaces), self.me().id);
        // With a number after it when that name was taken.
        let is_name = |it: &str| {
            let number = it.strip_prefix(&*name).and_then(|it| it.strip_prefix(' '));
            it == name || number.is_some_and(|it| it.parse::<u32>().is_ok())
        };
        let mut all = self.copy.filters().into_iter();
        let made = all.find(|it| {
            is_name(&it.name)
                && it.json["jql"] == *jql
                && it.json["owner"]["accountId"] == *me
                && !before.iter().any(|old| old.id == it.id)
        });
        made.map(|it| it.id)
    }

    pub(crate) fn create_board(
        &mut self,
        start: Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (space, filter) = match start {
            Start::Here => (self.current_space().map(String::from), None),
            Start::Space(id) => (Some(id), None),
            Start::Filter(id) => (None, Some(id)),
        };
        // The other ones have no work items here, so their boards would be empty.
        let copied: Vec<_> = self.copied_spaces().cloned().collect();
        let space = copied
            .iter()
            .find(|it| Some(&it.id) == space.as_ref() && is_software(it));
        let filters = self.copy.filters();
        let filter = filters.iter().find(|it| Some(&it.id) == filter.as_ref());
        // Two people can use the same name.
        let named_filter = |it: &Reference| {
            let is_twice = filters.iter().filter(|other| other.name == it.name).count() > 1;
            let owner = it.json["owner"]["displayName"].as_str();
            let name = match owner.filter(|_| is_twice) {
                Some(owner) => format!("{} ({owner})", it.name),
                None => it.name.clone(),
            };
            Named {
                name: name.into(),
                ..named(it)
            }
        };
        let start = |it: Option<&Reference>| it.map(|it| value(&named(it)));

        let choice = |name: &'static str, label: &'static str, all, value: Option<Value>| Row {
            kind: Kind::Field(FieldKind::Choice(all)),
            value: value.unwrap_or_default(),
            ..Row::line(name, label, "")
        };
        let of_spaces = Row {
            kind: Kind::Field(FieldKind::Choices(copied.iter().map(named).collect())),
            value: Value::Array(start(space).into_iter().collect()),
            ..Row::line("spaces", "Spaces", "")
        };
        // Jira puts a board only under a software space.
        let places = copied.iter().filter(|it| is_software(it)).map(named);
        let place = start(space).unwrap_or_else(|| value(&yourself()));
        let places = std::iter::once(yourself()).chain(places).collect();

        let fields = field_place(self, "", cx);
        let mut fill = |row| Filled::new(row, &fields, window, cx);
        let from_filter = filter.is_some();
        let fields = Rc::new(Fields {
            name: fill(Row::line("name", "Name", "")),
            spaces: fill(of_spaces),
            filter: fill(choice(
                "filter",
                "Filter",
                filters.iter().map(named_filter).collect(),
                filter.map(|it| value(&named_filter(it))),
            )),
            place: fill(choice("place", "Where it goes", places, Some(place))),
            is_scrum: Cell::new(false),
            from_filter: Cell::new(from_filter),
            started_from_filter: from_filter,
            is_placed: Cell::new(false),
            copied: copied.clone(),
            may_share: self.may_on_site().is_none_or(|may| may.share),
            filters,
            tried: RefCell::default(),
        });

        let (drawn, sent, asked) = (fields.clone(), fields.clone(), fields.clone());
        let content = move |dialog: &WaitingDialog, window: &Window, cx: &mut Context<_>| {
            drawn.draw(&drawn, dialog, window, cx)
        };
        let press = move |dialog: &mut WaitingDialog, window: &mut Window, cx: &mut Context<_>| {
            let Some(values) = Filled::read_all(sent.shown(), dialog, window, cx) else {
                return;
            };
            let shell = dialog.shell();
            let form = sent.form(shell.as_ref().map(|it| it.read(cx)), &values);
            let name = form.name.clone();
            let made = move |shell: &mut Shell,
                             id: Option<String>,
                             window: &mut Window,
                             cx: &mut Context<Shell>| {
                shell.lists_changed(cx);
                shell.notify(done(format!("Created {name}")), cx);
                if let Some(id) = id {
                    shell.open_board(&id, window, cx);
                }
            };
            dialog.send(SiteChange::CreateBoard(form), made, window, cx);
        };
        let shell = cx.weak_entity();
        let dialog = cx.new(|cx| {
            let dialog =
                WaitingDialog::new(shell, "Create board", "Create board", content, press, cx);
            let all = [&fields.name, &fields.spaces, &fields.filter, &fields.place];
            let dialog = all
                .into_iter()
                .fold(dialog, |dialog, it| listen(dialog, it, cx));
            if let Some(spaces) = fields.spaces.editor() {
                let fields = fields.clone();
                let follow = move |_: &mut WaitingDialog,
                                   _: &Entity<FieldEditor>,
                                   event: &FieldEvent,
                                   window: &mut Window,
                                   cx: &mut Context<WaitingDialog>| {
                    if let FieldEvent::Changed = event {
                        fields.follow_spaces(window, cx);
                    }
                };
                cx.subscribe_in(spaces, window, follow).detach();
            }
            if let Some(place) = fields.place.editor() {
                let fields = fields.clone();
                // Not sent for a place that followed the spaces.
                cx.subscribe(place, move |_, _, event: &FieldEvent, _| {
                    if let FieldEvent::Changed = event {
                        fields.is_placed.set(true);
                    }
                })
                .detach();
            }
            dialog.changed_when(move |cx| asked.is_changed(cx))
        });
        WaitingDialog::open(&dialog, window, cx);
    }

    pub(crate) fn delete_board(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(board) = self.board(id) else { return };
        let name = board.name.clone();
        let form = Form {
            title: format!("Delete board {name}?"),
            button: "Delete",
            is_danger: true,
            about: Some(
                "Its work items and its filter stay. Everyone loses the board, and this can't be \
                 undone."
                    .into(),
            ),
            rows: Vec::new(),
        };
        let to_delete = id.to_string();
        let make = move |_: &Values| SiteChange::DeleteBoard {
            id: to_delete.clone(),
        };
        let gone = move |shell: &mut Shell, _, _: &Values, _: &mut Window, cx: &mut Context<_>| {
            shell.notify(done(format!("Deleted {name}")), cx);
        };
        let dialog = self.ask("", form, make, gone, window, cx);
        let (shell, id) = (cx.weak_entity(), id.to_string());
        dialog.update(cx, |dialog, _| {
            // Also when someone closed the dialog before Jira answered.
            dialog.when_done(move |cx| {
                let _ = shell.update(cx, |shell, cx| shell.forget_board(&id, cx));
            });
        });
    }
}
