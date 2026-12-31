//! The details of a work item: every field that isn't shown elsewhere, with the way to change it.

use std::rc::Rc;

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, IntoElement, Role, SharedString,
    Stateful, Window,
    assets::IconName,
    base::{A11yDisabledExt, TestSupportExt},
    component::{
        ElementExt, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px, rems,
};
use jirst_core::{
    adf::{self, Block, Inline, Marks},
    agents::Session,
    ask::{FieldKind, FormField},
    details::{Shown, details, is_detail},
    edits::Person,
    forms::May,
    goals::HomeKind,
    item_layout::{ItemLayout, Part},
    jql::{Names, quote},
    model::{Reference, WorkItem},
};

use super::{
    Content, Open, Panel, below, day_text, due_text,
    editing::{is_classification, is_lock},
    more,
    related::{pressable, pressable_with},
    time_text, with_icon,
};
use crate::{
    agents::{AGENT, name_of},
    all_work::Search,
    board::{card::shown_key, face::agent_sign},
    edit::comment::DESCRIPTION,
    fields::{
        FieldPlace, can_edit,
        goals::{self, Home},
        value_of,
    },
    shell::Shell,
    theme::ActiveRoles,
    ui::{Priority, name, person},
    window_tabs::opens::*,
};

/// The fields that aren't in the list of details.
const ELSEWHERE: [&str; 2] = ["summary", DESCRIPTION];

/// A field with its value, ready to draw.
pub(super) struct Field {
    pub id: String,
    pub name: SharedString,
    /// `None` when it is empty.
    pub value: Option<Value>,
    pub how: How,
    /// The board that this is the estimate of.
    pub estimate_of: Option<String>,
    pub is_pinned: bool,
    /// Where Jira shows it. `None` when Jirst doesn't know, or when Jira has it elsewhere.
    pub part: Option<Part>,
    /// The key of the work item above it that the value comes from.
    pub inherited: Option<String>,
}

/// How someone changes it.
pub(super) enum How {
    /// Not at all.
    Plain,
    /// In its place.
    Edit(FormField),
    /// With the list of people, which the key for it opens too.
    Assignee,
    /// Jirst has no editor for it.
    Browser,
}

pub(super) enum Value {
    /// In the person's own words, or something with a link in it. It can be selected.
    Text(Rc<[Block]>),
    /// Pressing it opens the editor.
    Line(SharedString),
    Priority {
        id: String,
        name: SharedString,
    },
    People(Vec<Person>),
    WorkItem {
        key: String,
        summary: SharedString,
    },
    /// Goals, or an Atlassian project.
    Homes(Vec<Home>),
    /// Pressing one opens the work items with it.
    Labels(Vec<SharedString>),
    /// What each agent did last.
    Agents(Vec<Session>),
    /// Jirst can't show it.
    Unknown,
}

/// What Jirst knows about changing a work item.
pub(super) struct Rules<'a> {
    pub form: &'a [FormField],
    pub may: May,
    /// The board that the work item is a card on, and the field of its estimate.
    pub estimate: Option<(String, String)>,
    pub place: Option<&'a FieldPlace>,
    pub names: Option<&'a Names>,
    /// The Atlassian project of the nearest work item above this one, with the key of that.
    pub project_above: Option<(String, serde_json::Value)>,
}

