//! What a cell shows. It looks as in the work item panel, on one line.

use gpui_kit::{
    AnyElement, App, Empty, IntoElement, SharedString,
    component::{Icon, h_flex},
    div,
    prelude::*,
};
use jirst_core::{
    adf,
    details::Shown,
    duration,
    jql::Names,
    model::{Reference, WorkItem},
    query,
};

use crate::{
    board::card::{shown_key, work_type_of},
    fields::Help,
    panel::{day_text, time_text},
    theme::ActiveRoles,
    ui::{Lozenge, Priority, StatusCategory, name, person},
};

/// A text cell is cut off long before this many characters.
const LONGEST: usize = 300;

/// All of it as text.
pub fn words(item: &WorkItem, field: &Reference, help: &Help) -> String {
    match query::cell(item, field) {
        Shown::Text(_) if field.id == "issuekey" => shown_key(&item.key).to_string(),
        Shown::Text(text) | Shown::Link(text) => text,
        Shown::Number(number) => number.to_string(),
        Shown::Date(date) => day_text(date),
        Shown::Time(time) => time_text(time),
        Shown::Person(person) => person.name,
        Shown::People(all) => {
            let names: Vec<String> = all.into_iter().map(|it| it.name).collect();
            names.join(", ")
        }
        Shown::Tags(tags) => tags.join(", "),
        Shown::Rich(document) => {
            let text = adf::plain(&document);
            let text: String = text.chars().take(LONGEST).collect();
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        }
        Shown::WorkItem { key, summary } => format!("{} {summary}", shown_key(&key)),
        Shown::Unknown => match (&*field.id, item.fields[&field.id].as_i64()) {
            ("timeoriginalestimate" | "timeestimate" | "timespent", Some(seconds)) => {
                duration::write(seconds, &help.time)
            }
            _ => "Can't be shown here".into(),
        },
    }
}

/// The key, which opens the work item.
pub fn key(key: &str, cx: &App) -> AnyElement {
    div()
        .truncate()
        .text_color(cx.roles().accent_text)
        .hover(|it| it.underline())
        .child(shown_key(key))
        .into_any_element()
}

fn with_icon(icon: impl IntoElement, text: SharedString) -> AnyElement {
    h_flex()
        .min_w_0()
        .gap_1p5()
        .child(div().flex_shrink_0().child(icon))
        .child(name("value", text))
        .into_any_element()
}

pub fn draw(
    item: &WorkItem,
    field: &Reference,
    names: Option<&Names>,
    help: &Help,
    cx: &App,
) -> AnyElement {
    let text = SharedString::from(words(item, field, help));
    if text.is_empty() {
        // Jira says so too, because it is a choice.
        if field.id == "assignee" {
            let text = div().text_color(cx.roles().text_muted).child("Unassigned");
            return text.into_any_element();
        }
        return Empty.into_any_element();
    }
    let value = &item.fields[&field.id];
    let id = value["id"].as_str().unwrap_or_default();
    match &*field.id {
        "issuekey" => return key(&item.key, cx),
        "status" => {
            let category = value["statusCategory"]["key"].as_str();
            let category = names.and_then(|it| it.status_category(id)).or(category);
            return Lozenge::new(text, StatusCategory::of(category)).into_any_element();
        }
        "issuetype" => {
            let icon = names.map(|names| work_type_of(id, names).icon(cx));
            return match icon {
                Some(icon) => with_icon(icon, text),
                None => name("value", text),
            };
        }
        "priority" => {
            let level = names.and_then(|names| names.priority_level(id));
            let icon: Option<Icon> = level
                .and_then(|level| Priority::ALL.get(level))
                .map(|it| it.icon(cx));
            return match icon {
                Some(icon) => with_icon(icon, text),
                None => name("value", text),
            };
        }
        _ => {}
    }
    match query::cell(item, field) {
        Shown::Person(who) => with_icon(person(Some(who.name.into()), cx).of(Some(who.id)), text),
        Shown::Unknown => div()
            .truncate()
            .text_color(cx.roles().text_muted)
            .child(text)
            .into_any_element(),
        _ => name("value", text),
    }
}
