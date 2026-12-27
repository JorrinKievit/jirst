//! The list of edits that Jira doesn't have yet, in the status bar.

use std::{mem, rc::Rc};

use chrono::{DateTime, Local, TimeDelta, Utc};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, FontWeight, IntoElement, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        dialog::{DialogButtonProps, DialogEntrance},
        h_flex,
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf,
    edits::{Change, Edit, EditState, Person, StatusRef, entry_words, is_new},
    sync::Command,
};
use serde_json::Value;

use super::{What, many, older_change};
use crate::{
    board::card::{link_to, shown_key},
    message::{Notification, close_button},
    shell::{Shell, Status, ago, thousands},
    theme::ActiveRoles,
    ui::{clamped, name, web_link},
};

/// Most edits are in Jira before this. The status bar says nothing about those.
const SOON: TimeDelta = TimeDelta::seconds(2);
pub(crate) const MAY_BE_THERE: &str = "This may already be in Jira";

/// Marks the message about a refused edit, by the id of the edit.
struct RefusedNote;

/// What the person can do about an edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Retry(&'static str),
    Discard(&'static str),
    FillIn,
    /// Of a new work item that Jira refused.
    Change,
}

fn who(person: &Option<Person>) -> &str {
    person.as_ref().map_or("Unassigned", |it| &it.name)
}

fn short(document: &Value) -> String {
    adf::plain(document)
}

/// Our value and theirs, by name.
/// Two texts from just before the first difference, because only the start of a long one shows.
fn from_difference(ours: String, theirs: String) -> (String, String) {
    if ours == theirs {
        return (ours, "The same words with other formatting".into());
    }
    let mut pairs = ours.char_indices().zip(theirs.chars());
    let at = pairs.find(|((_, our), their)| our != their);
    let at = at.map_or(ours.len().min(theirs.len()), |((at, _), _)| at);
    if at < 100 {
        return (ours, theirs);
    }
    // With a few words that are the same.
    let spaces = ours[..at].char_indices().rev();
    let mut spaces = spaces.filter(|(_, letter)| letter.is_whitespace());
    let from = spaces.nth(4).map_or(0, |(at, space)| at + space.len_utf8());
    (
        format!("…{}", &ours[from..]),
        format!("…{}", &theirs[from..]),
    )
}

pub(super) fn both(change: &Change, theirs: &Value) -> Option<(String, String)> {
    let comment = |body: &Value| match body.is_null() {
        true => "Deleted".into(),
        false => short(body),
    };
    let entry = |entry: &Value| match entry.is_null() {
        true => "Deleted".into(),
        false => entry_words(entry),
    };
    Some(match change {
        Change::Status { to, .. } => {
            let theirs = StatusRef::of(theirs).map(|it| it.name);
            (to.name.clone(), theirs.unwrap_or_default())
        }
        Change::Assignee { to, .. } => (who(to).into(), who(&Person::of(theirs)).into()),
        Change::EditComment { to, .. } => from_difference(comment(to), comment(theirs)),
        Change::DeleteComment { .. } => (comment(&Value::Null), comment(theirs)),
        Change::Field { .. } | Change::Estimate { .. } | Change::Epic { .. } => {
            let (ours, theirs) = change.both(theirs)?;
            from_difference(ours, theirs)
        }
        Change::EditTime { to, .. } => (entry(&to.json()), entry(theirs)),
        Change::RemoveTime { .. } => (entry(&Value::Null), entry(theirs)),
        Change::Delete { .. } => change.both(theirs)?,
        // Nobody can be in the way of these.
        Change::Action { .. }
        | Change::Rank { .. }
        | Change::AddComment { .. }
        | Change::AddNote { .. }
        | Change::Items { .. }
        | Change::OnBoard { .. }
        | Change::Create(_)
        | Change::Link { .. }
        | Change::Unlink { .. }
        | Change::WebLink { .. }
        | Change::RemoveWebLink { .. }
        | Change::LogTime(_)
        | Change::Watch { .. }
        | Change::Vote { .. }
        | Change::Share { .. }
        | Change::AddFile { .. }
        | Change::RemoveFile { .. }
        | Change::Move(_)
        | Change::Archive
        | Change::Restore => return None,
    })
}

