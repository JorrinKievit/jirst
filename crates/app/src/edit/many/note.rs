//! One comment for several work items, and the one that goes with a flag.

use std::rc::Rc;

use gpui_kit::{
    App, Context, Entity, Focusable, IntoElement, Render, SharedString, Subscription, WeakEntity,
    Window,
    base::actions::Cancel,
    component::{WindowExt, button::Button, v_flex},
    div,
    prelude::*,
};
use jirst_core::edits::{Change, Step};
use serde_json::{Value, json};

use super::{
    super::comment::{About, CommentEditor, CommentEvent, Purpose},
    buttons, show_dialog, work_items,
};
use crate::{shell::Shell, theme::ActiveRoles, ui::problem};

const WHO_READS: &str = "Jirst doesn't know yet if a customer would read this";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Goal {
    Comment,
    Flag(bool),
}

impl Goal {
    fn name(self) -> &'static str {
        match self {
            Goal::Comment => "Comment",
            Goal::Flag(true) => "Add flag",
            Goal::Flag(false) => "Remove flag",
        }
    }
}

/// A comment that says what happened to the flag, as Jira writes it, and then what someone wrote.
pub(super) fn with_flag(on: bool, note: &Value) -> Value {
    let words = if on { " Flag added" } else { " Flag removed" };
    let first = json!({"type": "paragraph", "content": [
        {"type": "emoji", "attrs":
            {"shortName": ":triangular_flag_on_post:", "id": "1f6a9", "text": "🚩"}},
        {"type": "text", "text": words},
    ]});
    let rest = note["content"].as_array().into_iter().flatten().cloned();
    let content: Vec<Value> = std::iter::once(first).chain(rest).collect();
    json!({"type": "doc", "version": 1, "content": content})
}

pub(super) struct NoteDialog {
    shell: WeakEntity<Shell>,
    goal: Goal,
    items: Vec<u64>,
    /// How many get no comment, because Jirst doesn't know who would read it.
    left_out: usize,
    /// How many get an internal note, because a customer would read a comment.
    notes: usize,
    comment: Entity<CommentEditor>,
    problem: Option<SharedString>,
    _typing: Subscription,
}

impl Shell {
    /// Asks for one comment for all of these.
    pub(crate) fn comment_on(
        &mut self,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_note(Goal::Comment, items, window, cx);
    }

    /// Asks for the comment that can go with a flag.
    pub(crate) fn ask_flag(
        &mut self,
        items: Vec<u64>,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let area = self.board_area.read(cx);
        let items = items.into_iter().filter(|id| area.is_flagged(*id) != on);
        self.open_note(Goal::Flag(on), items.collect(), window, cx);
    }