/// The fields in Jira's order. `site` are all fields that the site has.
pub(super) fn read(item: &WorkItem, site: &[Reference], rules: Rules) -> Vec<Field> {
    let is_subtask = rules.place.is_some_and(|place| place.is_subtask);
    let mut form = rules.form.to_vec();
    let on_site = |id: &str| site.iter().find(|field| field.id == id);
    let estimate = rules.estimate.filter(|_| rules.may.edit && !is_subtask);
    if let Some((_, id)) = &estimate
        && !form.iter().any(|field| field.id == *id)
    {
        // Jira takes it all the same.
        let kind = match id.starts_with("time") {
            true => FieldKind::Time,
            false => FieldKind::Number,
        };
        form.push(FormField {
            id: id.clone(),
            name: on_site(id).map_or("Estimate", |field| &field.name).into(),
            required: false,
            kind,
            default: None,
            operations: vec!["set".into()],
        });
    }
    let details = details(item, site, &form).into_iter();
    let mut fields: Vec<Field> = details
        .map(|detail| {
            let id = detail.field;
            let in_form = form.iter().find(|field| field.id == id);
            let schema = on_site(&id).map(|field| &field.json["schema"]);
            let how = match in_form {
                _ if id == "assignee" && rules.may.assign => How::Assignee,
                _ if id == "assignee" => How::Plain,
                // The lock would say that everyone can see it, and an edit would lose it.
                Some(field)
                    if field.kind == FieldKind::Restriction
                        && !has_only_roles(&item.fields[&id]) =>
                {
                    How::Browser
                }
                Some(field) if can_edit(&field.kind, is_subtask) => How::Edit(field.clone()),
                Some(field) if field.kind == FieldKind::Unknown => How::Browser,
                None if schema.is_some_and(is_classification) => How::Browser,
                _ => How::Plain,
            };
            let text = |kind: &FieldKind, value: &serde_json::Value| {
                let text = rules.place.map(|place| place.text(kind, value));
                text.unwrap_or_default()
            };
            let homes = goals::homes(&item.fields[&id]);
            // Jira gives a child item nothing, and shows the project of its parent.
            let above = rules.project_above.as_ref().filter(|_| {
                let is_project = schema.is_some_and(is_atlassian_project)
                    || in_form.is_some_and(|it| it.kind == FieldKind::AtlassianProject);
                is_project && homes.is_empty()
            });
            let (homes, inherited) = match above {
                Some((key, project)) => (goals::homes(project), Some(key.clone())),
                None => (homes, None),
            };
            let value = match (detail.value, &how) {
                (Some(Shown::Tags(all)), _) if id == "labels" => {
                    Some(Value::Labels(all.into_iter().map(Into::into).collect()))
                }
                _ if !homes.is_empty() => Some(Value::Homes(homes)),
                (Some(_), How::Browser) if id == "issuerestriction" => Some(Value::Unknown),
                (None, _) => None,
                (Some(value), How::Edit(field)) => editable(&id, value, item, || {
                    text(&field.kind, &value_of(item, field, rules.names))
                }),
                (Some(_), _) if id == "issuerestriction" => {
                    Some(plain(text(&FieldKind::Restriction, &item.fields[&id])))
                }
                (Some(value), _) => Some(shown(&id, value, item)),
            };
            let board = estimate.as_ref().filter(|(_, field)| *field == id);
            Field {
                name: detail.name.into(),
                value,
                how,
                estimate_of: board.map(|(board, _)| board.clone()),
                is_pinned: false,
                part: None,
                inherited,
                id,
            }
        })
        .collect();
    // These have a place of their own, so only the way to change them is needed here.
    let elsewhere = form.iter().filter(|field| ELSEWHERE.contains(&&*field.id));
    fields.extend(elsewhere.map(|field| Field {
        id: field.id.clone(),
        name: field.name.clone().into(),
        value: None,
        how: How::Edit(field.clone()),
        estimate_of: None,
        is_pinned: false,
        part: None,
        inherited: None,
    }));
    // An empty one that nobody can fill in says nothing.
    fields.retain(|field| field.value.is_some() || !matches!(field.how, How::Plain));
    // Except this one.
    if item.fields["assignee"].is_null() && !fields.iter().any(|field| field.id == "assignee") {
        let name = on_site("assignee").map_or("Assignee", |field| &field.name);
        let assignee = Field {
            id: "assignee".into(),
            name: name.to_string().into(),
            value: None,
            how: match rules.may.assign {
                true => How::Assignee,
                false => How::Plain,
            },
            estimate_of: None,
            is_pinned: false,
            part: None,
            inherited: None,
        };
        fields.insert(0, assignee);
    }
    fields
}

/// What Jira has in a place of its own on the page, so a layout doesn't have it.
const BESIDE_THE_LAYOUT: [&str; 5] = [
    "created",
    "updated",
    "resolutiondate",
    "issuerestriction",
    "security",
];

