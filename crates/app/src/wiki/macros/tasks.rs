//! Reports about action items. Those of others are asked while someone looks, and a press on a box
//! ticks one on its own page.

use std::{collections::HashMap, rc::Rc, sync::Arc, time::Duration};

use chrono::{Local, Utc};
use gpui_kit::{
    AnyElement, Context, ElementId, Role, Task,
    accesskit::Toggled,
    assets::IconName,
    base::TestSupportExt,
    component::{ActiveTheme, Icon, h_flex, tooltip::Tooltip, v_flex},
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{Block, Macro},
    wiki::{
        Asked, Of, Task as ActionItem,
        macros::{TaskNews, TaskTable},
        tasks::{TaskKey, TaskRow},
    },
};

use super::{MacroView, Ready, Works, fallback};
use crate::{
    releases,
    theme::{ActiveRoles, ring},
    wiki::tasks::{self, no_tick},
};

/// How long an answer of Confluence counts.
const KEPT: Duration = Duration::from_secs(60);

/// What the reports of one page know.
#[derive(Default)]
pub struct Reports {
    pub news: TaskNews,
    asked: HashMap<Of, State>,
    asking: Option<Task<()>>,
    /// How often a tick arrived. An answer to a question from before that is old.
    arrivals: usize,
    /// Ticks that the copy doesn't have yet, each with the number of its press.
    pressed: HashMap<TaskKey, (bool, u64)>,
    presses: u64,
    /// These are in the copy now, and whether what is worked out began after that.
    saved: Vec<(TaskKey, u64, bool)>,
}

/// How far Confluence is with one question.
struct State {
    trouble: Option<Asked>,
    is_due: bool,
    /// Until it is due.
    _rest: Task<()>,
}

impl Reports {
    /// Nothing stays of what this person may not see.
    pub fn forget(&mut self) {
        self.news.answers.clear();
        self.asked.clear();
    }

    /// The connection is back.
    pub fn is_back(&mut self) {
        let all = self.asked.values_mut();
        all.filter(|it| it.trouble.is_some())
            .for_each(|it| it.is_due = true);
    }

    pub fn starts(&mut self) {
        self.saved.iter_mut().for_each(|it| it.2 = true);
    }

    /// What began at `starts` is worked out, or it failed.
    pub fn ends(&mut self, is_right: bool) {
        if !is_right {
            return self.saved.iter_mut().for_each(|it| it.2 = false);
        }
        for (key, press, _) in self.saved.extract_if(.., |it| it.2) {
            if self.pressed.get(&key).is_some_and(|it| it.1 == press) {
                self.pressed.remove(&key);
            }
        }
    }

    /// Gives the ticks that wait now.
    pub fn settle(&mut self, waits: HashMap<TaskKey, Option<bool>>) {
        if self.news.settle(waits, Utc::now()) {
            self.arrivals += 1;
            // Someone can have taken one back too, so Confluence says how it is.
            self.asked.values_mut().for_each(|it| it.is_due = true);
        }
    }

    fn is_done(&self, row: &TaskRow) -> bool {
        let pressed = self.pressed.get(&row.task.key());
        pressed.map_or(row.task.done, |it| it.0)
    }

    /// The first of these that has no answer, or an old one, and why.
    fn trouble(&self, of: &[Of]) -> (bool, Option<&Asked>) {
        let is_asked = of.iter().all(|it| self.news.answers.contains_key(it));
        let mut all = of.iter().filter_map(|it| self.asked.get(it));
        (is_asked, all.find_map(|it| it.trouble.as_ref()))
    }
}

impl Works {
    fn renew_reports(&mut self, cx: &mut Context<Self>) {
        for one in &mut self.all {
            if matches!(one.ready.as_deref(), Some(Ready::Tasks(_))) {
                (one.is_stale, one.is_near) = (true, false);
            }
        }
        cx.notify();
    }

    /// Something was ticked, here or elsewhere.
    pub(super) fn ticks_changed(&mut self, cx: &mut Context<Self>) {
        self.renew_reports(cx);
    }

