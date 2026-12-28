//! Archiving, restoring and deleting work items, one or several.

use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, FontWeight, IntoElement, KeyDownEvent, Pixels,
    Render, Role, ScrollHandle, SharedString, Subscription, WeakEntity, Window,
    base::TestSupportExt,
    component::{
        Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
};
use jirst_core::{
    edits::{Change, Edit, EditState, Step, is_new},
    forms::May,
    model::WorkItem,
};

use super::many::{show_dialog, work_items};
use crate::{
    board::card::shown_key,
    message::{Notification, close_button},
    shell::{Shell, thousands},
    theme::ActiveRoles,
    ui::{clamped, problem},
};

/// How many keys a question names before "Show all".
const FEW: usize = 5;
/// What someone types before something is deleted, as in Jira.
const WORD: &str = "Delete";

/// Marks the message about archived work items.
struct ArchivedNote;

pub(crate) fn is_subtask(item: &WorkItem) -> bool {
    item.fields["issuetype"]["subtask"] == true
}

pub(super) fn count(number: usize, one: &str, more: &str) -> String {
    match number {
        1 => format!("1 {one}"),
        number => format!("{} {more}", thousands(number as u64)),
    }
}

/// A work item that waits for something as a whole, so nothing in it can change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Closed {
    /// The key of the space that it goes to.
    Moving(String),
    Archived,
}

impl Closed {
    pub(crate) fn reason(&self) -> &'static str {
        match self {
            Closed::Moving(_) => "This work item is being moved. Try again when that is done.",
            Closed::Archived => "This work item is archived, so nobody can change it",
        }
    }
}

pub(crate) fn closed(item: &WorkItem, edits: &[Edit]) -> Option<Closed> {
    let parent = || item.fields["parent"]["id"].as_str()?.parse::<u64>().ok();
    let parent = is_subtask(item).then(parent).flatten();
    let to = edits.iter().find_map(|edit| match &edit.change {
        Change::Move(to)
            if (edit.item == item.id || Some(edit.item) == parent)
                && !matches!(edit.state, EditState::Refused { .. }) =>
        {
            Some(to.space["key"].as_str().unwrap_or_default().to_string())
        }
        _ => None,
    });
    let is_archived = item.fields["softArchived"]["isArchived"] == true;
    to.map(Closed::Moving)
        .or(is_archived.then_some(Closed::Archived))
}

impl Shell {
    pub(crate) fn closed(&self, item: &WorkItem) -> Option<Closed> {
        closed(item, &self.editing.edits)
    }

    /// The sub-tasks of a work item that are here, by id and key.
    pub(super) fn subtasks_of(&self, item: &WorkItem) -> Vec<(u64, String)> {
        let store = self.copy.store.borrow();
        let keys = store
            .as_ref()
            .and_then(|it| it.subtask_keys(&item.key).ok());
        let keys = keys.unwrap_or_default().into_iter();
        // One that waits to be deleted itself isn't there for anyone.
        let id = |key: &str| Some(store.as_ref()?.work_item(key).ok()??.id);
        let mut all: Vec<_> = keys.filter_map(|key| Some((id(&key)?, key))).collect();
        all.sort_by_key(|(id, _)| *id);
        all
    }

    /// The child items that aren't sub-tasks, such as those of an epic.
    pub(super) fn children_of(&self, item: &WorkItem, cx: &App) -> Vec<u64> {
        if self.level_of(item) < 1 {
            return Vec::new();
        }
        let index = self.board_area.read(cx).index();
        index.map_or(Vec::new(), |index| index.children(item.id).to_vec())
    }

    /// Those of these that can move, go or be archived as a whole. A sub-task goes along with its
    /// parent, so it isn't in here when that is.
    pub(super) fn whole(
        &self,
        items: &[u64],
        may: fn(&May) -> bool,
        cx: &mut Context<Self>,
    ) -> Vec<WorkItem> {
        let mut all = self.allowed(items, may, cx);
        let ids: Vec<u64> = all.iter().map(|item| item.id).collect();
        all.retain(|item| {
            let parent = item.fields["parent"]["id"].as_str();
            let parent = parent.and_then(|id| id.parse().ok());
            !(is_subtask(item) && parent.is_some_and(|id| ids.contains(&id)))
        });
        let before = all.len();
        all.retain(|item| !is_new(item.id));
        if all.len() < before {
            self.say(
                "Work items that Jira doesn't have yet stay as they are".into(),
                cx,
            );
        }
        let before = all.len();
        all.retain(|item| closed(item, &self.editing.edits).is_none());
        if all.len() < before {
            self.say(
                "Work items that are moving or archived stay as they are".into(),
                cx,
            );
        }
        all
    }

