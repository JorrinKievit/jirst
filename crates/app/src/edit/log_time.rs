//! Logging time, and changing or deleting what is logged.

use chrono::Local;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Role,
    SharedString, Subscription, WeakEntity, Window,
    base::{TestSupportExt, actions::Cancel},
    component::{
        WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        form, h_flex,
        radio::{Radio, RadioGroup},
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px, relative,
};
use jirst_core::{
    adf,
    ask::{FieldKind, FormField},
    duration::{self, WorkTime},
    edits::{Change, EditState, Left, TimeEntry},
    facts,
    model::WorkItem,
    store::Store,
};
use serde_json::{Value, json};

use super::comment::{DISCARD, confirm};
use crate::{
    board::card::shown_key,
    create::Send,
    fields::{FieldEditor, FieldEvent, FieldPlace},
    panel::{is_pending, time_text},
    shell::Shell,
    theme::ActiveRoles,
    ui::{clamped, problem},
};

const LEFT: &str = "timeestimate";
const DELETE: &str = "Delete this logged time?";
const NOTHING: &str = "Enter a time, such as 1h 30m";

/// Whether this work item keeps time. A site can turn that off, and a space can leave the field out.
pub(crate) fn tracks_time(store: &Store, item: &WorkItem) -> bool {
    let has_field = item.fields.get("timetracking").is_some();
    has_field && store.tracks_time().unwrap_or(true)
}

/// How much was logged and how much is left, against the estimate.
pub(crate) fn time_bar(
    spent: i64,
    left: Option<i64>,
    estimate: Option<i64>,
    time: &WorkTime,
    cx: &App,
) -> AnyElement {
    let left = left.unwrap_or(0);
    let estimate = estimate.filter(|it| *it > 0);
    // Someone can log more than was estimated.
    let whole = (spent + left).max(estimate.unwrap_or(0));
    let words = |seconds| duration::write(seconds, time);
    let logged = match spent {
        0 => "No time logged".to_string(),
        spent => format!("{} logged", words(spent)),
    };
    let over = estimate.map_or(0, |it| spent - it);
    let rest = match (left, estimate) {
        (0, Some(_)) if over > 0 => Some(format!("{} over the estimate", words(over))),
        (0, Some(estimate)) => Some(format!("{} estimated", words(estimate))),
        (0, None) => None,
        (left, _) => Some(format!("{} left", words(left))),
    };
    let label = match &rest {
        Some(rest) => format!("{logged}, {rest}"),
        None => logged.clone(),
    };
    let roles = cx.roles();
    // Without anything to compare it with, a full bar would look finished. It doesn't move
    // slowly, because it follows what someone types.
    let bar = rest.is_some().then(|| {
        let part = spent as f32 / whole.max(1) as f32;
        div()
            .h(px(6.))
            .rounded_full()
            .overflow_hidden()
            .bg(roles.line)
            .child(
                div()
                    .h_full()
                    .w(relative(part))
                    .rounded_full()
                    .bg(roles.accent_text),
            )
    });
    let is_over = left == 0 && over > 0;
    let line = h_flex()
        .justify_between()
        .gap_2()
        .text_xs()
        .text_color(roles.text_muted)
        .child(logged)
        .children(rest.map(|rest| {
            div()
                .when(is_over, |it| it.text_color(roles.warning))
                .child(rest)
        }));
    v_flex()
        .id("time-bar")
        .role(Role::Note)
        .aria_label(label)
        .test_support()
        .gap_1p5()
        .children(bar)
        .child(line)
        .into_any_element()
}

/// Whose entry it is, and when it was.
fn whose(entry: &Value) -> (String, String) {
    let who = entry["author"]["displayName"].as_str().unwrap_or("someone");
    let at = entry["started"].as_str().and_then(facts::time);
    let note = adf::plain(&entry["comment"]);
    let note = note.lines().next().unwrap_or_default().to_string();
    let when = at.map(time_text).into_iter();
    let about: Vec<_> = when.chain((!note.is_empty()).then_some(note)).collect();
    (who.into(), about.join(", "))
}

