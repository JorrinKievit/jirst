//! Changes to dashboards that Jira doesn't have yet. They are stored, and go one after the other,
//! also when nobody looks at the dashboard any more.

use std::time::Duration;

use chrono::{DateTime, Local, Utc};
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, IntoElement, Role, Task, Window,
    base::TestSupportExt,
    component::{Disableable, Sizable, button::Button, h_flex, v_flex},
    div,
    prelude::*,
    px,
};
use jirst_core::site_changes::{ChangeError, SiteChange, Waiting};

use super::page::DashboardPage;
use crate::{
    edit::pending::MAY_BE_THERE,
    shell::{Shell, Status, ago},
    theme::ActiveRoles,
    ui::{clamped, name},
    waiting_dialog::failed_note,
};

/// How long after a try without an answer the next one goes. After each one it's twice as long.
const AGAIN: Duration = Duration::from_secs(10);
const LONGEST: Duration = Duration::from_secs(300);

#[derive(Default)]
pub(crate) struct Sending {
    /// What the local copy has, the oldest first.
    pub rows: Vec<Waiting>,
    /// The one that is on its way to Jira.
    going: Option<i64>,
    failed: Option<Failed>,
    again: Option<Task<()>>,
}

/// The one that didn't go the last time.
struct Failed {
    id: i64,
    tries: u32,
    why: &'static str,
    next: DateTime<Utc>,
    /// Nothing says that it has to wait.
    can_hurry: bool,
}

type Answer = Result<Option<String>, ChangeError>;

/// Handles what Jira said. Not from the shell, because the pages ask it things.
fn answered(
    shell: &Entity<Shell>,
    row: &Waiting,
    answer: Answer,
    window: &mut Window,
    cx: &mut App,
) {
    if let Err(error) = &answer
        && error.may_work_later()
    {
        return shell.update(cx, |shell, cx| shell.wait_to_send(row.id, error, cx));
    }
    let made = answer
        .as_ref()
        .ok()
        .and_then(|id| id.as_ref()?.parse().ok());
    let pages = shell.read(cx).pages_of(&row.dashboard, cx);
    for page in &pages {
        // Before it is forgotten, so what comes in counts as our own change.
        page.update(cx, |page, cx| page.read(window, cx));
    }
    let is_kept = shell.update(cx, |shell, cx| {
        let forgotten = shell
            .copy
            .store
            .borrow_mut()
            .as_mut()
            .map(|store| match &answer {
                Ok(_) => store.finish_waiting(row, made),
                Err(_) => store.refuse_waiting(row),
            });
        match forgotten {
            Some(Ok(())) => {}
            // Doing it again does no harm.
            Some(Err(error)) => {
                shell.wait_to_send(row.id, &error.into(), cx);
                return true;
            }
            // The next window goes on with it.
            None => return true,
        }
        if let Err(error) = &answer {
            shell.notify(failed_note(error).title(row.title.clone()), cx);
        }
        shell.sending.going = None;
        shell.read_waiting(cx);
        false
    });
    if is_kept {
        return;
    }
    for page in &pages {
        page.update(cx, |page, cx| page.answered(row.id, made, window, cx));
    }
    shell.update(cx, |shell, cx| shell.send_waiting(cx));
}

impl Shell {
    /// The pages of dashboards that are open, also on a wallboard.
    pub(super) fn all_pages(&self, cx: &App) -> Vec<Entity<DashboardPage>> {
        let on_wall = self.wallboard.iter();
        let on_wall = on_wall.flat_map(|it| it.read(cx).pages().collect::<Vec<_>>());
        self.screens.dashboard_pages().chain(on_wall).collect()
    }

    fn pages_of(&self, dashboard: &str, cx: &App) -> Vec<Entity<DashboardPage>> {
        let mut pages = self.all_pages(cx);
        pages.retain(|it| it.read(cx).id() == dashboard);
        pages
    }

