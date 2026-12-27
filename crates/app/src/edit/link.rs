//! Linking work items to each other, to a parent and to addresses outside the site.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, FontWeight, IntoElement, Render, Role,
    SharedString, Subscription, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Sizable, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        dialog::{DialogButtonProps, DialogEntrance},
        h_flex,
        input::{Input, InputEvent, InputState},
        list::ListState,
        menu::{PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::{FieldKind, FormField},
    edits::{Change, LinkEnd, NewItem, Place, StatusRef, Step, WebLink, new_id},
    facts::{Facts, Named},
    forms::Purpose,
    model::{RefKind, Reference, WorkItem},
    search,
};
use serde_json::{Map, Value, json};

use super::What;
use crate::{
    board::card::shown_key,
    create::{Start, first_status, is_apart, last_type},
    edit::many::show_dialog,
    fields::{FieldEditor, FieldEvent, FieldPlace, FormOf, Help},
    item_picker::{self, Choose, Elsewhere, ItemPicker, Look},
    panel::links,
    shell::Shell,
    theme::ActiveRoles,
    ui::{clamped, problem, wrong},
};

/// The relation that someone used last.
const LAST: &str = "app.link_relation";
const NO_LINKS: &str = "This site has no kinds of links between work items";

/// One direction of a kind of link, such as "is blocked by".
#[derive(Clone)]
struct Relation {
    /// The id of the kind, and the direction.
    id: String,
    name: String,
    kind: Value,
    outward: bool,
}

const ONE_LEVEL: &str = "Choose work items of the same level to give them one parent";

/// A work item in a link, by its id.
fn other_of(link: &Value) -> Option<u64> {
    let end = [&link["outwardIssue"], &link["inwardIssue"]];
    let end = end.into_iter().find(|it| it.is_object())?;
    end["id"].as_str()?.parse().ok()
}

/// An address as Jira takes it. People leave the start out.
pub(crate) fn address(text: &str) -> String {
    let text = text.trim();
    // An address can have another one in it.
    let has_start = text
        .split_once("://")
        .is_some_and(|(start, _)| start.chars().all(|c| c.is_ascii_alphanumeric()));
    match has_start || text.starts_with("mailto:") || text.is_empty() {
        true => text.into(),
        false => format!("https://{text}"),
    }
}

/// How high a work type is, as Jira counts: an epic is 1 and a sub-task -1.
pub(crate) fn levels(all: &[Reference]) -> HashMap<String, i64> {
    let all = all.iter();
    all.filter_map(|it| Some((it.id.clone(), it.json["hierarchyLevel"].as_i64()?)))
        .collect()
}

impl Shell {
    fn relations(&self) -> Vec<Relation> {
        let store = self.copy.store.borrow();
        let kinds = store
            .as_ref()
            .and_then(|it| it.references(RefKind::LinkType).ok());
        let mut all: Vec<Relation> = Vec::new();
        for kind in kinds.unwrap_or_default() {
            for (side, outward) in [("inward", false), ("outward", true)] {
                let name = kind.json[side].as_str().unwrap_or(&kind.name);
                // "relates to" is the same from both sides.
                if outward && kind.json["inward"] == kind.json["outward"] {
                    continue;
                }
                all.push(Relation {
                    id: format!("{}/{side}", kind.id),
                    name: name.into(),
                    kind: kind.json.clone(),
                    outward,
                });
            }
        }
        all
    }

    /// How high each work type is, by its id.
    pub(crate) fn levels(&self) -> HashMap<String, i64> {
        let store = self.copy.store.borrow();
        let all = store
            .as_ref()
            .and_then(|it| it.references(RefKind::WorkType).ok());
        levels(&all.unwrap_or_default())
    }

    /// The level of a work item.
    pub(crate) fn level_of(&self, item: &WorkItem) -> i64 {
        let kind = item.fields["issuetype"]["id"].as_str().unwrap_or_default();
        self.levels().get(kind).copied().unwrap_or(0)
    }