fn field(id: &str, name: &str, kind: FieldKind, required: bool) -> FormField {
    FormField {
        id: id.into(),
        name: name.into(),
        required,
        kind,
        default: None,
        operations: Vec::new(),
    }
}

/// What the two dialogs show of the work item.
struct About {
    shell: WeakEntity<Shell>,
    item: u64,
    /// The key and the summary.
    title: String,
    /// The time that is left now.
    left: Option<i64>,
    /// The time that is left without an entry that Jira doesn't have yet, when that takes its
    /// time off.
    before: Option<i64>,
    time: WorkTime,
}

impl About {
    fn draw(&self, cx: &App) -> impl IntoElement + use<> {
        let line = clamped("about", self.title.clone(), 2);
        line.text_sm().text_color(cx.roles().text_muted)
    }

    /// Saves it and closes the dialog, or says why it can't be saved.
    fn save(&self, change: Change, window: &mut Window, cx: &mut App) -> Option<SharedString> {
        let saved = self
            .shell
            .update(cx, |shell, cx| shell.save_edit(self.item, change, None, cx));
        match saved {
            Ok(Err(reason)) => Some(format!("This isn't saved. {reason}").into()),
            Ok(Ok(())) => {
                window.close_dialog(cx);
                None
            }
            // The main window is closed.
            Err(_) => None,
        }
    }
}

fn wrong(text: &Option<SharedString>, cx: &App) -> Option<AnyElement> {
    let text = text.clone()?;
    let line = div().id("not-saved").role(Role::Alert);
    let line = line.aria_label(text.clone()).child(problem(text, cx));
    Some(line.test_support().into_any_element())
}

/// The entry that someone changes, and its id.
struct Before {
    id: String,
    raw: Value,
    seconds: i64,
}

pub(crate) struct LogTime {
    about: About,
    /// `None` for a new one.
    before: Option<Before>,
    spent: i64,
    estimate: Option<i64>,
    /// In the order on the screen.
    logged: Entity<FieldEditor>,
    left: Entity<FieldEditor>,
    started: Entity<FieldEditor>,
    note: Entity<FieldEditor>,
    problem: Option<SharedString>,
    _typing: Vec<Subscription>,
}

impl LogTime {
    fn new(
        about: About,
        place: FieldPlace,
        fields: &Value,
        entry: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LogTime {
        let before = entry.and_then(|raw| {
            Some(Before {
                id: raw["id"].as_str()?.into(),
                seconds: raw["timeSpentSeconds"].as_i64()?,
                raw,
            })
        });
        let raw = before.as_ref().map_or(&Value::Null, |it| &it.raw);
        let now = Local::now().format("%Y-%m-%dT%H:%M:%S%.3f%z").to_string();
        let started = match raw["started"].is_null() {
            true => json!(now),
            false => raw["started"].clone(),
        };
        let mut typing = Vec::new();
        let mut editor = |field: FormField, value: &Value| {
            let place = place.clone();
            let editor = cx.new(|cx| FieldEditor::new(&field, value, place, window, cx));
            typing.push(cx.subscribe_in(&editor, window, Self::on_field));
            editor
        };
        let logged = editor(
            // What is wrong with an empty one is said in `send`.
            field("logged", "Time spent", FieldKind::Time, false),
            &raw["timeSpentSeconds"],
        );
        let left = editor(
            field("left", "Time remaining", FieldKind::Time, false),
            &json!(about.left),
        );
        let started = editor(
            field("started", "Date started", FieldKind::DateTime, true),
            &started,
        );
        let note = editor(
            field("note", "Work description", FieldKind::LongText, false),
            &raw["comment"],
        );
        LogTime {
            about,
            spent: fields["timespent"].as_i64().unwrap_or(0),
            estimate: fields["timeoriginalestimate"].as_i64(),
            before,
            logged,
            left,
            started,
            note,
            problem: None,
            _typing: typing,
        }
    }

    fn on_field(
        &mut self,
        field: &Entity<FieldEditor>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Save(_) => self.send(window, cx),
            // The dialog asks first when something is filled in.
            FieldEvent::Cancel => window.dispatch_action(Box::new(Cancel), cx),
            FieldEvent::Changed => {
                self.problem = None;
                if *field == self.logged && !self.left.read(cx).is_changed(cx) {
                    let left = json!(self.worked_out(cx));
                    self.left
                        .update(cx, |it, cx| it.start_from(&left, window, cx));
                }
                cx.notify();
            }
        }
    }

