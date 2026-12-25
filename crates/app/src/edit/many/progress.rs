//! How it goes with changes that were made together: in the status bar, in the list of pending
//! edits, and when Jira refuses some of them.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, Context, IntoElement, Role, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        notification::Notification,
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::edits::{Change, Edit, EditState};

use super::{
    super::comment::{DISCARD, confirm},
    super::pending::trouble,
    work_items,
};
use crate::{
    board::card::shown_key,
    shell::{Shell, ago, thousands},
    theme::ActiveRoles,
};

/// How many rows an open group has. ponytail: a virtual list if people miss the others.
const MOST_ROWS: usize = 100;

/// Changes of several work items that someone made at once.
#[derive(Default)]
pub struct Batch {
    /// How many work items it is about.
    total: usize,
    /// The refused ones were said.
    is_told: bool,
}

/// Marks the message about the refused edits of a batch.
struct SomeRefusedNote;

fn is_going(edit: &Edit) -> bool {
    matches!(edit.state, EditState::Waiting | EditState::Sending)
}

fn count_items<'a>(edits: impl Iterator<Item = &'a Edit>) -> usize {
    edits.map(|edit| edit.item).collect::<HashSet<_>>().len()
}

/// What a change is about, for a line about many of them.
fn about(change: &Change) -> String {
    match change {
        Change::Status { .. } | Change::Action { .. } => "Status".into(),
        Change::Assignee { .. } => "Assignee".into(),
        Change::Rank { .. } => "Order".into(),
        Change::AddComment { .. } => "Comment".into(),
        Change::Watch { .. } => "Watchers".into(),
        Change::Field { name, .. } | Change::Items { name, .. } => name.clone(),
        change => change.words(),
    }
}

/// Such as "Priority, Labels", in the order in which they were made.
fn abouts(edits: &[&Edit]) -> String {
    let mut all: Vec<String> = Vec::new();
    for edit in edits {
        let about = about(&edit.change);
        if !all.contains(&about) {
            all.push(about);
        }
    }
    all.join(", ")
}

/// "Saving 84 of 100", while changes of several work items are on their way.
pub(in crate::edit) fn saving(edits: &[Edit], batches: &HashMap<i64, Batch>) -> Option<String> {
    let mut left: HashMap<i64, HashSet<u64>> = HashMap::new();
    for edit in edits.iter().filter(|edit| is_going(edit)) {
        let at = edit.made.timestamp_millis();
        if batches.contains_key(&at) {
            left.entry(at).or_default().insert(edit.item);
        }
    }
    let total: usize = left.keys().map(|at| batches[at].total).sum();
    let left: usize = left.values().map(HashSet::len).sum();
    let now = (total.saturating_sub(left) + 1).min(total);
    let (now, all) = (thousands(now as u64), thousands(total as u64));
    (total > 0).then(|| format!("Saving {now} of {all}"))
}

/// The reasons that Jira gave, each with the work items that it is about.
fn reasons(edits: &[&Edit]) -> Vec<(String, Vec<String>)> {
    let mut all: Vec<(String, Vec<String>)> = Vec::new();
    for edit in edits {
        let EditState::Refused { reason } = &edit.state else {
            continue;
        };
        match all.iter_mut().find(|(it, _)| it == reason) {
            Some((_, keys)) if keys.contains(&edit.key) => {}
            Some((_, keys)) => keys.push(edit.key.clone()),
            None => all.push((reason.clone(), vec![edit.key.clone()])),
        }
    }
    all
}

fn some(keys: &[String]) -> String {
    const FEW: usize = 5;
    let few = keys.iter().take(FEW).map(|key| shown_key(key));
    let few = few.collect::<Vec<_>>().join(", ");
    match keys.len() > FEW {
        true => format!("{few} and {} more", keys.len() - FEW),
        false => few,
    }
}

impl Shell {
    fn batch(&self, at: i64) -> Vec<&Edit> {
        let edits = self.editing.edits.iter();
        edits
            .filter(|it| it.made.timestamp_millis() == at)
            .collect()
    }

    /// Remembers how many work items were changed together at this time.
    pub(super) fn start_batch(&mut self, now: DateTime<Utc>) {
        let at = now.timestamp_millis();
        let total = count_items(self.batch(at).into_iter());
        if total > 1 {
            let is_told = false;
            self.editing.batches.insert(at, Batch { total, is_told });
        }
    }