/// What someone wrote for it, to copy. `None` when nobody wrote much.
pub(super) fn written(change: &Change) -> Option<String> {
    let body = match change {
        Change::AddComment { body, .. } => body,
        Change::AddNote { text } => return Some(text.clone()),
        Change::EditComment { to, .. } => to,
        // Not a list, such as many labels.
        Change::Field { to, .. } if change.is_text() && (to.is_string() || to["type"] == "doc") => {
            to
        }
        _ => return None,
    };
    let text = body.as_str().map(String::from);
    Some(text.unwrap_or_else(|| adf::to_markdown(body).unwrap_or_else(|| adf::plain(body))))
}

fn is_delete(edit: &Edit) -> bool {
    matches!(edit.change, Change::Delete { .. })
}

fn is_share(edit: &Edit) -> bool {
    matches!(edit.change, Change::Share { .. })
}

/// What someone has to look at. `None` when it goes by itself.
pub(super) fn trouble(edit: &Edit) -> Option<String> {
    Some(match &edit.state {
        EditState::Conflict { .. } if is_delete(edit) => "It has other sub-tasks now".into(),
        EditState::Conflict { .. } => "Someone else changed this".into(),
        EditState::Unsure if is_share(edit) => "Jirst doesn't know if this was sent".into(),
        EditState::Unsure => "Jirst doesn't know if this arrived".into(),
        EditState::NeedsForm => "Jira asks for more information".into(),
        EditState::Refused { reason } => format!("Jira refused this: {reason}"),
        EditState::Waiting | EditState::Sending | EditState::Sent => return None,
    })
}

/// What Jira didn't do.
fn refused_title(edit: &Edit) -> String {
    let key = &shown_key(&edit.key);
    match &edit.change {
        Change::Status { to, .. } => format!("{key} didn't move to {}", to.name),
        Change::Action { name, .. } => format!("{key}: {name} didn't go through"),
        Change::Assignee { to: Some(to), .. } => format!("{key} isn't assigned to {}", to.name),
        Change::Assignee { to: None, .. } => format!("{key} is still assigned"),
        Change::Rank { .. } => format!("{key} didn't get its new place"),
        Change::AddComment { .. } => format!("The comment on {key} isn't added"),
        Change::AddNote { .. } => format!("The internal note on {key} isn't added"),
        Change::EditComment { .. } => format!("The comment on {key} isn't changed"),
        Change::DeleteComment { .. } => format!("The comment on {key} isn't deleted"),
        Change::Field { name, .. } | Change::Items { name, .. } => {
            format!("{key}: {name} isn't changed")
        }
        Change::Estimate { .. } => format!("{key}: Estimate isn't changed"),
        Change::OnBoard { on: true, .. } => format!("{key} is still in the backlog"),
        Change::OnBoard { on: false, .. } => format!("{key} is still on the board"),
        Change::Epic {
            colour: Some(_), ..
        } => format!("{key}: Colour isn't changed"),
        Change::Epic {
            done: Some(true), ..
        } => format!("{key} isn't marked as done"),
        Change::Epic { .. } => format!("{key} is still marked as done"),
        Change::Create(_) => format!("Jira didn't create \"{}\"", edit.summary),
        Change::Link { .. } => format!("The link on {key} isn't added"),
        Change::Unlink { .. } => format!("The link on {key} isn't removed"),
        Change::WebLink { id: None, .. } => format!("The web link on {key} isn't added"),
        Change::WebLink { .. } => format!("The web link on {key} isn't changed"),
        Change::RemoveWebLink { .. } => format!("The web link on {key} isn't removed"),
        Change::LogTime(_) => format!("The time on {key} isn't logged"),
        Change::EditTime { .. } => format!("The logged time on {key} isn't changed"),
        Change::RemoveTime { .. } => format!("The logged time on {key} isn't deleted"),
        Change::Watch { .. } => format!("The watchers of {key} aren't changed"),
        Change::Vote { .. } => format!("The vote for {key} isn't changed"),
        Change::Share { .. } => format!("{key} isn't shared"),
        Change::AddFile { name, .. } => format!("{name} isn't attached to {key}"),
        Change::RemoveFile { name, .. } => format!("{name} isn't deleted from {key}"),
        Change::Move(_) => format!("{key} isn't moved, or not all of it"),
        Change::Archive => format!("{key} isn't archived"),
        Change::Restore => format!("{key} is still archived"),
        Change::Delete { .. } => format!("{key} isn't deleted"),
    }
}

