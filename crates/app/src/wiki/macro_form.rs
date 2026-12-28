//! The settings of a macro, next to the text of the page that someone edits. Every choice goes in
//! the text at once, so the macro there shows what it does.

use std::{rc::Rc, sync::Arc, time::Duration};

use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, Pixels, Render, Role, ScrollHandle, SharedString, Subscription, Task, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        form, h_flex,
        scroll::ScrollableElement,
        switch::Switch,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::{FieldKind, Questions},
    editor::Spot,
    edits::Person,
    facts::Named,
    query::{Choice, FieldFilter, FilterOn, Found, Test, basic::CURRENT_USER},
    wiki::{
        Kind,
        find::{Known, LIVE},
        macros::{
            Param, ParamKind as Is,
            conditions::{self, CURRENT_SPACE},
            forms::{self, Settings},
        },
    },
};
use serde_json::{Value, json};

use super::{
    finder::{Finder, FinderEvent},
    search_filters::FromCopy,
};
use crate::{
    editor::{RichText as TextEditor, macros::Came},
    fields::{FieldEditor, FieldEvent, Help, choice::Look},
    filter_bar::{FilterBar, FilterChanged, Offers},
    theme::ActiveRoles,
    ui::problem,
};

/// Of the form beside the text.
pub const WIDTH: Pixels = px(300.);
/// How long after the last letter the macro is drawn again, and what is wrong is said. The text
/// has each letter at once, so whatever ends the form or the page finds them there.
const REST: Duration = Duration::from_millis(400);

/// The form is done, and the text has what it says.
pub struct Closed;
/// The text has other settings now.
pub struct Applied;

/// What the form needs to know about the page.
pub struct OnPage {
    /// The key of its space, and its title.
    pub space: String,
    pub title: String,
    pub finder: Entity<Finder>,
    pub offers: FromCopy,
    pub questions: Option<Arc<dyn Questions>>,
    pub me: Person,
}

enum Control {
    Field(Entity<FieldEditor>),
    Switch,
    Conditions {
        bar: Entity<FilterBar>,
        filters: Vec<FieldFilter>,
    },
}

struct Row {
    param: &'static Param,
    control: Control,
    /// What the control had when it was last the same as the settings.
    last: String,
    /// What the settings had then. Another choice can take it out.
    had: String,
    _listening: Option<Subscription>,
}

