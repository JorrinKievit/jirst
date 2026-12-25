//! Making a copy of a work item. Jira's API can't, so it is a new work item with everything that
//! someone chose added to it, each as an edit of its own.

use std::collections::{HashMap, HashSet};

use gpui_kit::{
    AnyElement, App, Context, FocusHandle, Focusable, FontWeight, IntoElement, Render, Role,
    SharedString, Subscription, Task, WeakEntity, Window,
    base::{TestSupportExt, actions::Cancel},
    component::{
        WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        link::Link,
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    api::ApiError,
    ask::{FieldKind, FormField},
    edits::{
        Change, Edit, FileFrom, LinkEnd, NewItem, Step, WebLink, bring_along, new_id, new_key,
        picture_names,
    },
    forms::{Form, Purpose},
    model::{RefKind, WorkItem},
};
use serde_json::{Map, Value, json};

use super::{
    ask,
    fitting::{Row, answers, can_fill, lost, missing},
    many::{buttons_now, show_dialog},
    note,
    remove::{count, is_subtask, said},
    why,
};
use crate::{
    board::card::{browse_url, shown_key},
    create::{copy_fields, first_status, form_here, form_in_jira, quoted},
    fields::{FieldEditor, FieldEvent, FieldPlace, value_of},
    panel::moment,
    shell::Shell,
    theme::ActiveRoles,
    ui::problem,
};

const PREFIX: &str = "CLONE - ";
const DESCRIPTION: &str = "description";
/// What someone can change before it is made.
const SHOWN: &[&str] = &["summary", "assignee", "reporter"];

/// What comes along besides the fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Part {
    Files,
    Subtasks,
    Links,
    Comments,
    Children,
}

impl Part {
    const ALL: [Part; 5] = [
        // These can add lines, and those come below them, not under the pointer.
        Part::Subtasks,
        Part::Children,
        Part::Files,
        Part::Links,
        Part::Comments,
    ];

    fn id(self) -> &'static str {
        match self {
            Part::Files => "clone-files",
            Part::Subtasks => "clone-subtasks",
            Part::Links => "clone-links",
            Part::Comments => "clone-comments",
            Part::Children => "clone-children",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Part::Files => "Attachments",
            Part::Subtasks => "Sub-tasks",
            Part::Links => "Links",
            Part::Comments => "Comments",
            Part::Children => "Child items",
        }
    }
}

/// A text of a work item: the description, or the comment with this id.
type Text = (u64, Option<String>);

/// A work item to copy, with what the local copy has of it elsewhere.
#[derive(Clone)]
struct Source {
    item: WorkItem,
    web_links: Vec<WebLink>,
    /// A customer would see the comments.
    is_service: bool,
    /// Of a sub-task and a child item: which of the two it is.
    part: Option<Part>,
    /// What a new work item can't have, by name.
    lost: Vec<String>,
    /// What a new work item needs and this one doesn't have, by name.
    missing: Vec<String>,
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn id_in(value: &Value) -> &str {
    value["id"].as_str().unwrap_or_default()
}

impl Source {
    fn kind(&self) -> &str {
        id_in(&self.item.fields["issuetype"])
    }

    fn files(&self) -> impl Iterator<Item = &Value> {
        list(&self.item.fields["attachment"])
    }

    fn all_comments(&self) -> impl Iterator<Item = &Value> {
        let all = list(&self.item.fields["comment"]["comments"]);
        all.filter(|_| !self.is_service)
    }

    /// Those that everyone who sees the copy may read.
    fn comments(&self) -> impl Iterator<Item = &Value> {
        self.all_comments()
            .filter(|it| it["visibility"].is_null() && it["jsdPublic"] != false)
    }

    /// Without those that say what is a copy of what.
    fn links(&self) -> impl Iterator<Item = &Value> {
        let links = list(&self.item.fields["issuelinks"]);
        links.filter(|link| !is_clones(&link["type"]))
    }

    fn count(&self, part: Part) -> usize {
        match part {
            Part::Files => self.files().count(),
            Part::Links => self.links().count() + self.web_links.len(),
            Part::Comments => self.comments().count(),
            Part::Subtasks | Part::Children => usize::from(self.part == Some(part)),
        }
    }