    /// A work item as the end of a link.
    pub(crate) fn end_of(&self, item: &WorkItem) -> LinkEnd {
        let mut fields = Map::new();
        for field in ["summary", "status", "priority", "issuetype"] {
            if let Some(value) = item.fields.get(field) {
                fields.insert(field.into(), value.clone());
            }
        }
        LinkEnd {
            id: item.id,
            shown: json!({"id": item.id.to_string(), "key": item.key, "fields": fields}),
        }
    }

    /// Opens the dialog that links a work item to others.
    pub(crate) fn choose_link(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let item = self.id_now(item);
        let Some(now) = self.item(item) else { return };
        let relations = self.relations();
        if relations.is_empty() {
            return self.say(NO_LINKS.into(), cx);
        }
        let title = format!("Link {}", shown_key(&now.key));
        let shell = cx.entity();
        // The form reads the shell, which is busy now.
        window.defer(cx, move |window, cx| {
            let form = cx.new(|cx| LinkForm::new(&shell, item, relations, window, cx));
            let view = form.clone();
            window.open_dialog(cx, move |dialog, _, cx| {
                dialog
                    .bg(cx.roles().menu)
                    .title(title.clone())
                    .w(px(520.))
                    .entrance(DialogEntrance::None)
                    .on_ok(|_, _, _| false)
                    .child(view.clone())
            });
            form.read(cx).items.focus_handle(cx).focus(window, cx);
        });
    }

    /// Takes a link away, after asking. `id` is that of the link.
    pub(crate) fn ask_unlink(
        &mut self,
        item: u64,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(now) = self.item(item) else { return };
        let links = now.fields["issuelinks"].as_array().cloned();
        let links = links.unwrap_or_default().into_iter();
        let Some(link) = links.into_iter().find(|it| it["id"] == id) else {
            return;
        };
        let outward = link["outwardIssue"].is_object();
        let end = &link[if outward {
            "outwardIssue"
        } else {
            "inwardIssue"
        }];
        let Some(other) = other_of(&link) else { return };
        let key = shown_key(end["key"].as_str().unwrap_or_default());
        let change = Change::Unlink {
            id: id.into(),
            outward,
            kind: link["type"].clone(),
            other: LinkEnd {
                id: other,
                shown: end.clone(),
            },
        };
        let own = shown_key(&now.key).to_string();
        self.ask_first(
            format!("Remove the link between {own} and {key}?"),
            (item, change),
            window,
            cx,
        );
    }

    /// Whether a work item can be below another one: its site has a level above it, and its form
    /// has the field.
    pub(crate) fn can_have_parent(&self, item: &WorkItem) -> bool {
        let above = self.level_of(item) + 1;
        let form = FormOf::of(item).and_then(|about| {
            let store = self.copy.store.borrow();
            let form = store.as_ref()?;
            let form = form.form(&about.space, &about.work_type, Purpose::Edit);
            form.ok().flatten()
        });
        self.levels().values().any(|level| *level == above)
            // Until Jira told, it probably has it.
            && form.is_none_or(|form| form.fields.iter().any(|it| it.id == "parent"))
    }

