//! A dialog that changes something in Jira that isn't a work item, such as a sprint or a filter.
//! It waits for the answer, and what someone filled in stays there when it isn't a yes.
//!
//! Whoever opens one keeps the inputs. They draw them in `content`, and send the change from
//! `press`, which runs for the button and for Enter:
//!
//! ```ignore
//! let dialog = cx.new(|cx| {
//!     WaitingDialog::new(shell, "Create version", "Create", content, press)
//!         .field("name", name.focus_handle(cx))
//!         .changed_when(|cx| /* someone typed something */)
//!         .fill(|theirs, window, cx| /* for an edit: puts `theirs["name"]` in the input */)
//! });
//! WaitingDialog::open(&dialog, window, cx);
//! ```

#[cfg(test)]
mod tests;

use std::{rc::Rc, sync::Arc, time::Duration};

use chrono::{DateTime, Local, NaiveDate, Utc};
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, IntoElement, Pixels, Render, Role, SharedString,
    Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        dialog::{DialogButtonProps, DialogEntrance, DialogId},
        h_flex,
        live_region::LiveRegion,
        notification::Notification,
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::Questions,
    edits::Person,
    site_changes::{ChangeError, FilterForm, Share, SiteChange},
};
use serde_json::Value;

use crate::{
    create::Send,
    shell::Shell,
    theme::ActiveRoles,
    ui::{clamped, problem, section},
};

type Content = Rc<dyn Fn(&WaitingDialog, &Window, &mut Context<WaitingDialog>) -> AnyElement>;
type Press = Rc<dyn Fn(&mut WaitingDialog, &mut Window, &mut Context<WaitingDialog>)>;
type IsChanged = Rc<dyn Fn(&App) -> bool>;
type Fill = Rc<dyn Fn(&Value, &mut Window, &mut App)>;
type Waits = Rc<dyn Fn(&App) -> usize>;
type ShareName = Rc<dyn Fn(&Share) -> SharedString>;
type Had = Rc<dyn Fn(&mut App)>;
type IsOff = Rc<dyn Fn(&App) -> Option<&'static str>>;
type Check = Rc<dyn Fn(&SiteChange) -> Option<(&'static [&'static str], SharedString)>>;
type Done = Box<dyn FnOnce(&mut Shell, Option<String>, &mut Window, &mut Context<Shell>)>;

/// How often to count the edits that a change waits for.
const LOOK_EVERY: Duration = Duration::from_millis(300);

/// Marks the message about a change that failed after its dialog was closed.
struct FailedNote;

/// Marks the message about a dialog that made way for a work item.
struct SetAside;

/// What Jira didn't do.
struct Failed {
    error: ChangeError,
    change: SiteChange,
}

/// A filter that Jira has, but not shared with everyone it had to be. The next try goes on with it,
/// also when it was new.
struct HalfDone {
    id: String,
    /// Everything but the viewers is in Jira like this.
    there: FilterForm,
    /// Who saw it before the first try, and who had to after it.
    before: Vec<Share>,
    tried: Vec<Share>,
}

impl HalfDone {
    fn after(old: Option<HalfDone>, made: Option<&str>, change: &SiteChange) -> Option<HalfDone> {
        let (id, before, to) = match change {
            SiteChange::CreateFilter(to) => {
                // It is made without the roles.
                let mut first = to.viewers.clone();
                first.retain(|it| !matches!(it, Share::Role { .. }));
                (made?, first, to)
            }
            SiteChange::EditFilter { id, from, to } => (&**id, from.viewers.clone(), to),
            _ => return old,
        };
        let (before, tried) = match old {
            Some(old) => (old.before, old.tried),
            None => (before, to.viewers.clone()),
        };
        Some(HalfDone {
            id: id.into(),
            there: to.clone(),
            before,
            tried,
        })
    }

    /// Jira can have any part of the shares now. So the next try always says that they change,
    /// also to what they were at first, and never that they stay.
    fn next(&self, to: FilterForm) -> SiteChange {
        let is_undo = to.has_viewers(&self.before);
        let viewers = if is_undo { &self.tried } else { &self.before };
        let from = FilterForm {
            viewers: viewers.clone(),
            ..self.there.clone()
        };
        let id = self.id.clone();
        SiteChange::EditFilter { id, from, to }
    }
}