    /// The texts that can have pictures and come along with these parts.
    fn texts(&self, parts: &HashSet<Part>) -> Vec<(Text, &Value)> {
        let id = self.item.id;
        let mut all = vec![((id, None), &self.item.fields[DESCRIPTION])];
        if parts.contains(&Part::Comments) {
            let comments = self.comments();
            all.extend(comments.map(|it| ((id, Some(id_in(it).into())), &it["body"])));
        }
        all
    }

    /// The attachment of each picture in a text, as far as its name tells. `None` for the others.
    fn by_name(&self, names: &[String]) -> Vec<Option<(String, String)>> {
        files_by_name(&self.item, names)
    }
}

/// The attachment with each of these names. `None` when there are more of them, or none that Jira
/// has.
pub(super) fn files_by_name(item: &WorkItem, names: &[String]) -> Vec<Option<(String, String)>> {
    let find = |name: &String| {
        let mut all = list(&item.fields["attachment"])
            .filter(|it| it["filename"] == **name && !id_in(it).starts_with("edit-"));
        let one = all.next().filter(|_| all.next().is_none())?;
        Some((id_in(one).to_string(), name.clone()))
    };
    names.iter().map(find).collect()
}

fn is_clones(kind: &Value) -> bool {
    kind["outward"] == "clones" || kind["name"] == "Cloners"
}

/// Someone else's comment becomes yours, so it says whose it was.
fn with_author(comment: &Value, body: &Value) -> Value {
    let who = comment["author"]["displayName"]
        .as_str()
        .unwrap_or("Someone");
    let at = moment(&comment["created"]);
    let at = at.map(|at| format!(" on {at}")).unwrap_or_default();
    let first = json!({"type": "paragraph", "content": [
        {"type": "text", "text": format!("{who} wrote{at}:"), "marks": [{"type": "em"}]},
    ]});
    let content: Vec<Value> = std::iter::once(first)
        .chain(list(&body["content"]).cloned())
        .collect();
    json!({"type": "doc", "version": 1, "content": content})
}

impl Shell {
    fn source(&self, item: WorkItem, part: Option<Part>) -> Source {
        let store = self.copy.store.borrow();
        let web = store.as_ref().and_then(|it| it.web_links(item.id).ok());
        Source {
            web_links: web.unwrap_or_default(),
            is_service: self.is_service_space(&item.space_key),
            item,
            part,
            lost: Vec::new(),
            missing: Vec::new(),
        }
    }

    /// Asks what comes along in a copy.
    pub(crate) fn clone_item(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.item(item) else { return };
        let subtasks = self.subtasks_of(&now).into_iter().map(|(id, _)| id);
        let children = self.children_of(&now, cx);
        let below = subtasks.map(|id| (id, Part::Subtasks));
        let below = below.chain(children.into_iter().map(|id| (id, Part::Children)));
        let below: Vec<Source> = below
            .filter_map(|(id, part)| Some(self.source(self.item(id)?, Some(part))))
            .collect();
        let title = format!("Clone {}", now.key);
        let mut sources = vec![self.source(now, None)];
        sources.extend(below);
        // The menu it was chosen in would take the keyboard back from the dialog.
        self.close_floating(window, cx);
        let shell = cx.weak_entity();
        let view = cx.new(|cx| CloneDialog {
            shell,
            sources,
            parts: HashSet::new(),
            forms: HashMap::new(),
            state: State::Asking,
            rows: Vec::new(),
            blocked: Vec::new(),
            has_link: self.clones_link().is_some(),
            pictures: HashMap::new(),
            is_offline: false,
            looking: None,
            is_wanted: false,
            problem: None,
            cancel: cx.focus_handle(),
            _asking: Task::ready(()),
            _typing: Vec::new(),
        });
        show_dialog(
            title,
            "Discard what you filled in?",
            &view,
            CloneDialog::is_changed,
            CloneDialog::send,
            window,
            cx,
        );
        // It reads this shell.
        window.defer(cx, move |window, cx| {
            view.update(cx, |view, cx| view.load(window, cx));
        });
    }