    fn open_note(
        &mut self,
        goal: Goal,
        items: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let may = match goal {
            Goal::Comment => |may: &jirst_core::forms::May| may.comment,
            Goal::Flag(_) => |may: &jirst_core::forms::May| may.edit,
        };
        let items = self.allowed(&items, may, cx);
        let requests = items.iter().map(|item| self.is_request(item));
        let requests: Vec<Option<bool>> = requests.collect();
        let count = |what| requests.iter().filter(|it| **it == what).count();
        let (left_out, notes) = (count(None), count(Some(true)));
        let mut both = items.iter().zip(&requests);
        let first = both.find(|(_, it)| it.is_some()).map(|(item, _)| item.id);
        let all: Vec<u64> = items.iter().map(|item| item.id).collect();
        let Some(first) = first else {
            match goal {
                _ if all.is_empty() => {}
                Goal::Comment => self.say(WHO_READS.into(), cx),
                Goal::Flag(on) => {
                    if let Err(reason) = self.flag(all, on, None, cx) {
                        self.say_not_saved(reason, cx);
                    }
                }
            }
            return;
        };
        // The menu it was chosen in would take the keyboard back from the dialog.
        self.close_floating(window, cx);
        let shell = cx.weak_entity();
        let about = About {
            shell: shell.clone(),
            copy: self.copy.clone(),
            board_area: self.board_area.clone(),
            questions: self.editing.questions.clone(),
            item: first,
            pictures: Rc::default(),
        };
        let items = all;
        let title = match (goal, items.len()) {
            (Goal::Comment, count) => format!("Comment on {}", work_items(count - left_out)),
            (goal, 1) => goal.name().into(),
            (Goal::Flag(true), count) => format!("Add a flag to {}", work_items(count)),
            (Goal::Flag(false), count) => format!("Remove the flag of {}", work_items(count)),
        };
        let view = cx.new(|cx| {
            let comment = {
                // Who reads it differs per work item, and the line below says so.
                let purpose = Purpose::Move { body: None };
                cx.new(|cx| CommentEditor::new(about, Some(false), purpose, window, cx))
            };
            let typing = cx.subscribe_in(
                &comment,
                window,
                |this: &mut NoteDialog, _, event, window, cx| match event {
                    CommentEvent::Send => this.send(window, cx),
                    CommentEvent::Changed => {
                        if this.problem.take().is_some() {
                            cx.notify();
                        }
                    }
                    // The dialog asks first when something is filled in.
                    CommentEvent::Left => window.dispatch_action(Box::new(Cancel), cx),
                    CommentEvent::Opened | CommentEvent::Saved => {}
                },
            );
            NoteDialog {
                shell,
                goal,
                items,
                left_out,
                notes,
                comment,
                problem: None,
                _typing: typing,
            }
        });
        let is_changed = |view: &NoteDialog, cx: &App| view.comment.read(cx).is_changed(cx);
        let lose = "Discard this comment?";
        show_dialog(title, lose, &view, is_changed, NoteDialog::send, window, cx);
        let field = view.read(cx).comment.focus_handle(cx);
        window.defer(cx, move |window, cx| field.focus(window, cx));
    }

    fn add_comments(
        &mut self,
        items: &[u64],
        body: &Value,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let comment = Change::AddComment {
            body: body.clone(),
            to_customer: false,
            reply_to: None,
        };
        let steps = self.items(items, cx).into_iter().filter_map(|item| {
            Some(Step {
                item: item.id,
                change: self.comment_for(&item, &comment)?,
                after: Vec::new(),
            })
        });
        let steps: Vec<Step> = steps.collect();
        if steps.is_empty() {
            return Err("These work items are gone, or you can't see them any more".into());
        }
        self.save_steps(steps, cx)
    }
}

impl NoteDialog {
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body = self.comment.read(cx).body(cx);
        let saved = self.shell.update(cx, |shell, cx| match (self.goal, body) {
            (Goal::Comment, None) => Err("Write something first".into()),
            (Goal::Comment, Some(body)) => shell.add_comments(&self.items, &body, cx),
            (Goal::Flag(on), note) => shell.flag(self.items.clone(), on, note, cx),
        });
        match saved {
            Ok(Ok(())) => window.close_dialog(cx),
            Ok(Err(reason)) => {
                self.problem = Some(reason.into());
                cx.notify();
            }
            // The main window is closed.
            Err(_) => {}
        }
    }
}

impl Render for NoteDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let left_out = match (self.left_out, self.goal) {
            (0, _) => None,
            (1, Goal::Comment) => Some(format!("1 work item is left out: {WHO_READS}")),
            (count, Goal::Comment) => {
                Some(format!("{} are left out: {WHO_READS}", work_items(count)))
            }
            (1, _) => Some(format!("1 work item gets no comment: {WHO_READS}")),
            (count, _) => Some(format!("{} get no comment: {WHO_READS}", work_items(count))),
        };
        let notes = match self.notes {
            0 => None,
            1 => Some("1 request gets this as an internal note, without formatting".to_string()),
            count => Some(format!(
                "{count} requests get this as an internal note, without formatting"
            )),
        };
        let lines = notes.into_iter().chain(left_out);
        let lines: Vec<_> = lines.map(|text| super::super::note(text, cx)).collect();
        let hint = matches!(self.goal, Goal::Flag(_)).then(|| {
            let hint = div().text_sm().text_color(muted);
            hint.child("Everyone sees the flag. Say why, if that helps.")
        });
        let send = Button::new("send-note").label(self.goal.name());
        let send = send.on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .gap_4()
            .children(hint)
            .child(self.comment.clone())
            .children(lines)
            .children(self.problem.clone().map(|text| problem(text, cx)))
            .child(buttons(send))
    }
}