    /// There is a connection again, so nothing has to wait for its next try.
    pub(crate) fn send_waiting_now(&mut self, cx: &mut Context<Self>) {
        self.sending.again = None;
        self.send_waiting(cx);
    }

    /// Reads what waits from the local copy. Keeps what it had when that doesn't work, and says so.
    pub(crate) fn read_waiting(&mut self, cx: &mut Context<Self>) -> bool {
        let rows = self.copy.store.borrow().as_ref().map(|it| it.waiting());
        let Ok(rows) = rows.unwrap_or(Ok(Vec::new())) else {
            return false;
        };
        self.sending.rows = rows;
        self.refresh_status(cx);
        cx.notify();
        true
    }

    /// Sends the oldest one, and after its answer the next.
    // ponytail: one that Jira keeps failing on holds up those of other dashboards too, until
    // someone discards it. A queue per dashboard when that turns out to happen.
    pub(crate) fn send_waiting(&mut self, cx: &mut Context<Self>) {
        // After it is closed, the next window goes on with them.
        let is_closed = self.copy.store.borrow().is_none();
        let waits = self.sending.going.is_some() || self.sending.again.is_some();
        if waits || is_closed || self.is_offline() {
            return;
        }
        // Something else can have made one of them old.
        if !self.read_waiting(cx) {
            // What it had can be done already.
            return self.send_later(AGAIN, cx);
        }
        let Some(row) = self.sending.rows.first().cloned() else {
            return;
        };
        self.sending.going = Some(row.id);
        let questions = self.editing.questions.clone();
        let change = row.change.clone();
        let asking =
            cx.background_spawn(
                async move { questions.ok_or(ChangeError::Offline)?.change(&change) },
            );
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let answer = asking.await;
            let _ = window.update(cx, |_, window, cx| {
                if let Some(shell) = this.upgrade() {
                    answered(&shell, &row, answer, window, cx);
                }
            });
        })
        .detach();
    }

    fn send_later(&mut self, wait: Duration, cx: &mut Context<Self>) {
        self.sending.again = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |shell, cx| shell.send_waiting_now(cx));
        }));
    }

    fn wait_to_send(&mut self, id: i64, error: &ChangeError, cx: &mut Context<Self>) {
        self.sending.going = None;
        let before = self.sending.failed.as_ref().filter(|it| it.id == id);
        let tries = before.map_or(0, |it| it.tries + 1);
        let longer = LONGEST.min(AGAIN * 2u32.pow(tries.min(5)));
        let now = Utc::now();
        let (why, wait, can_hurry) = match error {
            ChangeError::SlowDown { until } => ("Jira asked us to wait", Some(*until), false),
            ChangeError::Unsure { again_at } => ("Jira hasn't answered", Some(*again_at), false),
            ChangeError::SignIn => ("Jira didn't accept your token", None, false),
            ChangeError::Store(_) => ("Jirst can't save this now", None, true),
            _ => ("Jira doesn't answer", None, true),
        };
        let wait = wait.map(|until| (until - now).to_std().unwrap_or_default());
        let wait = wait.unwrap_or(longer);
        self.sending.failed = Some(Failed {
            id,
            tries,
            why,
            next: now + wait,
            can_hurry,
        });
        self.send_later(wait, cx);
        cx.notify();
    }

    fn discard_waiting(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let rows = &self.sending.rows;
        let at = rows.iter().position(|it| it.id == id);
        let Some(at) = at.filter(|_| self.sending.going != Some(id)) else {
            return;
        };
        let row = rows[at].clone();
        self.keep_in_list(window, cx);
        let gone = self
            .copy
            .store
            .borrow_mut()
            .as_mut()
            .map(|it| it.refuse_waiting(&row));
        if let Some(Err(error)) = gone {
            return self.notify(failed_note(&error.into()).title(row.title), cx);
        }
        self.read_waiting(cx);
        let (window, pages) = (self.window, self.pages_of(&row.dashboard, cx));
        // The pages ask the shell things.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                for page in pages {
                    page.update(cx, |page, cx| page.answered(id, None, window, cx));
                }
            });
        });
        if at == 0 {
            // The others only waited for this one.
            self.sending.again = None;
        }
        self.send_waiting(cx);
    }

    /// Those that wait, as rows in the list of pending edits, below as many others.
    pub(crate) fn waiting_rows(&self, above: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (roles, now) = (cx.roles(), Utc::now());
        let (line, muted) = (roles.line, roles.text_muted);
        let names = self.copy.store.borrow();
        let names = names.as_ref().and_then(|it| it.dashboards().ok());
        let names = names.unwrap_or_default();
        let rows = self.sending.rows.iter().enumerate().map(|(at, row)| {
            let is_going = self.sending.going == Some(row.id);
            let dashboard = names.iter().find(|it| it.id == row.dashboard);
            let dashboard = dashboard.map_or("Dashboard", |it| &it.name).to_string();
            let failed = self.sending.failed.as_ref();
            let failed = failed.filter(|it| it.id == row.id);
            let state = match (&self.status, failed) {
                _ if is_going => "Sending…".to_string(),
                (Status::Offline, _) => "Waiting for a connection".into(),
                (Status::SignInNeeded, _) => "Waiting until you sign in again".into(),
                (_, Some(failed)) => {
                    let next = failed.next.with_timezone(&Local).format("%H:%M");
                    format!("{}. Trying again at {next}", failed.why)
                }
                _ if at > 0 => "Goes after another change".into(),
                _ => "Waiting".into(),
            };
            // Beside the button that would take it back.
            let is_new = matches!(row.change, SiteChange::AddGadget { .. });
            let mut more = Vec::new();
            if failed.is_some() && is_new {
                more.push(MAY_BE_THERE.to_string());
            }
            let all = &self.sending.rows;
            match all.iter().filter(|it| it.goes_with(row)).count() {
                0 => {}
                1 => more.push("Discard also takes back a later move".into()),
                count => more.push(format!("Discard also takes back {count} later moves")),
            }
            let id = row.id;
            // They stay while it is sent, or the keyboard would lose them each time.
            let button = |key: &'static str, label: &'static str| {
                Button::new((key, id as u64))
                    .small()
                    .label(label)
                    .accessibility_label(format!("{label}: {}", row.title))
                    .disabled(is_going)
            };
            let can_hurry = failed.is_some_and(|it| it.can_hurry) && !self.is_offline();
            let try_now = can_hurry.then(|| {
                button("try-waiting", "Try now").on_click(cx.listener(|this, _, window, cx| {
                    this.keep_in_list(window, cx);
                    this.send_waiting_now(cx);
                }))
            });
            let discard = button("discard-waiting", "Discard").on_click(
                cx.listener(move |this, _, window, cx| this.discard_waiting(id, window, cx)),
            );
            let said = std::iter::once(&state).chain(&more);
            let said = said.cloned().collect::<Vec<_>>().join(". ");
            let head = h_flex()
                .gap_2()
                .text_xs()
                .text_color(muted)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name("dashboard", dashboard.clone())),
                )
                .child(div().flex_shrink_0().child(ago(row.made, now)));
            let foot = h_flex()
                .flex_wrap()
                .gap_2()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(160.))
                        .child(state)
                        .children(more),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1()
                        .children(try_now)
                        .child(discard),
                );
            v_flex()
                .id(("waiting", id as u64))
                .role(Role::ListItem)
                .aria_label(format!("{dashboard}, {}. {said}", row.title))
                .test_support()
                .p_2()
                .gap_1()
                .text_sm()
                .when(above + at > 0, |row| row.border_t_1().border_color(line))
                .child(head)
                .child(clamped("change", row.title.clone(), 3))
                .child(foot)
                .into_any_element()
        });
        rows.collect()
    }
}