pub struct WaitingDialog {
    shell: WeakEntity<Shell>,
    title: SharedString,
    button: SharedString,
    content: Content,
    press: Press,
    is_changed: Option<IsChanged>,
    /// It is about what is on the screen now, so it can't come back later.
    pub is_of_now: bool,
    fill: Option<Fill>,
    check: Option<Check>,
    /// The fields that `check` had a problem with. Each of them can solve it.
    checked: &'static [&'static str],
    /// Runs when Jira has it, also after someone closed the dialog.
    had: Option<Had>,
    /// How many edits have to reach Jira first, and how many there were when it last looked.
    waits: Option<Waits>,
    waiting: usize,
    /// Why it can't be done at all, with the work items that are in the way.
    stopped: Option<(SharedString, Vec<u64>)>,
    /// Whether the button deletes something.
    is_danger: bool,
    width: Pixels,
    /// Why the button is off, which it then says itself.
    is_off: Option<IsOff>,
    /// To say who someone is, because Jira gives only ids.
    people: Vec<Person>,
    /// The same for who can see something.
    share_name: Option<ShareName>,
    /// Has the keyboard while the fields are off, so Escape still works.
    focus: FocusHandle,
    /// The fields that `content` shows, by the name that Jira gives them.
    fields: Vec<(&'static str, FocusHandle)>,
    /// What Jira said about those.
    wrong: Vec<(String, SharedString)>,
    failed: Option<Failed>,
    half: Option<HalfDone>,
    /// What someone else changed and this person saw, so the next change may replace it.
    seen: Vec<Value>,
    is_busy: bool,
    /// Someone doesn't wait for the answer any more.
    is_closed: bool,
    id: Option<DialogId>,
    /// Redraws the time that is left.
    _counting: Task<()>,
}

impl WaitingDialog {
    /// `button` says what happens, such as "Create". `content` has the fields and `press` calls
    /// [`send`](WaitingDialog::send) with what is in them, or shows what is wrong there.
    pub fn new(
        shell: WeakEntity<Shell>,
        title: impl Into<SharedString>,
        button: impl Into<SharedString>,
        content: impl Fn(&WaitingDialog, &Window, &mut Context<WaitingDialog>) -> AnyElement + 'static,
        press: impl Fn(&mut WaitingDialog, &mut Window, &mut Context<WaitingDialog>) + 'static,
        cx: &mut Context<WaitingDialog>,
    ) -> WaitingDialog {
        WaitingDialog {
            shell,
            title: title.into(),
            button: button.into(),
            content: Rc::new(content),
            press: Rc::new(press),
            is_changed: None,
            is_of_now: false,
            fill: None,
            check: None,
            checked: &[],
            had: None,
            waits: None,
            waiting: 0,
            stopped: None,
            is_danger: false,
            width: px(480.),
            is_off: None,
            people: Vec::new(),
            share_name: None,
            focus: cx.focus_handle(),
            fields: Vec::new(),
            wrong: Vec::new(),
            failed: None,
            half: None,
            seen: Vec::new(),
            is_busy: false,
            is_closed: false,
            id: None,
            _counting: Task::ready(()),
        }
    }

    /// Says that `content` shows this field, by the name that Jira gives it, such as `startDate`.
    /// What Jira says about other fields comes below the content. The first field gets the
    /// keyboard.
    pub fn field(mut self, name: &'static str, focus: FocusHandle) -> WaitingDialog {
        self.fields.push((name, focus));
        self
    }

    /// Whether someone filled something in. Then Escape asks before it throws that away.
    pub fn changed_when(mut self, is_changed: impl Fn(&App) -> bool + 'static) -> WaitingDialog {
        self.is_changed = Some(Rc::new(is_changed));
        self
    }

    /// Puts the values of someone else in the inputs, by the names of the form in `SiteChange`.
    /// Every dialog that edits something needs it, because "Use theirs" is only there with it.
    pub fn fill(mut self, fill: impl Fn(&Value, &mut Window, &mut App) + 'static) -> WaitingDialog {
        self.fill = Some(Rc::new(fill));
        self
    }

    /// For what sync doesn't tell about: runs when Jira has it, also after someone closed this.
    pub fn when_done(&mut self, had: impl Fn(&mut App) + 'static) {
        self.had = Some(Rc::new(had));
    }

