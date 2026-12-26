//! What someone does with a sprint: make, change, start, complete, move or delete it. And the line
//! about one that isn't completed yet.

use chrono::{DateTime, Datelike, Local, Timelike, Utc};
use chrono_tz::Tz;
use gpui_kit::{
    Context, Entity, FontWeight, IntoElement, Role, SharedString, Window,
    base::TestSupportExt,
    component::{
        WindowExt, button::Button, dialog::DialogEntrance, h_flex, notification::Notification,
        scroll::ScrollableElement, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::FieldKind,
    backlog::Load,
    board::Sprint,
    facts::Named,
    model::{RefKind, Reference},
    site::SiteUrl,
    site_changes::{OpenWork, SiteChange, SprintForm, Stuck, Unfinished},
    sprints::{last_column, length, next_name, suggest},
};
use serde_json::{Value, json};

use crate::{
    board::{SprintAct, To, load_text},
    releases::{
        OFFLINE,
        dialog::{Form, Kind, Row, Values, chosen, text},
        done, work_items,
    },
    reports::{self, Report, Subject},
    screens::Screen,
    shell::Shell,
    theme::ActiveRoles,
    ui::{name, person},
    waiting_dialog::WaitingDialog,
};

const NAME: &str = "name";
const LENGTH: &str = "length";
const START: &str = "startDate";
const END: &str = "endDate";
const GOAL: &str = "goal";
const OPEN_TO: &str = "open_to";

/// The choice for a sprint that isn't a whole number of weeks.
const OWN: &str = "own";
const BACKLOG: &str = "backlog";
const NEW: &str = "new";

fn time(value: &Value) -> Option<DateTime<Utc>> {
    let text = value.as_str()?;
    let time = DateTime::parse_from_rfc3339(text)
        .or_else(|_| DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f%z"));
    Some(time.ok()?.to_utc())
}

/// How long it is, as the id of a choice.
fn weeks(start: Option<DateTime<Utc>>, end: Option<DateTime<Utc>>, zone: Tz) -> String {
    let minute = |time: DateTime<Utc>| time.timestamp().div_euclid(60);
    let is_it = |weeks: &u8| {
        let ends = start.map(|start| length(*weeks, start, zone));
        ends.zip(end)
            .is_some_and(|(ends, end)| minute(ends) == minute(end))
    };
    let weeks = (1..=4).find(is_it);
    weeks.map_or(OWN.into(), |weeks| weeks.to_string())
}

fn lengths() -> Vec<Named> {
    let weeks = (1..=4).map(|count| Named {
        id: count.to_string().into(),
        name: match count {
            1 => "1 week".into(),
            count => format!("{count} weeks").into(),
        },
    });
    let own = Named {
        id: OWN.into(),
        name: "Custom".into(),
    };
    weeks.chain([own]).collect()
}

fn length_value(id: &str) -> Value {
    let all = lengths();
    let found = all.iter().find(|it| *it.id == *id);
    found.map_or(Value::Null, |it| json!({"id": &*it.id, "name": &*it.name}))
}

/// The length moves the end, and the end says which length it is.
fn follows(zone: Tz) -> impl Fn(&'static str, &Values) -> Vec<(&'static str, Value)> {
    move |name, values| {
        let at = |name: &str| values.get(name).and_then(time);
        let count = chosen(values, LENGTH).and_then(|it| it.parse().ok());
        match name {
            LENGTH | START => match (at(START), count) {
                (Some(start), Some(count)) => vec![(END, json!(length(count, start, zone)))],
                _ => Vec::new(),
            },
            END => vec![(LENGTH, length_value(&weeks(at(START), at(END), zone)))],
            _ => Vec::new(),
        }
    }
}

/// Jira gives a reason too, but not at the field.
fn wrong_dates(change: &SiteChange) -> Option<(&'static [&'static str], SharedString)> {
    let (SiteChange::EditSprint { to, .. } | SiteChange::StartSprint { to, .. }) = change else {
        return None;
    };
    let is_wrong = to
        .start
        .zip(to.end)
        .is_some_and(|(start, end)| end <= start);
    // The length moves the end, so it can solve it as well.
    is_wrong.then(|| {
        let fields: &[&str] = &[END, START, LENGTH];
        (fields, "Choose an end after the start".into())
    })
}

fn rows(form: &SprintForm, length: &str, has_dates: bool, needs_dates: bool) -> Vec<Row> {
    let date = |name, own, label, value: Option<DateTime<Utc>>| Row {
        required: needs_dates,
        kind: Kind::Field(FieldKind::DateTime),
        ..Row::date(name, own, label, json!(value))
    };
    let mut rows = vec![Row::line(NAME, "Name", &form.name)];
    if has_dates {
        rows.push(Row {
            value: length_value(length),
            ..Row::choice(LENGTH, "Length", lengths())
        });
        rows.push(date(START, "start", "Start date", form.start));
        rows.push(date(END, "end", "End date", form.end));
    }
    rows.push(Row {
        required: false,
        kind: Kind::Text,
        ..Row::line(GOAL, "Goal", &form.goal)
    });
    rows
}

/// What was filled in. A closed sprint keeps its dates, because its form has none.
fn form_of(values: &Values, from: &SprintForm) -> SprintForm {
    let date = |name: &str, was| values.get(name).map_or(was, time);
    SprintForm {
        name: text(values, NAME),
        goal: text(values, GOAL),
        start: date(START, from.start),
        end: date(END, from.end),
    }
}

/// Such as "3 January", with the year when that is another one.
fn day(time: DateTime<Utc>) -> String {
    let time = time.with_timezone(&Local);
    match time.year() == Local::now().year() {
        true => time.format("%-d %B").to_string(),
        false => time.format("%-d %B %Y").to_string(),
    }
}

/// Where Jira can open a closed sprint again.
fn report_url(site: &SiteUrl, board: &str, sprint: u64) -> String {
    format!(
        "{site}/secure/RapidBoard.jspa?rapidView={board}&view=reporting\
         &chart=sprintRetrospective&sprint={sprint}"
    )
}

/// The sprints to change places with, the nearest first. `at` is the place of this one.
fn swaps(order: &[u64], at: usize, to: To) -> Vec<u64> {
    let above = order[..at].iter().rev().copied();
    let below = order[at + 1..].iter().copied();
    match to {
        To::Top => above.collect(),
        To::Up => above.take(1).collect(),
        To::Down => below.take(1).collect(),
        To::Bottom => below.collect(),
    }
}

impl Shell {
    pub(crate) fn act_on_sprint(
        &mut self,
        act: SprintAct,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if act.needs_jira() && self.is_offline() {
            return self.say(OFFLINE.into(), cx);
        }
        match act {
            SprintAct::Create => self.create_sprint(cx),
            SprintAct::Start(id) => self.start_sprint(id, window, cx),
            SprintAct::Complete(id) => self.complete_sprint(id, window, cx),
            SprintAct::Edit(id) => drop(self.edit_sprint(id, window, cx)),
            SprintAct::AddDates(id) => {
                if let Some(dialog) = self.edit_sprint(id, window, cx) {
                    dialog
                        .read(cx)
                        .focus_on(START)
                        .inspect(|it| it.focus(window, cx));
                }
            }
            SprintAct::Move(id, to) => self.move_sprint(id, to, cx),
            SprintAct::Workload(id) => self.show_workload(id, window, cx),
            SprintAct::Burndown(id) => self.sprint_report(Report::Burndown, id, window, cx),
            SprintAct::Report(id) => self.sprint_report(Report::Sprint, id, window, cx),
            SprintAct::Reopen(id) => {
                if let Some(board) = self.current_board() {
                    let site = &self.session().credentials.site;
                    cx.open_url(&report_url(site, board, id));
                }
            }
            SprintAct::Delete(id) => self.delete_sprint(id, window, cx),
        }
    }

    fn sprint(&self, id: u64) -> Option<Reference> {
        let store = self.copy.store.borrow();
        let all = store.as_ref()?.references(RefKind::Sprint).ok()?;
        all.into_iter().find(|it| it.id == id.to_string())
    }

    fn zone(&self) -> Tz {
        let store = self.copy.store.borrow();
        let zone = store.as_ref().and_then(|it| it.time_zone().ok()?);
        zone.unwrap_or(Tz::UTC)
    }

    /// The sprints of the open board: the open ones in its order, and the closed ones, the oldest
    /// first.
    fn sprints_here(&self, cx: &gpui_kit::App) -> (Vec<Sprint>, Vec<Sprint>) {
        let settings = self.board_area.read(cx).sprint_settings();
        let open = settings.map(|it| it.sprints.clone()).unwrap_or_default();
        let store = self.copy.store.borrow();
        let closed = store
            .as_ref()
            .zip(self.current_board())
            .and_then(|(store, board)| store.closed_sprints(board).ok());
        (open, closed.unwrap_or_default())
    }

    /// The name that the next sprint of this board gets.
    fn next_sprint_name(&self, cx: &gpui_kit::App) -> String {
        let (open, closed) = self.sprints_here(cx);
        // One of another board has a name in another row.
        let board = self.current_board().and_then(|id| id.parse().ok());
        let is_ours = |it: &&Sprint| Some(it.board) == board;
        let last = open.iter().rev().find(is_ours);
        let last = last.or_else(|| closed.iter().rev().find(is_ours));
        let taken: Vec<&str> = open.iter().chain(&closed).map(|it| &*it.name).collect();
        let space = self.space_of_board();
        let space = space.and_then(|id| self.space(&id)?.json["key"].as_str().map(String::from));
        let space = space.unwrap_or_default();
        let name = next_name(last.map(|it| &*it.name), &taken, &space);
        name.trim().into()
    }

    /// One press makes it. Its dates come when it starts, or before that with "Add dates".
    pub(crate) fn create_sprint(&mut self, cx: &mut Context<Self>) {
        let Some(board) = self.current_board().map(String::from) else {
            return;
        };
        let sprint = SprintForm {
            name: self.next_sprint_name(cx),
            ..SprintForm::default()
        };
        let title = format!("Create {}", sprint.name);
        let said = format!("Created {}", sprint.name);
        let change = SiteChange::CreateSprint { board, sprint };
        self.change_sprints(title, SprintAct::Create, change, Some(said), cx);
    }

    /// Changes the list of sprints without a dialog, one change at a time.
    /// `said` is for what may not be on screen.
    fn change_sprints(
        &mut self,
        title: String,
        act: SprintAct,
        change: SiteChange,
        said: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let area = self.board_area.clone();
        if area.read(cx).are_sprints_busy() {
            return;
        }
        area.update(cx, |area, cx| area.set_sprints_busy(Some(act), cx));
        let changing = self.change_site(title, change, cx);
        cx.spawn(async move |shell, cx| {
            let is_done = changing.await;
            area.update(cx, |area, cx| area.set_sprints_busy(None, cx));
            if let Some(said) = said.filter(|_| is_done) {
                let _ = shell.update(cx, |shell, cx| shell.notify(done(said), cx));
            }
        })
        .detach();
    }

    fn move_sprint(&mut self, id: u64, to: To, cx: &mut Context<Self>) {
        let order = self.board_area.read(cx).future_order(id);
        let (Some((order, at)), Some(sprint)) = (order, self.sprint(id)) else {
            return;
        };
        let (swaps, board) = (swaps(&order, at, to), self.current_board());
        if let Some(board) = board.map(String::from).filter(|_| !swaps.is_empty()) {
            let change = SiteChange::MoveSprint { board, id, swaps };
            let title = format!("Move {}", sprint.name);
            self.change_sprints(title, SprintAct::Move(id, to), change, None, cx);
        }
    }

    /// The start and end of a sprint that starts now: as long as someone planned it, or else as
    /// long as the last one.
    fn suggested(&self, from: &SprintForm, cx: &gpui_kit::App) -> (DateTime<Utc>, DateTime<Utc>) {
        let (open, closed) = self.sprints_here(cx);
        let last = open.iter().filter(|it| it.active);
        let last = last.chain(closed.iter().rev()).map(|it| SprintForm {
            start: it.start,
            end: it.end,
            ..SprintForm::default()
        });
        let is_planned = |it: &SprintForm| it.start.is_some() && it.end.is_some();
        let like = std::iter::once(from.clone()).chain(last).find(is_planned);
        let now = Utc::now().with_nanosecond(0).unwrap_or_else(Utc::now);
        suggest(like.as_ref(), now, self.zone())
    }

    pub(crate) fn edit_sprint(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<WaitingDialog>> {
        let sprint = self.sprint(id)?;
        let (from, zone) = (SprintForm::of(&sprint.json), self.zone());
        // Without dates, choosing a start is enough.
        let (start, end) = match (from.start, from.end) {
            (None, None) => {
                let (start, end) = self.suggested(&from, cx);
                (Some(start), Some(end))
            }
            dates => dates,
        };
        let state = sprint.json["state"].as_str();
        let form = Form {
            title: format!("Edit {}", from.name),
            button: "Save",
            is_danger: false,
            about: None,
            // Jira wants both for an active one.
            rows: rows(
                &from,
                &weeks(start, end, zone),
                state != Some("closed"),
                state == Some("active"),
            ),
        };
        let make = move |values: &Values| SiteChange::EditSprint {
            id,
            from: from.clone(),
            to: form_of(values, &from),
        };
        let space = self.space_of_board().unwrap_or_default();
        let done = |_: &mut Shell, _, _: &Values, _: &mut Window, _: &mut Context<_>| {};
        let dialog = self.ask_with(&space, form, follows(zone), make, done, window, cx);
        dialog.update(cx, |dialog, _| dialog.check_with(wrong_dates));
        Some(dialog)
    }

    pub(crate) fn start_sprint(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.board_area.read(cx).list_of_sprint(id);
        let (Some(sprint), Some((list, _))) = (self.sprint(id), list) else {
            return;
        };
        let count = list.count();
        if count == 0 {
            return self.say(
                "Add work items to this sprint before you start it".into(),
                cx,
            );
        }
        let (from, zone) = (SprintForm::of(&sprint.json), self.zone());
        let (open, _) = self.sprints_here(cx);
        let active: Vec<&str> = open
            .iter()
            .filter(|it| it.active && it.id != id)
            .map(|it| &*it.name)
            .collect();
        let (start, end) = self.suggested(&from, cx);
        let mut about = vec![format!("{} in this sprint.", work_items(count))];
        about.extend(from.start.map(|it| format!("Planned for {}.", day(it))));
        about.extend(match active.as_slice() {
            [] => None,
            [one] => Some(format!("{one} is still active.")),
            all => Some(format!("{} are still active.", all.join(", "))),
        });
        let now = SprintForm {
            start: Some(start),
            end: Some(end),
            ..from.clone()
        };
        let form = Form {
            title: format!("Start {}", from.name),
            button: "Start",
            is_danger: false,
            about: Some(about.join("\n")),
            rows: rows(&now, &weeks(now.start, now.end, zone), true, true),
        };
        let make = move |values: &Values| SiteChange::StartSprint {
            id,
            from: from.clone(),
            to: form_of(values, &from),
        };
        let board = self.current_board().map(String::from);
        let done = move |shell: &mut Shell,
                         _,
                         values: &Values,
                         window: &mut Window,
                         cx: &mut Context<_>| {
            shell.notify(done(format!("Started {}", text(values, NAME))), cx);
            if let Some(board) = board.clone() {
                shell.go(Screen::Board(board), window, cx);
            }
        };
        let space = self.space_of_board().unwrap_or_default();
        let dialog = self.ask_with(&space, form, follows(zone), make, done, window, cx);
        dialog.update(cx, |dialog, _| dialog.check_with(wrong_dates));
    }

    pub(crate) fn complete_sprint(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let area = self.board_area.read(cx);
        let settings = area.sprint_settings();
        let (Some(sprint), Some((work, elsewhere)), Some(settings)) =
            (self.sprint(id), area.completing(id), settings)
        else {
            return;
        };
        let last = last_column(&settings.columns).to_vec();
        let future = settings.sprints.iter().filter(|it| !it.active);
        let sprints = future.map(|it| Named {
            id: it.id.to_string().into(),
            name: it.name.as_str().into(),
        });
        let new = SprintForm {
            name: self.next_sprint_name(cx),
            ..SprintForm::default()
        };
        let choice = |id: &str, name: String| Named {
            id: id.into(),
            name: name.into(),
        };
        let choices: Vec<Named> = sprints
            .chain([
                choice(BACKLOG, "Backlog".into()),
                choice(NEW, format!("New sprint ({})", new.name)),
            ])
            .collect();
        let is_stopped = !work.half_done.is_empty();
        let mut about = vec![match work.open.len() {
            0 => format!("{} done.", work_items(work.done)),
            open => format!("{} done, {open} open.", work_items(work.done)),
        }];
        if elsewhere > 0 {
            about.push("Work of other boards in this sprint goes to the backlog.".into());
        }
        let rows = match work.open.is_empty() || is_stopped {
            true => Vec::new(),
            false => vec![Row::choice(OPEN_TO, "Move open work items to", choices)],
        };
        let form = Form {
            title: format!("Complete {}", sprint.name),
            button: "Complete",
            is_danger: false,
            about: (!is_stopped).then(|| about.join("\n")),
            rows,
        };
        let Some(board) = self.current_board().map(String::from) else {
            return;
        };
        let (open, on) = (work.open, board.clone());
        let make = move |values: &Values| SiteChange::CompleteSprint {
            id,
            board: on.clone(),
            last: last.clone(),
            open: open.clone(),
            to: match chosen(values, OPEN_TO).as_deref() {
                Some(NEW) => OpenWork::New(new.clone()),
                Some(id) => id.parse().map_or(OpenWork::Backlog, OpenWork::Sprint),
                None => OpenWork::Backlog,
            },
        };
        let name = sprint.name.clone();
        let done =
            move |shell: &mut Shell, _, _: &Values, _: &mut Window, cx: &mut Context<Shell>| {
                shell.is_completed(id, &name, &board, cx);
                shell.read_releasing(cx);
            };
        let space = self.space_of_board().unwrap_or_default();
        let dialog = self.ask(&space, form, make, done, window, cx);
        self.count_edits(&dialog, id, cx);
        if is_stopped {
            let why = "These work items are done, but have open sub-tasks. Finish those first.";
            dialog.update(cx, |dialog, _| dialog.stopped_by(why, work.half_done));
        }
    }

    /// Has a dialog say how many edits of a sprint are still on their way.
    fn count_edits(
        &self,
        dialog: &gpui_kit::Entity<crate::waiting_dialog::WaitingDialog>,
        sprint: u64,
        cx: &mut Context<Self>,
    ) {
        let (copy, area) = (self.copy.clone(), self.board_area.clone());
        let count = move |cx: &gpui_kit::App| {
            let store = copy.store.borrow();
            let field = area.read(cx).names().and_then(|it| it.sprint_field());
            let count = store.as_ref().map(|it| it.edits_in_sprint(sprint, field));
            // It is only something to read.
            count.and_then(Result::ok).unwrap_or_default()
        };
        dialog.update(cx, |dialog, _| dialog.waits_for(count));
    }

    /// Says so, with the way to its report.
    fn is_completed(&mut self, id: u64, name: &str, board: &str, cx: &mut Context<Self>) {
        let said = format!("Completed {name}");
        let has_report = {
            let store = self.copy.store.borrow();
            let settings = store.as_ref().and_then(|it| it.board_settings(board).ok()?);
            settings.is_some_and(|settings| {
                let all = reports::reports(&settings, true, true);
                all.iter().any(|it| it.report == Report::Sprint)
            })
        };
        if !has_report {
            return self.notify(done(said), cx);
        }
        let to = report(Report::Sprint, id, board);
        let shell = cx.weak_entity();
        let note = done(said).action(move |_: &mut Notification, _, cx| {
            let (shell, to) = (shell.clone(), to.clone());
            Button::new("view-sprint-report")
                .label("View sprint report")
                .on_click(cx.listener(move |note, _, window, cx| {
                    note.dismiss(window, cx);
                    let (shell, to) = (shell.clone(), to.clone());
                    window.defer(cx, move |window, cx| {
                        let _ = shell.update(cx, |shell, cx| shell.go(to, window, cx));
                    });
                }))
        });
        // After the action, which turns it off.
        self.notify(note.autohide(true), cx);
    }

    fn sprint_report(
        &mut self,
        what: Report,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(board) = self.current_board() {
            self.go(report(what, id, board), window, cx);
        }
    }

    pub(crate) fn delete_sprint(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sprint) = self.sprint(id) else {
            return;
        };
        let list = self.board_area.read(cx).list_of_sprint(id);
        let count = list.map_or(0, |(list, _)| list.count());
        let about = match (&sprint.json["state"], count) {
            (state, _) if state == "closed" => {
                "Its work items stay as they are, but its reports are gone. This can't be undone."
                    .into()
            }
            (_, 0) => "This can't be undone.".into(),
            (_, 1) => "Its work item goes to the backlog. This can't be undone.".into(),
            (_, count) => {
                let items = work_items(count);
                format!("Its {items} go to the backlog. This can't be undone.")
            }
        };
        let form = Form {
            title: format!("Delete {}?", sprint.name),
            button: "Delete",
            is_danger: true,
            about: Some(about),
            rows: Vec::new(),
        };
        let said = format!("Deleted {}", sprint.name);
        let gone =
            move |shell: &mut Shell, _, _: &Values, _: &mut Window, cx: &mut Context<Shell>| {
                shell.notify(done(said.clone()), cx);
            };
        let make = move |_: &Values| SiteChange::DeleteSprint { id };
        let dialog = self.ask("", form, make, gone, window, cx);
        self.count_edits(&dialog, id, cx);
    }

    /// Everyone with work in a sprint.
    fn show_workload(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((list, field)) = self.board_area.read(cx).list_of_sprint(id) else {
            return;
        };
        let title = format!("Workload of {}", list.name);
        let people = std::rc::Rc::new(list.people);
        window.open_dialog(cx, move |dialog, _, cx| {
            // The same columns for everyone and for the total.
            let numbers = |load: &Load| {
                let estimate = field.as_deref();
                let estimate = estimate.map(|it| crate::board::amount(load.estimate, it));
                let all = std::iter::once(work_items(load.items)).chain(estimate);
                all.map(|it| div().min_w_24().whitespace_nowrap().text_right().child(it))
                    .collect::<Vec<_>>()
            };
            let line = |at: usize, load: &Load| {
                let who = load.person.as_ref().map(|it| SharedString::from(&*it.name));
                let shown = who.clone().unwrap_or("Unassigned".into());
                h_flex()
                    .id(("load", at))
                    .role(Role::Row)
                    .aria_label(load_text(load, field.as_deref()))
                    .test_support()
                    .h_9()
                    .gap_2()
                    .text_sm()
                    .child(person(who, cx).of(load.person.as_ref().map(|it| it.id.to_string())))
                    .child(div().flex_1().min_w_0().child(name("name", shown)))
                    .children(numbers(load))
            };
            let lines: Vec<_> = people
                .iter()
                .enumerate()
                .map(|(at, it)| line(at, it))
                .collect();
            let total = Load {
                person: None,
                items: people.iter().map(|it| it.items).sum(),
                estimate: people.iter().map(|it| it.estimate).sum(),
            };
            let sum = load_text(&total, field.as_deref());
            let sum = sum.replacen("Unassigned", "Total", 1);
            let sum = h_flex()
                .id("load-total")
                .role(Role::Note)
                .aria_label(sum.clone())
                .test_support()
                .pt_2()
                .border_t_1()
                .border_color(cx.roles().line)
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .gap_2()
                .child(div().flex_1().child("Total"))
                .children(numbers(&total));
            let content = match people.is_empty() {
                true => div()
                    .text_sm()
                    .child("Nobody has work in this sprint yet.")
                    .into_any_element(),
                false => v_flex()
                    .gap_2()
                    .child(
                        v_flex()
                            .id("loads")
                            .role(Role::Table)
                            .aria_label("Workload")
                            .max_h(px(360.))
                            .children(lines)
                            .overflow_y_scrollbar(),
                    )
                    .child(sum)
                    .into_any_element(),
            };
            dialog
                .bg(cx.roles().menu)
                .title(title.clone())
                .entrance(DialogEntrance::None)
                .w(px(480.))
                .child(content)
        });
    }

    /// Whether someone deleted the sprint of a row, or completed it elsewhere with nothing left to
    /// move.
    pub(crate) fn is_completed_elsewhere(&self, row: &Unfinished) -> bool {
        let SiteChange::CompleteSprint { id, to, open, .. } = &row.change else {
            return false;
        };
        let has_work = !row.open.is_empty() || !open.is_empty();
        let store = self.copy.store.borrow();
        // An unreadable copy says nothing about the sprint.
        let Some(Ok(all)) = store.as_ref().map(|it| it.references(RefKind::Sprint)) else {
            return false;
        };
        match all.iter().find(|it| it.id == id.to_string()) {
            Some(sprint) if sprint.json["state"] == "closed" => {
                !has_work || matches!(to, OpenWork::Backlog)
            }
            Some(_) => false,
            None => true,
        }
    }

    /// What the line above the board says about a sprint that isn't completed yet, and what
    /// someone can do about it. `is_busy` while Jirst goes on with it.
    pub(crate) fn completing_text(
        &self,
        row: &Unfinished,
        is_busy: bool,
    ) -> Option<(String, &'static str)> {
        let SiteChange::CompleteSprint { id, to, open, .. } = &row.change else {
            return None;
        };
        let sprint = self.sprint(*id);
        let is_closed = sprint
            .as_ref()
            .is_some_and(|it| it.json["state"] == "closed");
        let name = sprint.map_or("The sprint".into(), |it| it.name);
        let to = match to {
            OpenWork::Backlog => None,
            OpenWork::Sprint(id) => self.sprint(*id).map(|it| it.name),
            OpenWork::New(form) => Some(form.name.clone()),
        };
        // Jira's list and that of the dialog overlap.
        let mut open = [&*row.open, open].concat();
        open.sort_unstable();
        open.dedup();
        let to = to.filter(|_| is_closed && !open.is_empty());
        let leave = match is_closed {
            true => "Leave in backlog",
            false => "Leave active",
        };
        let reason = match &row.stuck {
            Some(Stuck::Refused { reason }) => format!(" {reason}"),
            _ => String::new(),
        };
        let is_stuck = row.stuck.is_some() && !is_busy;
        let text = match to {
            Some(to) if is_stuck => {
                format!("{name} is completed, but its open work isn't in {to} yet.{reason}")
            }
            None if is_stuck && is_closed => {
                format!("{name} is completed, but its open work isn't moved yet.{reason}")
            }
            None if is_stuck => format!("{name} wasn't completed.{reason}"),
            Some(to) => format!("Moving {} to {to}…", work_items(open.len())),
            None => format!("Completing {name}…"),
        };
        Some((text, leave))
    }
}

fn report(what: Report, sprint: u64, board: &str) -> Screen {
    Screen::Reports {
        board: board.into(),
        report: Some(what),
        about: Some(Subject::Sprint(sprint)),
    }
}

#[cfg(test)]
mod tests {
    use chrono_tz::Europe::Amsterdam;

    use super::*;

    #[test]
    fn lengths_of_a_sprint() {
        let at = |text: &str| Some(text.parse().unwrap());
        let weeks = |start, end| weeks(start, end, Amsterdam);
        let start = at("2026-03-20T08:00:00Z");
        // The clock changes in between, and seconds don't count.
        assert_eq!(weeks(start, at("2026-04-03T07:00:30Z")), "2");
        assert_eq!(weeks(start, at("2026-03-27T08:00:00Z")), "1");
        assert_eq!(weeks(start, at("2026-03-30T08:00:00Z")), OWN);
        assert_eq!(weeks(start, None), OWN);
    }

    #[test]
    fn who_changes_places() {
        let order = [6, 7, 8, 9];
        assert_eq!(swaps(&order, 2, To::Top), [7, 6]);
        assert_eq!(swaps(&order, 2, To::Up), [7]);
        assert_eq!(swaps(&order, 1, To::Bottom), [8, 9]);
        assert!(swaps(&order, 3, To::Down).is_empty());
    }
}
