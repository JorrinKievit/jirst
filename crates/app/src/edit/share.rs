//! Sharing a work item: its link, or an email that Jira sends.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, IntoElement, Render, Role, SharedString,
    Subscription, WeakEntity, Window,
    assets::IconName,
    base::{TestSupportExt, actions::Cancel},
    component::{
        WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        form, h_flex,
        input::{Textarea, TextareaState},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::{FieldKind, FormField},
    edits::{Change, Edit, EditState, Person},
};
use serde_json::Value;

use super::comment::{DISCARD, confirm};
use crate::{
    board::card::{browse_url, shown_key},
    create::Send,
    fields::{FieldEditor, FieldEvent, FieldPlace},
    shell::Shell,
    theme::ActiveRoles,
    ui::{name, problem},
};

const NOBODY: &str = "Choose who gets it";

pub(super) struct ShareForm {
    shell: WeakEntity<Shell>,
    item: u64,
    link: SharedString,
    to: Entity<FieldEditor>,
    note: Entity<TextareaState>,
    problem: Option<SharedString>,
    _listening: Subscription,
}

impl ShareForm {
    fn new(
        (shell, item): (WeakEntity<Shell>, u64),
        link: SharedString,
        place: FieldPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ShareForm {
        let field = FormField {
            id: "share-with".into(),
            name: "People".into(),
            // What is wrong with an empty one is said in `send`.
            required: false,
            kind: FieldKind::People,
            default: None,
            operations: Vec::new(),
        };
        let to = cx.new(|cx| FieldEditor::new(&field, &Value::Null, place, window, cx));
        ShareForm {
            shell,
            item,
            link,
            note: cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8)),
            problem: None,
            _listening: cx.subscribe(&to, |this, _, event, cx| {
                if matches!(event, FieldEvent::Changed) {
                    this.problem = None;
                    cx.notify();
                }
            }),
            to,
        }
    }

    fn is_changed(&self, cx: &App) -> bool {
        self.to.read(cx).is_changed(cx) || !self.note.read(cx).value().trim().is_empty()
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.to.read(cx).value(cx).unwrap_or_default();
        let to = to.as_array().into_iter().flatten().filter_map(Person::of);
        let to: Vec<Person> = to.collect();
        if to.is_empty() {
            self.to.update(cx, |it, cx| it.refuse(NOBODY, cx));
            return self.to.focus_handle(cx).focus(window, cx);
        }
        let note = self.note.read(cx).value().trim().to_string();
        let (item, change) = (self.item, Change::Share { to, note });
        let saved = self
            .shell
            .update(cx, |shell, cx| shell.save_edit(item, change, None, cx));
        match saved {
            Ok(Ok(())) => window.close_dialog(cx),
            Ok(Err(reason)) => {
                self.problem = Some(format!("This isn't sent. {reason}").into());
                cx.notify();
            }
            // The main window is closed.
            Err(_) => {}
        }
    }

    fn link(&self, cx: &mut Context<Self>) -> AnyElement {
        let copy = Button::new("copy-shared-link")
            .icon(IconName::Copy)
            .label("Copy link")
            .on_click(cx.listener(|this, _, _, cx| {
                let item = this.item;
                let _ = this
                    .shell
                    .update(cx, |shell, cx| shell.copy_item_link(item, cx));
            }));
        let link = name("link", self.link.clone());
        let link = div()
            .flex_1()
            .min_w_0()
            .text_sm()
            .text_color(cx.roles().text_muted)
            .child(link);
        let line = h_flex().gap_3().child(link).child(copy);
        line.into_any_element()
    }
}

impl Render for ShareForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let who = "Only people who use this site can get this";
        let who = div()
            .id("who-can-get-it")
            .role(Role::Note)
            .aria_label(who)
            .test_support()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(who);
        let note = Textarea::new(&self.note).aria_label("Message");
        let fields = form::v_form()
            .child(
                form::field()
                    .label("People")
                    .required(true)
                    .child(v_flex().gap_1().child(self.to.clone()).child(who)),
            )
            .child(form::field().label("Message").child(note));
        let problem = self.problem.clone().map(|text| {
            let line = div().id("not-saved").role(Role::Alert);
            line.aria_label(text.clone())
                .child(problem(text, cx))
                .test_support()
        });
        let cancel = Button::new("cancel")
            .label("Cancel")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
        let send = Button::new("send-share")
            .primary()
            .label("Send email")
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .key_context("ShareForm")
            .on_action(cx.listener(|this, _: &Send, window, cx| this.send(window, cx)))
            .gap_4()
            .child(self.link(cx))
            .child(fields)
            .children(problem)
            .child(h_flex().justify_end().gap_2().child(cancel).child(send))
    }
}

impl Shell {
    pub(crate) fn share(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let item = self.id_now(item);
        let Some(now) = self.item(item) else { return };
        let Some(mut place) = self.field_place(&now, cx) else {
            return;
        };
        if let Some(help) = Rc::get_mut(&mut place.help) {
            help.is_for_others = true;
        }
        let link = browse_url(&self.session().credentials.site, &now.key);
        let title = SharedString::from(format!("Share {}", shown_key(&now.key)));
        let shell = cx.weak_entity();
        let form = cx.new(|cx| ShareForm::new((shell, item), link, place, window, cx));
        let first = form.read(cx).to.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (sending, closing) = (form.clone(), form.clone());
            dialog
                .bg(cx.roles().menu)
                .title(title.clone())
                .w(px(480.))
                // A click next to it would throw away what someone typed.
                .overlay_closable(false)
                .entrance(DialogEntrance::None)
                .on_cancel(move |_, window, cx| {
                    let is_changed = closing.read(cx).is_changed(cx);
                    if is_changed {
                        let close = |window: &mut Window, cx: &mut App| window.close_dialog(cx);
                        confirm("Discard what you filled in?", DISCARD, close, window, cx);
                    }
                    !is_changed
                })
                .on_ok(move |_, window, cx| {
                    sending.update(cx, |form, cx| form.send(window, cx));
                    // It closes itself when it is saved.
                    false
                })
                .child(form.clone())
        });
        window.defer(cx, move |window, cx| {
            first.focus_handle(cx).focus(window, cx);
        });
    }

    /// Says which emails Jira has now. Until then nobody got one. `old` is what the edits were.
    pub(super) fn say_shared(&self, old: &[Edit], cx: &mut Context<Self>) {
        for edit in old.iter().filter(|it| it.state != EditState::Sent) {
            let Change::Share { to, .. } = &edit.change else {
                continue;
            };
            let has_arrived = match self.editing.edits.iter().find(|it| it.id == edit.id) {
                Some(now) => now.state == EditState::Sent,
                // An edit also goes with its work item, or because someone took it back.
                None => {
                    self.editing.taken_back != Some(edit.id)
                        && self.item_in_jira(edit.item).is_some()
                }
            };
            if has_arrived {
                let who = match &to[..] {
                    [one] => one.name.clone(),
                    all => format!("{} people", all.len()),
                };
                self.say(format!("Sent to {who}"), cx);
            }
        }
    }
}
