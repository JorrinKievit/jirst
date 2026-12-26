//! Boards, spaces and filters to choose the work of a plan from.

use gpui_kit::{
    App, Entity, IntoElement, Window,
    component::{
        list::{List, ListState},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{model::RefKind, plan::Source};
use serde_json::Value;

use crate::{
    fields::choice::{self, Look, Offer, Pick, Picks},
    shell::LocalCopy,
    theme::ActiveRoles,
    ui::clamped,
};

/// The order of [`parts`].
const HEADINGS: &[&str] = &["Boards", "Spaces", "Filters"];

/// The place of its heading, what it is and its id.
fn parts(source: &Source) -> (usize, RefKind, &str) {
    match source {
        Source::Board(id) => (0, RefKind::Board, id),
        Source::Space(id) => (1, RefKind::Space, id),
        Source::Filter(id) => (2, RefKind::Filter, id),
    }
}

fn source_of(section: usize, id: &str) -> Source {
    match section {
        0 => Source::Board(id.into()),
        1 => Source::Space(id.into()),
        _ => Source::Filter(id.into()),
    }
}

/// What to call a source, such as "the board Alpha".
pub fn name(copy: &LocalCopy, source: &Source) -> String {
    let (section, kind, id) = parts(source);
    let what = ["The board", "The space", "The filter"][section];
    let all = copy.store.borrow();
    let all = all.as_ref().and_then(|it| it.references(kind).ok());
    let found = all.into_iter().flatten().find(|it| it.id == id);
    match found {
        Some(it) => format!("{what} {}", it.name),
        None => format!("{what} with number {id}"),
    }
}

/// Everything that can be a source.
fn all(copy: &LocalCopy) -> Vec<Pick> {
    let store = copy.store.borrow();
    let mut picks = Vec::new();
    for (section, kind) in [RefKind::Board, RefKind::Space, RefKind::Filter]
        .into_iter()
        .enumerate()
    {
        let all = store.as_ref().and_then(|it| it.references(kind).ok());
        for it in all.unwrap_or_default() {
            let place = &it.json["location"];
            // Jira has no settings for the board of a business space. The space itself can be one.
            if place["projectTypeKey"]
                .as_str()
                .is_some_and(|it| it != "software")
            {
                continue;
            }
            let detail = match kind {
                RefKind::Board => place["projectName"].as_str(),
                RefKind::Space => it.json["key"].as_str(),
                _ => it.json["owner"]["displayName"].as_str(),
            };
            let detail = detail.map(|it| it.to_string().into());
            let mut pick = Pick::new(format!("{section}:{}", it.id), it.name, Value::Null);
            (pick.section, pick.detail) = (section, detail);
            picks.push(pick);
        }
    }
    picks
}

pub type Choices = Entity<ListState<Picks>>;

/// A list to choose several from.
pub fn several(known: Vec<Pick>, chosen: &[String], window: &mut Window, cx: &mut App) -> Choices {
    let has_headings = known.iter().any(|it| it.section > 0);
    choices(
        known,
        chosen,
        if has_headings { HEADINGS } else { &[] },
        true,
        window,
        cx,
    )
}

/// The same with headings of its own. The section of each says below which one it is.
pub fn with_headings(
    known: Vec<Pick>,
    chosen: &[String],
    headings: &'static [&'static str],
    window: &mut Window,
    cx: &mut App,
) -> Choices {
    choices(known, chosen, headings, true, window, cx)
}

/// A list to choose one from.
pub fn one(known: Vec<Pick>, chosen: &str, window: &mut Window, cx: &mut App) -> Choices {
    choices(known, &[chosen.into()], &[], false, window, cx)
}

fn choices(
    known: Vec<Pick>,
    chosen: &[String],
    headings: &'static [&'static str],
    several: bool,
    window: &mut Window,
    cx: &mut App,
) -> Choices {
    let chosen = chosen.iter().map(|id| {
        let found = known.iter().find(|it| it.id == *id).cloned();
        // It is gone in Jira, and has to be there to be taken away.
        found.unwrap_or_else(|| {
            // With headings, the place of its heading comes first.
            let (section, name) = match id.split_once(':').filter(|_| !headings.is_empty()) {
                Some((at, name)) => (at.parse().unwrap_or_default(), name),
                None => (0, &**id),
            };
            Pick {
                section,
                ..Pick::new(id.clone(), format!("Gone ({name})"), Value::Null)
            }
        })
    });
    let chosen = chosen.collect();
    let offer = Offer {
        none: None,
        look: Look::Plain,
        several,
        known,
        headings,
        source: choice::Source::Known,
        creates: false,
    };
    let picks = Picks::new(offer, chosen, None, cx);
    cx.new(|cx| ListState::new(picks, window, cx).searchable(true))
}

/// The list with every source.
pub fn picker(chosen: &[Source], copy: &LocalCopy, window: &mut Window, cx: &mut App) -> Choices {
    let chosen = chosen.iter().map(|it| {
        let (section, _, id) = parts(it);
        format!("{section}:{id}")
    });
    let chosen: Vec<String> = chosen.collect();
    let mut all = all(copy);
    all.sort_by_key(|it| (it.section, !chosen.contains(&it.id)));
    choices(all, &chosen, HEADINGS, true, window, cx)
}

/// The same list, to choose one from or none.
pub fn one_source(
    chosen: Option<&Source>,
    copy: &LocalCopy,
    window: &mut Window,
    cx: &mut App,
) -> Choices {
    let known = all(copy);
    let chosen = chosen.map(|it| {
        let (section, _, id) = parts(it);
        let id = format!("{section}:{id}");
        let found = known.iter().find(|it| it.id == id).cloned();
        found.unwrap_or_else(|| Pick::new(id, name(copy, it), Value::Null))
    });
    let offer = Offer {
        none: Some("No source".into()),
        look: Look::Plain,
        several: false,
        known,
        headings: HEADINGS,
        source: choice::Source::Known,
        creates: false,
    };
    let picks = Picks::new(offer, chosen.into_iter().collect(), None, cx);
    cx.new(|cx| ListState::new(picks, window, cx).searchable(true))
}

/// The ids that someone chose.
pub fn ids(list: &Choices, cx: &App) -> Vec<String> {
    let chosen = &list.read(cx).delegate().chosen;
    chosen.iter().map(|it| it.id.clone()).collect()
}

/// The same of the list with sources.
pub fn chosen(list: &Choices, cx: &App) -> Vec<Source> {
    let ids = ids(list, cx).into_iter().filter_map(|id| {
        let (section, id) = id.split_once(':')?;
        Some(source_of(section.parse().ok()?, id))
    });
    ids.collect()
}

pub const SEARCH: &str = "Search boards, spaces and filters";

/// The list in a dialog, with what is chosen above it: a list with headings doesn't move that up.
pub fn field(list: &Choices, search: &'static str, cx: &App) -> impl IntoElement + use<> {
    let names = list.read(cx).delegate().chosen.iter().map(|it| &*it.name);
    let names: Vec<&str> = names.collect();
    let names = match names.is_empty() {
        true => "Nothing chosen yet".to_string(),
        false => names.join(", "),
    };
    let roles = cx.roles();
    v_flex()
        .gap_1()
        .child(
            clamped("chosen", names, 2)
                .text_sm()
                .text_color(roles.text_muted),
        )
        .child(
            div()
                .h(px(240.))
                .border_1()
                .border_color(roles.line_input)
                .rounded_md()
                .child(List::new(list).search_placeholder(search).size_full().p_1()),
        )
}