    /// Archives these, with their sub-tasks. The message has the way back.
    pub(crate) fn archive(&mut self, items: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_floating(window, cx);
        let mut all = self.whole(&items, |may| may.administer, cx);
        let before = all.len();
        all.retain(|item| !is_subtask(item));
        if all.len() < before {
            self.say("A sub-task is archived with its parent".into(), cx);
        }
        let Some(first) = all.first() else { return };
        let subtasks: usize = all.iter().map(|item| self.subtasks_of(item).len()).sum();
        let mut title = match all.len() {
            1 => format!("Archived {}", first.key),
            count => format!("Archived {}", work_items(count)),
        };
        if subtasks > 0 {
            title += &format!(" with {}", count(subtasks, "sub-task", "sub-tasks"));
        }
        let ids: Vec<u64> = all.iter().map(|item| item.id).collect();
        let key = ids[0];
        if let Err(reason) = self.save_steps(steps(&ids, Change::Archive), cx) {
            return self.say_not_saved(reason, cx);
        }
        // The panel says it too, with the same button.
        if all.len() == 1 && self.panel.read(cx).item() == Some(key) {
            return;
        }
        let shell = cx.weak_entity();
        let heard = title.clone();
        let note = Notification::done(
            move |_| heard.clone(),
            move |_, _, cx| {
                let (shell, ids) = (shell.clone(), ids.clone());
                let restore =
                    Button::new("restore")
                        .small()
                        .label("Restore")
                        .on_click(cx.listener(move |note, _, window, cx| {
                            note.dismiss(window, cx);
                            let ids = ids.clone();
                            let _ = shell.update(cx, |shell, cx| shell.restore(ids, cx));
                        }));
                v_flex()
                    .id("archived")
                    .test_support()
                    .gap_2()
                    .items_start()
                    .text_sm()
                    .child(title.clone())
                    .child(h_flex().gap_2().child(restore).child(close_button(cx)))
                    .into_any_element()
            },
        )
        // No list has them any more, so this is the way back.
        .autohide(false)
        .id1::<ArchivedNote>(("archived", key));
        self.notify(note, cx);
    }

    /// Brings archived work items back.
    pub(crate) fn restore(&mut self, mut items: Vec<u64>, cx: &mut Context<Self>) {
        // The message about them can be older than that, and than the plan that is open.
        self.outside_plan(cx, |shell, cx| {
            let is_archived = |item: WorkItem| shell.closed(&item) == Some(Closed::Archived);
            items.retain(|id| shell.item(*id).is_some_and(is_archived));
            if let Err(reason) = shell.save_steps(steps(&items, Change::Restore), cx) {
                shell.say_not_saved(reason, cx);
            }
        });
    }

    /// Asks before these are deleted, because nobody can undo that.
    pub(crate) fn delete(&mut self, items: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.whole(&items, |may| may.delete, cx);
        if all.is_empty() {
            return;
        }
        // The menu it was chosen in would take the keyboard back from the dialog.
        self.close_floating(window, cx);
        let title = match all.as_slice() {
            [one] => format!("Delete {}?", one.key),
            all => format!("Delete {}?", work_items(all.len())),
        };
        let shell = cx.weak_entity();
        let named = self.named(&all);
        let can_archive = all
            .iter()
            .all(|item| !is_subtask(item) && self.may_with(item).administer);
        let children = all.iter().map(|item| self.children_of(item, cx).len());
        let children = children.sum();
        let view = cx.new(|cx| {
            let word = cx.new(|cx| InputState::new(window, cx));
            let typing =
                cx.subscribe_in(&word, window, |this: &mut DeleteDialog, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.problem = None;
                        cx.notify();
                    }
                });
            DeleteDialog {
                shell,
                summary: match all.as_slice() {
                    [one] => one.fields["summary"].as_str().map(String::from),
                    _ => None,
                },
                waiting: self.waiting_on(&named),
                named,
                children,
                can_archive,
                shows_all: false,
                scroll: ScrollHandle::new(),
                word,
                problem: None,
                _typing: typing,
            }
        });
        // Only the word is lost.
        let is_changed = |_: &DeleteDialog, _: &App| false;
        show_dialog(title, "", &view, is_changed, DeleteDialog::send, window, cx);
        let field = view.read(cx).word.focus_handle(cx);
        window.defer(cx, move |window, cx| field.focus(window, cx));
    }

    fn named(&self, all: &[WorkItem]) -> Vec<Named> {
        let named = |item: &WorkItem| Named {
            id: item.id,
            key: item.key.clone(),
            subtasks: self.subtasks_of(item),
        };
        all.iter().map(named).collect()
    }

    /// The changes that go with these and that Jira doesn't have yet.
    fn waiting_on(&self, named: &[Named]) -> Vec<i64> {
        let is_theirs = |edit: &&Edit| {
            let mut all = named.iter();
            all.any(|it| it.id == edit.item || it.subtasks.iter().any(|(id, _)| *id == edit.item))
        };
        let edits = self.editing.edits.iter().filter(is_theirs);
        edits.map(|edit| edit.id).collect()
    }

    /// Deletes exactly what the question named, and goes on with the next card.
    fn delete_named(
        &mut self,
        named: &[Named],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let step = |it: &Named| Step {
            item: it.id,
            change: Change::Delete {
                subtasks: it.subtasks.clone(),
            },
            after: Vec::new(),
        };
        let gone = |id: u64| {
            let mut all = named.iter();
            all.any(|it| it.id == id || it.subtasks.iter().any(|(sub, _)| *sub == id))
        };
        let area = self.board_area.read(cx);
        let was_selected = area.current().is_some_and(gone);
        let in_panel = self.panel.read(cx).item().is_some_and(gone);
        self.save_steps(named.iter().map(step).collect(), cx)?;
        self.forget_item_tabs(gone);
        let next = self.board_area.read(cx).current();
        let goes_on = was_selected && in_panel && !self.screens.is_item();
        match next.filter(|_| goes_on) {
            Some(next) => self.open_item(next, window, cx),
            None if in_panel => self.close_panel(window, cx),
            None => {}
        }
        // Nor the one that was in front until now.
        self.forget_item_tabs(gone);
        Ok(())
    }
}

