//! What happens after a card is dropped, and when that finishes the last sub-task of its parent.

use std::time::Duration;

use gpui_kit::{
    AsyncApp, Context, WeakEntity, Window,
    component::{
        WindowExt,
        dialog::{DialogButtonProps, DialogEntrance},
        notification::Notification,
    },
    prelude::*,
};
use jirst_core::{
    api::ApiError,
    edits::{Change, Place, StatusRef, Transition},
};

use super::{
    ask,
    status::{UNKNOWN_OFFLINE, status_of},
    why,
};
use crate::{board::card::shown_key, shell::Shell, theme::ActiveRoles};

fn is_done(status: &StatusRef) -> bool {
    status.json["statusCategory"]["key"] == "done"
}

/// The status, when this change finishes a work item that wasn't finished.
pub(super) fn closes(change: &Change) -> Option<StatusRef> {
    match change {
        Change::Status { from, to, .. } if is_done(to) && !is_done(from) => Some(to.clone()),
        _ => None,
    }
}

/// The move to the same status, or else to another one that is done.
fn way_to(all: Vec<Transition>, to: &StatusRef) -> Option<Transition> {
    let ends = all.into_iter().filter(|it| !it.looped && is_done(&it.to));
    ends.min_by_key(|it| (it.to.id != to.id, it.has_form))
}

/// Waits until no card is in the hand, or only one of these.
pub(super) async fn let_go(shell: &WeakEntity<Shell>, except: &[u64], cx: &mut AsyncApp) {
    let is_other = |shell: &mut Shell, cx: &mut Context<Shell>| {
        let area = shell.board_area.read(cx);
        area.in_hand().is_some() && !except.iter().any(|item| area.is_held(*item))
    };
    while let Ok(true) = shell.update(cx, is_other) {
        let timer = cx.background_executor().timer(Duration::from_millis(100));
        timer.await;
    }
}

impl Shell {
    pub(crate) fn say(&self, text: String, cx: &mut Context<Self>) {
        #[cfg(test)]
        self.editing.said.borrow_mut().push(text.clone());
        self.notify(Notification::info(text), cx);
    }

    #[cfg(test)]
    pub(crate) fn last_said(&self) -> String {
        self.editing
            .said
            .borrow()
            .last()
            .cloned()
            .unwrap_or_default()
    }

    /// Tells the board where a work item can go. Asks Jira when that isn't known.
    pub(crate) fn ask_moves(&mut self, item: u64, cx: &mut Context<Self>) {
        if let Some(known) = self.known_moves(item) {
            let known = self.with_way_back(item, known);
            let area = self.board_area.clone();
            return area.update(cx, |area, cx| area.know_moves(vec![(item, Ok(known))], cx));
        }
        let asking = self.ask_transitions(item, cx);
        cx.spawn(async move |this, cx| {
            let answer = asking.await;
            // The answer can open a form.
            let_go(&this, &[item], cx).await;
            let answer = answer.map_err(|error| match error {
                ApiError::Offline => UNKNOWN_OFFLINE.into(),
                error => why(&error),
            });
            let _ = this.update(cx, |shell, cx| {
                // Its status can have changed since the question.
                let answer = shell.outside_plan(cx, |shell, _| {
                    answer.map(|all| shell.with_way_back(item, all))
                });
                let area = shell.board_area.clone();
                area.update(cx, |area, cx| area.know_moves(vec![(item, answer)], cx));
            });
        })
        .detach();
    }

    /// With a move that takes an edit back, when the work item shows another status than Jira has.
    /// It has no id.
    pub(super) fn with_way_back(&self, item: u64, mut all: Vec<Transition>) -> Vec<Transition> {
        let shown = self.item(item).as_ref().and_then(status_of);
        if let Some((to, shown)) = self.status_in_jira(item).zip(shown)
            && to.id != shown.id
        {
            let back = Transition {
                id: String::new(),
                name: to.name.clone(),
                to,
                has_form: false,
                looped: false,
            };
            all.insert(0, back);
        }
        all
    }

    /// Does what a drop on the board means.
    pub(crate) fn drop_item(
        &mut self,
        item: u64,
        transition: Option<Transition>,
        place: Option<Place>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(transition) = transition else {
            return self.place(item, place, cx);
        };
        // A new one has moves without an id too.
        let is_back = || {
            self.status_in_jira(item)
                .is_none_or(|it| it.id == transition.to.id)
        };
        if transition.id.is_empty() && is_back() {
            if let Some(was) = self.item(item).as_ref().and_then(status_of) {
                self.take_back_move(item, &was, transition.to, cx);
            }
            return self.place(item, place, cx);
        }
        let has_form = transition.has_form;
        self.move_to(item, transition, place, window, cx);
        if !has_form {
            // When it couldn't be saved.
            let area = self.board_area.clone();
            area.update(cx, |area, cx| area.put_back(item, cx));
        }
    }

    /// Asks whether the parent is done too, when all its sub-tasks are and it can go there.
    pub(super) fn offer_parent(&mut self, item: u64, to: StatusRef, cx: &mut Context<Self>) {
        let questions = self.editing.questions.clone();
        cx.spawn(async move |this, cx| {
            // During a drag the board doesn't show this change yet.
            let_go(&this, &[], cx).await;
            // Someone can have opened a plan by now.
            let found = this.update(cx, |shell, cx| {
                shell.outside_plan(cx, |shell, cx| {
                    let parent = shell.board_area.read(cx).parent_to_finish(item)?;
                    Some((parent, shell.known_moves(parent)))
                })
            });
            let Ok(Some((parent, known))) = found else {
                return;
            };
            let all = match known {
                Some(all) => all,
                None => {
                    let asking =
                        cx.update(|cx| ask(questions, move |jira| jira.transitions(parent), cx));
                    // Without an answer there is nothing to offer.
                    let Ok(all) = asking.await else { return };
                    all
                }
            };
            let Some(way) = way_to(all, &to) else { return };
            let_go(&this, &[], cx).await;
            let _ = this.update(cx, |shell, cx| {
                shell.outside_plan(cx, |shell, cx| {
                    // It can have changed again by now.
                    if shell.board_area.read(cx).parent_to_finish(item) == Some(parent) {
                        shell.ask_parent(parent, way, cx);
                    }
                });
            });
        })
        .detach();
    }

    fn ask_parent(&mut self, parent: u64, way: Transition, cx: &mut Context<Self>) {
        let Some(key) = self.item(parent).map(|item| item.key) else {
            return;
        };
        let shell = cx.weak_entity();
        let ask = move |window: &mut Window, cx: &mut gpui_kit::App| {
            window.open_alert_dialog(cx, move |dialog, _, cx| {
                let (shell, way) = (shell.clone(), way.clone());
                let name = way.to.name.clone();
                dialog
                    .bg(cx.roles().menu)
                    .entrance(DialogEntrance::None)
                    .title(format!("All sub-tasks of {} are done", shown_key(&key)))
                    .description(format!("Move it to {name} too?"))
                    .button_props(
                        DialogButtonProps::default()
                            .ok_text(format!("Move to {name}"))
                            .cancel_text("Leave it"),
                    )
                    .show_cancel(true)
                    .on_ok(move |_, window, cx| {
                        let (shell, way) = (shell.clone(), way.clone());
                        // After this dialog is closed, because the move can open a form.
                        window.defer(cx, move |window, cx| {
                            let _ = shell.update(cx, |shell, cx| {
                                shell.outside_plan(cx, |shell, cx| {
                                    shell.move_to(parent, way, None, window, cx);
                                });
                            });
                        });
                        true
                    })
            });
        };
        self.in_window(ask, cx);
    }
}