    /// How much more is logged than before.
    fn more(&self, cx: &App) -> i64 {
        let was = self.before.as_ref().map_or(0, |it| it.seconds);
        let now = self.logged.read(cx).value(cx).ok();
        now.and_then(|it| it.as_i64()).map_or(0, |now| now - was)
    }

    /// What Jira makes of the time that is left when nobody fills it in.
    fn worked_out(&self, cx: &App) -> Option<i64> {
        let logged = self.logged.read(cx).value(cx).ok()?.as_i64().unwrap_or(0);
        match self.more(cx) {
            0 => self.about.left,
            // It never goes below nothing, so what the entry took can be less than its time.
            _ if self.about.before.is_some() => Some((self.about.before? - logged).max(0)),
            more => Some((self.about.left.unwrap_or(0) - more).max(0)),
        }
    }

    fn editors(&self) -> [&Entity<FieldEditor>; 4] {
        [&self.logged, &self.left, &self.started, &self.note]
    }

    fn is_changed(&self, cx: &App) -> bool {
        self.editors().iter().any(|it| it.read(cx).is_changed(cx))
    }

    /// The entry that someone changes can be sent in the meantime. Jira gave it another id then.
    fn find_sent(&mut self, cx: &App) {
        let Some(before) = &mut self.before else {
            return;
        };
        let Some(shell) = self.about.shell.upgrade() else {
            return;
        };
        let shell = shell.read(cx);
        if !is_pending(&before.id) || shell.logged(&before.id).is_some() {
            return;
        }
        let started = |it: &Value| it["started"].as_str().and_then(facts::time);
        let me = &shell.me().id;
        let item = shell.item(self.about.item);
        let mut all = item.map(|it| it.fields["worklog"]["worklogs"].clone());
        let all = all.as_mut().and_then(Value::as_array_mut);
        let sent = all.and_then(|all| {
            let at = all.iter().rposition(|it| {
                it["author"]["accountId"] == **me
                    && it["timeSpentSeconds"] == before.seconds
                    && started(it) == started(&before.raw)
            });
            at.map(|at| all.swap_remove(at))
        });
        if let Some((raw, id)) = sent.and_then(|it| Some((it.clone(), it["id"].as_str()?.into()))) {
            (before.id, before.raw) = (id, raw);
        }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.before.is_some() && !self.is_changed(cx) {
            return window.close_dialog(cx);
        }
        let mut first_wrong = None;
        for editor in self.editors() {
            if !editor.update(cx, |it, cx| it.check(cx)) {
                first_wrong = first_wrong.or(Some(editor.clone()));
            }
        }
        let value =
            |editor: &Entity<FieldEditor>, cx: &App| editor.read(cx).value(cx).unwrap_or_default();
        let seconds = value(&self.logged, cx).as_i64().unwrap_or(0);
        if first_wrong.is_none() && seconds < 60 {
            self.logged.update(cx, |it, cx| it.refuse(NOTHING, cx));
            first_wrong = Some(self.logged.clone());
        }
        if let Some(wrong) = first_wrong {
            return wrong.focus_handle(cx).focus(window, cx);
        }
        self.find_sent(cx);
        let entry = json!({"timeSpentSeconds": seconds, "started": value(&self.started, cx),
            "comment": value(&self.note, cx)});
        let Some(mut to) = TimeEntry::of(&entry) else {
            self.problem = Some("This isn't saved. Fill in the date again".into());
            return cx.notify();
        };
        if self.left.read(cx).is_changed(cx) {
            // An empty field is what no time looks like.
            to.left = Left::Set(value(&self.left, cx).as_i64().unwrap_or(0));
        }
        let change = match &self.before {
            Some(before) => Change::EditTime {
                id: before.id.clone(),
                from: before.raw.clone(),
                to,
            },
            None => Change::LogTime(to),
        };
        self.problem = self.about.save(change, window, cx);
        cx.notify();
    }
}