    /// The kind of link between a copy and what it is a copy of.
    fn clones_link(&self) -> Option<Value> {
        let store = self.copy.store.borrow();
        let all = store.as_ref()?.references(RefKind::LinkType).ok()?;
        all.into_iter().map(|it| it.json).find(is_clones)
    }

    /// The edit that adds a file that Jira doesn't have yet.
    pub(super) fn waiting_file(&self, id: &str) -> Option<&Edit> {
        let id: i64 = id.strip_prefix("edit-")?.parse().ok()?;
        self.editing.edits.iter().find(|edit| edit.id == id)
    }
}

enum State {
    Asking,
    Failed(SharedString),
    Ready,
}

struct CloneDialog {
    shell: WeakEntity<Shell>,
    /// The first one is the work item itself. The others are below it.
    sources: Vec<Source>,
    parts: HashSet<Part>,
    /// Per work type.
    forms: HashMap<String, Form>,
    state: State,
    rows: Vec<Row>,
    /// Required fields that Jirst can't fill in.
    blocked: Vec<String>,
    /// Whether this site has a kind of link for clones.
    has_link: bool,
    /// What Jira said about the pictures that no name tells anything about.
    pictures: HashMap<Text, Vec<Option<(String, String)>>>,
    /// Jira couldn't be asked about some.
    is_offline: bool,
    /// While Jira is asked about them.
    looking: Option<Task<()>>,
    /// Someone wants the copy as soon as that is over.
    is_wanted: bool,
    problem: Option<SharedString>,
    cancel: FocusHandle,
    _asking: Task<()>,
    _typing: Vec<Subscription>,
}

/// A copy that is being put together.
struct Copy<'a> {
    source: &'a Source,
    id: u64,
    new: NewItem,
}

impl CloneDialog {
    fn main(&self) -> &Source {
        &self.sources[0]
    }

    fn is_changed(&self, cx: &App) -> bool {
        let mut rows = self.rows.iter();
        !self.parts.is_empty() || rows.any(|row| row.editor.read(cx).is_changed(cx))
    }

    /// Everything that is copied with what is chosen now.
    fn chosen(&self) -> impl Iterator<Item = &Source> {
        let is_chosen = |it: &&Source| it.part.is_none_or(|part| self.parts.contains(&part));
        self.sources.iter().filter(is_chosen)
    }

    fn space(&self) -> &str {
        id_in(&self.main().item.fields["project"])
    }