    /// For fields that don't go together: says which, and what to do about it. That is shown at the
    /// first one, and it isn't sent.
    pub fn check_with(
        &mut self,
        check: impl Fn(&SiteChange) -> Option<(&'static [&'static str], SharedString)> + 'static,
    ) {
        self.check = Some(Rc::new(check));
    }

    /// For a change that waits until Jira has the edits it is about: how many are left.
    pub fn waits_for(&mut self, count: impl Fn(&App) -> usize + 'static) {
        self.waits = Some(Rc::new(count));
    }

    /// Says why it can't be done, with the work items that someone has to look at first. There is
    /// no button to go on.
    pub fn stopped_by(&mut self, why: impl Into<SharedString>, items: Vec<u64>) {
        self.stopped = Some((why.into(), items));
    }

    /// For a button that deletes something.
    pub fn danger(mut self) -> WaitingDialog {
        self.is_danger = true;
        self
    }

    /// For more than one column of fields.
    pub fn wide(mut self, width: Pixels) -> WaitingDialog {
        self.width = width;
        self
    }

    /// For what can't be sent now: the button says why. What someone filled in stays.
    pub fn off_when(
        mut self,
        is_off: impl Fn(&App) -> Option<&'static str> + 'static,
    ) -> WaitingDialog {
        self.is_off = Some(Rc::new(is_off));
        self
    }

    /// Who can be in the values of someone else.
    pub fn knows(mut self, people: Vec<Person>) -> WaitingDialog {
        self.people = people;
        self
    }

    /// What to call someone who can see or change it.
    pub fn knows_shares(
        mut self,
        name: impl Fn(&Share) -> SharedString + 'static,
    ) -> WaitingDialog {
        self.share_name = Some(Rc::new(name));
        self
    }

    pub fn open(this: &Entity<WaitingDialog>, window: &mut Window, cx: &mut App) {
        let view = this.clone();
        let id = window.open_dialog(cx, move |dialog, _, cx| {
            let (pressing, leaving, closing) = (view.clone(), view.clone(), view.clone());
            dialog
                .bg(cx.roles().menu)
                .title(view.read(cx).title.clone())
                .w(view.read(cx).width)
                // A click next to it would throw away what someone typed.
                .overlay_closable(false)
                .entrance(DialogEntrance::None)
                .on_ok(move |_, window, cx| {
                    pressing.update(cx, |this, cx| this.press(window, cx));
                    // It closes itself when Jira says yes.
                    false
                })
                .on_cancel(move |_, window, cx| {
                    let this = leaving.read(cx);
                    let is_changed = this.is_changed.clone().filter(|_| !this.may_happen());
                    let is_changed = is_changed.is_some_and(|it| it(cx));
                    if is_changed {
                        ask_close(leaving.downgrade(), window, cx);
                    }
                    !is_changed
                })
                .on_close(move |_, _, cx| {
                    closing.update(cx, |this, _| this.is_closed = true);
                })
                .child(view.clone())
        });
        let first = this.update(cx, |this, _| {
            this.id = Some(id);
            // It can come back after it made way for a work item.
            this.is_closed = false;
            this.fields.first().map(|(_, focus)| focus.clone())
        });
        if let Some(first) = first {
            first.focus(window, cx);
        }
    }

    pub fn focus_on(&self, field: &str) -> Option<FocusHandle> {
        let found = self.fields.iter().find(|(name, _)| *name == field);
        found.map(|(_, focus)| focus.clone())
    }

    /// Whether the fields have to be off: Jira is answering, or someone has to choose first
    /// between their values and those of someone else.
    pub fn is_locked(&self) -> bool {
        self.is_busy || self.is_conflict()
    }

    /// Who opened this.
    pub(crate) fn shell(&self) -> Option<Entity<Shell>> {
        self.shell.upgrade()
    }

    pub fn is_busy(&self) -> bool {
        self.is_busy
    }

    /// Whether Jira may do it, also when someone closes this. Then there is nothing to cancel or
    /// discard.
    fn may_happen(&self) -> bool {
        let failed = self.failed.as_ref();
        self.is_busy || failed.is_some_and(|it| matches!(it.error, ChangeError::Unsure { .. }))
    }

    fn is_conflict(&self) -> bool {
        let failed = self.failed.as_ref();
        failed.is_some_and(|it| matches!(it.error, ChangeError::Changed { .. }))
    }

    /// What is wrong with a field, by the name that Jira gives it.
    pub fn wrong(&self, field: &str) -> Option<SharedString> {
        let wrong = self.wrong.iter().find(|(name, _)| name == field);
        wrong.map(|(_, text)| text.clone())
    }

    /// Shows what is wrong with a field, or that it is right again, for when someone types in it.
    pub fn set_wrong(&mut self, field: &str, text: Option<SharedString>, cx: &mut Context<Self>) {
        self.wrong.retain(|(name, _)| name != field);
        self.wrong.extend(text.map(|text| (field.into(), text)));
        cx.notify();
    }

    /// Someone changed this field, so what was said about it is old.
    pub fn typed(&mut self, field: &'static str, cx: &mut Context<Self>) {
        let together = match self.checked.contains(&field) {
            true => std::mem::take(&mut self.checked),
            false => &[],
        };
        for field in [field].iter().chain(together) {
            if self.wrong(field).is_some() {
                self.set_wrong(field, None, cx);
            }
        }
    }

    /// Makes a change, unless one is on its way or Jira may still be doing the last one. `done`
    /// gets the id of what was made. It doesn't run when someone closed the dialog before that:
    /// they get a message, and stay where they are.
    pub fn send(
        &mut self,
        change: SiteChange,
        done: impl FnOnce(&mut Shell, Option<String>, &mut Window, &mut Context<Shell>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_send() {
            return;
        }
        let change = match (change, &self.half) {
            (SiteChange::CreateFilter(to) | SiteChange::EditFilter { to, .. }, Some(half)) => {
                half.next(to)
            }
            (change, _) => change,
        };
        let change = self.seen.iter().fold(change, |it, seen| it.settled(seen));
        let problem = self.check.as_ref().and_then(|check| check(&change));
        if let Some((fields, text)) = problem {
            self.checked = fields;
            let first = fields.first().copied().unwrap_or_default();
            self.set_wrong(first, Some(text), cx);
            if let Some((_, focus)) = self.fields.iter().find(|(name, _)| *name == first) {
                focus.focus(window, cx);
            }
            return;
        }
        let done: Done = Box::new(done);
        self.is_busy = true;
        self.failed = None;
        self.wrong.clear();
        cx.notify();
        let shell = self.shell.clone();
        let questions = shell.upgrade();
        let questions: Option<Arc<dyn Questions>> =
            questions.and_then(|shell| shell.read(cx).editing.questions.clone());
        let to_send = change.clone();
        let asking =
            cx.background_spawn(
                async move { questions.ok_or(ChangeError::Offline)?.change(&to_send) },
            );
        self.count_waiting(cx);
        let title = self.title.clone();
        let had = self.had.clone();
        let share_name = self.share_name.clone();
        let is_releasing = matches!(change, SiteChange::ReleaseFinished { .. });
        let answering = cx.spawn_in(window, async move |this, cx| {
            let answer = asking.await;
            let _ = cx.update(|window, cx| {
                if let Some(had) = had.filter(|_| answer.is_ok()) {
                    had(cx);
                }
                let this = this.upgrade();
                if let Some(this) = &this {
                    // Who opened it can keep it, and waits for this.
                    this.update(cx, |this, cx| {
                        this.is_busy = false;
                        cx.notify();
                    });
                }
                let this = this.filter(|this| !this.read(cx).is_closed);
                let Some(this) = this else {
                    let message = match &answer {
                        // It has only begun, and a line above the board says how it goes.
                        Ok(_) if is_releasing => return,
                        Ok(_) => Notification::success("Jira has it now"),
                        Err(error) => match share_name.as_deref().zip(half_shared(error)) {
                            Some((name, share)) => stays(half_said(error, &name(share))),
                            None => failed_note(error),
                        },
                    };
                    return window.push_notification(message.title(title), cx);
                };
                match answer {
                    Ok(made) => {
                        let made = this.update(cx, |this, cx| {
                            this.close(window, cx);
                            made.or(this.half.take().map(|half| half.id))
                        });
                        let _ = shell.update(cx, |shell, cx| done(shell, made, window, cx));
                    }
                    Err(error) => {
                        this.update(cx, |this, cx| {
                            this.fail(error, change, window, cx);
                        });
                    }
                }
            });
        });
        // Closing the dialog doesn't stop it.
        answering.detach();
    }

    /// Keeps saying how many edits are on their way, as long as Jira hasn't answered.
    fn count_waiting(&mut self, cx: &mut Context<Self>) {
        let Some(waits) = self.waits.clone() else {
            return;
        };
        self.waiting = waits(cx);
        self._counting = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK_EVERY).await;
                let is_busy = this.update(cx, |this, cx| {
                    let waiting = waits(cx);
                    if this.waiting != waiting {
                        this.waiting = waiting;
                        cx.notify();
                    }
                    this.is_busy && !this.is_closed
                });
                if !is_busy.unwrap_or(false) {
                    return;
                }
            }
        });
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_closed = true;
        if let Some(id) = self.id.take() {
            window.close_dialog_by_id(id, cx);
        }
    }

    /// Makes way for a work item that someone has to look at first. What they filled in stays, and
    /// a message brings it back.
    fn set_aside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_changed = self.is_changed.clone().is_some_and(|it| it(cx));
        self.close(window, cx);
        if !is_changed || self.is_of_now {
            return;
        }
        let this = cx.entity();
        let note = Notification::info("What you filled in is still here.")
            .title(self.title.clone())
            .id1::<SetAside>(("set-aside", this.entity_id()))
            .autohide(false)
            // Its cross would throw away what they filled in without a word.
            .closable(false)
            .content(move |_, _, cx| {
                let this = this.clone();
                let back = Button::new("go-on")
                    .small()
                    .label("Continue")
                    .on_click(cx.listener(move |note, _, window, cx| {
                        note.dismiss(window, cx);
                        let this = this.clone();
                        window.defer(cx, move |window, cx| {
                            WaitingDialog::open(&this, window, cx);
                        });
                    }));
                let discard = Button::new("discard-aside")
                    .ghost()
                    .small()
                    .label("Discard")
                    .on_click(cx.listener(|note, _, window, cx| note.dismiss(window, cx)));
                let line = h_flex().pt_2().gap_2().child(back).child(discard);
                line.into_any_element()
            });
        window.push_notification(note, cx);
    }

    /// Shows why this change didn't happen.
    pub fn fail(
        &mut self,
        error: ChangeError,
        change: SiteChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_busy = false;
        if self.id.is_none() {
            // Nobody saw it yet, because there was nothing to fill in.
            let this = cx.entity();
            window.defer(cx, move |window, cx| {
                WaitingDialog::open(&this, window, cx);
                this.read(cx).focus.clone().focus(window, cx);
            });
        }
        if let ChangeError::Refused { fields, .. } = &error {
            let is_shown = |name: &str| self.fields.iter().any(|(it, _)| *it == name);
            let shown = fields.iter().filter(|(name, _)| is_shown(name));
            self.wrong = shown.map(|(it, text)| (it.clone(), text.into())).collect();
            let first = self
                .fields
                .iter()
                .find(|(name, _)| self.wrong(name).is_some());
            if let Some((_, focus)) = first {
                focus.focus(window, cx);
            }
        }
        if let ChangeError::HalfShared { made, .. } = &error {
            self.half = HalfDone::after(self.half.take(), made.as_deref(), &change);
        }
        self.failed = Some(Failed { error, change });
        if self.is_conflict() {
            // Not on a button, because a second Enter would then replace what someone else did.
            self.focus.focus(window, cx);
        }
        if self.again_at().is_some() {
            self._counting = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let left = this.update(cx, |this, cx| {
                        cx.notify();
                        this.again_at().is_some()
                    });
                    if !left.unwrap_or(false) {
                        return;
                    }
                }
            });
        }
        cx.notify();
    }

    /// Until when trying again can do it twice, or Jira doesn't want to hear from us.
    fn again_at(&self) -> Option<DateTime<Utc>> {
        let at = match self.failed.as_ref()?.error {
            ChangeError::Unsure { again_at } => again_at,
            ChangeError::SlowDown { until } => until,
            _ => return None,
        };
        (at > Utc::now()).then_some(at)
    }

    fn can_send(&self) -> bool {
        !self.is_locked() && self.again_at().is_none() && self.stopped.is_none()
    }

    /// As the button does. For what needs no question, right after it opened.
    pub fn press(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_off = self.is_off.as_ref().is_some_and(|it| it(cx).is_some());
        if self.can_send() && !is_off {
            self.press.clone()(self, window, cx);
        }
    }

    /// After someone else changed the same thing.
    fn settle(&mut self, keep_mine: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Failed {
            error: ChangeError::Changed { theirs },
            ..
        }) = self.failed.take()
        else {
            return;
        };
        if let Some(fill) = self.fill.clone().filter(|_| !keep_mine) {
            fill(&theirs, window, cx);
        }
        self.seen.push(theirs);
        if let Some((_, first)) = self.fields.first() {
            first.focus(window, cx);
        }
        // From the fields, so what they show is what is sent, also when this doesn't work either.
        self.press(window, cx);
        cx.notify();
    }

    /// What went wrong, below the content.
    fn trouble(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let failed = self.failed.as_ref()?;
        let is_shown = |name: &str| self.fields.iter().any(|(it, _)| *it == name);
        let share_name = self.share_name.as_deref().zip(half_shared(&failed.error));
        let mut said = match share_name {
            Some((name, share)) => half_said(&failed.error, &name(share)),
            None => why(&failed.error, is_shown),
        };
        if said.is_empty() {
            return None;
        }
        let is_later = matches!(
            failed.error,
            ChangeError::Unsure { .. } | ChangeError::SlowDown { .. }
        );
        let again_at = self.again_at();
        if is_later && again_at.is_none() {
            said.push_str(" You can try again now.");
        }
        // Not in the alert, or a screen reader could read all of it every second.
        let again = again_at.map(|at| {
            let text = format!("You can try again in {}", left(at, Utc::now()));
            div()
                .id("again")
                .role(Role::Note)
                .aria_label(text.clone())
                .test_support()
                .child(text)
        });
        let is_lost = matches!(
            failed.error,
            ChangeError::Refused { .. }
                | ChangeError::HalfShared { .. }
                | ChangeError::SignIn
                | ChangeError::Store(_)
        );
        let line = match is_lost {
            true => problem(said.clone(), cx),
            // Nothing is lost.
            false => h_flex()
                .items_start()
                .gap_2()
                .text_sm()
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .small()
                        .mt_1()
                        .text_color(cx.roles().warning),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(LiveRegion::new(said.clone(), said.clone())),
                ),
        };
        let more = match &failed.error {
            ChangeError::Changed { theirs } => Some(self.both(theirs, &failed.change, cx)),
            ChangeError::EditsFirst { items } => Some(self.items(items, cx)),
            _ => None,
        };
        let line = line
            .id("trouble")
            .role(Role::Alert)
            .aria_label(said)
            .test_support();
        // The time lines up with the text, which is beside an icon.
        let again = again.map(|again| again.text_sm().pl(px(22.)));
        let trouble = v_flex()
            .gap_3()
            .child(v_flex().child(line).children(again))
            .children(more);
        Some(trouble.into_any_element())
    }

    /// Both values of everything that two people changed.
    fn both(&self, theirs: &Value, change: &SiteChange, cx: &mut Context<Self>) -> AnyElement {
        let mine = change.wanted();
        let said = |value: &Value| {
            if let Some(name) = &self.share_name
                && let Ok(shares) = serde_json::from_value::<Vec<Share>>(value.clone())
                && !shares.is_empty()
            {
                let names: Vec<_> = shares.iter().map(|it| name(it)).collect();
                return names.join(", ").into();
            }
            let id = value["id"].as_str().filter(|_| value["name"] == "");
            let person = id.and_then(|id| self.people.iter().find(|it| it.id == id));
            person.map_or_else(|| said(value), |it| it.name.clone().into())
        };
        let muted = cx.roles().text_muted;
        let fields = theirs.as_object().into_iter().flatten();
        let fields = fields.map(|(name, theirs)| {
            let value = |whose: &'static str, value: &Value| {
                let text = said(value);
                h_flex()
                    .id(whose)
                    .role(Role::Note)
                    .aria_label(format!("{}, {whose}: {text}", label(name)))
                    .test_support()
                    .items_start()
                    .gap_2()
                    .child(div().w_12().flex_shrink_0().text_color(muted).child(whose))
                    .child(clamped("value", text.to_string(), 3).flex_1())
            };
            v_flex()
                .id(SharedString::from(name.clone()))
                .gap_1()
                .child(section(label(name), cx))
                .child(value("Yours", &mine[name]))
                .child(value("Theirs", theirs))
        });
        let fields: Vec<_> = fields.collect();
        v_flex()
            .gap_3()
            .text_sm()
            .children(fields)
            .into_any_element()
    }

    /// Work items with an edit that has to go first. Each opens.
    fn items(&self, items: &[u64], cx: &mut Context<Self>) -> AnyElement {
        let shell = self.shell.upgrade();
        let lines = items.iter().filter_map(|id| {
            let item = shell.as_ref()?.read(cx).item(*id)?;
            let summary = item.fields["summary"].as_str().unwrap_or_default();
            let (id, key) = (*id, item.key.clone());
            let line = Button::new(SharedString::from(format!("first-{key}")))
                .ghost()
                .w_full()
                .px_2()
                .accessibility_label(format!("Open {key} {summary}"))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(cx.roles().text_muted)
                                .child(key.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .line_height(px(20.))
                                .child(summary.to_string()),
                        ),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_aside(window, cx);
                    let _ = this.shell.update(cx, |shell, cx| {
                        shell.open_edited(id, &key, window, cx);
                        shell.panel.read(cx).focus.clone().focus(window, cx);
                    });
                }));
            Some(line)
        });
        let lines: Vec<_> = lines.collect();
        v_flex()
            .id("edits-first")
            .max_h(px(200.))
            // Room for the focus rings, which would be cut off.
            .p_0p5()
            .children(lines)
            .overflow_y_scrollbar()
            .into_any_element()
    }
}