    /// Asks which link has to go, when there are several.
    pub(crate) fn choose_unlink(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.item(item).map(|it| links::removable(&it));
        let all = all.unwrap_or_default();
        if let [only] = &all[..] {
            return self.ask_unlink(item, &only.link, window, cx);
        }
        let shell = cx.weak_entity();
        let room = window.viewport_size().height - px(24.);
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            let menu = menu
                .accessibility_label("Remove link")
                .max_w(px(400.))
                .max_h(room);
            all.into_iter().fold(menu, |menu, it| {
                let summary = it.fields["summary"].as_str().unwrap_or_default();
                let label = format!("{} {} {summary}", it.relation, shown_key(&it.key));
                let label = SharedString::from(label.trim().to_string());
                let (shell, text, link) = (shell.clone(), label.clone(), it.link);
                let line = PopupMenuItem::element(move |_, _| {
                    div()
                        .max_w(px(360.))
                        .child(clamped("link", text.to_string(), 1))
                });
                let line = line.accessibility_label(label);
                menu.item(line.on_click(move |_, window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        // The dialog gives the keyboard back to what has it now.
                        let open = shell.editing.floating.as_ref();
                        if let Some(back) = open.and_then(|open| open.back.clone()) {
                            back.focus(window, cx);
                        }
                        shell.ask_unlink(item, &link, window, cx);
                    });
                }))
            })
        });
        self.float_menu(menu, window, cx);
    }

    /// Makes a change that takes something away when someone agrees.
    fn ask_first(
        &mut self,
        title: String,
        (item, change): (u64, Change),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let (shell, change) = (shell.clone(), change.clone());
            dialog
                .bg(cx.roles().menu)
                .title(title.clone())
                .entrance(DialogEntrance::None)
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("Remove")
                        .ok_variant(ButtonVariant::Danger),
                )
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    let change = change.clone();
                    let _ = shell.update(cx, |shell, cx| shell.edit(item, change, cx));
                    true
                })
        });
    }

    /// Opens the dialog for a web link: a new one, or this one to change it.
    pub(crate) fn web_link(
        &mut self,
        item: u64,
        link: Option<WebLink>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = cx.weak_entity();
        let (title, ask) = match link {
            Some(_) => ("Change web link", "Discard your changes?"),
            None => ("Add web link", "Discard this web link?"),
        };
        let form = cx.new(|cx| WebLinkForm::new(shell, item, link, window, cx));
        show_dialog(
            title,
            ask,
            &form,
            WebLinkForm::is_changed,
            WebLinkForm::save,
            window,
            cx,
        );
        window.defer(cx, move |window, cx| {
            form.read(cx).url.focus_handle(cx).focus(window, cx);
        });
    }

    pub(crate) fn ask_remove_web_link(
        &mut self,
        item: u64,
        link: WebLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let WebLink { id, url, title, .. } = link;
        let ask = format!("Remove the link to {title}?");
        let change = Change::RemoveWebLink { id, url, title };
        self.ask_first(ask, (item, change), window, cx);
    }

    /// Opens the list of work items that can be the parent.
    pub(crate) fn choose_parent(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_parent_of(vec![item], window, cx);
    }

    /// The same parent for several. They have to be at one level, or it can't be above them all.
    pub(crate) fn choose_parent_of(
        &mut self,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let all: Vec<WorkItem> = items.iter().filter_map(|id| self.item(*id)).collect();
        let Some(now) = all.first() else { return };
        let (levels, level) = (self.levels(), self.level_of(now));
        if all.iter().any(|it| self.level_of(it) != level) {
            return self.say(ONE_LEVEL.into(), cx);
        }
        let space = now.fields["project"]["id"].as_str().unwrap_or_default();
        let space = space.to_string();
        let current = now.fields["parent"]["id"].as_str().map(String::from);
        let has_parent = current.is_some();
        let look: Look = Rc::new(move |text, index, store, max| {
            let child = (&*space, level);
            let found = search::find_parents(text, child, &levels, (index, store), max + 1)?;
            let found = found.into_iter();
            // The one it has is no choice.
            let found = found.filter(|id| current.as_deref() != Some(&*id.to_string()));
            Ok(found.take(max).collect())
        });
        let shell = cx.weak_entity();
        let choose: Choose = Rc::new(move |end, window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                shell.close_floating(window, cx);
                match items[..] {
                    [item] => _ = shell.set_parent(item, Some(end), cx),
                    _ => {
                        let moves: Vec<_> = items.iter().map(|it| (*it, Some(end.id))).collect();
                        shell.put_rows(&moves, None, cx);
                    }
                }
            });
        });
        let list = ItemPicker::list(self, look, None, choose, window, cx);
        // Jira doesn't let a sub-task lose its parent.
        let can_remove = has_parent && level >= 0 && all.len() == 1;
        self.float_items(
            list,
            "Choose parent",
            can_remove.then_some(all[0].id),
            window,
            cx,
        );
    }

    fn float_items(
        &mut self,
        list: Entity<ListState<ItemPicker>>,
        label: &'static str,
        remove: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The line below the list is drawn here.
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        self.float(
            What::Items {
                list,
                label,
                remove,
            },
            window,
            cx,
        );
    }

    /// `None` for no parent.
    pub(crate) fn set_parent(
        &mut self,
        item: u64,
        to: Option<LinkEnd>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(now) = self.item(item) else {
            return false;
        };
        let change = Change::Field {
            field: "parent".into(),
            name: "Parent".into(),
            from: now.fields["parent"].clone(),
            to: to.map_or(Value::Null, |it| it.shown),
        };
        self.edit(item, change, cx)
    }

    /// Opens the list of work items that can become a child of this one.
    pub(crate) fn choose_child(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.item(item) else { return };
        let (levels, level) = (self.levels(), self.level_of(&now));
        let space = now.fields["project"]["id"].as_str().unwrap_or_default();
        let space = space.to_string();
        let (above, id) = (item.to_string(), item);
        let look: Look = Rc::new(move |text, index, store, max| {
            let shares = search::shares_parents(store)?;
            let fits = |it: &Facts| {
                let kind = it.first("issuetype").and_then(|it| levels.get(&*it.id));
                let is_below = kind == Some(&(level - 1));
                // A sub-task stays in the space of its parent.
                let is_here = || it.first("project").is_some_and(|it| *it.id == *space);
                let can = || it.first("project").is_some_and(|it| shares(&it.id, &space));
                let has_it = || it.first("parent").is_some_and(|it| *it.id == *above);
                it.id != id && is_below && (if level > 0 { can() } else { is_here() }) && !has_it()
            };
            search::find_where(text, index, store, max, fits)
        });
        let parent = self.end_of(&now);
        let shell = cx.weak_entity();
        // It stays open, for the next one.
        let choose: Choose = Rc::new(move |end, _, cx| {
            let parent = parent.clone();
            let _ = shell.update(cx, |shell, cx| shell.set_parent(end.id, Some(parent), cx));
        });
        let list = ItemPicker::list(self, look, None, choose, window, cx);
        self.float_items(list, "Add an existing work item", None, window, cx);
    }

    /// What can be made below a work item, and the type that was used last. `None` when Jirst
    /// doesn't know that yet.
    pub(crate) fn types_below(&self, item: &WorkItem) -> Option<(Vec<Named>, String)> {
        let (levels, level) = (self.levels(), self.level_of(item));
        let space = item.fields["project"]["id"].as_str()?;
        let store = self.copy.store.borrow();
        let store = store.as_ref()?;
        let mut types = store.create_types(space).ok()??;
        types.retain(|it| levels.get(&*it.id) == Some(&(level - 1)));
        let last = store.setting(&last_type(space)).ok().flatten();
        let last = last.filter(|last| types.iter().any(|it| *it.id == **last));
        let first = last.or_else(|| Some(types.first()?.id.to_string()))?;
        Some((types, first))
    }

    /// Makes a child item from its summary, or opens the dialog when it needs more than that.
    /// `true` when it is made, or in that dialog.
    pub(crate) fn add_child(
        &mut self,
        parent: u64,
        kind: Option<Named>,
        summary: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Option<u64>> {
        let above = self.item(parent)?;
        let space = above.fields["project"]["id"].as_str().unwrap_or_default();
        let space = space.to_string();
        let mut fields = Map::new();
        if !summary.is_empty() {
            fields.insert("summary".into(), json!(summary));
        }
        fields.insert("parent".into(), self.end_of(&above).shown);
        self.make(space, kind, fields, None, window, cx)
    }

    /// Makes a work item, or opens the dialog when it needs more than these fields. Without a
    /// status it gets the first one. Gives its id, or `None` in that when it is in the dialog.
    /// `None` when neither worked, and then a message says why.
    pub(crate) fn make(
        &mut self,
        space: String,
        kind: Option<Named>,
        mut fields: Map<String, Value>,
        status: Option<StatusRef>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Option<u64>> {
        let form = {
            let store = self.copy.store.borrow();
            let form = |kind: &Named| {
                let store = store.as_ref()?;
                store.form(&space, &kind.id, Purpose::Create).ok()?
            };
            kind.as_ref().and_then(form)
        };
        let is_filled = |field: &FormField| {
            !field.required
                || field.default.is_some()
                || is_apart(field)
                || fields.contains_key(&field.id)
        };
        let first = form.as_ref().and_then(|it| first_status(&it.statuses));
        let first = status.clone().or_else(|| first.cloned());
        let known = self.spaces().iter().find(|it| it.id == space);
        let ready = form.as_ref().zip(first).zip(kind.as_ref()).zip(known);
        let ready = ready.filter(|(((form, _), _), _)| form.fields.iter().all(is_filled));
        let Some((((form, first), kind), known)) = ready else {
            let start = Start {
                space: Some(space),
                work_type: kind.map(|it| it.id.to_string()),
                fields,
                status,
                ..Start::default()
            };
            return self.create_or_say(start, window, cx).then_some(None);
        };
        let then: Vec<Step> = self.sprint_after(&fields, form, cx).into_iter().collect();
        for step in &then {
            // Jira takes it only after that.
            if let Change::Field { field, .. } = &step.change {
                fields.remove(field);
            }
        }
        let new = NewItem {
            space: json!({"id": known.id, "key": known.json["key"], "name": known.name}),
            work_type: self.work_type_json(kind, cx),
            fields,
            status: first,
            chosen: status.is_some(),
        };
        let id = new_id();
        if let Err(reason) = self.add_new(id, new, then, cx) {
            self.say(format!("Jirst couldn't save this: {reason}"), cx);
            return None;
        }
        self.used_type(&space, kind, cx);
        Some(Some(id))
    }

    /// Opens the dialog, unless it is busy with another one.
    pub(crate) fn create_or_say(
        &mut self,
        start: Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_open = self.create(start, window, cx);
        if !is_open {
            self.say("Finish or discard this new work item first".into(), cx);
        }
        is_open
    }

    /// Gives rows of a list another parent, and other ones a place among the rest.
    pub(crate) fn put_rows(
        &mut self,
        moves: &[(u64, Option<u64>)],
        ranks: Option<(Vec<u64>, Place)>,
        cx: &mut Context<Self>,
    ) {
        let step = |item: u64, change: Change| Step {
            item,
            change,
            after: Vec::new(),
        };
        let parents = moves.iter().filter_map(|(item, to)| {
            let now = self.item(*item)?;
            let to = to.and_then(|to| self.item(to));
            let change = Change::Field {
                field: "parent".into(),
                name: "Parent".into(),
                from: now.fields["parent"].clone(),
                to: to.map_or(Value::Null, |it| self.end_of(&it).shown),
            };
            Some(step(*item, change))
        });
        let mut steps: Vec<Step> = parents.collect();
        if let Some((items, place)) = ranks {
            let ranks = self.board_area.read(cx).rank_changes(&items, place);
            steps.extend(ranks.into_iter().map(|(item, change)| step(item, change)));
        }
        self.save_all(steps, cx);
    }
}

/// What is below a list of work items in a menu.
pub(super) fn menu(
    list: &Entity<ListState<ItemPicker>>,
    remove: Option<u64>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let remove = remove.map(|item| {
        let button = Button::new("remove-parent")
            .ghost()
            .small()
            .label("Remove parent")
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_floating(window, cx);
                this.set_parent(item, None, cx);
            }));
        h_flex().p_1().child(button)
    });
    v_flex()
        .child(item_picker::draw(list, item_picker::LOW, cx))
        .children(remove)
        .into_any_element()
}