    /// Gets the forms that say what Jira takes.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let shell = shell.read(cx);
        // Child items can be in other spaces, and those stay there.
        let kinds = self.sources.iter().map(|it| {
            let space = id_in(&it.item.fields["project"]).to_string();
            (space, it.kind().to_string())
        });
        let mut wanted: Vec<(String, String)> = kinds.collect();
        wanted.sort();
        wanted.dedup();
        {
            let store = shell.copy.store.borrow();
            wanted.retain(|(space, kind)| {
                let form = store.as_ref().and_then(|it| form_here(it, space, kind));
                let is_missing = form.is_none();
                self.forms
                    .extend(form.map(|form| (format!("{space}/{kind}"), form)));
                is_missing
            });
        }
        // The fields that these have, which tell what stays behind.
        let mut own: HashMap<String, Vec<FormField>> = HashMap::new();
        let mut unknown: HashMap<String, u64> = HashMap::new();
        for source in &self.sources {
            let space = id_in(&source.item.fields["project"]);
            let about = format!("{space}/{}", source.kind());
            if own.contains_key(&about) || unknown.contains_key(&about) {
                continue;
            }
            match shell.form_of(space, source.kind(), Purpose::Edit) {
                Some(form) => drop(own.insert(about, form.fields)),
                None => drop(unknown.insert(about, source.item.id)),
            }
        }
        if wanted.is_empty() && unknown.is_empty() {
            return self.show(own, window, cx);
        }
        let here = own.clone();
        let asking = ask(
            shell.editing.questions.clone(),
            move |jira| {
                let forms = wanted.into_iter().map(|(space, kind)| {
                    let form = form_in_jira(jira, &space, &kind)?;
                    Ok((format!("{space}/{kind}"), form))
                });
                let forms = forms.collect::<Result<Vec<_>, ApiError>>()?;
                // Without it, only the names of what stays behind are missing.
                for (about, item) in unknown {
                    if let Ok(form) = jira.edit_form(item) {
                        own.insert(about, form);
                    }
                }
                Ok((forms, own))
            },
            cx,
        );
        self.state = State::Asking;
        self._asking = cx.spawn_in(window, async move |this, cx| {
            let answer = asking.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let is_here = this.sources.iter().all(|it| this.form_of(it).is_some());
                match answer {
                    Ok((forms, own)) => {
                        this.forms.extend(forms);
                        this.show(own, window, cx);
                    }
                    Err(_) if is_here => this.show(here, window, cx),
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
                        cx.notify();
                    }
                }
            });
        });
        cx.notify();
    }

    fn form_of(&self, source: &Source) -> Option<&Form> {
        let space = id_in(&source.item.fields["project"]);
        self.forms.get(&format!("{space}/{}", source.kind()))
    }

    /// `own` has the fields of each work type.
    fn show(
        &mut self,
        own: HashMap<String, Vec<FormField>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = self.main().clone();
        let place = self.shell.upgrade().and_then(|shell| {
            let shell = shell.read(cx);
            shell.form_place(self.space(), source.kind(), cx)
        });
        let Some((form, place)) = self.form_of(&source).cloned().zip(place) else {
            self.state = State::Failed("Jirst can't read this work item".into());
            return cx.notify();
        };
        let item = &source.item;
        let found: Vec<_> = {
            let shell = self.shell.upgrade();
            let names = shell.as_ref();
            let names = names.and_then(|it| it.read(cx).board_area.read(cx).names());
            let find = |it: &Source| {
                let Some(form) = self.form_of(it) else {
                    return (Vec::new(), Vec::new());
                };
                let space = id_in(&it.item.fields["project"]);
                let own = own.get(&format!("{space}/{}", it.kind()));
                let own = own.map_or(&[][..], |it| it);
                let missing = missing(&it.item, form).into_iter().map(|it| it.name);
                (lost(&it.item, own, &form.fields, names), missing.collect())
            };
            self.sources.iter().map(find).collect()
        };
        for (source, (lost, missing)) in self.sources.iter_mut().zip(found) {
            (source.lost, source.missing) = (lost, missing);
        }
        let shown = SHOWN.iter();
        let shown = shown.filter_map(|id| form.fields.iter().find(|field| field.id == *id));
        let shown: Vec<FormField> = shown.cloned().collect();
        for field in shown {
            let mut now = item.fields[&field.id].clone();
            if field.id == "summary" {
                now = json!(format!("{PREFIX}{}", now.as_str().unwrap_or_default()));
            }
            self.add_row(field, &now, &place, window, cx);
        }
        for field in missing(item, &form) {
            if SHOWN.contains(&&*field.id) {
                continue;
            }
            match can_fill(&field, place.is_subtask) {
                true => self.add_row(field, &Value::Null, &place, window, cx),
                false => self.blocked.push(field.name),
            }
        }
        self.state = State::Ready;
        if let Some(row) = self.rows.first() {
            row.editor.focus_handle(cx).focus(window, cx);
        }
        self.look_for_pictures(window, cx);
        cx.notify();
    }

    fn add_row(
        &mut self,
        field: FormField,
        now: &Value,
        place: &FieldPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = cx.new(|cx| FieldEditor::new(&field, now, place.clone(), window, cx));
        self._typing.push(cx.subscribe_in(
            &editor,
            window,
            |this, _, event, window, cx| match event {
                FieldEvent::Save(_) => this.send(window, cx),
                FieldEvent::Cancel => window.dispatch_action(Box::new(Cancel), cx),
                FieldEvent::Changed => {
                    this.problem = None;
                    cx.notify();
                }
            },
        ));
        self.rows.push(Row { field, editor });
    }

    fn choose(&mut self, part: Part, is_on: bool, window: &mut Window, cx: &mut Context<Self>) {
        match is_on {
            true => drop(self.parts.insert(part)),
            false => drop(self.parts.remove(&part)),
        }
        self.look_for_pictures(window, cx);
        cx.notify();
    }

    /// The attachments of the pictures in a text, in order. `None` for those that nobody knows.
    fn pictures_in(
        &self,
        source: &Source,
        text: &Text,
        body: &Value,
    ) -> Vec<Option<(String, String)>> {
        let by_name = source.by_name(&picture_names(body));
        match self.pictures.get(text) {
            // Jira leaves some out, and then nobody can tell which.
            Some(told) if told.len() == by_name.len() => {
                let both = told.iter().zip(by_name);
                both.map(|(told, by_name)| told.clone().or(by_name))
                    .collect()
            }
            _ => by_name,
        }
    }

    /// How many pictures of what is chosen would only leave their name.
    fn unknown_pictures(&self) -> usize {
        let texts = self.chosen().flat_map(|source| {
            let texts = source.texts(&self.parts).into_iter();
            texts.map(move |(text, body)| self.pictures_in(source, &text, body))
        });
        texts.flatten().filter(Option::is_none).count()
    }

    /// Asks Jira about the pictures that no name tells anything about.
    fn look_for_pictures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.looking.is_some() {
            return;
        }
        let texts = self.chosen().flat_map(|source| {
            let texts = source.texts(&self.parts).into_iter();
            texts.filter_map(|(text, body)| {
                let is_known = |all: Vec<Option<_>>| all.iter().all(Option::is_some);
                let is_ours = text.1.as_ref().is_some_and(|id| id.starts_with("edit-"));
                let is_asked = self.pictures.contains_key(&text);
                let is_known = is_known(self.pictures_in(source, &text, body));
                (!is_asked && !is_ours && !is_known).then_some(text)
            })
        });
        let texts: Vec<Text> = texts.collect();
        if texts.is_empty() || jirst_core::edits::is_new(self.main().item.id) {
            return;
        }
        let questions = self.shell.upgrade();
        let questions = questions.and_then(|it| it.read(cx).editing.questions.clone());
        let asked = texts.clone();
        let asking = ask(
            questions,
            move |jira| {
                let mut all = Vec::new();
                for (item, comment) in texts {
                    match jira.pictures(item, comment.as_deref()) {
                        Ok(ids) => all.push(((item, comment), ids)),
                        // Another time it can work.
                        Err(
                            error @ (ApiError::Offline
                            | ApiError::SlowDown { .. }
                            | ApiError::SignIn),
                        ) => return Err(error),
                        // Its names have to do.
                        Err(_) => {}
                    }
                }
                Ok(all)
            },
            cx,
        );
        self.looking = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = asking.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.looking = None;
                this.is_offline = answer.is_err();
                let is_answered = answer.is_ok();
                for (text, ids) in answer.unwrap_or_default() {
                    let source = this.sources.iter().find(|it| it.item.id == text.0);
                    let name = |id: String| {
                        let file = source?.files().find(|it| id_in(it) == id)?;
                        Some((id, file["filename"].as_str()?.to_string()))
                    };
                    let known = ids.into_iter().map(name).collect();
                    this.pictures.insert(text, known);
                }
                if is_answered {
                    // Not again and again when Jira doesn't know them either.
                    for text in asked {
                        this.pictures.entry(text).or_default();
                    }
                    // More can be chosen by now.
                    this.look_for_pictures(window, cx);
                }
                // Someone who hasn't seen that some stay behind has to see it first.
                if this.looking.is_none()
                    && std::mem::take(&mut this.is_wanted)
                    && this.unknown_pictures() == 0
                {
                    return this.send(window, cx);
                }
                cx.notify();
            });
        }));
    }

    fn can_send(&self) -> bool {
        matches!(self.state, State::Ready) && self.blocked.is_empty()
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send() {
            return;
        }
        let answers = match answers(&self.rows, cx) {
            Ok(answers) => answers,
            Err(wrong) => return wrong.focus(window, cx),
        };
        if self.looking.is_none() {
            let before = self.unknown_pictures();
            let shell = self.shell.clone();
            let now = shell.update(cx, |shell, _| self.refresh(shell));
            if let Ok(Err(reason)) = now {
                self.problem = Some(format!("This isn't saved. {reason}").into());
                return cx.notify();
            }
            // Without a connection, asking again each time would keep it from ever being made.
            if self.unknown_pictures() > before {
                self.look_for_pictures(window, cx);
                if self.looking.is_none() {
                    return cx.notify();
                }
            }
        }
        if self.looking.is_some() {
            self.is_wanted = true;
            return cx.notify();
        }
        let saved = self.shell.clone().update(cx, |shell, cx| {
            let (id, new, then) = self.put_together(shell, answers, cx)?;
            shell.add_new(id, new, then, cx)?;
            // It is at the other end of a link now.
            shell.edited(self.main().item.id, None, cx);
            let more = shell.not_on_board(id, cx);
            shell.say_created(id, more, cx);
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

    /// Takes everything as it is now: a file can have arrived in Jira while this was open.
    fn refresh(&mut self, shell: &Shell) -> Result<(), String> {
        let is_there = shell.item(self.main().item.id).is_some();
        if !is_there {
            return Err("The work item is gone".into());
        }
        let pictures = &mut self.pictures;
        self.sources.retain_mut(|source| {
            let Some(item) = shell.item(source.item.id) else {
                return false;
            };
            let now = shell.source(item, source.part);
            // What Jira said was about the pictures of another text.
            let all = HashSet::from(Part::ALL);
            let texts = now.texts(&all);
            for old in source.texts(&all) {
                if !texts.contains(&old) {
                    pictures.remove(&old.0);
                }
            }
            (source.item, source.web_links) = (now.item, now.web_links);
            true
        });
        Ok(())
    }

    /// The copy, and what follows it: the link, then what someone chose, and then what is below it.
    fn put_together(
        &self,
        shell: &Shell,
        answers: Map<String, Value>,
        cx: &App,
    ) -> Result<(u64, NewItem, Vec<Step>), String> {
        let id = new_id();
        let mut steps = Vec::new();
        let main = self.main();
        let mut first = self.copy_of(main, id, shell, cx)?;
        // Before the answers, which have no texts of the old one.
        let files = self.with_texts(&mut first);
        for (field, value) in answers {
            match crate::create::is_empty(&value) {
                true => drop(first.new.fields.remove(&field)),
                false => drop(first.new.fields.insert(field, value)),
            }
        }
        let shown = json!({"id": id.to_string(), "key": new_key(id), "fields": {
            "summary": first.new.fields.get("summary"), "issuetype": first.new.work_type,
        }});
        if let Some(kind) = shell.clones_link() {
            let change = Change::Link {
                kind,
                outward: true,
                other: shell.end_of(&main.item),
            };
            steps.push(step(id, change));
        }
        self.add_parts(&first, files, shell, &mut steps)?;
        for source in self.chosen().skip(1) {
            let mut copy = self.copy_of(source, new_id(), shell, cx)?;
            copy.new.fields.insert("parent".into(), shown.clone());
            let files = self.with_texts(&mut copy);
            steps.push(step(copy.id, Change::Create(copy.new.clone())));
            self.add_parts(&copy, files, shell, &mut steps)?;
        }
        Ok((id, first.new, steps))
    }

    fn copy_of<'a>(
        &self,
        source: &'a Source,
        id: u64,
        shell: &Shell,
        cx: &App,
    ) -> Result<Copy<'a>, String> {
        let item = &source.item;
        let form = self.form_of(source);
        let form = form.ok_or("Jirst doesn't know the fields of this work type yet")?;
        let status = first_status(&form.statuses);
        let status = status.ok_or("Jira gave no statuses for this work type")?;
        let mut fields = copy_fields(item, form);
        let area = shell.board_area.read(cx);
        for field in &form.fields {
            if field.kind != FieldKind::Sprint {
                continue;
            }
            // The one it is in now. A sub-task is in that of its parent.
            fields.remove(&field.id);
            let sprint = value_of(item, field, area.names());
            if !is_subtask(item) && !sprint.is_null() {
                fields.insert(field.id.clone(), sprint);
            }
        }
        let (space, kind) = (&item.fields["project"], &item.fields["issuetype"]);
        Ok(Copy {
            source,
            id,
            new: NewItem {
                space: json!({"id": space["id"], "key": space["key"], "name": space["name"]}),
                work_type: kind.clone(),
                fields,
                status: status.clone(),
                chosen: false,
            },
        })
    }

    /// Makes the pictures in the texts of a copy its own. Gives the comments, and the files that
    /// go with them. One in two texts goes once.
    fn with_texts(&self, copy: &mut Copy) -> (Vec<Value>, Vec<Change>) {
        let source = copy.source;
        let mut texts = source.texts(&self.parts);
        let has_description = copy.new.fields.contains_key(DESCRIPTION);
        if !has_description {
            texts.remove(0);
        }
        let known = texts
            .iter()
            .flat_map(|(text, body)| self.pictures_in(source, text, body));
        let known: Vec<_> = known.collect();
        let bodies: Vec<&Value> = texts.iter().map(|(_, body)| *body).collect();
        let (bodies, files) = bring_along(&json!(bodies), &known);
        let mut bodies = match bodies {
            Value::Array(all) => all,
            _ => Vec::new(),
        };
        if has_description {
            let description = bodies.remove(0);
            copy.new.fields.insert(DESCRIPTION.into(), description);
        }
        let forms = self.form_of(source).into_iter().flat_map(|it| &it.fields);
        for field in forms.filter(|it| it.kind == FieldKind::LongText && it.id != DESCRIPTION) {
            if let Some(text) = copy.new.fields.get_mut(&field.id) {
                // ponytail: Jira doesn't tell which pictures are in these, so they leave their name.
                *text = bring_along(text, &[]).0;
            }
        }
        (bodies, files)
    }

    /// Everything of a copy that isn't a field.
    fn add_parts(
        &self,
        copy: &Copy,
        (bodies, files): (Vec<Value>, Vec<Change>),
        shell: &Shell,
        steps: &mut Vec<Step>,
    ) -> Result<(), String> {
        let (source, id) = (copy.source, copy.id);
        let mut add = |change: Change| steps.push(step(id, change));
        let brought: HashSet<String> = files
            .iter()
            .filter_map(|change| match change {
                Change::AddFile {
                    from: FileFrom::Jira { attachment },
                    ..
                } => Some(attachment.clone()),
                _ => None,
            })
            .collect();
        files.into_iter().for_each(&mut add);
        if self.parts.contains(&Part::Files) {
            for file in source.files().filter(|it| !brought.contains(id_in(it))) {
                // One that Jira doesn't have yet is still on this computer.
                if let Some(edit) = shell.waiting_file(id_in(file)) {
                    if let Change::AddFile {
                        name, size, from, ..
                    } = &edit.change
                    {
                        add(Change::AddFile {
                            name: name.clone(),
                            size: *size,
                            from: from.clone(),
                            mark: None,
                        });
                    }
                    continue;
                }
                let name = file["filename"].as_str().unwrap_or_default();
                if id_in(file).starts_with("edit-") {
                    return Err(format!(
                        "{name} is on its way to Jira. Try again in a moment."
                    ));
                }
                add(Change::AddFile {
                    name: name.into(),
                    size: 0,
                    from: FileFrom::Jira {
                        attachment: id_in(file).into(),
                    },
                    mark: None,
                });
            }
        }
        if self.parts.contains(&Part::Links) {
            for link in source.links() {
                let outward = link["outwardIssue"].is_object();
                let end = &link[if outward {
                    "outwardIssue"
                } else {
                    "inwardIssue"
                }];
                let Ok(other) = id_in(end).parse() else {
                    continue;
                };
                add(Change::Link {
                    kind: link["type"].clone(),
                    outward,
                    other: LinkEnd {
                        id: other,
                        shown: end.clone(),
                    },
                });
            }
            for link in &source.web_links {
                add(Change::WebLink {
                    id: None,
                    url: link.url.clone(),
                    title: link.title.clone(),
                });
            }
        }
        // They are there only when someone chose them.
        for (comment, body) in source.comments().zip(bodies) {
            add(Change::AddComment {
                body: with_author(comment, &body),
            });
        }
        Ok(())
    }

    /// What someone has to know before it is made.
    fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if !self.has_link {
            let key = shown_key(&self.main().item.key);
            notes.push(format!(
                "The copy isn't linked to {key}, because this site has no link for clones"
            ));
        }
        let mut lost: Vec<&str> = Vec::new();
        for name in self.chosen().flat_map(|it| &it.lost) {
            if !lost.contains(&&**name) {
                lost.push(name);
            }
        }
        if !lost.is_empty() {
            notes.push(format!(
                "These can't be filled in on a new work item, so they stay behind: {}",
                lost.join(", ")
            ));
        }
        // The fields of the first one are in this dialog.
        let below = self.chosen().skip(1);
        let empty: Vec<&Source> = below.filter(|it| !it.missing.is_empty()).collect();
        if let Some(first) = empty.first() {
            let key = shown_key(&first.item.key);
            let who = match empty.len() {
                1 => key.to_string(),
                all => format!("{key} and {} more", all - 1),
            };
            notes.push(format!(
                "Jira can refuse the copy of {who}, because this is empty: {}",
                first.missing.join(", ")
            ));
        }
        if self.parts.contains(&Part::Comments) {
            let left = self
                .chosen()
                .map(|it| it.all_comments().count() - it.comments().count());
            let left: usize = left.sum();
            if left > 0 {
                notes.push(count(
                    left,
                    "comment stays behind, because not everyone can see it",
                    "comments stay behind, because not everyone can see them",
                ));
            }
        }
        let unknown = self.unknown_pictures();
        if self.looking.is_some() {
            notes.push("Looking up the pictures…".into());
        } else if unknown > 0 {
            notes.push(match self.is_offline {
                true => count(
                    unknown,
                    "picture only comes along with a connection",
                    "pictures only come along with a connection",
                ),
                false => count(
                    unknown,
                    "picture can't be found, so only its name comes along",
                    "pictures can't be found, so only their names come along",
                ),
            });
        }
        notes
    }
}

