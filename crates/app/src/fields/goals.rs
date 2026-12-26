//! Goals and Atlassian projects: how one looks, and what the list for them offers.

use std::sync::Arc;

use gpui_kit::{
    AnyElement, App, Empty, IntoElement, SharedString,
    component::{h_flex, tooltip::Tooltip},
    div,
    prelude::*,
};
use jirst_core::{
    api::ApiError,
    ask::FieldKind,
    goals::{Goal, HomeKind},
};
use serde_json::{Value, json};

use super::choice::{Find, New, Pick};
use crate::{
    theme::ActiveRoles,
    ui::{Lozenge, StatusCategory, name},
};

/// Where someone starts with goals on a site that has none.
pub const HOME: &str = "https://home.atlassian.com";

/// A goal or project that a work item has.
#[derive(Clone, PartialEq)]
pub struct Home {
    pub name: SharedString,
    /// Such as "On track".
    pub status: Option<(SharedString, StatusCategory)>,
    /// `None` for one that is gone, or that this person can't see.
    pub url: Option<String>,
    pub kind: HomeKind,
}

/// The goals or projects in the value of a field. None for any other field.
pub fn homes(value: &Value) -> Vec<Home> {
    let all = match value {
        Value::Array(all) => all.as_slice(),
        one => std::slice::from_ref(one),
    };
    let homes = all.iter().filter_map(|it| {
        let kind = HomeKind::of(it["id"].as_str()?)?;
        let known = Goal::read(it);
        Some(Home {
            name: known
                .as_ref()
                .map_or(kind.unknown().into(), |it| it.name.clone().into()),
            status: known
                .as_ref()
                .and_then(|it| it.status.as_deref())
                .map(status),
            url: known.map(|it| it.url),
            kind,
        })
    });
    homes.collect()
}

/// What Atlassian calls a status, and which of the three colours of a status it gets.
fn status(id: &str) -> (SharedString, StatusCategory) {
    let category = match id {
        "on_track" | "at_risk" | "off_track" => StatusCategory::InProgress,
        "done" | "completed" => StatusCategory::Done,
        _ => StatusCategory::ToDo,
    };
    let mut words = id.replace('_', " ");
    if let Some(first) = words.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    (words.into(), category)
}

impl Home {
    /// All of it as text.
    pub fn words(&self) -> String {
        match &self.status {
            Some((status, _)) => format!("{} ({status})", self.name),
            None => self.name.to_string(),
        }
    }

    /// The name, which is cut off first, and the status.
    pub fn draw(&self) -> AnyElement {
        let status = self.status.clone();
        let status = status.map(|(text, category)| Lozenge::new(text, category));
        h_flex()
            .min_w_0()
            .gap_1p5()
            .child(div().min_w_0().child(name("value", self.name.clone())))
            .children(status.map(|it| div().flex_shrink_0().child(it)))
            .into_any_element()
    }
}

/// Several as text.
pub fn words(all: &[Home]) -> String {
    let all: Vec<String> = all.iter().map(Home::words).collect();
    all.join(", ")
}

/// On one line of a table: the first one, and how many more there are.
pub fn cell(all: &[Home], cx: &App) -> AnyElement {
    let Some(first) = all.first() else {
        return Empty.into_any_element();
    };
    let more = all.len() - 1;
    let line = h_flex().min_w_0().gap_1p5().child(first.draw());
    if more == 0 {
        return line.into_any_element();
    }
    let more = div()
        .flex_shrink_0()
        .text_xs()
        .text_color(cx.roles().text_muted)
        .child(format!("+{more}"));
    let words = SharedString::from(words(all));
    line.child(more)
        .id("goals")
        .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
        .into_any_element()
}

pub fn kind_of(kind: &FieldKind) -> Option<HomeKind> {
    match kind {
        FieldKind::Goals => Some(HomeKind::Goal),
        FieldKind::AtlassianProject => Some(HomeKind::Project),
        _ => None,
    }
}

/// `None` for a value that isn't one.
pub fn pick(value: &Value) -> Option<Pick> {
    let home = homes(value).pop()?;
    Some(Pick {
        detail: home.status.map(|it| it.0),
        ..Pick::new(value["id"].as_str()?, home.name, value.clone())
    })
}

/// Looks for a name, a key or a link. For one that isn't there, the rows to make it are below
/// what was found.
pub fn find(kind: HomeKind) -> Find {
    Arc::new(move |jira, text| {
        let found = match jira.goals(kind, text) {
            Err(ApiError::Offline) => {
                let what = match kind {
                    HomeKind::Goal => "search or create goals",
                    HomeKind::Project => "search or create Atlassian projects",
                };
                return Err(ApiError::Refused {
                    status: 0,
                    messages: vec![format!("No connection, so you can't {what}")],
                });
            }
            found => found?,
        };
        let mut picks: Vec<Pick> = found.iter().filter_map(|it| pick(&it.json())).collect();
        let text = text.trim();
        let is_it = |name: &str| name.eq_ignore_ascii_case(text);
        let is_there = found.iter().any(|it| is_it(&it.name) || is_it(&it.key));
        if !text.is_empty() && !text.contains("://") && !is_there {
            let new = |goal_type: Option<String>, word: &str| Pick {
                makes: Some(New {
                    name: text.into(),
                    goal_type: goal_type.clone(),
                }),
                ..Pick::new(
                    format!("new/{}", goal_type.unwrap_or_default()),
                    format!("Create {word} \"{text}\""),
                    json!(null),
                )
            };
            match kind {
                HomeKind::Goal => {
                    // Who can't make a goal can still choose one.
                    let types = jira.goal_types().unwrap_or_default();
                    picks.extend(
                        types
                            .iter()
                            .map(|it| new(Some(it.id.to_string()), &it.name)),
                    );
                }
                HomeKind::Project => picks.push(new(None, kind.word_for())),
            }
        }
        Ok(picks)
    })
}