pub struct MacroForm {
    text: Entity<TextEditor>,
    pub at: Spot,
    came: Came,
    settings: Settings,
    /// What it was when the form opened.
    start: Value,
    /// As the text has it.
    applied: Value,
    /// The text got something from this form.
    has_applied: bool,
    place: OnPage,
    /// Empty while the names of spaces, pages and labels are read.
    rows: Vec<Row>,
    waits: bool,
    /// So there are no names to choose from.
    cant_read: bool,
    /// "Done" was pressed while something is missing.
    is_checked: bool,
    /// The name of a field that has something wrong in it, and why.
    wrong: Option<(&'static str, String)>,
    typed: Option<Task<()>>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _reading: Option<Subscription>,
}

impl EventEmitter<Closed> for MacroForm {}
impl EventEmitter<Applied> for MacroForm {}

impl Focusable for MacroForm {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Whether what there is to choose comes from the copy of Confluence.
fn is_from_copy(param: &Param) -> bool {
    matches!(
        param.kind,
        Is::Labels | Is::Page | Is::Pages | Is::Space | Is::SpaceKeys | Is::Spaces | Is::Cql
    )
}

fn named(id: &str, name: impl Into<String>) -> Named {
    Named {
        id: id.into(),
        name: name.into().into(),
    }
}

/// What people call the default, or a value that isn't in the list.
fn word_for(param: &Param, value: &str) -> String {
    let all = match param.kind {
        Is::Choice(all) | Is::Several(all) => all,
        Is::Page => PAGES,
        Is::Space | Is::Spaces => SPACES,
        Is::SpaceKeys => HERE,
        _ => &[],
    };
    let one = |value: &str| {
        let found = all.iter().find(|it| it.0.eq_ignore_ascii_case(value));
        found.map_or(value.to_string(), |it| it.1.into())
    };
    value
        .split(',')
        .map(str::trim)
        .map(one)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Pages that a tree can start from without a name.
const PAGES: &[(&str, &str)] = &[
    ("@home", "The overview of the space"),
    ("@self", "This page"),
    ("@parent", "The page above this one"),
];
const SPACES: &[(&str, &str)] = &[
    ("@self", "The space of this page"),
    ("@all", "All spaces"),
    ("@favourite", "Starred spaces"),
    ("@favorite", "Starred spaces"),
    ("@global", "All but personal spaces"),
    ("@personal", "Personal spaces"),
];

/// A task report finds nothing for the words of [`SPACES`].
const HERE: &[(&str, &str)] = &[(CURRENT_SPACE, "The space of this page")];

/// What there is to choose from, by what goes in the page.
fn options(param: &Param, known: Option<&Known>, own: &str) -> Vec<Named> {
    let words = |all: &[(&str, &str)]| -> Vec<Named> {
        all.iter().map(|(id, name)| named(id, *name)).collect()
    };
    let spaces = || {
        let all = known.into_iter().flat_map(|it| &it.spaces);
        let mut all: Vec<_> = all
            .filter(|it| !it.archived)
            .map(|it| named(&it.key, it.name.clone()))
            .collect();
        all.sort_by_cached_key(|it| it.name.to_lowercase());
        all
    };
    match param.kind {
        Is::Choice(all) | Is::Several(all) => words(all),
        Is::Space => spaces(),
        Is::SpaceKeys => words(HERE).into_iter().chain(spaces()).collect(),
        Is::Pages => {
            let all = known.into_iter().flat_map(|it| &it.content);
            let all = all.filter(|it| matches!(it.kind, Kind::Page | Kind::Blog));
            let mut all: Vec<_> = all
                .filter_map(|it| {
                    let space = known.and_then(|known| known.space(it.space))?;
                    let name = match space.key == own {
                        true => it.title.clone(),
                        false => format!("{} ({})", it.title, space.name),
                    };
                    Some(named(&it.id.to_string(), name))
                })
                .collect();
            all.sort_by_cached_key(|it| it.name.to_lowercase());
            all
        }
        Is::Spaces => {
            // The two spellings are one choice.
            let words = words(SPACES)
                .into_iter()
                .filter(|it| &*it.id != "@favorite");
            words.chain(spaces()).collect()
        }
        Is::Page => {
            // Only the pages of the own space go without the key of it.
            let is_title_only = param.name == "rootPage";
            let mut all = Vec::new();
            for it in known.into_iter().flat_map(|it| &it.content) {
                let space = known.and_then(|known| known.space(it.space));
                // What shows a page can show a blog post too, by its day.
                let shows = param.name.is_empty();
                let is_post = shows && it.kind == Kind::Blog;
                let Some(space) = space.filter(|_| it.kind == Kind::Page || is_post) else {
                    continue;
                };
                let is_own = space.key == own;
                if is_post {
                    if let Some(made) = it.made.filter(|_| is_own) {
                        let day = made.format("%Y/%m/%d");
                        all.push(named(&format!("/{day}/{}", it.title), it.title.clone()));
                    }
                    continue;
                }
                if shows && is_own {
                    // Confluence takes the key of the own space off.
                    all.push(named(&it.title, it.title.clone()));
                    continue;
                }
                match is_title_only {
                    true if is_own => all.push(named(&it.title, it.title.clone())),
                    true => {}
                    false => {
                        let name = match is_own {
                            true => it.title.clone(),
                            false => format!("{} ({})", it.title, space.name),
                        };
                        all.push(named(&format!("{}:{}", space.key, it.title), name));
                    }
                }
            }
            all.sort_by_cached_key(|it| it.name.to_lowercase());
            match param.default.starts_with('@') {
                true => words(PAGES).into_iter().chain(all).collect(),
                false => all,
            }
        }
        _ => Vec::new(),
    }
}

/// What an empty field says.
fn hint(param: &Param) -> String {
    match param.kind {
        _ if !param.default.is_empty() => word_for(param, param.default),
        Is::Period => "Such as 3d or 2h 30m".into(),
        Is::Pattern => "Such as Draft.*".into(),
        Is::Cql => "label = \"vat\"".into(),
        Is::Text if param.name == "url" => "https://www.youtube.com/watch?v=…".into(),
        Is::Text if param.name.contains("jql") => "project = VAT and status = Done".into(),
        Is::People if param.required => "Choose a person".into(),
        Is::People => "Everyone".into(),
        Is::Labels if param.required => "Choose labels".into(),
        Is::Labels => "Any label".into(),
        Is::Space | Is::Spaces => "Every space".into(),
        Is::SpaceKeys => "Choose spaces".into(),
        Is::Pages => "Choose pages".into(),
        Is::Day => "Such as 31-12-2026".into(),
        Is::Page if param.name == "page" => "This page".into(),
        Is::Several(_) => "Everything".into(),
        _ => String::new(),
    }
}

/// What a control has, as it goes in the page.
fn as_text(value: &Value) -> String {
    let one = |it: &Value| {
        let id = it["accountId"]
            .as_str()
            .or(it["id"].as_str())
            .or(it.as_str());
        id.unwrap_or_default().to_string()
    };
    match value {
        Value::Array(all) => all.iter().map(one).collect::<Vec<_>>().join(","),
        one_value => one(one_value),
    }
}

/// The names in conditions, which only have ids.
fn with_names(filters: &mut [FieldFilter], offers: &ForQuery, cx: &App) {
    for filter in filters {
        let known = offers.options(&filter.field, None, cx);
        if let Test::Any(all) | Test::NoneOf(all) = &mut filter.test {
            for choice in all.iter_mut().flatten() {
                let mut names = known.iter().filter_map(|it| it.choice.as_ref());
                if let Some(found) = names.find(|it| it.ids == choice.ids) {
                    choice.name.clone_from(&found.name);
                }
            }
        }
    }
}

/// What there is to choose in the query of a macro.
struct ForQuery {
    copy: FromCopy,
}

impl Offers for ForQuery {
    fn fields(&self, cx: &App) -> Vec<FilterOn> {
        let all = conditions::FIELDS.iter();
        all.map(|(id, ..)| self.field(id, cx)).collect()
    }

    fn field(&self, id: &str, _: &App) -> FilterOn {
        let found = conditions::FIELDS.iter().find(|it| it.0 == id);
        let found = found.unwrap_or(&conditions::FIELDS[0]);
        FilterOn {
            id: id.into(),
            name: found.1.into(),
            control: found.2,
        }
    }

    fn options(&self, field: &str, test: Option<&Test>, cx: &App) -> Vec<Found> {
        let like = match field {
            "creator" | "owner" | "mention" | "lastModifier" => "contributor",
            "parent" => "ancestor",
            field => field,
        };
        let mut all = self.copy.options(like, test, cx);
        // CQL sees a live doc as a page.
        let is_live = |it: &Found| {
            let choice = it.choice.as_ref();
            choice.is_some_and(|it| it.ids.iter().any(|id| id == LIVE))
        };
        all.retain(|it| !is_live(it));
        if field == "space" {
            let here = Found {
                choice: Some(Choice {
                    name: "The space of this page".into(),
                    ids: vec![CURRENT_SPACE.into()],
                }),
                count: 0,
            };
            all.insert(0, here);
        }
        all
    }

    fn has_count(&self, field: &str, id: &str) -> bool {
        // The counts are those of the contributor, and of what has something below it.
        let is_counted = matches!(field, "label" | "type" | "contributor" | "space");
        is_counted && id != CURRENT_SPACE && self.copy.has_count(field, id)
    }

    fn look(&self, _: &str, _: &str, _: &App) -> Look {
        Look::Plain
    }

    fn me(&self, _: &App) -> String {
        CURRENT_USER.into()
    }

    fn week_start(&self, cx: &App) -> chrono::Weekday {
        self.copy.week_start(cx)
    }
}

impl MacroForm {
    /// `at` is where the macro is, and how it came there.
    pub fn new(
        text: Entity<TextEditor>,
        (at, came): (Spot, Came),
        settings: Settings,
        place: OnPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MacroForm {
        let start = settings.parameters().clone();
        let focus = cx.focus_handle();
        let mut form = MacroForm {
            text,
            at,
            came,
            applied: start.clone(),
            start,
            has_applied: false,
            settings,
            place,
            rows: Vec::new(),
            waits: false,
            cant_read: false,
            is_checked: false,
            wrong: None,
            typed: None,
            focus,
            scroll: ScrollHandle::new(),
            _reading: None,
        };
        let mut params = form.settings.params().into_iter();
        if params.any(is_from_copy) {
            let finder = form.place.finder.clone();
            finder.update(cx, |it, cx| it.start(cx));
            form.waits = finder.read(cx).known().is_none();
            if form.waits {
                let reading = cx.subscribe_in(
                    &finder,
                    window,
                    move |this, finder, _: &FinderEvent, window, cx| {
                        // It says so when there is nothing to read, or when that went wrong. It
                        // can work later.
                        let has_names = finder.read(cx).known().is_some();
                        let is_new = this.waits || this.cant_read && has_names;
                        if !is_new || finder.read(cx).is_reading() {
                            return;
                        }
                        this.waits = false;
                        this.cant_read = !has_names;
                        let has_keyboard = this.focus.contains_focused(window, cx);
                        this.rows.retain(|row| !is_from_copy(row.param));
                        let is_kept = this.rows.iter().any(|row| match &row.control {
                            Control::Field(it) => it.focus_handle(cx).contains_focused(window, cx),
                            _ => false,
                        });
                        this.make_rows(window, cx);
                        // Someone can have gone on in the text.
                        if has_keyboard && !is_kept {
                            this.focus_first(window, cx);
                        }
                    },
                );
                form._reading = Some(reading);
            }
        }
        if !form.waits {
            form.make_rows(window, cx);
        }
        form
    }

    pub fn name(&self) -> &'static str {
        self.settings.about.name
    }

    /// The keyboard goes to the first field.
    pub fn focus_first(&self, window: &mut Window, cx: &mut Context<Self>) {
        let first = self.rows.iter().find_map(|row| match &row.control {
            Control::Field(editor) => Some(editor.focus_handle(cx)),
            Control::Conditions { .. } | Control::Switch => None,
        });
        let first_row = self.rows.first().map(|it| &it.control);
        match first.filter(|_| matches!(first_row, Some(Control::Field(_)))) {
            Some(first) => first.focus(window, cx),
            None => self.focus.focus(window, cx),
        }
    }

    fn make_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let params = self.settings.params();
        let known = self.place.finder.read(cx).known().cloned();
        let mut old = std::mem::take(&mut self.rows);
        for param in params {
            // What is there keeps its keyboard.
            let was = old.iter().position(|it| std::ptr::eq(it.param, param));
            let row = match was {
                Some(at) => old.remove(at),
                None => self.row(param, known.as_deref(), window, cx),
            };
            self.rows.push(row);
        }
        cx.notify();
    }

    fn row(
        &self,
        param: &'static Param,
        known: Option<&Known>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Row {
        let had = self.settings.get(param).to_string();
        let chosen = match param.kind {
            Is::Cql => self.settings.query().unwrap_or_default(),
            _ => had.clone(),
        };
        if param.kind == Is::Switch {
            return Row {
                param,
                control: Control::Switch,
                last: String::new(),
                had,
                _listening: None,
            };
        }
        if param.kind == Is::Cql
            && let Some(mut filters) = conditions::read(&chosen)
        {
            let copy = FromCopy {
                finder: self.place.offers.finder.clone(),
                jira: self.place.offers.jira.clone(),
                archived: self.place.offers.archived.clone(),
                among: None,
            };
            let offers = ForQuery { copy };
            with_names(&mut filters, &offers, cx);
            let offers: Rc<dyn Offers> = Rc::new(offers);
            let bar = cx.new(|cx| FilterBar::new(offers, true, cx.focus_handle()));
            let fixed = vec!["label".to_string()];
            let shown = filters.clone();
            bar.update(cx, |bar, cx| bar.show(fixed, shown, window, cx));
            let listening = cx.subscribe_in(&bar, window, Self::condition);
            return Row {
                param,
                last: conditions::write(&filters),
                had,
                control: Control::Conditions { bar, filters },
                _listening: Some(listening),
            };
        }
        let options = options(param, known, &self.place.space);
        let one = |id: &str| {
            let found = options.iter().find(|it| it.id.eq_ignore_ascii_case(id));
            let name = match found {
                Some(it) => it.name.to_string(),
                None if param.kind == Is::Pages && known.is_some() => {
                    format!("A page that isn't here ({id})")
                }
                None => word_for(param, id),
            };
            json!({"id": id, "name": name})
        };
        let parts = || {
            let parts = chosen.split(',').map(str::trim);
            parts.filter(|it| !it.is_empty())
        };
        let (kind, value) = match param.kind {
            // Confluence always does one of these.
            Is::Choice(_) if !param.default.is_empty() => (
                FieldKind::Choice(options.clone()),
                one(self.settings.value(param)),
            ),
            Is::Choice(_) | Is::Page | Is::Space => {
                let value = match &*chosen {
                    "" => Value::Null,
                    id => one(id),
                };
                (FieldKind::Choice(options.clone()), value)
            }
            Is::Several(_) | Is::Spaces | Is::SpaceKeys | Is::Pages => {
                let value = parts().map(one).collect();
                (FieldKind::Choices(options.clone()), Value::Array(value))
            }
            Is::Labels => {
                let value = parts().map(|it| json!(it)).collect();
                (FieldKind::Labels, Value::Array(value))
            }
            // Such as whose picture it is.
            Is::People if param.required => {
                let name = known.and_then(|it| it.person(&chosen)).unwrap_or("Someone");
                let value = match chosen.is_empty() {
                    true => Value::Null,
                    false => json!({"accountId": &*chosen, "displayName": name}),
                };
                (FieldKind::Person, value)
            }
            Is::People => {
                let name = |id: &str| known.and_then(|it| it.person(id)).unwrap_or("Someone");
                let value = parts().map(|id| json!({"accountId": id, "displayName": name(id)}));
                (FieldKind::People, Value::Array(value.collect()))
            }
            // A number is a text here, so that what is wrong can be said in one way.
            _ => (
                FieldKind::Text,
                match chosen.is_empty() {
                    true => Value::Null,
                    false => json!(chosen),
                },
            ),
        };
        let labels = match param.kind {
            Is::Labels => {
                let all = known.into_iter().flat_map(|it| &it.content);
                let all = all
                    .filter_map(|it| it.extras.as_ref())
                    .flat_map(|it| &it.labels);
                let mut all: Vec<String> = all.cloned().collect();
                all.sort();
                all.dedup();
                all
            }
            _ => Vec::new(),
        };
        let help = Help {
            questions: self.place.questions.clone(),
            people: vec![self.place.me.clone()],
            labels,
            has_all_labels: true,
            empty: Some(hint(param).into()).filter(|it: &SharedString| !it.is_empty()),
            ..Help::default()
        };
        let id = match param.name {
            "" => "macro-name".to_string(),
            name => format!("macro-{name}"),
        };
        let is_required = matches!(param.kind, Is::Choice(_)) && !param.default.is_empty();
        let editor = FieldEditor::in_form(
            (id, param.label.into()),
            is_required,
            &kind,
            &value,
            &Rc::new(help),
            window,
            cx,
        );
        let is_typed = kind == FieldKind::Text;
        let listening = cx.subscribe_in(&editor, window, move |this, _, event, window, cx| {
            if let FieldEvent::Changed = event {
                match is_typed {
                    true => this.wait(window, cx),
                    false => {
                        this.apply(window, cx);
                    }
                }
            }
        });
        let first = editor.read(cx).value(cx);
        Row {
            param,
            last: first.as_ref().map(as_text).unwrap_or_default(),
            had,
            control: Control::Field(editor),
            _listening: Some(listening),
        }
    }

    /// Someone chose something in the query.
    fn condition(
        &mut self,
        _: &Entity<FilterBar>,
        FilterChanged(new): &FilterChanged,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.choose_condition(new.clone(), window, cx);
    }

    /// There is one query in a form.
    pub fn choose_condition(
        &mut self,
        new: FieldFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for row in &mut self.rows {
            if let Control::Conditions { bar, filters } = &mut row.control {
                match filters.iter_mut().find(|it| it.field == new.field) {
                    Some(was) => was.test = new.test.clone(),
                    None => filters.push(new.clone()),
                }
                filters.retain(|it| !it.test.is_empty());
                let filters = filters.clone();
                bar.update(cx, |bar, cx| {
                    bar.show(vec!["label".into()], filters, window, cx);
                });
            }
        }
        self.apply(window, cx);
    }

    fn switch(
        &mut self,
        param: &'static Param,
        is_on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings
            .set(param, if is_on { "true" } else { "false" });
        self.apply(window, cx);
    }

    /// Someone types.
    fn wait(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.put(false, window, cx);
        self.typed = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let _ = this.update_in(cx, |this, window, cx| this.apply(window, cx));
        }));
    }