/// Why it didn't happen, in one line, without what is said at a field already.
fn why(error: &ChangeError, is_shown: impl Fn(&str) -> bool) -> String {
    match error {
        ChangeError::Refused { reason, fields } => {
            let others = fields.iter().filter(|(name, _)| !is_shown(name));
            let texts = [reason].into_iter().chain(others.map(|(_, text)| text));
            let texts: Vec<_> = texts.filter(|it| !it.is_empty()).cloned().collect();
            texts.join(" ")
        }
        ChangeError::Unsure { .. } => "Jira hasn't answered. It may still happen.".into(),
        ChangeError::HalfShared { .. } => half_said(error, "someone you chose"),
        ChangeError::SlowDown { .. } => format!("{error}."),
        ChangeError::SignIn => {
            "Jira didn't accept your token. Close this and sign in again at the bottom of the window."
                .into()
        }
        error => error.to_string(),
    }
}

/// For when someone closed the dialog before the answer. It stays until they close it, because
/// nothing else says that the change isn't there.
pub(crate) fn failed_note(error: &ChangeError) -> Notification {
    let text = match error {
        ChangeError::SignIn => {
            "Jira didn't accept your token. Sign in again at the bottom of the window.".into()
        }
        error => why(error, |_| false),
    };
    stays(text)
}