fn steps(items: &[u64], change: Change) -> Vec<Step> {
    let step = |item: &u64| Step {
        item: *item,
        change: change.clone(),
        after: Vec::new(),
    };
    items.iter().map(step).collect()
}

/// One that the question is about, with what goes along.
struct Named {
    id: u64,
    key: String,
    subtasks: Vec<(u64, String)>,
}

struct DeleteDialog {
    shell: WeakEntity<Shell>,
    named: Vec<Named>,
    /// Of the only one.
    summary: Option<String>,
    waiting: Vec<i64>,
    /// Child items that stay.
    children: usize,
    can_archive: bool,
    shows_all: bool,
    scroll: ScrollHandle,
    word: Entity<InputState>,
    problem: Option<SharedString>,
    _typing: Subscription,
}

impl DeleteDialog {
    fn is_sure(&self, cx: &App) -> bool {
        self.word.read(cx).value().trim().eq_ignore_ascii_case(WORD)
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_sure(cx) {
            self.problem = Some(format!("Type {WORD} first").into());
            return cx.notify();
        }
        let saved = self.shell.update(cx, |shell, cx| {
            // Someone can have added a sub-task while this was open.
            let ids: Vec<u64> = self.named.iter().map(|it| it.id).collect();
            let now = shell.named(&shell.items(&ids, cx));
            let is_named = |it: &Named, id: u64| {
                let named = self.named.iter().find(|named| named.id == it.id);
                named.is_some_and(|named| named.subtasks.iter().any(|(sub, _)| *sub == id))
            };
            let all = now
                .iter()
                .flat_map(|it| it.subtasks.iter().map(move |sub| (it, sub)));
            let added = all.filter(|(it, (id, _))| !is_named(it, *id));
            let added: Vec<String> = added.map(|(_, (_, key))| shown_key(key).into()).collect();
            if !added.is_empty() {
                self.waiting = shell.waiting_on(&now);
                self.named = now;
                return Err(match added.as_slice() {
                    [one] => format!("{one} was added just now, and goes too. Delete it as well?"),
                    all => format!(
                        "{} were added just now, and go too. Delete them as well?",
                        all.join(", ")
                    ),
                });
            }
            let waiting = shell.waiting_on(&now);
            let before = std::mem::replace(&mut self.waiting, waiting);
            if self.waiting.iter().any(|id| !before.contains(id)) {
                return Err(
                    "Something changed just now, and that gets lost too. Delete it?".into(),
                );
            }
            shell.delete_named(&now, window, cx)
        });
        match saved {
            Ok(Ok(())) => {
                window.close_dialog(cx);
                let area = self
                    .shell
                    .read_with(cx, |shell, cx| shell.board_area.read(cx).focus.clone());
                if let Ok(area) = area {
                    window.defer(cx, move |window, cx| area.focus(window, cx));
                }
            }
            Ok(Err(reason)) => {
                self.problem = Some(reason.into());
                // Agreed to something else than there is now.
                self.word
                    .update(cx, |word, cx| word.set_value("", window, cx));
                self.word.focus_handle(cx).focus(window, cx);
                cx.notify();
            }
            // The main window is closed.
            Err(_) => {}
        }
    }

