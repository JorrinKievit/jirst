//! One comment for several work items, and the one that goes with a flag.

use std::rc::Rc;

use gpui_kit::{
    App, Context, Entity, Focusable, IntoElement, Render, SharedString, Subscription, WeakEntity,
    Window,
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
    /// How many get no comment, because a customer would see it.
    left_out: usize,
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
        let is_open = |item: &&jirst_core::model::WorkItem| !self.is_service_space(&item.space_key);
        let open = items.iter().filter(is_open);
        let open: Vec<u64> = open.map(|item| item.id).collect();
        let left_out = items.len() - open.len();
        let all: Vec<u64> = items.iter().map(|item| item.id).collect();
        let Some(first) = open.first().copied() else {
            match goal {
                _ if all.is_empty() => {}
                Goal::Comment => self.say(
                    "Jirst can't comment in a service space yet, because the customer would see it"
                        .into(),
                    cx,
                ),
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
        let items = match goal {
            Goal::Comment => open,
            Goal::Flag(_) => all,
        };
        let title = match (goal, items.len()) {
            (Goal::Comment, count) => format!("Comment on {}", work_items(count)),
            (goal, 1) => goal.name().into(),
            (Goal::Flag(true), count) => format!("Add a flag to {}", work_items(count)),
            (Goal::Flag(false), count) => format!("Remove the flag of {}", work_items(count)),
        };
        let view = cx.new(|cx| {
            let comment =
                cx.new(|cx| CommentEditor::new(about, Purpose::Move { body: None }, window, cx));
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
                    CommentEvent::Opened | CommentEvent::Saved | CommentEvent::Left => {}
                },
            );
            NoteDialog {
                shell,
                goal,
                items,
                left_out,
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
        let steps = self.items(items, cx).into_iter().map(|item| Step {
            item: item.id,
            change: Change::AddComment { body: body.clone() },
            after: Vec::new(),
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
        let left_out = (self.left_out > 0).then(|| {
            let (what, is) = match self.left_out {
                1 => ("1 work item in a service space".to_string(), "gets"),
                count => (format!("{} in a service space", work_items(count)), "get"),
            };
            let text = match self.goal {
                Goal::Comment => match self.left_out {
                    1 => format!("{what} is left out, because the customer would see this"),
                    _ => format!("{what} are left out, because customers would see this"),
                },
                Goal::Flag(_) => {
                    format!("{what} {is} no comment, because the customer would see it")
                }
            };
            super::super::note(text, cx)
        });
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
            .children(left_out)
            .children(self.problem.clone().map(|text| problem(text, cx)))
            .child(buttons(send))
    }
}