/// The share where it stopped.
fn half_shared(error: &ChangeError) -> Option<&Share> {
    match error {
        ChangeError::HalfShared { share, .. } => Some(share),
        _ => None,
    }
}

fn half_said(error: &ChangeError, name: &str) -> String {
    match error {
        ChangeError::HalfShared {
            added: true,
            reason,
            ..
        } => format!("Saved, but Jira didn't share it with {name}. {reason}"),
        ChangeError::HalfShared { reason, .. } => {
            format!("Saved, but Jira still shares it with {name}. {reason}")
        }
        error => error.to_string(),
    }
}

/// A message that stays until someone closes it.
fn stays(text: String) -> Notification {
    Notification::error(text)
        .id1::<FailedNote>(SharedString::from(Utc::now().to_rfc3339()))
        .autohide(false)
        .content(|_, _, cx| {
            // The kit's own button only shows under the pointer, so no key can get there.
            let close = Button::new("close-note")
                .small()
                .label("Close")
                .on_click(cx.listener(|note, _, window, cx| note.dismiss(window, cx)));
            h_flex().pt_2().child(close).into_any_element()
        })
}

/// Before a dialog goes that someone filled in.
fn ask_close(this: WeakEntity<WaitingDialog>, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let this = this.clone();
        let buttons = DialogButtonProps::default()
            .ok_text("Discard")
            .ok_variant(ButtonVariant::Danger);
        dialog
            .bg(cx.roles().menu)
            .entrance(DialogEntrance::None)
            .title("Discard what you filled in?")
            .button_props(buttons)
            .show_cancel(true)
            .on_ok(move |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.close(window, cx));
                true
            })
    });
}