/// The relation first, and then the work items one by one.
struct LinkForm {
    shell: WeakEntity<Shell>,
    item: u64,
    relations: Vec<Relation>,
    relation: Entity<FieldEditor>,
    items: Entity<ListState<ItemPicker>>,
    /// Linked in this way already.
    taken: Rc<RefCell<HashSet<u64>>>,
    /// What was linked since it opened.
    done: Vec<SharedString>,
    _listening: [Subscription; 2],
}

impl LinkForm {
    fn new(
        shell: &Entity<Shell>,
        item: u64,
        relations: Vec<Relation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LinkForm {
        let last = {
            let store = shell.read(cx).copy.store.borrow();
            store.as_ref().and_then(|it| it.setting(LAST).ok()?)
        };
        let named = |it: &Relation| Named {
            id: it.id.as_str().into(),
            name: it.name.as_str().into(),
        };
        let field = FormField {
            id: "relation".into(),
            name: "Relation".into(),
            required: true,
            kind: FieldKind::Choice(relations.iter().map(named).collect()),
            default: None,
            operations: Vec::new(),
        };
        let first = relations.iter().find(|it| Some(&it.id) == last.as_ref());
        let first = first.unwrap_or(&relations[0]);
        let value = json!({"id": first.id, "name": first.name});
        let place = FieldPlace {
            space: String::new(),
            space_key: String::new(),
            item: None,
            is_subtask: false,
            in_panel: false,
            estimate_of: None,
            help: Rc::new(Help::default()),
        };
        let relation = cx.new(|cx| FieldEditor::new(&field, &value, place, window, cx));
        let this = cx.weak_entity();
        let choose: Choose = Rc::new(move |end, _, cx| {
            let _ = this.update(cx, |this, cx| this.link(end, cx));
        });
        let taken: Rc<RefCell<HashSet<u64>>> = Rc::default();
        let look: Look = {
            let taken = taken.clone();
            Rc::new(move |text, index, store, max| {
                let taken = taken.borrow();
                let fits = |it: &Facts| it.id != item && !taken.contains(&it.id);
                search::find_where(text, index, store, max, fits)
            })
        };
        let elsewhere: Elsewhere = {
            let taken = taken.clone();
            Rc::new(move |id| !taken.borrow().contains(&id))
        };
        let items = shell.update(cx, |shell, cx| {
            ItemPicker::list(shell, look, Some(elsewhere), choose, window, cx)
        });
        let listening = [
            cx.subscribe(&relation, |this, _, event, cx| {
                if matches!(event, FieldEvent::Changed) {
                    this.look_again(cx);
                }
            }),
            // The line below the list is drawn here.
            cx.observe(&items, |_, _, cx| cx.notify()),
        ];
        let mut form = LinkForm {
            shell: shell.downgrade(),
            item,
            relations,
            relation,
            items,
            taken,
            done: Vec::new(),
            _listening: listening,
        };
        form.look_again(cx);
        form
    }

    fn chosen(&self, cx: &App) -> Option<&Relation> {
        let value = self.relation.read(cx).value(cx).ok()?;
        self.relations.iter().find(|it| value["id"] == it.id)
    }

    /// Offers what isn't linked in this way yet.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        let now = self.shell.upgrade();
        let now = now.and_then(|shell| shell.read(cx).item(self.item));
        let links = now.map(|it| it.fields["issuelinks"].clone());
        let links = links.as_ref().and_then(Value::as_array);
        let relation = self.chosen(cx);
        let same = links.into_iter().flatten().filter(|link| {
            relation.is_some_and(|it| {
                let is_both = it.kind["inward"] == it.kind["outward"];
                let is_same = link["outwardIssue"].is_object() == it.outward;
                link["type"]["id"] == it.kind["id"] && (is_both || is_same)
            })
        });
        *self.taken.borrow_mut() = same.filter_map(other_of).collect();
        self.items.update(cx, |list, cx| {
            list.delegate_mut().starts_again(cx);
            cx.notify();
        });
    }

