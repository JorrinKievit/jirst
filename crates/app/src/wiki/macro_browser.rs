//! All macros that can be put in a page, with what each does and a search.

use gpui_kit::{Context, Window};
use jirst_core::wiki::macros::{Group, forms::Offer};
use serde_json::Value;

use crate::{fields::choice::Pick, reports::source::Choosing};

const HEADINGS: &[&str] = &["Find the way", "Content", "Work items"];

/// The list. `chosen` gets the key of the macro, or `None` when nothing was.
pub(crate) fn list<V: 'static>(
    offers: &[Offer],
    chosen: fn(&mut V, Option<String>, &mut Window, &mut Context<V>),
    window: &mut Window,
    cx: &mut Context<V>,
) -> Choosing {
    let mut picks: Vec<_> = offers
        .iter()
        .map(|it| Pick {
            detail: Some(it.does.into()),
            section: match it.about.group {
                Group::Navigation => 0,
                Group::Content | Group::Formatting => 1,
                Group::Data => 2,
            },
            ..Pick::new(it.about.key, it.about.name, Value::Null)
        })
        .collect();
    picks.sort_by_key(|it| it.name.to_lowercase());
    let done = move |view: &mut V, pick: Option<Pick>, window: &mut Window, cx: &mut Context<V>| {
        chosen(view, pick.map(|it| it.id), window, cx);
    };
    Choosing::new(picks, HEADINGS, "", done, window, cx)
}