/// How it is going with an edit.
pub(super) fn state_text(edit: &Edit, sync: &Status, now: DateTime<Utc>) -> String {
    if let Some(trouble) = trouble(edit) {
        return trouble;
    }
    match (&edit.state, &edit.change) {
        (EditState::Sending, _) => "Sending…".into(),
        (EditState::Sent, _) => "Saved in Jira".into(),
        _ if edit.is_moving() => "Jira is moving it…".into(),
        _ if is_failing(edit, now) => {
            let at = edit.next_try.unwrap_or(now).with_timezone(&Local);
            // A comment that can be there already isn't sent again before that is clear.
            let is_lost = edit.may_have_arrived && edit.change.is_new_comment();
            let what = match is_lost {
                true => "Jirst doesn't know yet if this arrived. Looking again at",
                false => "Jira gives an error on this. Trying again at",
            };
            let mut text = format!("{what} {}", at.format("%H:%M"));
            if matches!(edit.change, Change::Rank { .. }) {
                text += ". Later moves wait for this one";
            }
            text
        }
        (_, change) if change.is_new_comment() && !edit.after.is_empty() && !is_new(edit.item) => {
            "Goes after the move".into()
        }
        _ if !edit.after.is_empty() => "Goes after another change".into(),
        _ => match sync {
            Status::Offline => "Waiting for a connection".into(),
            Status::SignInNeeded => "Waiting until you sign in again".into(),
            _ => "Waiting".into(),
        },
    }
}

pub(super) fn is_failing(edit: &Edit, now: DateTime<Utc>) -> bool {
    edit.state == EditState::Waiting
        && !edit.is_moving()
        && edit.next_try.is_some_and(|at| at > now)
}

pub(super) fn acts(edit: &Edit, now: DateTime<Utc>) -> Vec<Act> {
    let has_form = matches!(
        edit.change,
        Change::Status { form: Some(_), .. } | Change::Action { form: Some(_), .. }
    );
    match &edit.state {
        EditState::Sending | EditState::Sent => Vec::new(),
        EditState::Waiting if edit.is_moving() => Vec::new(),
        EditState::Waiting if is_failing(edit, now) => {
            vec![Act::Retry("Try now"), Act::Discard("Discard")]
        }
        EditState::Waiting => vec![Act::Discard("Discard")],
        EditState::Conflict { .. } if is_delete(edit) => {
            vec![Act::Retry("Delete these too"), Act::Discard("Don't delete")]
        }
        EditState::Conflict { .. } => vec![Act::Retry("Keep mine"), Act::Discard("Use theirs")],
        EditState::Unsure if is_share(edit) => {
            vec![Act::Retry("Send again"), Act::Discard("Don't send")]
        }
        EditState::Unsure => vec![Act::Retry("Send again"), Act::Discard("It's done")],
        EditState::NeedsForm => vec![Act::FillIn, Act::Discard("Discard")],
        // The same answers would give the same reason, so they can be changed.
        EditState::Refused { .. } if has_form => vec![Act::FillIn, Act::Discard("Discard")],
        EditState::Refused { .. } if matches!(edit.change, Change::Create(_)) => {
            vec![Act::Change, Act::Discard("Discard")]
        }
        EditState::Refused { .. } => vec![Act::Retry("Try again"), Act::Discard("Discard")],
    }
}

/// Such as "3 edits pending, 1 needs you". `None` when there is nothing to say.
/// `others` are changes to dashboards and in Confluence: when they were made, and whether they
/// need someone.
/// `saving` takes the place of the number, while several are on their way together.
fn summary(
    edits: &[Edit],
    others: impl Iterator<Item = (DateTime<Utc>, bool)>,
    saving: Option<String>,
    now: DateTime<Utc>,
) -> Option<String> {
    let others: Vec<_> = others.collect();
    let need = edits.iter().filter(|it| trouble(it).is_some()).count();
    let need = need + others.iter().filter(|it| it.1).count();
    // Also when the clock went back.
    let is_old = |made: DateTime<Utc>| (now - made).abs() >= SOON;
    let is_late = |edit: &&Edit| trouble(edit).is_some() || is_old(edit.made);
    let others = others.iter().filter(|it| it.1 || is_old(it.0)).count();
    let mut text = match edits.iter().filter(is_late).count() + others {
        0 => return None,
        1 => "1 edit pending".to_string(),
        count => format!("{} edits pending", thousands(count as u64)),
    };
    if let Some(saving) = saving {
        text = saving;
    }
    match need {
        0 => {}
        1 => text += ", 1 needs you",
        need => text += &format!(", {need} need you"),
    }
    Some(text)
}