    fn link(&mut self, other: LinkEnd, cx: &mut Context<Self>) {
        let Some(relation) = self.chosen(cx).cloned() else {
            return;
        };
        let key = shown_key(other.shown["key"].as_str().unwrap_or_default());
        let change = Change::Link {
            kind: relation.kind,
            outward: relation.outward,
            other,
        };
        let item = self.item;
        let is_saved = self.shell.update(cx, |shell, cx| {
            let is_saved = shell.edit(item, change, cx);
            if is_saved {
                shell.set(LAST, &relation.id, cx);
            }
            is_saved
        });
        if is_saved.unwrap_or(false) {
            let done = format!("{} {key}", relation.name);
            self.done.push(done.into());
            cx.notify();
        }
    }

    /// Opens the create dialog for a work item that gets this link.
    fn create(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(relation) = self.chosen(cx).cloned() else {
            return;
        };
        let (shell, item) = (self.shell.clone(), self.item);
        window.close_dialog(cx);
        // This one has to be gone first.
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                let Some(now) = shell.item(item) else { return };
                let space = now.fields["project"]["id"].as_str().map(String::from);
                let link = Step {
                    item: 0,
                    // Seen from the new one.
                    change: Change::Link {
                        kind: relation.kind,
                        outward: !relation.outward,
                        other: shell.end_of(&now),
                    },
                    after: Vec::new(),
                };
                shell.set(LAST, &relation.id, cx);
                let start = Start {
                    space,
                    then: vec![link],
                    ..Start::default()
                };
                if !shell.create(start, window, cx) {
                    shell.say("Finish or discard this new work item first".into(), cx);
                }
            });
        });
    }
}