    /// Brings the batches up to date with the edits, also with those from before a restart. Says
    /// what Jira refused of one that is done. `is_first` when these edits were just read.
    pub(in crate::edit) fn follow_batches(&mut self, is_first: bool, cx: &mut Context<Self>) {
        let mut there: HashMap<i64, (HashSet<u64>, bool, bool)> = HashMap::new();
        for edit in &self.editing.edits {
            let at = edit.made.timestamp_millis();
            let (items, going, refused) = there.entry(at).or_default();
            items.insert(edit.item);
            *going |= is_going(edit);
            *refused |= matches!(edit.state, EditState::Refused { .. });
        }
        self.editing.batches.retain(|at, _| there.contains_key(at));
        let mut to_say = Vec::new();
        for (at, (items, is_going, is_refused)) in there {
            if is_first && items.len() > 1 {
                let (total, is_told) = (items.len(), true);
                self.editing.batches.insert(at, Batch { total, is_told });
            }
            let Some(batch) = self.editing.batches.get_mut(&at) else {
                continue;
            };
            if is_going {
                batch.is_told &= is_first;
            } else if is_refused && !std::mem::replace(&mut batch.is_told, true) {
                to_say.push(at);
            }
        }
        for at in to_say {
            self.say_some_refused(at, cx);
        }
    }

    /// Whether the edit has a message together with others.
    pub(in crate::edit) fn is_in_batch(&self, edit: &Edit) -> bool {
        let at = edit.made.timestamp_millis();
        self.editing.batches.contains_key(&at)
    }

    fn say_some_refused(&self, at: i64, cx: &mut Context<Self>) {
        let mut refused = self.batch(at);
        refused.retain(|it| matches!(it.state, EditState::Refused { .. }));
        // The one it waited for says why.
        let ids: HashSet<i64> = refused.iter().map(|it| it.id).collect();
        refused.retain(|it| !it.after.iter().any(|id| ids.contains(id)));
        let count = count_items(refused.iter().copied());
        if let ([edit, ..], 1) = (refused.as_slice(), count) {
            return self.say_refused(edit, cx);
        }
        let reasons = reasons(&refused);
        let text = reasons
            .iter()
            .map(|(reason, keys)| format!("{reason} ({})", some(keys)));
        let text: Vec<String> = text.collect();
        let shell = cx.weak_entity();
        let note = Notification::error(text.join("\n"))
            .id1::<SomeRefusedNote>(("some-refused", at as u64))
            .title(format!("{} weren't changed", work_items(count)))
            .autohide(false)
            .content(move |_, _, cx| {
                let shell = shell.clone();
                let show = Button::new("show-refused").small().label("Show them");
                let show = show.on_click(cx.listener(move |note, _, window, cx| {
                    note.dismiss(window, cx);
                    let _ = shell.update(cx, |shell, cx| {
                        shell.editing.open_batch = Some(at);
                        shell.show_pending(window, cx);
                    });
                }));
                let close = Button::new("close-note").small().label("Close");
                let close =
                    close.on_click(cx.listener(|note, _, window, cx| note.dismiss(window, cx)));
                let line = h_flex().pt_2().gap_2().child(show).child(close);
                line.into_any_element()
            });
        self.notify(note, cx);
    }