/// What else goes with a new work item, such as "ABC-3 loses its new link. 2 new sub-tasks go
/// too." `behind` is from [`Store::behind`](jirst_core::store::Store::behind).
fn lost_with(item: u64, behind: &[Edit]) -> String {
    let is_new_one = |edit: &&Edit| matches!(edit.change, Change::Create(_));
    let below: Vec<&Edit> = behind
        .iter()
        .filter(is_new_one)
        .filter(|it| it.item != item)
        .collect();
    let is_below = |id: u64| id == item || below.iter().any(|it| it.item == id);
    let mut lines = Vec::new();
    for edit in behind.iter().filter(|it| !is_below(it.item)) {
        let what = match &edit.change {
            Change::Link { .. } => "its new link",
            Change::Field { field, .. } if field == "parent" => "its new parent",
            Change::Rank { .. } => "its new place",
            _ => "a change",
        };
        let line = format!("{} loses {what}.", shown_key(&edit.key));
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    let is_subtask = |edit: &&Edit| match &edit.change {
        Change::Create(new) => new.work_type["subtask"] == true,
        _ => false,
    };
    let name = match below.iter().all(is_subtask) {
        true => "sub-task",
        false => "work item",
    };
    match below.len() {
        0 => {}
        1 => lines.push(format!("1 new {name} goes too.")),
        count => lines.push(format!("{count} new {name}s go too.")),
    }
    lines.join(" ")
}

impl Shell {
    /// Reads them from the local copy, and says which ones Jira refused since the last time.
    pub(crate) fn read_edits(&mut self, cx: &mut Context<Self>) {
        let edits = {
            let store = self.copy.store.borrow();
            let Some(store) = store.as_ref() else { return };
            store.edits()
        };
        let edits = match edits {
            Ok(edits) => edits,
            Err(error) => {
                self.status = Status::CopyFailed {
                    reason: error.to_string(),
                };
                return self.refresh_status(cx);
            }
        };
        let old = mem::replace(&mut self.editing.edits, edits);
        // The next try starts from nothing.
        let goes_on = |it: &Edit| it.state == EditState::Sending;
        let mut going = self.editing.edits.iter().filter(|it| goes_on(it));
        if let Some((id, _)) = self.editing.uploading
            && !going.any(|it| it.id == id)
        {
            self.editing.uploading = None;
        }
        let is_refused = |edit: &&Edit| matches!(edit.state, EditState::Refused { .. });
        let ids = |edits: &[Edit]| -> Vec<i64> {
            edits.iter().filter(is_refused).map(|it| it.id).collect()
        };
        let (were, are) = (ids(&old), ids(&self.editing.edits));
        for id in were.iter().filter(|id| !are.contains(id)) {
            let key = *id as u64;
            self.in_window(
                move |window, cx| {
                    window.remove_notification1::<RefusedNote>(("refused", key), cx);
                },
                cx,
            );
        }
        // At the start, the status bar is enough for what someone saw before.
        let is_first = !mem::replace(&mut self.editing.is_read, true);
        let refused = self.editing.edits.iter().filter(is_refused);
        for edit in refused
            .filter(|_| !is_first)
            .filter(|it| !were.contains(&it.id))
        {
            // The one it waited for has a message of its own.
            if !self.is_in_batch(edit) && !edit.after.iter().any(|id| are.contains(id)) {
                self.say_refused(edit, cx);
            }
        }
        self.say_shared(&old, cx);
        self.close_some_refused(cx);
        self.follow_batches(is_first, cx);
        let marks = self.marks();
        self.board_area
            .update(cx, |area, cx| area.set_marks(marks, cx));
        self.refresh_status(cx);
        cx.notify();
    }

    /// Jira made a comment for the customer of an internal note. It stays until someone read it.
    pub(crate) fn say_note_shows(&self, key: &str, cx: &mut Context<Self>) {
        let title = format!("The customer can see your note on {}", shown_key(key));
        #[cfg(test)]
        self.editing.said.borrow_mut().push(title.clone());
        let why = "Jira didn't keep it internal. Delete it in Jirst or in Jira if they shouldn't \
                   read it.";
        let note = Notification::error(why).title(title).stays();
        self.notify(note, cx);
    }

    pub(super) fn say_refused(&self, edit: &Edit, cx: &Context<Self>) {
        let EditState::Refused { reason } = &edit.state else {
            return;
        };
        let (shell, item, key) = (cx.weak_entity(), edit.item, edit.key.clone());
        let is_create = matches!(edit.change, Change::Create(_));
        let (title, reason) = match self.not_in_column(edit, cx) {
            Some(both) => both,
            None => (refused_title(edit), reason.clone()),
        };
        let gone = edit.clone();
        let note = Notification::error(reason)
            .id1::<RefusedNote>(("refused", edit.id as u64))
            .title(title)
            .autohide(false)
            .content(move |_, _, cx| {
                let (shell, key, gone) = (shell.clone(), key.clone(), gone.clone());
                let (id, label) = match is_create {
                    true => ("change-item", "Change"),
                    false => ("open-item", "Open work item"),
                };
                let open = Button::new(id).small().label(label).on_click(cx.listener(
                    move |note, _, window, cx| {
                        note.dismiss(window, cx);
                        let _ = shell.update(cx, |shell, cx| match is_create {
                            true => shell.change_refused(&gone, window, cx),
                            false => shell.open_edited(item, &key, window, cx),
                        });
                    },
                ));
                let line = h_flex().pt_2().gap_2().child(open);
                let line = line.child(close_button(cx));
                line.into_any_element()
            });
        let window = self.window;
        // Not from here, because the window can be busy with what led to this.
        cx.spawn(async move |_, cx| {
            let _ = window.update(cx, |_, window, cx| window.push_notification(note, cx));
        })
        .detach();
    }

    /// Whether the status bar has to be drawn again.
    pub(crate) fn refresh_pending(&mut self) -> bool {
        let is_connected = !matches!(self.status, Status::Offline | Status::SignInNeeded);
        let edits = &self.editing.edits;
        let saving = is_connected.then(|| many::saving(edits, &self.editing.batches));
        let others = self.sending.rows.iter().map(|it| (it.made, false));
        let wiki = self.wiki_waits().map(|it| (it.edit.made, it.needs_me()));
        let others = others.chain(wiki);
        let text = summary(edits, others, saving.flatten(), Utc::now());
        let changed = text != self.editing.pending_text;
        self.editing.pending_text = text;
        // The times in the list move on.
        changed
            || matches!(
                self.editing.floating,
                Some(super::Floating {
                    what: What::Pending(_),
                    ..
                })
            )
    }

    /// The button in the status bar.
    pub(crate) fn pending_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = self.editing.pending_text.clone()?;
        let needs_you = self.editing.edits.iter().any(|it| trouble(it).is_some())
            || self.wiki_waits().any(|it| it.needs_me());
        let place = self.editing.pending_button.clone();
        let button = Button::new("pending")
            .ghost()
            .xsmall()
            .label(text)
            .when(needs_you, |button| {
                button.icon(Icon::new(IconName::TriangleAlert).text_color(cx.roles().warning))
            })
            .on_click(cx.listener(|this, _, window, cx| this.toggle_pending(window, cx)));
        let button = div()
            .on_prepaint(move |bounds, _, _| place.set(bounds))
            .child(button);
        Some(button.into_any_element())
    }

    fn toggle_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.editing.floating.as_ref();
        if open.is_some_and(|open| matches!(open.what, What::Pending(_))) {
            return self.close_floating(window, cx);
        }
        self.show_pending(window, cx);
    }

    pub(super) fn pending_list(&self, _: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = self.pending_rows(cx);
        rows.extend(self.waiting_rows(rows.len(), cx));
        rows.extend(self.wiki_rows(rows.len(), cx));
        if rows.is_empty() {
            let text = match self.confluence {
                Some(true) => "Everything is saved in Jira and Confluence",
                _ => "Everything is saved in Jira",
            };
            return super::note(text, cx);
        }
        let list = v_flex()
            .id("pending-list")
            .role(Role::List)
            .aria_label("Pending edits")
            .w(px(440.))
            .max_h(px(400.))
            .p_1()
            .children(rows)
            .overflow_y_scrollbar();
        list.into_any_element()
    }

    /// The edits of a work item that someone has to look at, for the panel.
    pub(crate) fn troubles(
        &self,
        item: u64,
        (has_comments, has_entries): (bool, bool),
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let edits = self.editing.edits.iter();
        // New comments and logged time say it themselves, where they show.
        let is_here = |edit: &&Edit| match &edit.change {
            change if change.is_new_comment() => !has_comments,
            Change::LogTime(_) => !has_entries,
            _ => true,
        };
        let edits = edits.filter(|edit| edit.item == item && trouble(edit).is_some());
        let edits = edits.filter(is_here);
        let rows = edits.enumerate();
        let rows: Vec<_> = rows
            .map(|(at, edit)| self.pending_row(at, edit, true, cx))
            .collect();
        let list = v_flex()
            .id("troubles")
            .role(Role::List)
            .aria_label("Edits that need you")
            .border_1()
            .border_color(cx.roles().line)
            .rounded(cx.theme().radius);
        (!rows.is_empty()).then(|| list.children(rows).into_any_element())
    }

    /// `in_panel` when it is clear which work item it is about.
    pub(super) fn pending_row(
        &self,
        at: usize,
        edit: &Edit,
        in_panel: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (roles, now) = (cx.roles(), Utc::now());
        let (line, muted) = (roles.line, roles.text_muted);
        let site = &self.session().credentials.site;
        let state = state_text(edit, &self.status, now);
        let icon = match (&edit.state, trouble(edit)) {
            (EditState::Refused { .. }, _) => {
                Some(Icon::new(IconName::CircleX).text_color(roles.danger))
            }
            (_, Some(_)) => Some(Icon::new(IconName::TriangleAlert).text_color(roles.warning)),
            _ => None,
        };
        let theirs = match &edit.state {
            EditState::Conflict { theirs } => both(&edit.change, theirs),
            _ => None,
        };
        let text = written(&edit.change).filter(|_| trouble(edit).is_some());
        let is_field = matches!(edit.change, Change::Field { .. });
        let refused = matches!(edit.state, EditState::Refused { .. }) && is_field;
        let ours = edit.change.both(&Value::Null).map(|it| it.0);
        let ours = ours.filter(|it| refused && edit.change.is_text() && !it.is_empty());
        let mut label = format!(
            "{} {}, {}. {state}",
            shown_key(&edit.key),
            edit.summary,
            edit.change.words()
        );
        let all = acts(edit, now);
        // Beside a button that would take it back.
        let may_be_there = edit.may_have_arrived && all.contains(&Act::Discard("Discard"));
        if may_be_there {
            label += &format!(". {MAY_BE_THERE}");
        }
        let id = edit.id;
        let buttons = all.into_iter().map(|act| {
            let (key, text) = match act {
                Act::Retry(text) => ("retry", text),
                Act::Discard(text) => ("discard", text),
                Act::FillIn => ("fill-in", "Fill in"),
                Act::Change => ("change", "Change"),
            };
            // The list of all pending edits can be open too.
            let place = if in_panel { "panel-" } else { "" };
            Button::new(SharedString::from(format!("{place}{key}-{id}")))
                .small()
                .label(text)
                .accessibility_label(format!("{text}: {}", shown_key(&edit.key)))
                .on_click(cx.listener(move |this, _, window, cx| this.act_on(id, act, window, cx)))
        });
        let copy = text.map(|text| {
            let place = if in_panel { "panel-" } else { "" };
            Button::new(SharedString::from(format!("{place}copy-edit-{id}")))
                .small()
                .label("Copy text")
                .accessibility_label(format!("Copy text: {}", shown_key(&edit.key)))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                })
        });
        let buttons: Vec<_> = copy.into_iter().chain(buttons).collect();
        let value = |id: &'static str, title: &'static str, text: String| {
            h_flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .w(px(44.))
                        .flex_shrink_0()
                        .text_color(muted)
                        .child(title),
                )
                .child(
                    clamped(id, text.clone(), 4)
                        .aria_label(format!("{title}: {text}"))
                        .test_support()
                        .flex_1(),
                )
        };
        v_flex()
            .id(("edit", id as u64))
            .role(Role::ListItem)
            .aria_label(label)
            .test_support()
            .p_2()
            .gap_1()
            .text_sm()
            .when(at > 0, |row| row.border_t_1().border_color(line))
            .children((!in_panel).then(|| {
                h_flex()
                    .gap_2()
                    .text_xs()
                    .text_color(muted)
                    .child({
                        let key = shown_key(&edit.key);
                        let key = match link_to(site, &edit.key) {
                            Some(url) => web_link("key", key, url)
                                .xsmall()
                                .text_color(muted)
                                .into_any_element(),
                            None => key.into_any_element(),
                        };
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(key)
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(name("summary", edit.summary.clone())),
                    )
                    .child(div().flex_shrink_0().child(ago(edit.made, now)))
            }))
            .child(clamped("change", edit.change.words(), 3))
            .children(ours.map(|text| value("ours", "Yours", text)))
            .children(theirs.map(|(ours, theirs)| {
                v_flex()
                    .gap_0p5()
                    .child(value("ours", "Yours", ours))
                    .child(value("theirs", "Theirs", theirs))
            }))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(160.))
                            .items_start()
                            .gap_1p5()
                            .children(icon.map(|icon| icon.size_3p5().mt_1().flex_shrink_0()))
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .child(state)
                                    .when(may_be_there, |text| text.child(MAY_BE_THERE)),
                            ),
                    )
                    .child(h_flex().flex_shrink_0().gap_1().children(buttons)),
            )
            .into_any_element()
    }

    pub(super) fn act_on(
        &mut self,
        id: i64,
        act: Act,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.editing.edits.iter().find(|it| it.id == id).cloned() else {
            return;
        };
        match act {
            Act::Retry(_) => {
                self.keep_in_list(window, cx);
                self.retry(&edit, None, cx)
            }
            Act::FillIn => {
                self.close_floating(window, cx);
                self.fill_in(&edit, window, cx);
            }
            Act::Change => {
                self.close_floating(window, cx);
                self.change_refused(&edit, window, cx);
            }
            Act::Discard(_) if matches!(edit.change, Change::Create(_)) => {
                self.close_floating(window, cx);
                self.ask_discard_new(edit.item, window, cx);
            }
            Act::Discard(text) => {
                let has_note =
                    matches!(&edit.change, Change::Share { note, .. } if !note.is_empty());
                let is_written =
                    written(&edit.change).is_some() || has_note || edit.change.is_filled_in();
                match is_written && text == "Discard" {
                    true => {
                        self.close_floating(window, cx);
                        let gone = edit.clone();
                        let act = move |shell: &mut Shell, cx: &mut Context<Shell>| {
                            shell.discard(&gone, cx)
                        };
                        self.ask_discard(&edit, act, window, cx);
                    }
                    false => {
                        self.keep_in_list(window, cx);
                        self.discard(&edit, cx)
                    }
                }
            }
        }
    }

    /// The button that was pressed goes away, and the keyboard would go with it.
    pub(crate) fn keep_in_list(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.editing.floating {
            open.what.focus(window, cx);
        }
    }

    #[cfg(test)]
    pub(crate) fn pending_words(&self) -> Option<String> {
        self.editing.pending_text.clone()
    }

    #[cfg(test)]
    pub(crate) fn pending_focus(&self) -> Option<gpui_kit::FocusHandle> {
        match &self.editing.floating.as_ref()?.what {
            What::Pending(handle) => Some(handle.clone()),
            _ => None,
        }
    }

    /// Opens the list of pending edits.
    pub(crate) fn show_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.float(What::Pending(cx.focus_handle()), window, cx);
    }

    /// What someone wrote is nowhere else.
    pub(super) fn ask_discard(
        &mut self,
        edit: &Edit,
        act: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (shell, edit, act) = (cx.weak_entity(), edit.clone(), Rc::new(act));
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let (shell, act) = (shell.clone(), act.clone());
            dialog
                .bg(cx.roles().menu)
                .title(match &edit.change {
                    Change::Status { .. } | Change::Action { .. } => {
                        "Discard this move and what you filled in?".to_string()
                    }
                    Change::Share { .. } => "Discard this message?".into(),
                    Change::Field { name, .. } => format!("Discard your change to {name}?"),
                    _ => "Discard this comment?".into(),
                })
                .entrance(DialogEntrance::None)
                .description(edit.change.words())
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("Discard")
                        .ok_variant(ButtonVariant::Danger),
                )
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    let _ = shell.update(cx, |shell, cx| act(shell, cx));
                    true
                })
        });
    }

    /// Where a card is that couldn't go to the column it was made in, or back to its old one: a
    /// title and a reason. `None` for any other edit.
    pub(crate) fn not_in_column(
        &self,
        edit: &Edit,
        cx: &Context<Self>,
    ) -> Option<(String, String)> {
        let Change::Status { to, transition, .. } = &edit.change else {
            return None;
        };
        let now = self
            .status_in_jira(edit.item)
            .filter(|_| transition.is_empty())?;
        let column = self.board_area.read(cx).column_of(&now.id);
        let title = format!("{} is in {}", edit.key, column.unwrap_or(now.name.into()));
        Some((
            title,
            format!("Jira doesn't allow a move from there to {}", to.name),
        ))
    }

    /// The line in the panel about a work item that Jira doesn't have yet. A refused one says more
    /// itself.
    pub(crate) fn not_in_jira_line(&self, item: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let create = self.create_of(item).filter(|it| trouble(it).is_none())?;
        let text = state_text(create, &self.status, Utc::now());
        let dot = if text.ends_with('…') { "" } else { "." };
        let text = format!("Jira doesn't have this yet. {text}{dot}");
        let can_discard = !acts(create, Utc::now()).is_empty();
        let discard = Button::new("discard-new-item")
            .small()
            .label("Discard")
            .on_click(cx.listener(move |this, _, window, cx| {
                this.ask_discard_new(item, window, cx);
            }));
        let line = h_flex()
            .flex_wrap()
            .gap_2()
            .text_sm()
            .text_color(cx.roles().text_muted)
            .child(
                div()
                    .id("not-in-jira")
                    .role(Role::Note)
                    .aria_label(text.clone())
                    .child(text)
                    .test_support(),
            )
            .when(can_discard, |line| line.child(discard));
        Some(line.into_any_element())
    }

    /// The edit that makes this work item.
    pub(crate) fn create_of(&self, item: u64) -> Option<&Edit> {
        let mut edits = self.editing.edits.iter();
        edits.find(|it| it.item == item && matches!(it.change, Change::Create(_)))
    }

    /// Takes a new work item back, after saying what goes with it.
    fn ask_discard_new(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.create_of(item).cloned() else {
            return;
        };
        let behind = {
            let store = self.copy.store.borrow();
            store.as_ref().and_then(|it| it.behind(item).ok())
        };
        let behind = behind.unwrap_or_default();
        let lost = lost_with(item, &behind);
        let (shell, summary) = (cx.weak_entity(), edit.summary.clone());
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let (shell, edit, behind) = (shell.clone(), edit.clone(), behind.clone());
            dialog
                .bg(cx.roles().menu)
                .title(format!("Discard '{summary}'?"))
                .entrance(DialogEntrance::None)
                .description(match lost.is_empty() {
                    true => "It's nowhere else.".to_string(),
                    false => lost.clone(),
                })
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("Discard")
                        .ok_variant(ButtonVariant::Danger),
                )
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        shell.discard(&edit, cx);
                        // The others look different now.
                        for other in &behind {
                            shell.edited(other.item, None, cx);
                        }
                    });
                    true
                })
        });
    }

    /// Sends it again, with other answers when there are.
    pub(super) fn retry(&mut self, edit: &Edit, form: Option<Value>, cx: &mut Context<Self>) {
        let done = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.retry_edit(edit.id, form),
            None => return,
        };
        match done {
            Ok(()) => self.edited(edit.item, older_change(edit), cx),
            Err(error) => self.say_not_saved(error.to_string(), cx),
        }
    }

    fn discard(&mut self, edit: &Edit, cx: &mut Context<Self>) {
        if !self.take_back(edit, cx) {
            self.notify(Notification::info("This was just sent"), cx);
        }
    }

    /// `false` when it is too late.
    pub(super) fn take_back(&mut self, edit: &Edit, cx: &mut Context<Self>) -> bool {
        let done = match self.copy.store.borrow_mut().as_mut() {
            Some(store) => store.discard_edit(edit.id),
            None => return true,
        };
        match done {
            Ok(true) => {
                self.editing.taken_back = Some(edit.id);
                self.edited(edit.item, older_change(edit), cx);
                // Their value may not be here yet.
                if matches!(edit.state, EditState::Conflict { .. })
                    && let Some(sync) = &self.sync
                {
                    sync.send(Command::Now);
                }
            }
            Ok(false) => {
                self.read_edits(cx);
                return false;
            }
            Err(error) => self.say_not_saved(error.to_string(), cx),
        }
        true
    }
}
