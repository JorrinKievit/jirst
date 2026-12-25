//! Making several work items out of one. Jira's API can't, so each new one is made on its own, with
//! a link to the first and a place right below it.

use std::collections::HashSet;

use gpui_kit::{
    AnyElement, App, Context, FocusHandle, Focusable, IntoElement, Pixels, Render, Role,
    ScrollHandle, SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::{TestSupportExt, actions::Cancel},
    component::{
        Sizable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        link::Link,
        notification::Notification,
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    ask::{FieldKind, FormField},
    backlog::ListKind,
    edits::{Change, NewItem, Place, Step, bring_along, new_id, picture_names},
    facts::Named,
    forms::{Form, Purpose},
    model::{RefKind, WorkItem},
};
use serde_json::{Map, Value, json};

use super::{
    ask,
    clone::{files_by_name, step},
    fitting::{Row, answers, can_fill, field_for, json_of, lost, missing},
    many::{buttons_now, show_wide_dialog},
    note,
    remove::{count, is_subtask, said},
    why,
};
use crate::{
    board::card::{browse_url, shown_key},
    create::{Send, copy_fields, form_here, form_in_jira, is_empty, quoted},
    fields::{FieldEditor, FieldEvent, FieldPlace, Save},
    shell::Shell,
    theme::ActiveRoles,
    ui::problem,
};

const SUMMARY: &str = "summary";
const DESCRIPTION: &str = "description";
const GOES_TO: &str = "goes-to";
/// Of the work as a whole. With a copy in each new one, the sum would be too much.
const TIME: [&str; 2] = ["timeoriginalestimate", "timeestimate"];
const BACKLOG: &str = "backlog";
/// How wide the columns next to the summary are.
const ESTIMATE: Pixels = px(120.);
const GOES: Pixels = px(168.);
const REMOVE: Pixels = px(28.);
/// How high a field is, for what stands next to one.
const FIELD: Pixels = px(32.);

/// The estimate that the board counts.
#[derive(Clone)]
struct Estimate {
    board: String,
    field: FormField,
}

fn list_id(list: ListKind) -> String {
    match list {
        // A choice shows the icon of a priority with the same id.
        ListKind::Sprint(id) => format!("sprint-{id}"),
        _ => BACKLOG.into(),
    }
}

impl Shell {
    /// Jira does this in a backlog only, and only in software spaces.
    pub(crate) fn can_split(&self, item: &WorkItem, cx: &App) -> bool {
        let space = item.fields["project"]["id"].as_str();
        let mut spaces = self.spaces().iter();
        let space = spaces.find(|it| Some(&*it.id) == space);
        space.is_some_and(|it| it.json["projectTypeKey"] == "software")
            && !is_subtask(item)
            && self.board_area.read(cx).list_of(item.id).is_some()
    }

    pub(crate) fn split_item(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.item(item) else { return };
        let area = self.board_area.read(cx);
        let Some((page, list)) = area.page().zip(area.list_of(item)) else {
            return;
        };
        let list = list.kind;
        // Without that permission, Jira doesn't take a sprint.
        let is_in_sprint = matches!(list, ListKind::Sprint(_)) && self.may_with(&now).schedule;
        let goes_to = page.lists.iter().filter(|_| is_in_sprint);
        let mut goes_to: Vec<(ListKind, Named)> = goes_to
            .map(|it| {
                let (id, name) = (list_id(it.kind).into(), it.name.as_str().into());
                (it.kind, Named { id, name })
            })
            .collect();
        goes_to.sort_by_key(|(kind, _)| *kind != ListKind::Backlog);
        let title = format!("Split {}", shown_key(&now.key));
        // The menu it was chosen in would take the keyboard back from the dialog.
        self.close_floating(window, cx);
        let shell = cx.weak_entity();
        let view = cx.new(|cx| SplitDialog {
            shell,
            item: now,
            list,
            goes_to,
            form: None,
            place: None,
            estimate: None,
            state: State::Asking,
            parts: Vec::new(),
            made: 0,
            rows: Vec::new(),
            blocked: Vec::new(),
            own: Vec::new(),
            told: Vec::new(),
            problem: None,
            scroll: ScrollHandle::new(),
            cancel: cx.focus_handle(),
            _asking: Task::ready(()),
        });
        show_wide_dialog(
            title,
            px(640.),
            "Discard what you filled in?",
            &view,
            SplitDialog::is_changed,
            SplitDialog::send,
            window,
            cx,
        );
        // It reads this shell.
        window.defer(cx, move |window, cx| {
            view.update(cx, |view, cx| view.load(window, cx));
        });
    }

    /// The kind of link between a work item and what was split from it.
    fn split_link(&self) -> Option<Value> {
        let store = self.copy.store.borrow();
        let all = store.as_ref()?.references(RefKind::LinkType).ok()?;
        let named = |name: &str| {
            let mut all = all.iter();
            all.find(|it| it.name.eq_ignore_ascii_case(name))
        };
        let names = ["Issue split", "Work item split", "Relates"];
        let mut found = names.into_iter().filter_map(named);
        Some(found.next()?.json.clone())
    }
}

enum State {
    Asking,
    Failed(SharedString),
    Ready,
}

/// One work item of the result.
struct Part {
    /// 0 is the one that is there already.
    number: usize,
    summary: Row,
    estimate: Option<Row>,
    goes_to: Option<Row>,
    _typing: Vec<Subscription>,
}

impl Part {
    fn rows(&self) -> impl Iterator<Item = &Row> {
        let more = self.estimate.iter().chain(&self.goes_to);
        std::iter::once(&self.summary).chain(more)
    }

    /// Nobody typed anything here.
    fn is_blank(&self, cx: &App) -> bool {
        let mut typed = std::iter::once(&self.summary).chain(&self.estimate);
        typed.all(|row| row.editor.read(cx).is_blank(cx))
    }
}

struct SplitDialog {
    shell: WeakEntity<Shell>,
    item: WorkItem,
    /// Where it is now.
    list: ListKind,
    /// The backlog and the open sprints, when it is in a sprint.
    goes_to: Vec<(ListKind, Named)>,
    form: Option<Form>,
    place: Option<FieldPlace>,
    estimate: Option<Estimate>,
    state: State,
    /// The first one is the work item itself.
    parts: Vec<Part>,
    /// How many new ones there were so far.
    made: usize,
    /// What every new one needs and this one doesn't have.
    rows: Vec<Row>,
    /// Required fields that Jirst can't fill in.
    blocked: Vec<String>,
    /// The fields that the work item has itself, which tell what stays behind.
    own: Vec<FormField>,
    /// The attachments of the pictures in the description, as Jira told.
    told: Vec<String>,
    problem: Option<SharedString>,
    scroll: ScrollHandle,
    cancel: FocusHandle,
    _asking: Task<()>,
}

impl SplitDialog {
    fn is_changed(&self, cx: &App) -> bool {
        let rows = self.parts.iter().flat_map(Part::rows).chain(&self.rows);
        self.parts.len() > 2
            || rows
                .into_iter()
                .any(|row| row.editor.read(cx).is_changed(cx))
    }

    fn space(&self) -> &str {
        self.item.fields["project"]["id"]
            .as_str()
            .unwrap_or_default()
    }

    fn kind(&self) -> &str {
        let kind = &self.item.fields["issuetype"]["id"];
        kind.as_str().unwrap_or_default()
    }

    /// The attachment of each picture in the description. `None` for those that nobody knows.
    fn pictures(&self) -> Vec<Option<(String, String)>> {
        let names = picture_names(&self.item.fields[DESCRIPTION]);
        let by_name = files_by_name(&self.item, &names);
        // Jira leaves some out, and then nobody can tell which.
        if self.told.len() != by_name.len() {
            return by_name;
        }
        let files = &self.item.fields["attachment"];
        let named = |id: &String| {
            let mut files = files.as_array().into_iter().flatten();
            let file = files.find(|it| it["id"] == **id)?;
            Some((id.clone(), file["filename"].as_str()?.to_string()))
        };
        let both = self.told.iter().zip(by_name);
        both.map(|(id, by_name)| named(id).or(by_name)).collect()
    }

    /// Gets the form that says what Jira takes, and the pictures that no name tells about.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let shell = shell.read(cx);
        self.form = {
            let store = shell.copy.store.borrow();
            let store = store.as_ref();
            store.and_then(|it| form_here(it, self.space(), self.kind()))
        };
        let own = shell.form_of(self.space(), self.kind(), Purpose::Edit);
        let has_own = own.is_some();
        self.own = own.map(|it| it.fields).unwrap_or_default();
        let has_unknown = self.pictures().iter().any(Option::is_none);
        if self.form.is_some() && has_own && !has_unknown {
            return self.show(window, cx);
        }
        let (space, kind) = (self.space().to_string(), self.kind().to_string());
        let (item, has_form) = (self.item.id, self.form.is_some());
        let asking = ask(
            shell.editing.questions.clone(),
            move |jira| {
                let form = match has_form {
                    true => None,
                    false => Some(form_in_jira(jira, &space, &kind)?),
                };
                let told = match has_unknown {
                    // Without an answer the names have to do.
                    true => jira.pictures(item, None).unwrap_or_default(),
                    false => Vec::new(),
                };
                // Without it, only the names of what stays behind are missing.
                let own = match has_own {
                    true => None,
                    false => jira.edit_form(item).ok(),
                };
                Ok((form, told, own))
            },
            cx,
        );
        self.state = State::Asking;
        self._asking = cx.spawn_in(window, async move |this, cx| {
            let answer = asking.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok((form, told, own)) => {
                        this.form = this.form.take().or(form);
                        this.own.extend(own.into_iter().flatten());
                        this.told = told;
                    }
                    Err(_) if this.form.is_some() => {}
                    Err(error) => {
                        let text = match error {
                            ApiError::Offline => {
                                "Jirst doesn't know the fields of this space yet, and there's no \
                                 connection"
                                    .into()
                            }
                            error => why(&error),
                        };
                        this.state = State::Failed(text.into());
                        return cx.notify();
                    }
                }
                this.show(window, cx);
            });
        });
        cx.notify();
    }

    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.shell.upgrade().and_then(|shell| {
            let shell = shell.read(cx);
            shell.form_place(self.space(), self.kind(), cx)
        });
        let Some((form, place)) = self.form.clone().zip(place) else {
            self.state = State::Failed("Jirst can't read this work item".into());
            return cx.notify();
        };
        self.place = Some(place.clone());
        self.estimate = self.find_estimate(&form, cx);
        let estimate = self.estimate.as_ref().map(|it| it.field.id.clone());
        self.add_part(window, cx);
        self.add_part(window, cx);
        for field in missing(&self.item, &form) {
            if field.kind == FieldKind::Sprint || estimate.as_ref() == Some(&field.id) {
                continue;
            }
            if !can_fill(&field, place.is_subtask) {
                self.blocked.push(field.name);
                continue;
            }
            let editor =
                cx.new(|cx| FieldEditor::new(&field, &Value::Null, place.clone(), window, cx));
            self.rows.push(Row { field, editor });
        }
        self.state = State::Ready;
        self.focus_on(1, window, cx);
        cx.notify();
    }

    /// The estimate of this board, when the work item has that field.
    fn find_estimate(&self, form: &Form, cx: &App) -> Option<Estimate> {
        let shell = self.shell.upgrade()?;
        let area = shell.read(cx).board_area.read(cx);
        let (board, id) = area.estimate_on_page()?;
        let is_on_form = form.fields.iter().any(|it| it.id == id);
        if !is_on_form && self.item.fields.get(&id).is_none() {
            return None;
        }
        let kind = match id.starts_with("time") {
            true => FieldKind::Time,
            false => FieldKind::Number,
        };
        Some(Estimate {
            board,
            field: FormField {
                required: false,
                ..field_for(&id, "Estimate", kind)
            },
        })
    }

    /// Whether a new work item needs this field.
    fn is_required(&self, field: &str) -> bool {
        let mut fields = self.form.iter().flat_map(|it| &it.fields);
        fields.any(|it| it.id == field && it.required && it.default.is_none())
    }

    fn row(
        &self,
        field: FormField,
        now: &Value,
        place: FieldPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Row {
        let editor = cx.new(|cx| FieldEditor::new(&field, now, place, window, cx));
        Row { field, editor }
    }

    /// The work item itself, or a new one below the others.
    fn add_part(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.place.clone() else {
            return;
        };
        let is_first = self.parts.is_empty();
        let number = match is_first {
            true => 0,
            false => {
                self.made += 1;
                self.made
            }
        };
        // Only a screen reader says it: the names are above the columns.
        let of = match is_first {
            true => shown_key(&self.item.key).to_string(),
            false => format!("new work item {number}"),
        };
        let named = |field: FormField, what: &str| FormField {
            name: format!("{what} of {of}"),
            ..field
        };
        let own = |id: &str| match is_first {
            true => self.item.fields[id].clone(),
            false => Value::Null,
        };
        let field = named(field_for(SUMMARY, "", FieldKind::Text), "Summary");
        let summary = self.row(field, &own(SUMMARY), place.clone(), window, cx);
        let estimate = self.estimate.clone().map(|mut it| {
            let now = own(&it.field.id);
            // Jira doesn't make one without it then.
            it.field.required = !is_first && self.is_required(&it.field.id);
            let place = FieldPlace {
                estimate_of: Some(it.board),
                ..place.clone()
            };
            self.row(named(it.field, "Estimate"), &now, place, window, cx)
        });
        let goes_to = (!is_first && !self.goes_to.is_empty()).then(|| {
            let all: Vec<Named> = self.goes_to.iter().map(|it| it.1.clone()).collect();
            // Most often they all go to the same place.
            let last = self.parts.last().and_then(|it| it.goes_to.as_ref());
            let last = last.and_then(|row| row.editor.read(cx).value(cx).ok());
            let now = last.unwrap_or_else(|| json_of(&all[0]));
            let field = field_for(GOES_TO, format!("Where {of} goes"), FieldKind::Choice(all));
            self.row(field, &now, place.clone(), window, cx)
        });
        let mut part = Part {
            number,
            summary,
            estimate,
            goes_to,
            _typing: Vec::new(),
        };
        let listen = |row: &Row| {
            cx.subscribe_in(&row.editor, window, |this, _, event, window, cx| {
                match event {
                    FieldEvent::Changed => {
                        this.problem = None;
                        // The sum is another one.
                        cx.notify();
                    }
                    FieldEvent::Save(_) => this.send(window, cx),
                    FieldEvent::Cancel => window.dispatch_action(Box::new(Cancel), cx),
                }
            })
        };
        part._typing = part.rows().map(listen).collect();
        self.parts.push(part);
    }

    /// The place of a line in what scrolls. There is a name above the first one and above the
    /// new ones.
    fn place_of(&self, part: usize) -> usize {
        usize::from(!self.blocked.is_empty()) + 1 + part + usize::from(part > 0)
    }

    fn focus_on(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(part) = self.parts.get(at) {
            self.scroll.scroll_to_item(self.place_of(at));
            part.summary.editor.focus_handle(cx).focus(window, cx);
        }
    }

    fn add_another(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.add_part(window, cx);
        self.focus_on(self.parts.len() - 1, window, cx);
        cx.notify();
    }

    fn remove(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.parts.iter().position(|it| it.number == number) else {
            return;
        };
        self.parts.remove(at);
        self.focus_on(at.min(self.parts.len() - 1), window, cx);
        cx.notify();
    }

    /// Enter goes to the next one. After the last one it makes room for another.
    fn enter(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        let has_focus = |part: &Part| {
            let mut rows = part.rows();
            rows.any(|row| row.editor.focus_handle(cx).contains_focused(window, cx))
        };
        let Some(at) = self.parts.iter().position(has_focus) else {
            // A field below them.
            return self.send(window, cx);
        };
        if at + 1 < self.parts.len() {
            self.focus_on(at + 1, window, cx);
        } else if !self.parts[at].is_blank(cx) {
            self.add_another(window, cx);
        }
    }

    /// The work item and the new ones that someone filled in. Always at least one new one.
    fn filled_in(&self, cx: &App) -> Vec<&Part> {
        let (first, new) = (self.parts.iter().take(1), self.parts.iter().skip(1));
        let mut all: Vec<&Part> = new.filter(|part| !part.is_blank(cx)).collect();
        if all.is_empty() {
            all.extend(self.parts.get(1));
        }
        first.chain(all).collect()
    }

    /// What the estimates come to together, next to what it was.
    fn sum(&self, cx: &App) -> Option<String> {
        let (estimate, place) = self.estimate.as_ref().zip(self.place.as_ref())?;
        let text = |value: f64| {
            // 0.1 and 0.2 is 0.3 to people.
            let value = (value * 1000.).round() / 1000.;
            match place.text(&estimate.field.kind, &json!(value)) {
                text if text.is_empty() => "0".into(),
                text => text,
            }
        };
        let rows = self.parts.iter().filter_map(|it| it.estimate.as_ref());
        // One that is wrong says so itself.
        let values = rows.filter_map(|row| row.editor.read(cx).value(cx).ok()?.as_f64());
        let sum = text(values.sum());
        Some(match self.item.fields[&estimate.field.id].as_f64() {
            Some(was) => format!("Total {sum}, was {}", text(was)),
            None => format!("Total {sum}, no estimate before"),
        })
    }

    fn can_send(&self) -> bool {
        matches!(self.state, State::Ready) && self.blocked.is_empty()
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send() {
            return;
        }
        let ids: Vec<usize> = self.filled_in(cx).iter().map(|it| it.number).collect();
        let (mut new, mut wrong) = (Vec::new(), None);
        let parts = self.parts.iter().enumerate();
        for (at, part) in parts.filter(|(_, it)| ids.contains(&it.number)) {
            match answers(part.rows(), cx) {
                Ok(answers) => new.push(answers),
                Err(field) => wrong = wrong.or(Some((self.place_of(at), field))),
            }
        }
        let mut shared = Map::new();
        for (at, row) in self.rows.iter().enumerate() {
            match answers([row], cx) {
                Ok(answers) => shared.extend(answers),
                // "Add another" is between the lines and these.
                Err(field) => {
                    let place = self.place_of(self.parts.len()) + 1 + at;
                    wrong = wrong.or(Some((place, field)));
                }
            }
        }
        if let Some((place, field)) = wrong {
            // It can be out of view.
            self.scroll.scroll_to_item(place);
            return field.focus(window, cx);
        }
        // The first one is the work item itself, which gets edits of its own.
        new.remove(0);
        let saved = self.shell.clone().update(cx, |shell, cx| {
            // A picture can have arrived while this was open.
            let now = shell.item(self.item.id);
            let now = now.ok_or("The work item is gone".to_string())?;
            let is_same = now.fields[DESCRIPTION] == self.item.fields[DESCRIPTION];
            self.item = now;
            if !is_same {
                // What Jira said was about the pictures of another text.
                self.told.clear();
                if self.pictures().iter().any(Option::is_none) {
                    return Err(
                        "The description changed, and not all of its pictures can come \
                                along"
                            .into(),
                    );
                }
            }
            let (id, first, then) = self.put_together(shell, &new, &shared, cx)?;
            shell.add_new(id, first, then, cx)?;
            // It is at the other end of the links now.
            shell.edited(self.item.id, None, cx);
            let key = shown_key(&self.item.key).to_string();
            let made = count(new.len(), "work item", "work items");
            let text = format!("Split {made} from {key}");
            shell.notify(Notification::success(text), cx);
            Ok::<_, String>(())
        });
        match saved {
            Ok(Ok(())) => window.close_dialog(cx),
            Ok(Err(reason)) => {
                self.problem = Some(format!("This isn't saved. {reason}").into());
                cx.notify();
            }
            // The main window is closed.
            Err(_) => {}
        }
    }

    /// The first new one, and everything that follows it.
    fn put_together(
        &self,
        shell: &Shell,
        new: &[Map<String, Value>],
        shared: &Map<String, Value>,
        cx: &App,
    ) -> Result<(u64, NewItem, Vec<Step>), String> {
        let item = &self.item;
        let form = self.form.as_ref();
        let form = form.ok_or("Jirst doesn't know the fields of this work type yet")?;
        let area = shell.board_area.read(cx);
        let (status, on_board) = area.status_in_list(self.list, self.space(), self.kind(), form);
        let (status, is_chosen) = status.ok_or("Jira gave no statuses for this work type")?;
        let on_form: HashSet<&str> = form.fields.iter().map(|it| &*it.id).collect();
        let copied = self.copied(form);
        let link = shell.split_link();
        let pictures = self.pictures();
        let (space, kind) = (&item.fields["project"], &item.fields["issuetype"]);
        let mut steps = Vec::new();
        let mut ids = Vec::new();
        for answers in new {
            let id = new_id();
            ids.push(id);
            let mut fields = copied.clone();
            let mut then = Vec::new();
            if let Some(description) = fields.get_mut(DESCRIPTION) {
                let (text, files) = bring_along(description, &pictures);
                *description = text;
                then.extend(files);
            }
            for (field, value) in shared.iter().filter(|it| !is_empty(it.1)) {
                fields.insert(field.clone(), value.clone());
            }
            fields.insert(SUMMARY.into(), answers[SUMMARY].clone());
            if let Some(estimate) = &self.estimate {
                let field = estimate.field.id.clone();
                let value = answers.get(&field).filter(|it| !is_empty(it));
                match value {
                    Some(value) if on_form.contains(&*field) => {
                        fields.insert(field, value.clone());
                    }
                    Some(value) => then.push(Change::Estimate {
                        board: estimate.board.clone(),
                        field,
                        from: None,
                        to: value.as_f64(),
                    }),
                    None => {}
                }
            }
            let to = answers.get(GOES_TO).and_then(|it| it["id"].as_str());
            let to = self.goes_to.iter().find(|it| Some(&*it.1.id) == to);
            let sprint = to.and_then(|(list, _)| area.sprint_of_list(*list));
            if let (Some((ListKind::Sprint(_), to)), None) = (to, &sprint) {
                return Err(format!("{} isn't open any more", to.name));
            }
            let field = area.names().and_then(|it| it.sprint_field());
            if let Some((field, sprint)) = field.zip(sprint) {
                fields.insert(field.into(), sprint);
            }
            let sprint = shell.sprint_after(&fields, form, cx).map(|it| it.change);
            fields.retain(|field, _| on_form.contains(&**field));
            let new = NewItem {
                space: json!({"id": space["id"], "key": space["key"], "name": space["name"]}),
                work_type: kind.clone(),
                fields,
                status: status.clone(),
                chosen: is_chosen,
            };
            steps.push(step(id, Change::Create(new)));
            let link = link.clone().map(|kind| Change::Link {
                kind,
                outward: false,
                other: shell.end_of(item),
            });
            let on_board = on_board.iter().map(|it| it.change.clone());
            let then = link.into_iter().chain(then).chain(sprint).chain(on_board);
            steps.extend(then.map(|change| step(id, change)));
        }
        if shell.may_with(item).schedule && area.page().is_some_and(|it| it.is_ranked) {
            // The last one goes first, and each right below the work item. So the order is right
            // at the end, and none needs a new one that Jira refused.
            let place = Place::After(item.id);
            let places = area.rank_changes(&ids, place).into_iter().rev();
            steps.extend(places.map(|(id, mut change)| {
                if let Change::Rank { place: at, .. } = &mut change {
                    *at = place;
                }
                step(id, change)
            }));
        }
        let own = self.parts[0].rows();
        let own = own.filter_map(|row| row.editor.read(cx).change(cx));
        steps.extend(own.map(|mut change| {
            // The editor has a name for a screen reader.
            if let Change::Field { name, .. } = &mut change {
                *name = "Summary".into();
            }
            step(item.id, change)
        }));
        let first = steps.remove(0);
        let Change::Create(new) = first.change else {
            return Err("There is nothing to make".into());
        };
        Ok((first.item, new, steps))
    }

    /// What every new one has from this work item. Estimates stay behind, and so does the
    /// sprint: someone fills in those of the new ones.
    fn copied(&self, form: &Form) -> Map<String, Value> {
        let mut fields = copy_fields(&self.item, form);
        for field in &form.fields {
            if field.kind == FieldKind::Sprint {
                fields.remove(&field.id);
            }
            if field.kind == FieldKind::LongText
                && field.id != DESCRIPTION
                && let Some(text) = fields.get_mut(&field.id)
            {
                // ponytail: Jira doesn't tell which pictures are in these, so they leave their name.
                *text = bring_along(text, &[]).0;
            }
        }
        for time in TIME.into_iter().filter(|it| !self.is_required(it)) {
            fields.remove(time);
        }
        if let Some(estimate) = &self.estimate {
            fields.remove(&estimate.field.id);
        }
        fields
    }

    /// What the new ones can't have, by name. The sprint and the estimate get there in another way.
    fn left_behind(&self, cx: &App) -> Vec<String> {
        let (Some(shell), Some(form)) = (self.shell.upgrade(), &self.form) else {
            return Vec::new();
        };
        let estimate = self.estimate.as_ref().map(|it| &*it.field.id);
        let is_apart = |it: &FormField| {
            it.kind == FieldKind::Sprint || Some(&*it.id) == estimate || TIME.contains(&&*it.id)
        };
        let own = self.own.iter().filter(|it| !is_apart(it)).cloned();
        let own: Vec<FormField> = own.collect();
        let area = shell.read(cx).board_area.read(cx);
        lost(&self.item, &own, &form.fields, area.names())
    }

    /// What someone has to know before they are made.
    fn notes(&self, cx: &App) -> Vec<String> {
        let mut notes = Vec::new();
        let shell = self.shell.upgrade();
        if shell.is_some_and(|it| it.read(cx).split_link().is_none()) {
            let key = shown_key(&self.item.key);
            notes.push(format!(
                "The new ones aren't linked to {key}, because this site has no link for that"
            ));
        }
        let left = self.left_behind(cx);
        if !left.is_empty() {
            notes.push(format!(
                "These can't be filled in on a new work item, so they stay behind: {}",
                left.join(", ")
            ));
        }
        let unknown = self.pictures().iter().filter(|it| it.is_none()).count();
        if unknown > 0 {
            notes.push(count(
                unknown,
                "picture can't be found, so only its name comes along",
                "pictures can't be found, so only their names come along",
            ));
        }
        notes
    }

    /// One line, with a place for every column.
    fn line(
        &self,
        summary: impl IntoElement,
        estimate: Option<AnyElement>,
        goes_to: Option<AnyElement>,
        remove: Option<AnyElement>,
    ) -> gpui_kit::Div {
        let has_choice = !self.goes_to.is_empty();
        h_flex()
            .w_full()
            .flex_none()
            // What is wrong comes below a field.
            .items_start()
            .gap_2()
            .child(div().flex_1().min_w_0().child(summary))
            .when(self.estimate.is_some(), |line| {
                line.child(div().w(ESTIMATE).flex_none().children(estimate))
            })
            .when(has_choice, |line| {
                line.child(div().w(GOES).flex_none().children(goes_to))
            })
            .child(
                h_flex()
                    .w(REMOVE)
                    .when(remove.is_some(), |it| it.h(FIELD))
                    .flex_none()
                    .justify_center()
                    .children(remove),
            )
    }

    /// Every line, with a name above the work item and above the new ones.
    fn lines(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let muted = cx.roles().text_muted;
        let head = |text: &'static str| Some(div().child(text).into_any_element());
        let key = shown_key(&self.item.key).to_string();
        let head = self
            .line(key, head("Estimate"), head("Where"), None)
            .text_sm()
            .text_color(muted);
        let new = div()
            .flex_none()
            .pt_2()
            .text_sm()
            .text_color(muted)
            .child("New work items");
        let can_remove = self.parts.len() > 2;
        let parts = self.parts.iter().map(|part| {
            let number = part.number;
            let remove = (number > 0 && can_remove).then(|| {
                Button::new("remove")
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .tooltip("Remove")
                    .accessibility_label(format!("Remove new work item {number}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.remove(number, window, cx);
                    }))
                    .into_any_element()
            });
            let editor = |row: &Option<Row>| {
                let row = row.as_ref()?;
                Some(row.editor.clone().into_any_element())
            };
            let goes_to = match number {
                // It stays where it is.
                0 => Some(
                    h_flex()
                        .h(FIELD)
                        .px_2p5()
                        .text_sm()
                        .text_color(muted)
                        .child(div().min_w_0().truncate().child(self.stays_in()))
                        .into_any_element(),
                ),
                _ => editor(&part.goes_to),
            };
            self.line(
                part.summary.editor.clone(),
                editor(&part.estimate),
                goes_to,
                remove,
            )
            .id(("part", number))
            .into_any_element()
        });
        let mut lines = vec![head.into_any_element()];
        lines.extend(parts);
        lines.insert(2, new.into_any_element());
        lines
    }

    /// The name of the list that the work item is in.
    fn stays_in(&self) -> SharedString {
        let mut all = self.goes_to.iter();
        let own = all.find(|(kind, _)| *kind == self.list);
        own.map(|(_, it)| it.name.to_string().into())
            .unwrap_or_default()
    }
}

