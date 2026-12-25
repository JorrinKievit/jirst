//! The details of a work item: every field with a value that isn't shown elsewhere.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, Context, IntoElement, SharedString,
    base::TestSupportExt,
    component::{h_flex, v_flex},
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Block, Inline, Marks},
    details::{Shown, details},
    model::{Reference, WorkItem},
};

use super::{Content, Panel, time_text, with_icon};
use crate::{
    shell::Shell,
    theme::ActiveRoles,
    ui::{Priority, name, person},
};

/// A field with its value, ready to draw.
pub(super) struct Field {
    id: String,
    name: SharedString,
    value: Value,
}

enum Value {
    /// In the person's own words, or something with a link in it. It can be selected.
    Text(Rc<[Block]>),
    Priority {
        id: String,
        name: SharedString,
    },
    People(Vec<SharedString>),
    WorkItem {
        key: String,
        summary: SharedString,
    },
}

/// The fields in Jira's order. `site` are all fields that the site has.
pub(super) fn read(item: &WorkItem, site: &[Reference]) -> Vec<Field> {
    let details = details(item, site).into_iter();
    let mut fields: Vec<Field> = details
        .map(|detail| {
            let value = match detail.value {
                Shown::Text(name) if detail.field == "priority" => Value::Priority {
                    id: item.fields["priority"]["id"].as_str().unwrap_or("").into(),
                    name: name.into(),
                },
                Shown::Text(text) => plain(text),
                Shown::Number(number) => plain(number.to_string()),
                Shown::Date(date) => plain(date.format("%-d %b %Y").to_string()),
                Shown::Time(time) => plain(time_text(time)),
                Shown::Tags(tags) => plain(tags.join(", ")),
                Shown::Person(person) => Value::People(vec![person.name.into()]),
                Shown::People(all) => {
                    Value::People(all.into_iter().map(|it| it.name.into()).collect())
                }
                Shown::Rich(document) => Value::Text(adf::read(&document).into()),
                Shown::Link(url) => text(Inline::Link { url }),
                Shown::WorkItem { key, summary } => Value::WorkItem {
                    key,
                    summary: summary.into(),
                },
                Shown::Unknown => text(Inline::Unknown {
                    kind: "field".into(),
                }),
            };
            Field {
                id: detail.field,
                name: detail.name.into(),
                value,
            }
        })
        .collect();
    // The only one that says something when it is empty.
    if item.fields["assignee"].is_null() {
        let name = site.iter().find(|field| field.id == "assignee");
        let assignee = Field {
            id: "assignee".into(),
            name: name.map_or("Assignee".into(), |it| it.name.clone().into()),
            value: Value::People(Vec::new()),
        };
        fields.insert(0, assignee);
    }
    fields
}

fn plain(value: String) -> Value {
    text(Inline::Text {
        text: value,
        marks: Marks::default(),
    })
}

fn text(inline: Inline) -> Value {
    Value::Text([Block::Paragraph(vec![inline])].into())
}

impl Field {
    /// The texts in it, for their pictures.
    pub(super) fn blocks(&self) -> Option<&Rc<[Block]>> {
        match &self.value {
            Value::Text(blocks) => Some(blocks),
            _ => None,
        }
    }
}

impl Panel {
    pub(super) fn details(
        &self,
        content: &Content,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let rows = content.fields.iter().map(|field| {
            let value = self.value(field, cx);
            h_flex()
                .id(SharedString::from(format!("field-{}", field.id)))
                .role(gpui_kit::Role::Group)
                .aria_label(field.name.clone())
                .test_support()
                .items_start()
                .min_h_8()
                .gap_2()
                .text_sm()
                .child(
                    div()
                        .w(px(120.))
                        .flex_shrink_0()
                        .py_1()
                        .text_color(cx.roles().text_muted)
                        .child(name("name", field.name.clone())),
                )
                .child(div().flex_1().min_w_0().py_1().child(value))
        });
        v_flex().children(rows.collect::<Vec<_>>())
    }

    fn value(&self, field: &Field, cx: &mut Context<Self>) -> AnyElement {
        match &field.value {
            Value::Text(blocks) => {
                let text = self.text(format!("value-{}", field.id), blocks);
                div().children(text).into_any_element()
            }
            Value::Priority { id, name } => {
                let level = self.board_area.read(cx).names();
                let level = level.and_then(|names| names.priority_level(id));
                let level = level.and_then(|level| Priority::ALL.get(level));
                match level {
                    Some(level) => with_icon(level.icon(cx), name.clone()).into_any_element(),
                    None => name.clone().into_any_element(),
                }
            }
            Value::People(all) if field.id == "assignee" => {
                let who = all.first().cloned();
                let name = who.clone().unwrap_or("Unassigned".into());
                let label = format!("{}: {name}", field.name);
                let value = with_icon(person(who, cx), name);
                let choose = Shell::choose_assignee;
                self.choice("assignee", label, &self.assignee_at, choose, value)
            }
            Value::People(all) => {
                let all = all.iter().enumerate().map(|(at, who)| {
                    let who = with_icon(person(Some(who.clone()), cx), who.clone());
                    div().id(at).child(who)
                });
                v_flex()
                    .gap_1()
                    .children(all.collect::<Vec<_>>())
                    .into_any_element()
            }
            Value::WorkItem { key, summary } => {
                let id = SharedString::from(format!("field-item-{key}"));
                self.link_to(id, key.clone(), summary.clone(), cx)
            }
        }
    }
}