/// Leaves only the fields that Jira shows, in its order.
pub(super) fn arrange(fields: Vec<Field>, layout: &ItemLayout, site: &[Reference]) -> Vec<Field> {
    let on_site = |id: &str| site.iter().find(|field| field.id == id);
    let mut placed = Vec::new();
    for mut field in fields {
        let schema = on_site(&field.id).map_or(&serde_json::Value::Null, |it| &it.json["schema"]);
        let at = match layout.place(&field.id, schema) {
            _ if !field.is_in_list() => usize::MAX,
            Some((part, at)) => {
                field.part = Some(part);
                at
            }
            None if BESIDE_THE_LAYOUT.contains(&&*field.id) || is_approval(schema) => usize::MAX,
            None => continue,
        };
        placed.push((at, field));
    }
    // Jira shows these without a value too, also to someone who can't fill them in.
    for id in layout.always() {
        let Some(on_site) = on_site(id) else { continue };
        let schema = &on_site.json["schema"];
        if !is_detail(id, schema) || placed.iter().any(|(_, field)| field.id == id) {
            continue;
        }
        let Some((part, at)) = layout.place(id, schema) else {
            continue;
        };
        let field = Field {
            id: id.into(),
            name: on_site.name.clone().into(),
            value: None,
            how: How::Plain,
            estimate_of: None,
            is_pinned: false,
            part: Some(part),
            inherited: None,
        };
        placed.push((at, field));
    }
    placed.sort_by_key(|(at, _)| *at);
    placed.into_iter().map(|(_, field)| field).collect()
}

fn is_approval(schema: &serde_json::Value) -> bool {
    let custom = schema["custom"].as_str().unwrap_or_default();
    custom.ends_with(":sd-approvals")
}

/// A value that someone can press to change it. The editor writes it in the same way.
fn editable(id: &str, value: Shown, item: &WorkItem, text: impl Fn() -> String) -> Option<Value> {
    match value {
        Shown::Rich(_) | Shown::Link(_) | Shown::WorkItem { .. } => Some(shown(id, value, item)),
        Shown::Person(_) | Shown::People(_) => Some(shown(id, value, item)),
        Shown::Text(_) if id == "priority" => Some(shown(id, value, item)),
        // As the dates that nobody can change.
        Shown::Date(date) => Some(Value::Line(day_text(date).into())),
        Shown::Time(time) => Some(Value::Line(time_text(time).into())),
        _ => Some(text())
            .filter(|text| !text.is_empty())
            .map(|text| Value::Line(text.into())),
    }
}

fn shown(id: &str, value: Shown, item: &WorkItem) -> Value {
    match value {
        Shown::Text(name) if id == "priority" => Value::Priority {
            id: item.fields["priority"]["id"].as_str().unwrap_or("").into(),
            name: name.into(),
        },
        Shown::Text(text) => plain(text),
        Shown::Number(number) => plain(number.to_string()),
        Shown::Date(date) => plain(day_text(date)),
        Shown::Time(time) => plain(time_text(time)),
        Shown::Due(until) => plain(due_text(until, Utc::now())),
        Shown::Tags(tags) => plain(tags.join(", ")),
        Shown::Person(person) => Value::People(vec![person]),
        Shown::People(all) => Value::People(all),
        Shown::Rich(document) => Value::Text(adf::read(&document).into()),
        Shown::Link(url) => text(Inline::Link { url }),
        Shown::WorkItem { key, summary } => Value::WorkItem {
            key,
            summary: summary.into(),
        },
        Shown::Unknown => Value::Unknown,
    }
}

fn plain(value: String) -> Value {
    text(Inline::Text {
        text: value,
        marks: Marks::default(),
    })
}

fn text(inline: Inline) -> Value {
    Value::Text([Block::paragraph(vec![inline])].into())
}

impl Field {
    /// The texts in it, for their pictures.
    pub(super) fn blocks(&self) -> Option<&Rc<[Block]>> {
        match &self.value {
            Some(Value::Text(blocks)) => Some(blocks),
            _ => None,
        }
    }

    /// Whether it is about who can see the work item. That is at the top, and not in the list.
    pub(super) fn is_lock(&self) -> bool {
        matches!(&self.how, How::Edit(field) if is_lock(&field.kind))
    }

    /// Whether a button at the right end opens the editor, because a press on the value follows a
    /// link or selects the text.
    pub(super) fn has_pencil(&self) -> bool {
        matches!(self.how, How::Edit(_))
            && matches!(
                self.value,
                Some(Value::Text(_) | Value::WorkItem { .. } | Value::Homes(_) | Value::Labels(_))
            )
    }

    /// Whether the list of details has it.
    pub(super) fn is_in_list(&self) -> bool {
        !self.is_lock() && !ELSEWHERE.contains(&&*self.id)
    }