/// Such as "1:40".
fn left(until: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let seconds = (until - now).as_seconds_f32().ceil().max(0.) as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// What people call a field of a form.
fn label(name: &str) -> SharedString {
    match name {
        "name" => "Name".into(),
        "goal" => "Goal".into(),
        "description" => "Description".into(),
        "start" => "Start date".into(),
        "end" => "End date".into(),
        "release" => "Release date".into(),
        "driver" => "Driver".into(),
        "lead" => "Lead".into(),
        "assignee" => "Default assignee".into(),
        "jql" => "Query".into(),
        "viewers" => "Who can see it".into(),
        "editors" => "Who can change it".into(),
        name => name.to_string().into(),
    }
}

/// The value of a field of a form, for people.
pub(crate) fn said(value: &Value) -> SharedString {
    if let Some(name) = value["name"].as_str().filter(|name| !name.is_empty()) {
        return name.to_string().into();
    }
    let Some(text) = value.as_str() else {
        return match value {
            Value::Null => "Empty".into(),
            Value::Array(all) if all.is_empty() => "Nobody else".into(),
            Value::Array(all) if all.len() == 1 => "1 choice".into(),
            Value::Array(all) => format!("{} choices", all.len()).into(),
            _ => "Someone else".into(),
        };
    };
    if let Ok(time) = text.parse::<DateTime<Utc>>() {
        let time = time.with_timezone(&Local);
        return time.format("%-d %B %Y, %H:%M").to_string().into();
    }
    if let Ok(day) = text.parse::<NaiveDate>() {
        return day.format("%-d %B %Y").to_string().into();
    }
    match text {
        "" => "Empty",
        "PROJECT_DEFAULT" => "Space default",
        "PROJECT_LEAD" => "Space owner",
        "COMPONENT_LEAD" => "Component lead",
        "UNASSIGNED" => "Nobody",
        text => return text.to_string().into(),
    }
    .into()
}

impl Render for WaitingDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.content.clone()(self, window, cx);
        let is_conflict = self.is_conflict();
        let stopped = self.stopped.as_ref().map(|(why, items)| {
            let why = div()
                .id("stopped")
                .role(Role::Alert)
                .aria_label(why.clone())
                .test_support()
                .text_sm()
                .child(LiveRegion::new(why.clone(), why.clone()));
            v_flex().gap_3().child(why).child(self.items(items, cx))
        });
        let waiting = (self.is_busy && self.waiting > 0).then(|| {
            let text = SharedString::from(match self.waiting {
                1 => "Waiting for 1 change to reach Jira…".to_string(),
                count => format!("Waiting for {count} changes to reach Jira…"),
            });
            div()
                .id("waiting")
                .role(Role::Status)
                .aria_label(text.clone())
                .test_support()
                .mr_auto()
                .text_sm()
                .text_color(cx.roles().text_muted)
                .child(text)
        });
        // Wide enough for the longest of both, so nothing moves when it starts to wait.
        let cancel = Button::new("cancel")
            .min_w(px(72.))
            .label(
                match self.may_happen() || self.half.is_some() || self.stopped.is_some() {
                    true => "Close",
                    false => "Cancel",
                },
            )
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let is_off = self.is_off.as_ref().and_then(|it| it(cx));
        let send = Button::new("send")
            .min_w(px(96.))
            .map(|send| match self.is_danger {
                true => send.danger(),
                false => send.primary(),
            })
            .label(is_off.map_or(self.button.clone(), SharedString::from))
            .loading(self.is_busy)
            .disabled(self.again_at().is_some() || is_off.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.press(window, cx)));
        let settle = |id: &'static str, label: &'static str, keep_mine: bool| {
            let act = cx.listener(move |this, _, window, cx| this.settle(keep_mine, window, cx));
            Button::new(id).label(label).on_click(act)
        };
        let theirs = settle("use-theirs", "Use theirs", false);
        let mine = settle("keep-mine", "Keep mine", true);
        let buttons = h_flex()
            .justify_end()
            .gap_2()
            .children(waiting)
            .child(cancel);
        let buttons = match is_conflict {
            // Then the question is whose value it gets.
            true => buttons
                .when(self.fill.is_some(), |line| line.child(theirs))
                .child(mine),
            false => buttons.when(self.stopped.is_none(), |line| line.child(send)),
        };
        v_flex()
            .id("waiting-dialog")
            .track_focus(&self.focus)
            // Enter is a new line in a long text.
            .key_context("WaitingDialog")
            .on_action(cx.listener(|this, _: &Send, window, cx| this.press(window, cx)))
            .gap_4()
            .child(content)
            .children(stopped)
            .children(self.trouble(cx))
            .child(buttons)
    }
}