pub(super) fn step(item: u64, change: Change) -> Step {
    Step {
        item,
        change,
        after: Vec::new(),
    }
}

impl Render for CloneDialog {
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
        let boxes = Part::ALL.into_iter().filter_map(|part| {
            let all = match part {
                Part::Subtasks | Part::Children => {
                    self.sources.iter().map(|it| it.count(part)).sum()
                }
                _ => self.chosen().map(|it| it.count(part)).sum::<usize>(),
            };
            let line = Checkbox::new(part.id())
                .label(format!("{} ({all})", part.name()))
                .checked(self.parts.contains(&part))
                .on_click(cx.listener(move |this, is_on: &bool, window, cx| {
                    this.choose(part, *is_on, window, cx);
                }));
            (all > 0).then_some(line)
        });
        let boxes: Vec<_> = boxes.collect();
        let boxes = (is_ready && !boxes.is_empty()).then(|| {
            v_flex()
                .id("clone-parts")
                .role(Role::Group)
                .aria_label("Also clone")
                .test_support()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Also clone"),
                )
                .children(boxes)
        });
        let rows: Vec<AnyElement> = self.rows.iter().map(Row::render).collect();
        let notes = if is_ready { self.notes() } else { Vec::new() };
        let notes = notes.into_iter().enumerate();
        let notes: Vec<_> = notes
            .map(|(at, text)| said(format!("note-{at}"), text))
            .collect();
        let muted = cx.roles().text_muted;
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
            let url = browse_url(site, &self.main().item.key);
            let link = Link::new("link").href(url).child("Open in browser");
            let link = div().id("open-in-browser").text_sm().child(link);
            link.test_support().into_any_element()
        });
        let send = Button::new("send-clone")
            .primary()
            .label("Clone")
            .loading(self.is_wanted)
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let send = self.can_send().then(|| send.into_any_element());
        let content = v_flex()
            .id("clone-fields")
            .max_h(window.viewport_size().height * 0.55)
            .gap_4()
            // Room for the focus rings, which would be cut off.
            .p_1()
            .children(state)
            .children(rows)
            .children(boxes)
            .overflow_y_scrollbar();
        v_flex()
            .gap_4()
            .child(div().m_neg_1().child(content))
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