    /// Puts what is filled in, in the text. What is wrong stays out of it, and says so.
    pub fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let is_shown = self.typed.take().is_none();
        if self.put(true, window, cx) || !is_shown {
            cx.emit(Applied);
        }
        self.wrong.is_none()
    }

    /// Gives whether the text has something else now. Someone who is still typing doesn't hear yet
    /// what is wrong.
    fn put(&mut self, says: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut wrong = None;
        for row in &mut self.rows {
            let value = match &row.control {
                Control::Switch => continue,
                Control::Conditions { filters, .. } => conditions::write(filters),
                Control::Field(editor) => match editor.read(cx).value(cx) {
                    Ok(value) => as_text(&value),
                    Err(why) => {
                        wrong = Some((row.param.label, why.to_string()));
                        continue;
                    }
                },
            };
            // What nobody touched stays as the page has it, also when it is odd.
            if value == row.last {
                continue;
            }
            if let Some(why) = forms::problem(row.param, &value) {
                if says && let Control::Field(editor) = &row.control {
                    editor.update(cx, |it, cx| it.refuse(why.clone(), cx));
                }
                wrong = Some((row.param.label, why));
                continue;
            }
            self.settings.set(row.param, &value);
            row.had = self.settings.get(row.param).into();
            row.last = value;
        }
        // One choice can take out another, and that shows too.
        for at in 0..self.rows.len() {
            let row = &self.rows[at];
            let now = self.settings.get(row.param);
            if now == row.had {
                continue;
            }
            match row.control {
                Control::Switch => self.rows[at].had = now.into(),
                _ => {
                    let known = self.place.finder.read(cx).known().cloned();
                    self.rows[at] = self.row(row.param, known.as_deref(), window, cx);
                }
            }
        }
        self.wrong = wrong;
        // Another kind of chart has other choices.
        let shown = self.settings.params();
        let is_same = shown.len() == self.rows.len()
            && shown
                .iter()
                .zip(&self.rows)
                .all(|(it, row)| std::ptr::eq(*it, row.param));
        if !is_same {
            self.make_rows(window, cx);
        }
        let new = self.settings.parameters().clone();
        let is_new = new != self.applied;
        if is_new {
            let goes_on = self.has_applied || self.came != Came::Before;
            let (at, text) = (self.at, self.text.clone());
            let sent = new.clone();
            // Set first: the text tells the page about it at once.
            self.applied = new;
            self.has_applied = true;
            text.update(cx, |it, cx| it.set_macro(at, sent, goes_on, window, cx));
        }
        cx.notify();
        is_new
    }

    /// Whether the text still has the macro as this form left it. After an undo it hasn't.
    pub fn is_same_as_text(&self, cx: &App) -> bool {
        let it = self.text.read(cx).macro_at(self.at);
        it.is_some_and(|it| it.params.raw == self.applied)
    }

    /// Someone goes on somewhere else. What was typed last still counts. Gives what didn't get in
    /// the text.
    pub fn end(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let mut waits = self.typed.is_some();
        for row in &mut self.rows {
            if let Control::Conditions { bar, filters } = &mut row.control
                && let Some(new) = bar.update(cx, |bar, cx| bar.close(cx))
            {
                filters.retain(|it| it.field != new.field);
                filters.push(new);
                waits = true;
            }
        }
        if waits && self.is_same_as_text(cx) {
            self.apply(window, cx);
        }
        let (label, why) = self.wrong.as_ref()?;
        let (name, why) = (self.name(), why.trim_end_matches('.'));
        Some(format!("“{label}” of {name} wasn't changed. {why}."))
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_right = self.apply(window, cx);
        self.is_checked = true;
        let missing = self.settings.missing();
        if let Some(param) = missing {
            let row = self.rows.iter().find(|it| std::ptr::eq(it.param, param));
            if let Some(Control::Field(editor)) = row.map(|it| &it.control) {
                editor.update(cx, |it, cx| it.refuse("Fill this in", cx));
                editor.focus_handle(cx).focus(window, cx);
            }
        }
        cx.notify();
        if is_right && missing.is_none() {
            self.leave(window, cx);
        }
    }

    /// Everything as it was when the form opened. A new macro goes away.
    pub fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.typed = None;
        let (at, came) = (self.at, self.came);
        if self.is_same_as_text(cx) {
            if came != Came::Before {
                self.text
                    .update(cx, |it, cx| it.take_back(at, came, window, cx));
            } else if self.applied != self.start {
                let start = self.start.clone();
                // A step of its own, so that undo brings the choices back.
                self.text
                    .update(cx, |it, cx| it.set_macro(at, start, false, window, cx));
            }
        }
        self.leave(window, cx);
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.focus_handle(cx).focus(window, cx);
        cx.emit(Closed);
    }

    fn draw(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let param = row.param;
        match &row.control {
            Control::Switch => {
                let is_on = self.settings.value(param).eq_ignore_ascii_case("true");
                let switch = Switch::new(SharedString::from(format!("macro-{}", param.name)))
                    .small()
                    .checked(is_on)
                    .label(param.label)
                    .on_change(cx.listener(move |this, on: &bool, window, cx| {
                        this.switch(param, *on, window, cx);
                    }));
                switch.into_any_element()
            }
            Control::Field(editor) => form::field()
                .label(param.label)
                .required(param.required)
                .child(editor.clone())
                .into_any_element(),
            Control::Conditions { bar, .. } => {
                let is_missing = self.is_checked && self.settings.missing().is_some();
                let missing = is_missing.then(|| {
                    let text = "Choose at least one label or another condition";
                    div()
                        .id("no-conditions")
                        .role(Role::Alert)
                        .aria_label(text)
                        .test_support()
                        .child(problem(text, cx))
                });
                form::field()
                    .label(param.label)
                    .required(param.required)
                    .child(v_flex().gap_1().child(bar.clone()).children(missing))
                    .into_any_element()
            }
        }
    }

    fn notes(&self, cx: &App) -> Option<AnyElement> {
        let here = (&*self.place.space, &*self.place.title);
        self.settings.shows_itself(here).then(|| {
            let text = "This is the page itself. A page can't show itself.";
            div()
                .id("shows-itself")
                .test_support()
                .child(problem(text, cx))
                .into_any_element()
        })
    }
}