    /// The rows in the list of pending edits. What was changed together is one row, which opens.
    pub(in crate::edit) fn pending_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let mut seen = HashSet::new();
        for edit in &self.editing.edits {
            let at = edit.made.timestamp_millis();
            if !self.is_in_batch(edit) {
                rows.push(self.pending_row(rows.len(), edit, false, cx));
                continue;
            }
            if !seen.insert(at) {
                continue;
            }
            let mut edits = self.batch(at);
            rows.push(self.batch_row(rows.len(), at, &edits, cx));
            if self.editing.open_batch == Some(at) {
                // What needs someone first.
                edits.sort_by_key(|edit| trouble(edit).is_none());
                let more = edits.len().saturating_sub(MOST_ROWS);
                for edit in edits.into_iter().take(MOST_ROWS) {
                    let row = self.pending_row(rows.len(), edit, false, cx);
                    rows.push(div().pl_5().child(row).into_any_element());
                }
                if more > 0 {
                    let text = format!("And {} more", thousands(more as u64));
                    rows.push(super::super::note(text, cx));
                }
            }
        }
        rows
    }

    fn batch_row(
        &self,
        row: usize,
        at: i64,
        edits: &[&Edit],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let (line, muted, warning) = (roles.line, roles.text_muted, roles.warning);
        let total = self.editing.batches.get(&at).map_or(0, |it| it.total);
        let going = count_items(edits.iter().copied().filter(|it| is_going(it)));
        let need = count_items(edits.iter().copied().filter(|it| trouble(it).is_some()));
        let mut state = match going {
            0 => "Done".to_string(),
            going => format!("{} of {total} to go", thousands(going as u64)),
        };
        if need > 0 {
            let verb = if need == 1 { "needs" } else { "need" };
            state += &format!(", {} {verb} you", thousands(need as u64));
        }
        let is_open = self.editing.open_batch == Some(at);
        let title = work_items(total);
        let what = abouts(edits);
        let (chevron, act) = match is_open {
            true => (IconName::ChevronDown, "Hide"),
            false => (IconName::ChevronRight, "Show"),
        };
        let toggle = Button::new(("batch-toggle", at as u64))
            .ghost()
            .small()
            .icon(chevron)
            .accessibility_label(format!("{act} the changes of {title}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                let open = &mut this.editing.open_batch;
                *open = (*open != Some(at)).then_some(at);
                cx.notify();
            }));
        let can_discard = edits.iter().any(|edit| can_discard(edit));
        let discard = can_discard.then(|| {
            Button::new(("batch-discard", at as u64))
                .small()
                .label("Discard the rest")
                .accessibility_label(format!("Discard the rest: {what} of {title}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.ask_discard_rest(at, window, cx);
                }))
        });
        let made = edits.first().map(|edit| ago(edit.made, Utc::now()));
        let icon = (need > 0).then(|| {
            let icon = Icon::new(IconName::TriangleAlert).size_3p5();
            icon.flex_shrink_0().text_color(warning)
        });
        h_flex()
            .id(("batch", at as u64))
            .role(Role::ListItem)
            .aria_label(format!("{title}. {what}. {state}"))
            .test_support()
            .py_2()
            .pr_2()
            .gap_1()
            .items_start()
            .text_sm()
            .when(row > 0, |it| it.border_t_1().border_color(line))
            .child(toggle)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .text_xs()
                            .text_color(muted)
                            .child(div().flex_1().child(title))
                            .children(made),
                    )
                    .child(div().line_clamp(2).child(what))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .child(h_flex().flex_1().gap_1p5().children(icon).child(state))
                            .children(discard),
                    ),
            )
            .into_any_element()
    }

    fn ask_discard_rest(&mut self, at: i64, window: &mut Window, cx: &mut Context<Self>) {
        let edits = self.batch(at);
        let mut rest = edits.iter().filter(|edit| can_discard(edit));
        let is_written = rest.any(|edit| {
            matches!(edit.change, Change::AddComment { .. }) || edit.change.is_filled_in()
        });
        if !is_written {
            return self.discard_rest(at, window, cx);
        }
        self.close_floating(window, cx);
        let shell = cx.weak_entity();
        let discard = move |window: &mut Window, cx: &mut gpui_kit::App| {
            let _ = shell.update(cx, |shell, cx| shell.discard_rest(at, window, cx));
        };
        let title = "Discard the rest, with what you wrote?";
        confirm(title, DISCARD, discard, window, cx);
    }

    /// Takes back everything of a batch that Jira doesn't have.
    fn discard_rest(&mut self, at: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_in_list(window, cx);
        let edits = self.batch(at).into_iter().filter(|it| can_discard(it));
        // The last one first, so that nothing is left waiting for what is gone.
        let edits: Vec<Edit> = edits.rev().cloned().collect();
        let mut problem = None;
        for edit in &edits {
            if let Some(store) = self.copy.store.borrow_mut().as_mut()
                && let Err(error) = store.discard_edit(edit.id)
            {
                problem = Some(error.to_string());
            }
        }
        let items: HashSet<u64> = edits.iter().map(|edit| edit.item).collect();
        let items: Vec<u64> = items.into_iter().collect();
        let changes = edits
            .into_iter()
            .filter(|edit| super::super::older_change(edit).is_some())
            .map(|edit| (edit.item, edit.change));
        let changes: Vec<(u64, Change)> = changes.collect();
        self.show_edited(&items, &changes, cx);
        if let Some(reason) = problem {
            let title = "Not everything is discarded";
            self.notify(Notification::error(reason).title(title), cx);
        }
    }

    /// The message goes when nothing is refused any more.
    pub(in crate::edit) fn close_some_refused(&self, cx: &mut Context<Self>) {
        for (at, batch) in &self.editing.batches {
            let at = *at;
            let is_refused = |it: &&Edit| matches!(it.state, EditState::Refused { .. });
            if batch.is_told && !self.batch(at).iter().any(is_refused) {
                self.in_window(
                    move |window, cx| {
                        let id: (&'static str, u64) = ("some-refused", at as u64);
                        window.remove_notification1::<SomeRefusedNote>(id, cx);
                    },
                    cx,
                );
            }
        }
    }
}

/// Jira certainly doesn't have it, or it is about something that the person has to choose.
fn can_discard(edit: &Edit) -> bool {
    !matches!(
        edit.state,
        EditState::Sending | EditState::Sent | EditState::Unsure
    )
}

#[cfg(test)]
mod tests {
    use super::some;

    #[test]
    fn names_a_few() {
        let keys: Vec<String> = (1..=7).map(|at| format!("AB-{at}")).collect();
        assert_eq!(some(&keys[..2]), "AB-1, AB-2");
        assert_eq!(some(&keys), "AB-1, AB-2, AB-3, AB-4, AB-5 and 2 more");
    }
}