    /// Asks Confluence for what this report is about, when that is due. One after the other.
    pub(super) fn ask_tasks(&mut self, table: &TaskTable, cx: &mut Context<Self>) {
        let is_due = |it: &&Of| self.reports.asked.get(it).is_none_or(|it| it.is_due);
        let due: Vec<Of> = table.of.iter().filter(is_due).cloned().collect();
        if self.reports.asking.is_some() || due.is_empty() {
            return;
        }
        let shell = self.shell.upgrade();
        let Some(around) = shell.and_then(|it| it.read(cx).ask_around()) else {
            for of in due {
                self.rest(of, Some(Asked::Offline), cx);
            }
            return;
        };
        let away = self.copy.away();
        self.reports.asking = Some(cx.spawn(async move |this, cx| {
            for of in due {
                let Ok(began) = this.read_with(cx, |it, _| (it.round, it.reports.arrivals)) else {
                    return;
                };
                let (around, away, asked) = (around.clone(), away.clone(), of.clone());
                let answer = cx.background_spawn(async move { tasks::ask(&*around, away, &asked) });
                let answer = answer.await;
                let _ = this.update(cx, |this, cx| {
                    if began == (this.round, this.reports.arrivals) {
                        this.answered(of, answer, cx);
                    }
                });
            }
            let _ = this.update(cx, |this, cx| {
                this.reports.asking = None;
                cx.notify();
            });
        }));
    }

    fn answered(&mut self, of: Of, answer: Result<Vec<ActionItem>, Asked>, cx: &mut Context<Self>) {
        let trouble = match answer {
            Ok(tasks) => {
                self.reports.news.answers.insert(of.clone(), tasks.into());
                None
            }
            Err(why) => {
                if matches!(why, Asked::Gone | Asked::NotAllowed) {
                    self.reports.news.answers.remove(&of);
                }
                Some(why)
            }
        };
        self.rest(of, trouble, cx);
        self.renew_reports(cx);
    }

    /// The next time is in a minute, when someone still looks.
    fn rest(&mut self, of: Of, trouble: Option<Asked>, cx: &mut Context<Self>) {
        let next = of.clone();
        let rest = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(KEPT).await;
            let _ = this.update(cx, |this: &mut Works, cx| {
                if let Some(state) = this.reports.asked.get_mut(&next) {
                    state.is_due = true;
                    cx.notify();
                }
            });
        });
        let state = State {
            trouble,
            is_due: false,
            _rest: rest,
        };
        self.reports.asked.insert(of, state);
    }

    fn ask_tasks_again(&mut self, cx: &mut Context<Self>) {
        for state in self.reports.asked.values_mut() {
            if state.trouble.take().is_some() {
                state.is_due = true;
            }
        }
        cx.notify();
    }

    /// It shows at once and stays in its place, so another press takes it back.
    fn tick(&mut self, row: &TaskRow, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        if let Some(why) = no_tick(row) {
            return cx.defer(move |cx| {
                let _ = shell.update(cx, |shell, cx| shell.say(why.into(), cx));
            });
        }
        let (key, done) = (row.task.key(), !self.reports.is_done(row));
        let words = row.words.clone();
        self.reports.news.kept.insert(row.task.id);
        self.reports.presses += 1;
        let press = self.reports.presses;
        self.reports.pressed.insert(key.clone(), (done, press));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let ticking = shell.update(cx, |shell, cx| {
                shell.tick_task(key.clone(), done, &words, cx)
            });
            let is_ticked = match ticking {
                Ok(ticking) => ticking.await,
                Err(_) => false,
            };
            let _ = this.update(cx, |this, cx| {
                if is_ticked {
                    // It can be in Confluence before the copy is read again.
                    this.reports.news.waited.insert(key.clone(), done);
                }
                this.reports.saved.push((key, press, false));
                this.renew_reports(cx);
            });
        })
        .detach();
    }
}

/// Whether this can be a task report.
pub fn is_report(it: &Macro) -> bool {
    it.key == "tasks-report-macro"
}