    /// What stands there without a value.
    fn nothing(&self) -> &'static str {
        match &self.how {
            How::Edit(field) if field.kind == FieldKind::Classification => "Space default",
            _ => "None",
        }
    }

    /// Whether it shows without a value too.
    pub(super) fn is_always_there(&self) -> bool {
        if let Some(part) = self.part {
            return part != Part::WhenFilled;
        }
        let is_level = matches!(&self.how, How::Edit(it) if it.kind == FieldKind::Classification);
        self.id == "assignee" || self.estimate_of.is_some() || is_level
    }

    /// Whether it is below the description, as in Jira. Pinning brings it to the details.
    fn is_text(&self) -> bool {
        self.part == Some(Part::Text) && !self.is_pinned
    }

    /// The value for a screen reader.
    pub(super) fn words(&self) -> SharedString {
        match &self.value {
            None => self.nothing().into(),
            Some(Value::Line(text) | Value::Priority { name: text, .. }) => text.clone(),
            Some(Value::People(all)) => {
                let names: Vec<&str> = all.iter().map(|it| &*it.name).collect();
                names.join(", ").into()
            }
            Some(Value::WorkItem { key, summary }) => format!("{key} {summary}").into(),
            Some(Value::Homes(all)) => goals::words(all).into(),
            Some(Value::Labels(all)) => all.join(", ").into(),
            Some(Value::Text(_) | Value::Agents(_) | Value::Unknown) => "".into(),
        }
    }
}

/// The fields that Jira has below the description. Nothing when there are none.
pub(super) fn texts(
    panel: &Panel,
    open: &Open,
    content: &Content,
    window: &Window,
    cx: &mut Context<Panel>,
) -> Option<AnyElement> {
    let fields = content.fields.iter();
    let fields = fields.filter(|field| field.is_in_list() && field.is_text());
    let all: Vec<_> = fields.map(|it| panel.field(open, it, window, cx)).collect();
    (!all.is_empty()).then(|| v_flex().children(all).into_any_element())
}

/// The list of details with the pinned ones on top, and below them the empty fields.
pub(super) fn render(
    panel: &Panel,
    open: &Open,
    content: &Content,
    window: &Window,
    cx: &mut Context<Panel>,
) -> AnyElement {
    let is_unfolded = panel.unfolded.contains(&open.view.id);
    let fields = content.fields.iter();
    let fields = fields.filter(|field| field.is_in_list() && !field.is_text());
    let (below, above): (Vec<_>, Vec<_>) = fields.partition(|it| open.fields.is_below(it));
    let more = (!below.is_empty()).then(|| {
        let label = match (is_unfolded, below.len()) {
            (true, _) => "Show fewer fields".to_string(),
            (false, 1) => "Show 1 more field".into(),
            (false, count) => format!("Show {count} more fields"),
        };
        let id = open.view.id;
        let more = more("more-fields", label).on_click(cx.listener(move |this, _, _, cx| {
            if !this.unfolded.remove(&id) {
                this.unfolded.insert(id);
            }
            // One that was filled in there stays in sight.
            this.place_fields(cx);
            this.finish_hidden(cx);
            cx.notify();
        }));
        h_flex().h_8().child(more)
    });
    let no_form = open.fields.no_form.clone().map(|text| {
        div()
            .id("no-form")
            .role(Role::Status)
            .aria_label(text.clone())
            .test_support()
            .pt_2()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(text)
    });
    let (pinned, above): (Vec<_>, Vec<_>) = above.into_iter().partition(|it| it.is_pinned);
    let pinned = pinned.iter().map(|it| panel.field(open, it, window, cx));
    let pinned: Vec<_> = pinned.collect();
    let above = above.iter().map(|it| panel.field(open, it, window, cx));
    let above: Vec<_> = above.collect();
    let below = below.iter().filter(|_| is_unfolded);
    let below: Vec<_> = below.map(|it| panel.field(open, it, window, cx)).collect();
    v_flex()
        .children(pinned)
        .children(above)
        .children(more)
        .children(below)
        .children(no_form)
        .into_any_element()
}