impl Render for LogTime {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let highest = window.viewport_size().height * 0.65;
        let left = self.left.read(cx).value(cx).ok();
        let left = left.and_then(|it| it.as_i64());
        let spent = (self.spent + self.more(cx)).max(0);
        let bar = time_bar(spent, left, self.estimate, &self.about.time, cx);
        let row = |name: &'static str, required, editor: &Entity<FieldEditor>| {
            let field = form::field().label(name).required(required);
            field.child(editor.clone())
        };
        let times = h_flex()
            .items_start()
            .gap_4()
            .child(div().flex_1().min_w_0().child(form::v_form().child(row(
                "Time spent",
                true,
                &self.logged,
            ))))
            .child(div().flex_1().min_w_0().child(form::v_form().child(row(
                "Time remaining",
                false,
                &self.left,
            ))));
        let says = [&self.logged, &self.left].map(|it| it.read(cx).says_something(cx));
        let rest = form::v_form()
            .child(row("Date started", true, &self.started))
            .child(row("Work description", false, &self.note));
        let hint = "Use w, d, h and m, such as 2d 4h 30m";
        let hint = div()
            .absolute()
            .bottom_0()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(hint);
        let fields = v_flex()
            .id("fields")
            .max_h(highest)
            .gap_4()
            // Room for the focus rings, which would be cut off.
            .p_1()
            .child(bar)
            // What a field says takes the place of the hint, so nothing below it moves.
            .child(
                div()
                    .relative()
                    .min_h(px(86.))
                    .child(times)
                    .when(says == [false, false], |it| it.child(hint)),
            )
            .child(rest)
            .overflow_y_scrollbar();
        let cancel = Button::new("cancel")
            .label("Cancel")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
        let save = Button::new("save-time")
            .primary()
            .label("Save")
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .key_context("LogTime")
            .on_action(cx.listener(|this, _: &Send, window, cx| this.send(window, cx)))
            .gap_4()
            .child(self.about.draw(cx))
            .child(div().m_neg_1().child(fields))
            .children(wrong(&self.problem, cx))
            .child(h_flex().justify_end().gap_2().child(cancel).child(save))
    }
}

/// Asks what happens to the time that is left when an entry goes.
pub(crate) struct RemoveTime {
    about: About,
    id: String,
    raw: Value,
    /// When it was, and what it was about.
    entry: String,
    seconds: i64,
    choice: usize,
    other: Entity<FieldEditor>,
    problem: Option<SharedString>,
    cancel: FocusHandle,
    _typing: Subscription,
}

const GIVE_BACK: usize = 0;
const KEEP: usize = 1;
const SET: usize = 2;

impl RemoveTime {
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let left = match self.choice {
            GIVE_BACK => Left::Auto,
            KEEP => Left::Keep,
            _ => {
                if !self.other.update(cx, |it, cx| it.check(cx)) {
                    return self.other.focus_handle(cx).focus(window, cx);
                }
                let value = self.other.read(cx).value(cx).unwrap_or_default();
                Left::Set(value.as_i64().unwrap_or(0))
            }
        };
        let change = Change::RemoveTime {
            id: self.id.clone(),
            from: self.raw.clone(),
            left,
        };
        self.problem = self.about.save(change, window, cx);
        cx.notify();
    }
}