    /// What goes, one line each.
    fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        let some = |keys: Vec<&str>| {
            let most = if self.shows_all { usize::MAX } else { FEW };
            let few: Vec<_> = keys.iter().take(most).map(|key| shown_key(key)).collect();
            let few = few.join(", ");
            match keys.len().saturating_sub(most) {
                0 => few,
                left => format!("{few} and {} more", thousands(left as u64)),
            }
        };
        if self.named.len() > 1 {
            lines.push(some(self.named.iter().map(|it| &*it.key).collect()));
        }
        let subtasks: Vec<&str> = self.subtasks().collect();
        if !subtasks.is_empty() {
            let number = count(subtasks.len(), "sub-task goes too", "sub-tasks go too");
            lines.push(format!("{number}: {}", some(subtasks)));
        }
        if !self.waiting.is_empty() {
            let (one, more) = (
                "change that Jira doesn't have yet is lost",
                "changes that Jira doesn't have yet are lost",
            );
            lines.push(count(self.waiting.len(), one, more));
        }
        if self.children > 0 {
            let (one, more) = (
                "child item stays, without this parent",
                "child items stay, without this parent",
            );
            lines.push(count(self.children, one, more));
        }
        lines
    }

    fn subtasks(&self) -> impl Iterator<Item = &str> {
        let all = self.named.iter().flat_map(|it| &it.subtasks);
        all.map(|(_, key)| &**key)
    }

    fn has_more(&self) -> bool {
        !self.shows_all && (self.named.len() > FEW || self.subtasks().count() > FEW)
    }
}

/// A line of a dialog that a screen reader reads as one.
pub(super) fn said(id: impl Into<SharedString>, text: String) -> AnyElement {
    div()
        .id(id.into())
        .role(Role::Note)
        .aria_label(text.clone())
        .test_support()
        .text_sm()
        .child(text)
        .into_any_element()
}

impl Render for DeleteDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let lines = self.lines().into_iter().enumerate();
        let lines: Vec<_> = lines
            .map(|(at, text)| said(format!("goes-{at}"), text))
            .collect();
        let all = self.has_more().then(|| {
            Button::new("show-all-keys")
                .link()
                .small()
                .label("Show all")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.shows_all = true;
                    // This button is gone.
                    this.word.focus_handle(cx).focus(window, cx);
                    cx.notify();
                }))
        });
        let what = v_flex()
            .id("what-goes")
            .max_h(window.viewport_size().height * 0.4)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .gap_2()
            .items_start()
            .children(self.summary.clone().map(|text| {
                let line = clamped("about", text, 2).text_sm();
                line.text_color(muted)
            }))
            .child(said("no-way-back", "This can't be undone.".into()))
            .children(lines)
            .children(all);
        let what = div()
            .relative()
            .child(what)
            .vertical_scrollbar(&self.scroll);
        let hint = format!("Type \"{WORD}\" to confirm");
        let word = v_flex()
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(hint.clone()),
            )
            .child(Input::new(&self.word).id("confirm-word").aria_label(hint))
            .children(self.problem.clone().map(|text| {
                let line = problem(text.clone(), cx).id("problem");
                line.role(Role::Alert).aria_label(text).test_support()
            }));
        let instead = self.can_archive.then(|| {
            Button::new("archive-instead")
                .ghost()
                .label("Archive instead")
                .on_click(cx.listener(|this, _, window, cx| {
                    let ids: Vec<u64> = this.named.iter().map(|it| it.id).collect();
                    let shell = this.shell.clone();
                    window.close_dialog(cx);
                    window.defer(cx, move |window, cx| {
                        let _ = shell.update(cx, |shell, cx| shell.archive(ids, window, cx));
                    });
                }))
        });
        let delete = Button::new("delete-items")
            .danger()
            .label("Delete")
            .disabled(!self.is_sure(cx))
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let cancel = Button::new("cancel")
            .label("Cancel")
            .on_click(|_, window, cx| window.close_dialog(cx));
        // The keyboard is in the field, and these keys do nothing there.
        let page = cx.listener(|this, event: &KeyDownEvent, _, cx| {
            let page = this.scroll.bounds().size.height * 0.8;
            let down = match &*event.keystroke.key {
                "pagedown" => page,
                "pageup" => -page,
                _ => return,
            };
            let mut offset = this.scroll.offset();
            let end = this.scroll.max_offset().y;
            offset.y = (offset.y - down).clamp(-end, Pixels::ZERO);
            this.scroll.set_offset(offset);
            cx.stop_propagation();
            cx.notify();
        });
        let content = v_flex().gap_4().on_key_down(page).child(what).child(word);
        content.child(
            h_flex()
                .gap_2()
                .children(instead)
                .child(div().flex_1())
                .child(cancel)
                .child(delete),
        )
    }
}