impl Render for SplitDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_ready = matches!(self.state, State::Ready);
        let state = match &self.state {
            State::Asking => Some(note("Asking Jira…", cx)),
            State::Failed(text) => {
                let line = problem(text.clone(), cx).id("failed").role(Role::Alert);
                let line = line.aria_label(text.clone()).test_support();
                Some(line.into_any_element())
            }
            State::Ready if !self.blocked.is_empty() => {
                let text = format!("Jirst can't fill in {} yet", quoted(&self.blocked));
                Some(note(text, cx))
            }
            State::Ready => None,
        };
        let muted = cx.roles().text_muted;
        let lines = match is_ready {
            true => self.lines(cx),
            false => Vec::new(),
        };
        let rows = self
            .rows
            .iter()
            .map(|row| div().flex_none().pt_2().child(row.render()));
        let rows: Vec<_> = rows.collect();
        let sum = self.sum(cx).filter(|_| is_ready);
        let sum = sum.map(|text| div().text_color(muted).child(said("sum", text)));
        let another = is_ready.then(|| {
            Button::new("add-another")
                .ghost()
                .small()
                .icon(IconName::Plus)
                .label("Add another")
                .on_click(cx.listener(|this, _, window, cx| this.add_another(window, cx)))
        });
        let below = h_flex()
            .flex_none()
            .justify_between()
            .gap_2()
            .children(another)
            .children(sum);
        // Next to the lines, and in view as long as nothing comes after them.
        let (inside, outside) = match rows.is_empty() {
            true => (None, Some(below)),
            false => (Some(below), None),
        };
        let notes = if is_ready { self.notes(cx) } else { Vec::new() };
        let notes = notes.into_iter().enumerate();
        let notes: Vec<_> = notes
            .map(|(at, text)| said(format!("note-{at}"), text))
            .collect();
        let again = matches!(self.state, State::Failed(_)).then(|| {
            Button::new("ask-again")
                .label("Try again")
                .on_click(cx.listener(|this, _, window, cx| {
                    // This button goes away while Jira is asked.
                    this.cancel.focus(window, cx);
                    this.load(window, cx);
                }))
                .into_any_element()
        });
        let shell = self.shell.upgrade();
        let shell = shell.filter(|_| is_ready && !self.blocked.is_empty());
        let in_browser = shell.map(|shell| {
            let site = &shell.read(cx).session().credentials.site;
            let link = Link::new("link").href(browse_url(site, &self.item.key));
            let link = div()
                .id("open-in-browser")
                .text_sm()
                .child(link.child("Open in browser"));
            link.test_support().into_any_element()
        });
        let send = Button::new("send-split")
            .primary()
            .label("Split")
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let send = self.can_send().then(|| send.into_any_element());
        let content = v_flex()
            .id("split-fields")
            .max_h(window.viewport_size().height * 0.5)
            .test_support()
            .gap_2()
            // Room for the focus rings, which would be cut off.
            .p_1()
            .children(state)
            // The places of these are in `place_of`.
            .children(lines)
            .children(inside.filter(|_| is_ready))
            .children(rows)
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        let content = div()
            .relative()
            .m_neg_1()
            .child(content)
            .vertical_scrollbar(&self.scroll);
        v_flex()
            .key_context("SplitForm")
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(|this, _: &Send, window, cx| this.send(window, cx)))
            .gap_4()
            .child(content)
            .children(outside.filter(|_| is_ready))
            // Below what scrolls, so nobody misses them.
            .when(!notes.is_empty(), |all| {
                all.child(v_flex().gap_2().text_color(muted).children(notes))
            })
            .children(self.problem.clone().map(|text| {
                let line = problem(text.clone(), cx).id("problem");
                line.role(Role::Alert).aria_label(text).test_support()
            }))
            .child(buttons_now(&self.cancel, [again, in_browser, send]))
    }
}
