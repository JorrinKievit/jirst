//! One editor per kind of field with made-up answers, for the gallery.

use std::{collections::HashMap, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::{
    Context, Entity, FocusHandle, FontWeight, IntoElement, Render, SharedString, Subscription,
    Window,
    base::TestSupportExt,
    component::{
        button::{Button, ButtonVariants},
        h_flex,
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    api::ApiError,
    ask::{Among, FieldKind, FormField, Level, Questions, SprintChoice},
    edits::{Change, Person, Transition},
    facts::Named,
    goals::{Goal, HomeKind},
    model::{RefKind, Reference},
    query::{Columns, Suggestion},
};
use serde_json::{Value, json};

use crate::{
    fields::{Above, FieldEditor, FieldEvent, FieldPlace, Help, Left, can_edit},
    sample::PEOPLE,
    theme::{ActiveRoles, raised_shadow},
    ui::{Priority, WorkType, name},
};

type Answer<T> = Result<T, ApiError>;

/// Jira, as far as fields ask it something.
pub struct SampleJira;

fn person(index: usize) -> Person {
    Person {
        id: index.to_string(),
        name: PEOPLE[index].into(),
        email: Some(format!("{index}@example.com")),
    }
}

/// As slow as Jira, except in the tests.
fn think() {
    if !cfg!(test) {
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn with_text(all: &[&str], text: &str) -> Vec<String> {
    let text = text.to_lowercase();
    let fits = all.iter().filter(|it| it.to_lowercase().contains(&text));
    fits.map(ToString::to_string).collect()
}

impl Questions for SampleJira {
    fn assignable(&self, _: Among, text: &str) -> Answer<Vec<Person>> {
        think();
        let all = (0..PEOPLE.len()).map(person);
        let text = text.to_lowercase();
        Ok(all
            .filter(|it| it.name.to_lowercase().contains(&text))
            .collect())
    }
    fn mentionable(&self, among: Among, text: &str) -> Answer<Vec<Person>> {
        self.assignable(among, text)
    }
    fn labels(&self, text: &str) -> Answer<Vec<String>> {
        think();
        Ok(with_text(&["harbour", "harbour-master", "tickets"], text))
    }
    fn groups(&self, text: &str) -> Answer<Vec<Named>> {
        think();
        let all = with_text(&["Captains", "Harbour masters", "Ticket office"], text);
        Ok(all.iter().map(|it| named(it, it)).collect())
    }
    fn roles(&self, _: &str) -> Answer<Vec<Named>> {
        think();
        Ok(all(&["Administrators", "Members"]))
    }
    fn sprints(&self, _: &str) -> Answer<Vec<SprintChoice>> {
        think();
        let sprint = |id, name: &str, active| SprintChoice {
            id,
            name: name.into(),
            active,
            board: "Ferry board".into(),
            board_id: 7,
        };
        Ok(vec![
            sprint(12, "Sprint 12", true),
            sprint(13, "Sprint 13", false),
            sprint(14, "Winter, still empty", false),
        ])
    }
    fn levels(&self) -> Answer<Vec<Level>> {
        think();
        let level = |id: &str, name: &str, colour: &str, description: &str| Level {
            id: id.into(),
            name: name.into(),
            colour: Some(colour.into()),
            description: Some(description.into()),
        };
        Ok(vec![
            level("1", "Public", "GREEN", "Anyone can see it"),
            level("2", "Internal", "YELLOW", "Only for colleagues"),
            level("3", "Secret", "RED", "Only for people who need it"),
        ])
    }

    fn goals(&self, kind: HomeKind, text: &str) -> Answer<Vec<Goal>> {
        think();
        match text {
            "No connection" => return Err(ApiError::Offline),
            "No goals on this site" => {
                return Err(ApiError::Refused {
                    status: 500,
                    messages: vec![kind.not_used().into()],
                });
            }
            _ => {}
        }
        let text = text.to_lowercase();
        let all = sample_homes(kind).into_iter();
        // A link has the key at its end.
        Ok(all
            .filter(|it| it.name.to_lowercase().contains(&text) || it.url.to_lowercase() == text)
            .collect())
    }
    fn goal_types(&self) -> Answer<Vec<Named>> {
        Ok(vec![named("1", "Objective")])
    }
    fn create_goal(&self, name: &str, _: &str) -> Answer<Goal> {
        think();
        match name {
            "Refuse this" => Err(ApiError::NotAllowed),
            name => Ok(home(HomeKind::Goal, 9, name, "pending")),
        }
    }
    fn create_project(&self, name: &str) -> Answer<Goal> {
        think();
        Ok(home(HomeKind::Project, 9, name, "pending"))
    }

    fn transitions(&self, _: u64) -> Answer<Vec<Transition>> {
        Err(ApiError::Offline)
    }
    fn form(&self, _: u64, _: &str) -> Answer<Vec<FormField>> {
        Err(ApiError::Offline)
    }
    fn query(&self, _: &str, _: u32) -> Answer<Vec<u64>> {
        Err(ApiError::Offline)
    }
    fn query_page(&self, _: &str, _: Option<&str>) -> Answer<(Vec<u64>, Option<String>)> {
        Err(ApiError::Offline)
    }
    fn check(&self, _: &str) -> Answer<Vec<String>> {
        Err(ApiError::Offline)
    }
    fn suggestions(&self, _: &str, _: &str, _: Option<&str>) -> Answer<Vec<Suggestion>> {
        Err(ApiError::Offline)
    }
    fn columns(&self, _: Option<&str>) -> Answer<Columns> {
        Err(ApiError::Offline)
    }
    fn find_key(&self, _: &str) -> Answer<Option<u64>> {
        Err(ApiError::Offline)
    }
    fn pictures(&self, _: u64, _: Option<&str>) -> Answer<Vec<String>> {
        Err(ApiError::Offline)
    }
    fn threads(&self, _: u64) -> Answer<HashMap<String, Option<String>>> {
        Err(ApiError::Offline)
    }
    fn file(&self, _: &str, _: bool) -> Answer<Vec<u8>> {
        Err(ApiError::Offline)
    }
}

fn home(kind: HomeKind, at: usize, name: &str, status: &str) -> Goal {
    let word = match kind {
        HomeKind::Goal => "goal",
        HomeKind::Project => "project",
    };
    Goal {
        id: format!("ari:cloud:townsquare:sample:{word}/{at}"),
        key: format!("FERRY-{at}"),
        name: name.into(),
        url: format!("https://home.atlassian.com/{word}/FERRY-{at}"),
        status: Some(status.into()),
        target: None,
        owner: None,
    }
}

fn sample_homes(kind: HomeKind) -> Vec<Goal> {
    let all = match kind {
        HomeKind::Goal => [
            ("Every boat on time", "on_track"),
            ("Half the waste", "off_track"),
            ("Tickets without paper", "done"),
        ],
        HomeKind::Project => [
            ("New harbour", "on_track"),
            ("Night boats", "pending"),
            ("Winter timetable", "paused"),
        ],
    };
    let all = all.iter().zip(1..);
    all.map(|((name, status), at)| home(kind, at, name, status))
        .collect()
}

fn named(id: &str, name: &str) -> Named {
    Named {
        id: id.into(),
        name: name.into(),
    }
}

fn all(names: &[&str]) -> Vec<Named> {
    let names = names.iter().enumerate();
    names
        .map(|(at, name)| named(&at.to_string(), name))
        .collect()
}

pub fn help() -> Help {
    let version = |id: &str, name: &str| Reference {
        kind: RefKind::Version,
        id: id.into(),
        name: name.into(),
        json: json!({"released": name == "1.0", "archived": name == "0.9"}),
    };
    let priorities = Priority::ALL.into_iter().enumerate();
    let types = [WorkType::Story, WorkType::Task, WorkType::Bug];
    let types = types.into_iter().enumerate();
    Help {
        questions: Some(Arc::new(SampleJira)),
        people: vec![person(0), person(1)],
        labels: ["boats", "night", "quotes"].map(Into::into).into(),
        teams: all(&["Captains", "Ticket office"]),
        versions: vec![
            version("0", "0.9"),
            version("1", "1.0"),
            version("2", "1.1"),
        ],
        parents: Rc::new(|text, _| {
            let all = [(1, "Tickets on your phone"), (2, "Boats after midnight")];
            let all = all.map(|(id, summary)| Above {
                id,
                key: format!("FERRY-{id}"),
                summary: summary.into(),
                work_type: "epic".into(),
            });
            let text = text.to_lowercase();
            let fits = |it: &Above| {
                format!("{} {}", it.key, it.summary)
                    .to_lowercase()
                    .contains(&text)
            };
            all.into_iter().filter(fits).collect()
        }),
        priorities: priorities.map(|(at, it)| (at.to_string(), it)).collect(),
        work_types: types
            .map(|(at, it)| (at.to_string(), it))
            .chain([("epic".into(), WorkType::Epic)])
            .collect::<HashMap<_, _>>(),
        ..Help::default()
    }
}

/// One of every kind, with its value.
pub fn samples() -> Vec<(FormField, Value)> {
    let field = |id: &str, name: &str, kind: FieldKind| FormField {
        id: id.into(),
        name: name.into(),
        required: false,
        kind,
        default: None,
        operations: ["add", "set", "remove"].map(Into::into).into(),
    };
    let one = |id: &str, name: &str| json!({"id": id, "name": name});
    let who = |at: usize| json!({"accountId": at.to_string(), "displayName": PEOPLE[at]});
    let priorities = all(&Priority::ALL.map(Priority::name));
    let cascade = vec![
        (named("1", "Harbour"), all(&["Pier 1", "Pier 2"])),
        (named("2", "Boat"), Vec::new()),
    ];
    let text = json!({"type": "doc", "version": 1, "content": [{"type": "paragraph",
        "content": [{"type": "text", "text": "Rain, and waves of two metres"}]}]});
    let sprint = json!([{"id": 11, "name": "Sprint 11", "state": "closed"},
        {"id": 12, "name": "Sprint 12", "state": "active", "boardId": 7}]);
    let parent = json!({"id": "1", "key": "FERRY-1", "fields": {"summary": "Tickets on your phone", "issuetype": {"id": "epic"}}});
    let roles = json!({"issuerestrictions": {"projectrole": [one("0", "Administrators")]}});
    vec![
        (field("assignee", "Assignee", FieldKind::Person), who(0)),
        (
            field("priority", "Priority", FieldKind::Choice(priorities)),
            one("2", "Medium"),
        ),
        (
            field("labels", "Labels", FieldKind::Labels),
            json!(["night"]),
        ),
        (field("parent", "Parent", FieldKind::Parent), parent),
        (field("customfield_1", "Sprint", FieldKind::Sprint), sprint),
        (
            field(
                "fixVersions",
                "Fix versions",
                FieldKind::Versions(all(&["0.9", "1.0", "1.1"])),
            ),
            json!([one("2", "1.1")]),
        ),
        (
            field(
                "components",
                "Components",
                FieldKind::Components(all(&["App", "Quotes", "Website"])),
            ),
            json!([]),
        ),
        (
            field(
                "customfield_2",
                "Weather",
                FieldKind::Choices(all(&["Fog", "Rain", "Storm"])),
            ),
            json!([{"id": "1", "value": "Rain"}]),
        ),
        (
            field("customfield_3", "Place", FieldKind::Cascade(cascade)),
            json!({"id": "1", "value": "Harbour", "child": {"id": "0", "value": "Pier 1"}}),
        ),
        (
            field("duedate", "Due date", FieldKind::Date),
            json!("2026-12-31"),
        ),
        (
            field("customfield_4", "Departure", FieldKind::DateTime),
            Value::Null,
        ),
        (
            field("timeoriginalestimate", "Original estimate", FieldKind::Time),
            json!(9000),
        ),
        (
            field("timeestimate", "Remaining estimate", FieldKind::Time),
            Value::Null,
        ),
        (
            field("customfield_5", "Story points", FieldKind::Number),
            json!(3.0),
        ),
        (
            field("customfield_6", "Boat", FieldKind::Text),
            json!("Sea Breeze"),
        ),
        (
            field("customfield_7", "Timetable", FieldKind::Url),
            Value::Null,
        ),
        (
            field("customfield_8", "Crew", FieldKind::People),
            json!([who(1)]),
        ),
        (
            field("customfield_9", "Owner group", FieldKind::Group),
            Value::Null,
        ),
        (
            field("customfield_10", "Informed", FieldKind::Groups),
            json!([]),
        ),
        (
            field("customfield_11", "Team", FieldKind::Team),
            one("0", "Captains"),
        ),
        (
            field(
                "issuetype",
                "Work type",
                FieldKind::WorkType(all(&["Story", "Task", "Bug"])),
            ),
            one("0", "Story"),
        ),
        (
            field(
                "security",
                "Security level",
                FieldKind::Security(all(&["Crew only", "Management"])),
            ),
            Value::Null,
        ),
        (
            field("issuerestriction", "Restricted to", FieldKind::Restriction),
            roles,
        ),
        (
            field(
                "classification",
                "Classification",
                FieldKind::Classification,
            ),
            Value::Null,
        ),
        (
            field("customfield_12", "Remarks", FieldKind::LongText),
            text,
        ),
        (
            field("customfield_14", "Goals", FieldKind::Goals),
            json!([sample_homes(HomeKind::Goal)[0].json()]),
        ),
        (
            field(
                "customfield_15",
                "Atlassian project",
                FieldKind::AtlassianProject,
            ),
            sample_homes(HomeKind::Project)[0].json(),
        ),
        (
            field("customfield_13", "Severity matrix", FieldKind::Unknown),
            json!("From an add-on"),
        ),
    ]
}

struct Row {
    field: FormField,
    value: Value,
    focus: FocusHandle,
    /// The same field in a form.
    form: Entity<FieldEditor>,
}

pub struct SampleFields {
    rows: Vec<Row>,
    pub place: FieldPlace,
    pub open: Option<(usize, Entity<FieldEditor>, Subscription)>,
    /// What the panel would have saved.
    pub saved: Vec<Change>,
}

impl SampleFields {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> SampleFields {
        let place = FieldPlace {
            space: "1".into(),
            space_key: "FERRY".into(),
            item: Some("FERRY-7".into()),
            is_subtask: false,
            in_panel: true,
            estimate_of: None,
            help: Rc::new(help()),
        };
        SampleFields::with(samples(), place, window, cx)
    }

    pub fn with(
        fields: Vec<(FormField, Value)>,
        place: FieldPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SampleFields {
        let in_form = FieldPlace {
            in_panel: false,
            ..place.clone()
        };
        let rows = fields.into_iter().map(|(field, value)| Row {
            form: cx.new(|cx| FieldEditor::new(&field, &value, in_form.clone(), window, cx)),
            focus: cx.focus_handle(),
            field,
            value,
        });
        SampleFields {
            rows: rows.collect(),
            place,
            open: None,
            saved: Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn form(&self, at: usize) -> Entity<FieldEditor> {
        self.rows[at].form.clone()
    }

    pub fn edit(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let row = &self.rows[at];
        if !can_edit(&row.field.kind, self.place.is_subtask) {
            return;
        }
        let place = self.place.clone();
        let editor = cx.new(|cx| FieldEditor::new(&row.field, &row.value, place, window, cx));
        let done = cx.subscribe_in(&editor, window, move |this, editor, event, window, cx| {
            let left = match event {
                FieldEvent::Changed => return,
                FieldEvent::Cancel => Left::Here,
                FieldEvent::Save(left) => {
                    if let Some(change) = editor.read(cx).change(cx) {
                        this.rows[at].value = editor.read(cx).value(cx).unwrap_or_default();
                        this.saved.push(change);
                    }
                    *left
                }
            };
            // A click can have opened another one.
            if this.open.as_ref().is_some_and(|open| open.1 == *editor) {
                this.open = None;
            }
            let to = match left {
                Left::Here => Some(at),
                Left::Next => Some(at + 1),
                Left::Previous => at.checked_sub(1),
                Left::Elsewhere => None,
            };
            if let Some(row) = to.and_then(|at| this.rows.get(at)) {
                row.focus.focus(window, cx);
            }
            cx.notify();
        });
        self.open = Some((at, editor, done));
        cx.notify();
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let row = &self.rows[at];
        let muted = cx.roles().text_muted;
        let label = SharedString::from(row.field.name.clone());
        let open = self.open.as_ref().filter(|open| open.0 == at);
        let value = match open {
            Some((_, editor, _)) => editor.clone().into_any_element(),
            None => {
                let text = self.place.text(&row.field.kind, &row.value);
                let is_empty = text.is_empty();
                let text = SharedString::from(if is_empty { "None".into() } else { text });
                let id = SharedString::from(format!("value-{}", row.field.id));
                Button::new(id)
                    .ghost()
                    .w_full()
                    .px_2()
                    .track_focus(&row.focus)
                    .accessibility_label(format!("{label}: {text}"))
                    .child(
                        div()
                            .w_full()
                            .text_left()
                            .when(is_empty, |it| it.text_color(muted))
                            .child(name("value", text)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.edit(at, window, cx)))
                    .into_any_element()
            }
        };
        let named = |content: gpui_kit::AnyElement| {
            h_flex()
                .items_start()
                .gap_2()
                .text_sm()
                .child(
                    div()
                        .w(px(130.))
                        .flex_shrink_0()
                        .py_1p5()
                        .text_color(muted)
                        .child(name("name", label.clone())),
                )
                .child(div().w(px(260.)).child(content))
        };
        h_flex()
            .items_start()
            .gap_8()
            .child(named(value))
            .child(named(row.form.clone().into_any_element()))
    }
}

impl Render for SampleFields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<_> = (0..self.rows.len()).map(|at| self.row(at, cx)).collect();
        let heading = |text: &'static str| {
            let heading = div().w(px(398.)).font_weight(FontWeight::SEMIBOLD);
            heading.child(text)
        };
        let last = self.saved.last().map(Change::words);
        let last = SharedString::from(match last {
            Some(words) => format!("Saved: {words}"),
            None => "Nothing saved yet".into(),
        });
        let paper = v_flex()
            .gap_2()
            .p_6()
            .rounded(px(10.))
            .bg(cx.roles().raised)
            .shadow(raised_shadow(cx))
            .child(
                h_flex()
                    .gap_8()
                    .child(heading("In the panel"))
                    .child(heading("In a form")),
            )
            .children(rows)
            .child(
                div()
                    .id("saved")
                    .aria_label(last.clone())
                    .pt_4()
                    .text_sm()
                    .text_color(cx.roles().text_muted)
                    .child(last)
                    .test_support(),
            );
        div()
            .size_full()
            .overflow_y_scrollbar()
            .child(h_flex().items_start().p_6().child(paper))
    }
}