impl Panel {
    /// A field with its name in front. Its value and its editor take the same room.
    fn field(
        &self,
        open: &Open,
        field: &Field,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let in_place = open.fields.in_place.as_ref();
        let in_place = in_place.filter(|it| it.field == field.id);
        // Below its name, because its toolbar needs the room.
        let is_long = in_place.is_some()
            && matches!(&field.how, How::Edit(it) if it.kind == FieldKind::LongText);
        let cell = div().min_w_0().map(|cell| match is_long {
            true => cell.w_full().pb_2(),
            false => cell.flex_1(),
        });
        let cell = match in_place {
            Some(it) => {
                let cell = cell.min_h(it.height).child(it.editor.clone());
                cell.on_prepaint(open.reveals(&open.fields.reveal))
            }
            None => {
                let height = open.fields.heights.get(&field.id).cloned();
                cell.py_1()
                    .child(self.value(open, field, cx))
                    .when_some(height, |cell, height| {
                        cell.on_prepaint(move |bounds, _, _| height.set(bounds.size.height))
                    })
            }
        };
        let row = match is_long {
            true => v_flex(),
            false => h_flex().gap_2(),
        };
        let row = row
            .id(SharedString::from(format!("field-{}", field.id)))
            .role(Role::Group)
            .aria_label(field.name.clone())
            .items_start()
            .min_h_8()
            .text_sm()
            .child(
                div()
                    .w(px(120.))
                    .flex_shrink_0()
                    .py_1()
                    .text_color(cx.roles().text_muted)
                    .child(name("name", field.name.clone())),
            )
            .child(cell);
        let row = self.arranged(row, open, field, window, cx);
        row.test_support().into_any_element()
    }