impl MacroView {
    pub(super) fn draw_tasks(
        &mut self,
        of: &Rc<Ready>,
        it: &TaskTable,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let table = self.draw_table(of, &it.table, cx);
        let (is_asked, trouble) = self.works.read(cx).reports.trouble(&it.of);
        let note = match (is_asked, trouble) {
            (true, None) => None,
            (true, Some(why)) => Some(format!("Not up to date: {why}")),
            (false, None) => {
                Some("Only tasks that you have or gave, until Confluence answers".to_string())
            }
            (false, Some(why)) => Some(format!("Only tasks that you have or gave. {why}.")),
        };
        let again = trouble.is_some().then(|| {
            fallback::again_button(cx)
                .track_focus(&self.again)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.works.update(cx, |works, cx| works.ask_tasks_again(cx));
                }))
        });
        let note = note.map(|note| {
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(self.note("tasks-note", note, cx))
                .children(again)
        });
        v_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .child(table)
            .children(note)
            .into_any_element()
    }

    /// Whether "Try again" shows below this report.
    pub(super) fn has_trouble(&self, it: &TaskTable, cx: &Context<Self>) -> bool {
        self.works.read(cx).reports.trouble(&it.of).1.is_some()
    }

    /// An action item with its box.
    pub(super) fn task_cell(
        &self,
        id: usize,
        row: &Arc<TaskRow>,
        blocks: &[Block],
        cx: &Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let is_done = self.works.read(cx).reports.is_done(row);
        let why = no_tick(row);
        let (icon, colour) = match (is_done, why) {
            (true, None) => (IconName::SquareCheck, roles.accent_text),
            (false, None) => (IconName::Square, roles.line_input),
            (true, Some(_)) => (IconName::SquareCheck, roles.text_muted),
            (false, Some(_)) => (IconName::Square, roles.text_muted),
        };
        let words = match row.words.is_empty() {
            true => "Without words".to_string(),
            false => row.words.clone(),
        };
        let ticked = row.clone();
        let mark = h_flex()
            .id(ElementId::from(format!("report-tick-{}", row.task.id)))
            .role(Role::CheckBox)
            .aria_label(words)
            .aria_toggled(match is_done {
                true => Toggled::True,
                false => Toggled::False,
            })
            .tab_index(0)
            .flex_shrink_0()
            // As high as a line, and easier to hit.
            .h_5()
            .px_1()
            .mx(px(-4.))
            .rounded(cx.theme().radius)
            .when(why.is_none(), |it| {
                it.cursor_pointer().hover(move |it| it.bg(roles.hover))
            })
            .focus_visible(|it| it.bg(roles.hover).shadow(vec![ring(roles.accent_text, 2.)]))
            .when_some(why, |it, why| {
                it.aria_description(why)
                    .tooltip(move |window, cx| Tooltip::new(why).build(window, cx))
            })
            .child(Icon::new(icon).size_4().text_color(colour))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.works.update(cx, |works, cx| works.tick(&ticked, cx));
            }))
            .test_support();
        let text = self.text(("cell", id), blocks.to_vec().into());
        h_flex()
            .items_start()
            .gap_2()
            .child(mark)
            .child(div().flex_1().min_w_0().child(text))
            .into_any_element()
    }

    /// The day that it is due, in red when that has passed.
    pub(super) fn due_cell(&self, row: &TaskRow, cx: &Context<Self>) -> AnyElement {
        let Some(day) = row.day else {
            return div().into_any_element();
        };
        let is_done = self.works.read(cx).reports.is_done(row);
        let is_late = !is_done && day < Local::now().date_naive();
        let words = releases::date(day);
        div()
            .id(ElementId::from(format!("report-due-{}", row.task.id)))
            .role(Role::Label)
            .aria_label(match is_late {
                true => format!("{words}, overdue"),
                false => words.clone(),
            })
            .test_support()
            .when(is_late, |it| it.text_color(cx.roles().danger))
            .child(words)
            .into_any_element()
    }
}