impl Render for RemoveTime {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let words = |seconds| duration::write(seconds, &self.about.time);
        let left = self.about.left.unwrap_or(0);
        let give_back = format!(
            "Add {} to it, so {} is left",
            words(self.seconds),
            words(left + self.seconds)
        );
        let keep = format!("Keep it at {}", words(left));
        let choices = RadioGroup::vertical("left")
            .children([
                Radio::new("give-back").label(give_back),
                Radio::new("keep").label(keep),
                Radio::new("set").label("Change it to"),
            ])
            .selected_index(Some(self.choice))
            .on_change(cx.listener(|this, at: &usize, window, cx| {
                this.choice = *at;
                // An arrow key only passes by. Tab goes to the field.
                if *at == SET && !window.last_input_was_keyboard() {
                    this.other.focus_handle(cx).focus(window, cx);
                }
                cx.notify();
            }));
        let other = (self.choice == SET).then(|| div().pl_6().child(self.other.clone()));
        let question = "What happens to the time remaining?";
        let choices = v_flex()
            .id("time-left")
            .role(Role::Group)
            .aria_label(question)
            .gap_2()
            .text_sm()
            .child(question)
            .child(choices)
            // Its room is always there, so the buttons stay where they are.
            .child(div().h(px(56.)).children(other));
        let cancel = Button::new("cancel")
            .label("Cancel")
            .track_focus(&self.cancel)
            .on_click(|_, window, cx| window.close_dialog(cx));
        let delete = Button::new("delete-time")
            .danger()
            .label("Delete")
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .gap_4()
            .child(
                v_flex().gap_1().child(self.about.draw(cx)).child(
                    clamped("entry", self.entry.clone(), 2)
                        .text_sm()
                        .text_color(cx.roles().text_muted),
                ),
            )
            .child(choices)
            .children(wrong(&self.problem, cx))
            .child(h_flex().justify_end().gap_2().child(cancel).child(delete))
    }
}

impl Shell {
    /// What the dialogs need. `None` when the work item is gone.
    fn about_time(&self, item: u64, cx: &Context<Self>) -> Option<(About, FieldPlace, Value)> {
        let now = self.item(item)?;
        let place = self.field_place(&now, cx)?;
        let summary = now.fields["summary"].as_str().unwrap_or_default();
        let about = About {
            shell: cx.weak_entity(),
            item,
            title: format!("{} {summary}", shown_key(&now.key)),
            left: now.fields[LEFT].as_i64(),
            before: None,
            time: place.help.time,
        };
        Some((about, place, now.fields))
    }

    /// The logged time that waits, by the id it has until Jira has it.
    fn logged(&self, id: &str) -> Option<(&TimeEntry, &EditState)> {
        let id = id.strip_prefix("edit-")?.parse::<i64>().ok()?;
        let edit = self.editing.edits.iter().find(|it| it.id == id)?;
        match &edit.change {
            Change::LogTime(entry) => Some((entry, &edit.state)),
            _ => None,
        }
    }

    /// Whether someone can log time on this work item.
    pub(crate) fn has_time(&self, item: &WorkItem) -> bool {
        let store = self.copy.store.borrow();
        store.as_ref().is_some_and(|store| tracks_time(store, item))
    }

    pub fn log_time(&mut self, item: u64, window: &mut Window, cx: &mut Context<Self>) {
        let can = self.actions(item, cx);
        if can.iter().any(|it| it.name == crate::panel::menu::LOG_TIME) {
            self.time_dialog(item, None, window, cx);
        }
    }

    /// `entry` is as Jira gives it.
    pub(crate) fn change_entry(
        &mut self,
        item: u64,
        entry: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.time_dialog(item, Some(entry), window, cx);
    }