impl Render for LinkForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = |text: &'static str| {
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        // It keeps its height, so the buttons stay in place while someone types.
        let list = item_picker::draw(&self.items, px(280.), cx);
        let done = match self.done.is_empty() {
            true => "Choose one or more. Each is linked at once.".to_string(),
            false => {
                let last = self.done.last().cloned().unwrap_or_default();
                format!("{} linked, last: {last}", self.done.len())
            }
        };
        let done = div()
            .id("linked")
            .role(Role::Status)
            .aria_label(done.clone())
            .test_support()
            .text_sm()
            .text_color(cx.roles().text_muted)
            .truncate()
            .child(done);
        let create = Button::new("create-linked")
            .ghost()
            .icon(IconName::Plus)
            .label("Create linked work item")
            .on_click(cx.listener(|this, _, window, cx| this.create(window, cx)));
        let close = Button::new("close-link")
            .primary()
            .label("Done")
            .on_click(|_, window, cx| window.close_dialog(cx));
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(label("This work item"))
                    .child(self.relation.clone()),
            )
            .child(
                v_flex()
                    .h(px(330.))
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.roles().line)
                    .overflow_hidden()
                    .child(list),
            )
            .child(done)
            .child(h_flex().justify_between().child(create).child(close))
    }
}

struct WebLinkForm {
    shell: WeakEntity<Shell>,
    item: u64,
    /// The one that is being changed.
    id: Option<u64>,
    url: Entity<InputState>,
    name: Entity<InputState>,
    /// The address and name it started with.
    was: [SharedString; 2],
    problem: Option<SharedString>,
    _typing: [Subscription; 2],
}