impl Render for MacroForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let name = self.name();
        let rows = self.rows.iter();
        let rows: Vec<_> = rows
            .map(|row| div().flex_none().child(self.draw(row, cx)))
            .collect();
        let close = Button::new("close-macro-form")
            .ghost()
            .xsmall()
            .icon(IconName::X)
            .tooltip("Cancel")
            .accessibility_label("Cancel")
            .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)));
        let top = h_flex()
            .flex_shrink_0()
            .justify_between()
            .gap_2()
            .pl_4()
            .pr_2()
            .pt_3()
            .pb_2()
            .child(
                div()
                    .id("macro-form-title")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(name)
                    .test_support()
                    .min_w_0()
                    .truncate()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(name),
            )
            .child(close);
        let waits = self.waits.then(|| {
            div()
                .id("macro-form-waits")
                .role(Role::Status)
                .aria_label("Reading pages and labels")
                .test_support()
                .text_color(roles.text_muted)
                .child("Reading pages and labels…")
        });
        let list = v_flex()
            .id("macro-form-rows")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px_4()
            .pt_1()
            .pb_4()
            .gap_4()
            .text_sm()
            .children(waits)
            .children(self.cant_read.then(|| {
                let text = "Jirst can't read its copy, so there are no names to choose from";
                div().id("no-names").test_support().child(problem(text, cx))
            }))
            .children(self.notes(cx))
            .children(rows);
        let buttons = h_flex()
            .flex_shrink_0()
            .justify_end()
            .gap_2()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(roles.line)
            .child(
                Button::new("cancel-macro")
                    .ghost()
                    .small()
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
            )
            .child(
                Button::new("macro-done")
                    .primary()
                    .small()
                    .label("Done")
                    .on_click(cx.listener(|this, _, window, cx| this.done(window, cx))),
            );
        v_flex()
            .id("macro-form")
            .role(Role::Form)
            .aria_label(format!("Set up {name}"))
            .test_support()
            // Letters aren't shortcuts here.
            .key_context("PopoverContent")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let keys = &event.keystroke;
                if keys.modifiers.modified()
                    && !(keys.modifiers.secondary(cx) && keys.key == "enter")
                {
                    return;
                }
                match &*keys.key {
                    "escape" => this.cancel(window, cx),
                    // In a field on one line. A button has its own.
                    "enter" => this.done(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .size_full()
            .bg(roles.raised)
            .text_color(roles.text)
            .child(top)
            .child(list)
            .child(buttons)
            .vertical_scrollbar(&self.scroll)
    }
}
