//! The time that people logged on the work item.

use std::{cell::OnceCell, rc::Rc};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, Context, IntoElement, SharedString,
    assets::IconName,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Block},
    duration,
    edits::{Change, Edit, EditState},
    model::Account,
    search::Part,
};
use serde_json::{Value, json};

use super::{
    Content, Open, Panel,
    activity::{Deed, Tab, about, line},
    comments::is_pending,
    time_of,
};
use crate::{edit::log_time::time_bar, theme::ActiveRoles};

/// One entry of the work log.
pub(super) struct Entry {
    pub id: String,
    author_id: Option<String>,
    author: SharedString,
    pub started: Option<DateTime<Utc>>,
    /// When someone logged it.
    pub created: Option<DateTime<Utc>>,
    seconds: i64,
    only_for: Option<SharedString>,
    /// As Jira has it.
    raw: Value,
    note: OnceCell<Rc<[Block]>>,
}

impl Entry {
    fn of(raw: Value) -> Option<Entry> {
        let text = |value: &Value| value.as_str().map(|it| SharedString::from(it.to_string()));
        let visible = &raw["visibility"];
        Some(Entry {
            id: raw["id"].as_str()?.into(),
            author_id: raw["author"]["accountId"].as_str().map(Into::into),
            author: text(&raw["author"]["displayName"]).unwrap_or("Someone".into()),
            started: time_of(&raw["started"]),
            created: time_of(&raw["created"]),
            seconds: raw["timeSpentSeconds"].as_i64()?,
            only_for: text(&visible["value"]).or_else(|| text(&visible["identifier"])),
            raw,
            note: OnceCell::new(),
        })
    }

    pub(super) fn note(&self) -> &Rc<[Block]> {
        self.note
            .get_or_init(|| adf::read(&self.raw["comment"]).into())
    }
}

pub(super) fn read(all: Value) -> Vec<Entry> {
    let Value::Array(all) = all else {
        return Vec::new();
    };
    all.into_iter().filter_map(Entry::of).collect()
}

/// The new entries that Jira refused, which the local copy leaves out.
pub(super) fn refused(edits: &[Edit], item: u64, me: &Account) -> Vec<Entry> {
    let all = edits.iter().filter(|edit| edit.item == item);
    let all = all.filter(|edit| matches!(edit.state, EditState::Refused { .. }));
    let all = all.filter_map(|edit| match &edit.change {
        Change::LogTime(entry) => {
            let mut raw = entry.json();
            raw["id"] = json!(format!("edit-{}", edit.id));
            raw["created"] = json!(edit.made.to_rfc3339());
            raw["author"] = json!({"accountId": me.account_id, "displayName": me.display_name});
            Entry::of(raw)
        }
        _ => None,
    });
    all.collect()
}

impl Panel {
    /// How much is logged, and the button to log more.
    pub(super) fn time_part(&self, content: &Content, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let fields = &content.item.fields;
        let seconds = |field: &str| fields[field].as_i64();
        let (spent, left) = (seconds("timespent"), seconds("timeestimate"));
        let estimate = seconds("timeoriginalestimate");
        let bar = time_bar(spent.unwrap_or(0), left, estimate, &content.time, cx);
        let button = content.may.log_work.then(|| {
            let shell = self.shell.clone();
            let item = content.item.id;
            Button::new("log-time")
                .small()
                .label("Log time")
                .on_click(move |_, window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.log_time(item, window, cx));
                })
        });
        let top = h_flex()
            .pt_1()
            .gap_4()
            .child(div().flex_1().min_w_0().child(bar))
            .children(button);
        let nothing = content.entries.is_empty().then(|| {
            let text = line("no-entries", "Nobody logged time yet", cx);
            div().pt_2().child(text).into_any_element()
        });
        [top.into_any_element()]
            .into_iter()
            .chain(nothing)
            .collect()
    }

    pub(super) fn entry(
        &self,
        open: &Open,
        entry: &Entry,
        content: &Content,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_waiting = is_pending(&entry.id);
        let state = match is_waiting {
            true => {
                let state = self
                    .shell
                    .update(cx, |shell, cx| shell.waiting_state(&entry.id, cx));
                state.ok().flatten()
            }
            false => None,
        };
        let (state, is_quiet, can_change) = match state {
            Some(it) => (Some(it.line), it.is_quiet, it.can_change),
            None => (None, false, !is_waiting),
        };
        let only_for = entry.only_for.as_ref().map(|who| {
            let text = format!("Only {who} can see this");
            about("only-for", IconName::Lock, text.into()).into_any_element()
        });
        let mut beside: Vec<AnyElement> = only_for.into_iter().collect();
        let mut below = Vec::new();
        if !entry.note().is_empty() {
            let note = self.text(format!("entry-{}-text", entry.id), entry.note());
            below.extend(note.map(IntoElement::into_any_element));
        }
        match is_quiet {
            true => beside.extend(state),
            false => below.extend(state),
        }
        let time = duration::write(entry.seconds, &content.time);
        let is_mine =
            is_waiting || entry.author_id.as_ref() == Some(&self.session.account.account_id);
        if can_change {
            below.push(self.entry_acts(entry, is_mine, content, cx));
        }
        let did = format!("logged {time}");
        let deed = Deed {
            id: format!("entry-{}", entry.id).into(),
            who: entry.author.clone(),
            who_id: entry.author_id.clone().map(Into::into),
            label: format!("{} {did}", entry.author).into(),
            did: did.into(),
            at: match self.looking().tab {
                Tab::WorkLog => entry.started,
                _ => entry.created,
            },
        };
        let row = deed.draw(beside, below, now, cx);
        self.mark_goal(open, Part::Entry(entry.id.clone()), row, cx)
    }

    fn entry_acts(
        &self,
        entry: &Entry,
        is_mine: bool,
        content: &Content,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let may = &content.may;
        // Jira doesn't have this one yet, so nobody has to allow it.
        let is_ours = is_pending(&entry.id);
        let can_edit = is_ours || may.edit_all_entries || is_mine && may.edit_own_entries;
        let can_delete = is_ours || may.delete_all_entries || is_mine && may.delete_own_entries;
        let whose = match is_mine {
            true => "your logged time".into(),
            false => format!("the time {} logged", entry.author),
        };
        let button = |key: &str, text: &'static str| {
            Button::new(SharedString::from(format!("{key}-entry-{}", entry.id)))
                .ghost()
                .xsmall()
                .label(text)
                .accessibility_label(format!("{text} {whose}"))
                .text_color(cx.roles().text_muted)
        };
        let item = content.item.id;
        let edit = can_edit.then(|| {
            let (shell, raw) = (self.shell.clone(), entry.raw.clone());
            button("change", "Edit").on_click(move |_, window, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.change_entry(item, raw.clone(), window, cx);
                });
            })
        });
        let delete = can_delete.then(|| {
            let (shell, raw) = (self.shell.clone(), entry.raw.clone());
            button("delete", "Delete").on_click(move |_, window, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.remove_entry(item, raw.clone(), window, cx);
                });
            })
        });
        let copy = (!is_ours).then(|| {
            let part = Part::Entry(entry.id.clone());
            button("copy", "Copy link").on_click(cx.listener(move |this, _, _, cx| {
                this.copy_link(&part, cx);
            }))
        });
        h_flex()
            // The text of the first button lines up with the rest.
            .mx(px(-4.))
            .gap_1()
            .children(edit)
            .children(delete)
            .children(copy)
            .into_any_element()
    }
}