impl WebLinkForm {
    fn new(
        shell: WeakEntity<Shell>,
        item: u64,
        link: Option<WebLink>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> WebLinkForm {
        let (url, title) = match &link {
            // Jira needs a title, so without one it is the address.
            Some(it) if it.title == it.url => (it.url.clone(), String::new()),
            Some(it) => (it.url.clone(), it.title.clone()),
            None => Default::default(),
        };
        let was = [url.clone().into(), title.clone().into()];
        let mut input = |hint: &'static str, value: String| {
            cx.new(|cx| {
                let input = InputState::new(window, cx).placeholder(hint);
                input.default_value(value)
            })
        };
        let url = input("https://example.com", url);
        let name = input("Optional", title);
        let typing = [&url, &name].map(|input| {
            cx.subscribe_in(
                input,
                window,
                |this: &mut Self, input, event, window, cx| match event {
                    // What is wrong is about the address.
                    InputEvent::Change if *input == this.url && this.problem.take().is_some() => {
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.save(window, cx),
                    _ => {}
                },
            )
        });
        WebLinkForm {
            shell,
            item,
            id: link.map(|it| it.id),
            url,
            name,
            was,
            problem: None,
            _typing: typing,
        }
    }

    fn is_changed(&self, cx: &App) -> bool {
        [&self.url, &self.name].map(|it| it.read(cx).value()) != self.was
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = address(&self.url.read(cx).value());
        let title = self.name.read(cx).value().trim().to_string();
        let is_right = is_address(&url);
        let change = Change::WebLink {
            id: self.id,
            url,
            title,
        };
        let item = self.item;
        let saved = match is_right {
            true => self
                .shell
                .update(cx, |shell, cx| shell.save_edit(item, change, None, cx))
                .unwrap_or(Ok(())),
            false => Err(NO_ADDRESS.into()),
        };
        match saved {
            Ok(()) => window.close_dialog(cx),
            Err(reason) => {
                self.problem = Some(reason.into());
                self.url.focus_handle(cx).focus(window, cx);
                cx.notify();
            }
        }
    }
}

pub(crate) const NO_ADDRESS: &str = "Enter an address like https://example.com";

/// Whether Jira takes it, with its start.
pub(crate) fn is_address(url: &str) -> bool {
    let rest = url.split_once("://").map_or("", |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or_default();
    // An address of numbers can have colons in it, between brackets.
    let port = host.rsplit_once(':').filter(|_| !host.ends_with(']'));
    let is_port = |port: &str| port.chars().all(|c| c.is_ascii_digit());
    !host.is_empty()
        && port.is_none_or(|(host, port)| !host.is_empty() && is_port(port))
        && !url.contains(char::is_whitespace)
}

impl Render for WebLinkForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = |text: &'static str| {
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let said = match &self.problem {
            Some(problem) => format!("Address, {problem}"),
            None => "Address".into(),
        };
        let url = Input::new(&self.url).id("web-address").aria_label(said);
        let is_focused = self.url.focus_handle(cx).is_focused(window);
        let url = match self.problem.is_some() {
            true => wrong(url, is_focused, cx).into_any_element(),
            false => url.into_any_element(),
        };
        let name = Input::new(&self.name).id("web-name").aria_label("Name");
        let send = match self.id {
            Some(_) => "Save",
            None => "Add",
        };
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Address"))
                    .child(url)
                    .children(self.problem.clone().map(|it| problem(it, cx))),
            )
            .child(v_flex().gap_1().child(label("Name")).child(name))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-web-link")
                            .ghost()
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("save-web-link")
                            .primary()
                            .label(send)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for (typed, saved) in [
            ("example.com/a", "https://example.com/a"),
            (" http://example.com ", "http://example.com"),
            ("mailto:kim@example.com", "mailto:kim@example.com"),
            (
                "example.com/?to=https://a.b",
                "https://example.com/?to=https://a.b",
            ),
            ("", ""),
        ] {
            assert_eq!(address(typed), saved);
        }
        for url in ["https://a.b:80/c:d", "http://me:word@a.b", "http://[::1]/"] {
            assert!(is_address(url), "{url}");
        }
        for url in [
            "https://",
            "https:///a",
            "https://javascript:alert(1)",
            "https://a b",
        ] {
            assert!(!is_address(url), "{url}");
        }
    }
}