    fn value(&self, open: &Open, field: &Field, cx: &mut Context<Self>) -> AnyElement {
        let drawn = self.drawn(field, cx);
        let button = open.fields.buttons.get(&field.id);
        let (How::Edit(_), Some(button)) = (&field.how, button) else {
            return match field.how {
                How::Assignee => {
                    let (shell, item) = (self.shell.clone(), self.item());
                    let (place, at) = (self.assignee_at.clone(), self.assignee_at.clone());
                    let line = value_line("assignee", field, drawn, cx).test_support();
                    let line = line.when_some(button, |line, button| line.track_focus(button));
                    let line = line.on_click(move |_, window, cx| {
                        let _ = shell.update(cx, |shell, cx| {
                            if let Some(item) = item {
                                let choose = Shell::choose_assignee;
                                shell.choose_at(below(&at), choose, item, window, cx);
                            }
                        });
                    });
                    let line = line.a11y_disabled(false);
                    let line = div()
                        .flex_1()
                        .min_w_0()
                        .on_prepaint(move |bounds, _, _| place.set(bounds))
                        .child(line);
                    let me = &self.session.account.account_id;
                    let is_mine = matches!(&field.value, Some(Value::People(all))
                        if all.first().is_some_and(|it| it.id == *me));
                    let button = button.cloned();
                    let to_me = Button::new("assign-to-me")
                        .link()
                        .xsmall()
                        .label("Assign to me")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            // This one goes away.
                            if let Some(button) = &button {
                                button.focus(window, cx);
                            }
                            if let Some(item) = this.item() {
                                let shell = this.shell.clone();
                                // The shell reads this panel, which is busy with the click.
                                cx.defer(move |cx| {
                                    let _ = shell.update(cx, |it, cx| it.assign_to_me(item, cx));
                                });
                            }
                        }));
                    // On the same line, so nothing moves when it goes.
                    let to_me = (!is_mine).then(|| div().flex_shrink_0().child(to_me));
                    let line = h_flex().gap_3().child(line).children(to_me);
                    line.into_any_element()
                }
                How::Browser => {
                    let id = SharedString::from(format!("browse-{}", field.id));
                    let label = format!("Edit {} in browser", field.name);
                    let link = pressable(id, cx).aria_label(label).test_support();
                    let link = link
                        .underline()
                        .text_color(cx.roles().accent_text)
                        .on_click(cx.listener(|this, _, _, cx| cx.open_url(&this.url())))
                        .child("Edit in browser")
                        .a11y_disabled(false);
                    let has_value = !matches!(field.value, None | Some(Value::Unknown));
                    v_flex()
                        .items_start()
                        .when(has_value, |it| it.child(drawn))
                        .child(link)
                        .into_any_element()
                }
                _ => drawn,
            };
        };
        let id = SharedString::from(format!("change-{}", field.id));
        let change = {
            let field = field.id.clone();
            cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.edit(&field, window, cx);
            })
        };
        if field.has_pencil() {
            let label = format!("Edit {}", field.name);
            let edit = Button::new(id)
                .ghost()
                .xsmall()
                .icon(IconName::Pencil)
                .track_focus(button)
                .tooltip(label.clone())
                .accessibility_label(label)
                .on_click(change);
            // As high as the first line of the text.
            let edit = h_flex().h(rems(1.25)).child(edit);
            return h_flex()
                .items_start()
                .gap_1()
                .child(div().flex_1().min_w_0().child(drawn))
                .child(edit)
                .into_any_element();
        }
        let line = value_line(id, field, drawn, cx).test_support();
        let line = line.track_focus(button);
        line.on_click(change)
            .a11y_disabled(false)
            .into_any_element()
    }

    fn drawn(&self, field: &Field, cx: &mut Context<Self>) -> AnyElement {
        match &field.value {
            Some(Value::Text(blocks)) => {
                let text = self.text(format!("value-{}", field.id), blocks);
                div().children(text).into_any_element()
            }
            Some(Value::Line(text)) => div().child(text.clone()).into_any_element(),
            Some(Value::Priority { id, name }) => {
                let level = self.board_area.read(cx).names();
                let level = level.and_then(|names| names.priority_level(id));
                let level = level.and_then(|level| Priority::ALL.get(level));
                match level {
                    Some(level) => with_icon(level.icon(cx), name.clone()).into_any_element(),
                    None => name.clone().into_any_element(),
                }
            }
            _ if field.id == "assignee" => {
                let one = match &field.value {
                    Some(Value::People(all)) => all.first(),
                    _ => None,
                };
                let name = one.map(|it| it.name.clone().into());
                let icon = person(name, cx).of(one.map(|it| it.id.clone()));
                with_icon(icon, who(field)).into_any_element()
            }
            Some(Value::People(all)) => {
                let all = all.iter().enumerate().map(|(at, who)| {
                    let name = SharedString::from(who.name.clone());
                    let icon = person(Some(name.clone()), cx).of(Some(who.id.clone()));
                    let who = with_icon(icon, name);
                    div().id(at).child(who)
                });
                v_flex()
                    .gap_1()
                    .children(all.collect::<Vec<_>>())
                    .into_any_element()
            }
            Some(Value::WorkItem { key, summary }) => {
                let id = SharedString::from(format!("field-item-{key}"));
                self.link_to(id, key.clone(), summary.clone(), cx)
            }
            Some(Value::Homes(all)) => {
                let all = all.iter().enumerate();
                let from = field.inherited.clone();
                let mut from = from.map(|key| self.inherited(key, cx));
                let all = all.map(|(at, home)| home_line(&field.id, at, home, from.take(), cx));
                v_flex()
                    .gap_1()
                    .items_start()
                    .children(all)
                    .into_any_element()
            }
            Some(Value::Labels(all)) => {
                let all = all.iter().enumerate();
                let all = all.map(|(at, label)| self.label(at, label.clone(), cx));
                let all: Vec<_> = all.collect();
                h_flex()
                    .flex_wrap()
                    .gap_x_2()
                    .gap_y_1()
                    .children(all)
                    .into_any_element()
            }
            Some(Value::Agents(all)) => {
                let all = all.iter().enumerate().map(|(at, session)| {
                    let id = SharedString::from(&*session.agent);
                    let agent = name_of(&id, cx).unwrap_or(AGENT.into());
                    let icon = person(Some(agent.clone()), cx).of(Some(id));
                    h_flex()
                        .id(at)
                        .gap_2()
                        .child(with_icon(icon, agent))
                        .child(div().flex_shrink_0().child(agent_sign(session, cx)))
                });
                v_flex()
                    .gap_1()
                    .children(all.collect::<Vec<_>>())
                    .into_any_element()
            }
            Some(Value::Unknown) => {
                let kind = "field".into();
                let raw = serde_json::Value::Null;
                let blocks = [Block::paragraph(vec![Inline::Unknown { kind, raw }])].into();
                let text = self.text(format!("value-{}", field.id), &blocks);
                div().children(text).into_any_element()
            }
            None => div()
                .text_color(cx.roles().text_muted)
                .child(field.nothing())
                .into_any_element(),
        }
    }
}