    fn time_dialog(
        &mut self,
        item: u64,
        entry: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((mut about, place, mut fields)) = self.about_time(item, cx) else {
            return;
        };
        let id = entry.as_ref().and_then(|it| it["id"].as_str());
        if let Some((old, state)) = id.and_then(|id| self.logged(id)) {
            let left = about.left.unwrap_or(0);
            let is_refused = matches!(state, EditState::Refused { .. });
            let before = match (is_refused, left) {
                (true, left) => left,
                (false, 0) => {
                    let there = self.item_in_jira(item);
                    there.map_or(0, |it| it.fields[LEFT].as_i64().unwrap_or(0))
                }
                (false, left) => left + old.seconds,
            };
            about.before = (old.left == Left::Auto).then_some(before);
            if is_refused {
                // The local copy leaves it out, and the dialog starts from how it was meant.
                about.left = match old.left {
                    Left::Auto => Some((left - old.seconds).max(0)),
                    Left::Keep => about.left,
                    Left::Set(left) => Some(left),
                };
                let spent = fields["timespent"].as_i64().unwrap_or(0);
                fields["timespent"] = json!(spent + old.seconds);
            }
        }
        let title = match &entry {
            Some(it) if it["author"]["accountId"] == *self.me().id => "Edit logged time".into(),
            Some(it) => SharedString::from(format!("Edit time logged by {}", whose(it).0)),
            None => "Log time".into(),
        };
        let view = cx.new(|cx| LogTime::new(about, place, &fields, entry, window, cx));
        let first = view.read(cx).logged.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (form, closing) = (view.clone(), view.clone());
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
                    form.update(cx, |form, cx| form.send(window, cx));
                    // It closes itself when it is saved.
                    false
                })
                .child(view.clone())
        });
        window.defer(cx, move |window, cx| {
            first.focus_handle(cx).focus(window, cx);
        });
    }

    pub(crate) fn remove_entry(
        &mut self,
        item: u64,
        entry: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((about, place, _)) = self.about_time(item, cx) else {
            return;
        };
        if entry["id"].as_str().is_some_and(is_pending) {
            // Jira never heard of it, so the time that is left goes back to what it was.
            let shell = cx.weak_entity();
            let act = move |_: &mut Window, cx: &mut App| {
                let id = entry["id"].as_str().unwrap_or_default().into();
                let (from, left) = (entry.clone(), Left::Auto);
                let change = Change::RemoveTime { id, from, left };
                let _ = shell.update(cx, |shell, cx| shell.edit(item, change, cx));
            };
            let buttons = ("Delete", "Cancel");
            return confirm(DELETE, buttons, act, window, cx);
        }
        let (Some(id), Some(seconds)) = (
            entry["id"].as_str().map(String::from),
            entry["timeSpentSeconds"].as_i64(),
        ) else {
            return;
        };
        let (who, entry_about) = whose(&entry);
        let spent = duration::write(seconds, &about.time);
        let title = SharedString::from(format!("Delete {spent} logged by {who}?"));
        let view = cx.new(|cx| {
            let time = field("other", "Time remaining", FieldKind::Time, true);
            let other = cx.new(|cx| FieldEditor::new(&time, &Value::Null, place, window, cx));
            let typing = cx.observe(&other, |_, _, cx| cx.notify());
            RemoveTime {
                about,
                id,
                raw: entry,
                entry: entry_about,
                seconds,
                choice: GIVE_BACK,
                other,
                problem: None,
                cancel: cx.focus_handle(),
                _typing: typing,
            }
        });
        let first = view.read(cx).cancel.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let form = view.clone();
            dialog
                .bg(cx.roles().menu)
                .title(title.clone())
                .w(px(440.))
                .entrance(DialogEntrance::None)
                .on_ok(move |_, window, cx| {
                    form.update(cx, |form, cx| form.send(window, cx));
                    false
                })
                .child(view.clone())
        });
        window.defer(cx, move |window, cx| first.focus(window, cx));
    }
}