impl Panel {
    /// A label, which opens the work items that have it.
    fn label(&self, at: usize, label: SharedString, cx: &mut Context<Self>) -> AnyElement {
        let jql = format!("labels = {}", quote(&label));
        let hint = format!("Work items with label {label}");
        let line = pressable(SharedString::from(format!("label-{at}")), cx)
            .aria_label(hint.clone())
            .test_support()
            .max_w_full()
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                let (shell, jql) = (this.shell.clone(), jql.clone());
                // The shell reads the panel again.
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        shell.search_for(Search { jql, base: None }, window, cx);
                    });
                });
            }));
        line.child(
            // Without an id it doesn't know that the pointer is over it.
            div()
                .id("text")
                .truncate()
                .hover(|it| it.underline())
                .child(label),
        )
        .a11y_disabled(false)
        .into_any_element()
    }

    /// Says that a value is that of a work item above this one, and opens that.
    fn inherited(&self, key: String, cx: &mut Context<Self>) -> AnyElement {
        let text = format!("Inherited from {}", shown_key(&key));
        pressable("inherited", cx)
            .aria_label(text.clone())
            .test_support()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .on_open(cx.listener(move |this, _, window, cx| this.open_by_key(&key, window, cx)))
            .child(div().id("text").hover(|it| it.underline()).child(text))
            .a11y_disabled(false)
            .into_any_element()
    }
}

/// Whether Jirst can read all of who a work item is restricted to.
fn has_only_roles(value: &serde_json::Value) -> bool {
    let kinds = value["issuerestrictions"].as_object().into_iter().flatten();
    let mut all = kinds.flat_map(|(kind, all)| {
        let all = all.as_array().into_iter().flatten();
        all.map(move |one| kind == "projectrole" && !one["id"].is_null())
    });
    all.all(|is_role| is_role)
}

/// Whether this is the field for an Atlassian project. Its name is translated.
pub(super) fn is_atlassian_project(schema: &serde_json::Value) -> bool {
    let custom = schema["custom"].as_str().unwrap_or_default();
    custom.rsplit(':').next() == Some(HomeKind::Project.field_type())
}

/// A goal or project, which opens in the browser. Updates about a project are written there too.
/// `from` says where it is inherited from.
fn home_line(
    field: &str,
    at: usize,
    home: &Home,
    from: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let Some(url) = home.url.clone() else {
        let lines = v_flex().min_w_0().items_start().child(home.draw());
        return lines.children(from).into_any_element();
    };
    let link = |id: String, label: String| {
        let url = url.clone();
        pressable(SharedString::from(id), cx)
            .aria_label(label)
            .test_support()
            .on_click(move |_, _, cx| cx.open_url(&url))
    };
    let label = format!("Open {} in browser", home.words());
    let line = link(format!("home-{field}-{at}"), label);
    let line = line
        .max_w_full()
        .tooltip(|window, cx| Tooltip::new("Open in browser").build(window, cx))
        .child(
            div()
                .id("text")
                .max_w_full()
                .hover(|it| it.underline())
                .child(home.draw()),
        )
        .a11y_disabled(false);
    let update = (home.kind == HomeKind::Project).then(|| {
        let label = "Post an update".to_string();
        link(
            format!("update-{field}-{at}"),
            format!("{label} in browser"),
        )
        .underline()
        .text_color(cx.roles().accent_text)
        .child(label)
        .a11y_disabled(false)
    });
    v_flex()
        .min_w_0()
        .max_w_full()
        .items_start()
        .child(line)
        .children(from)
        .children(update)
        .into_any_element()
}

/// A value that someone can press to change it, over the whole width. Its text stays in line with
/// what is around it.
fn value_line(
    id: impl Into<ElementId>,
    field: &Field,
    drawn: AnyElement,
    cx: &App,
) -> Stateful<Div> {
    let words = match field.id == "assignee" {
        true => who(field),
        false => field.words(),
    };
    pressable_with(id, cx.roles().hover, cx)
        .role(Role::Button)
        .aria_label(format!("{}: {words}", field.name))
        .mx(px(-8.))
        .my(px(-2.))
        .px_2()
        .py(px(2.))
        .child(div().min_w_0().flex_1().child(drawn))
}

/// The assignee, or that there is none.
fn who(field: &Field) -> SharedString {
    match &field.value {
        Some(Value::People(all)) => all.first().map(|it| it.name.clone().into()),
        _ => None,
    }
    .unwrap_or("Unassigned".into())
}
