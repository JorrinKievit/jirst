//! The dialog that puts the sprints of a team in the columns of a program board.

use gpui_kit::{
    App, Context, IntoElement, Render, SharedString, WeakEntity, Window,
    component::{
        Sizable, WindowExt,
        button::Button,
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::plan::{Source, add_sprints};

use super::{PlanScreen, period};
use crate::{
    edit::many::{buttons, show_dialog},
    plan::put,
    theme::ActiveRoles,
    ui::name as cut_off,
};

const NOWHERE: &str = "Not on the board";

struct Line {
    sprint: u64,
    name: SharedString,
    /// Empty without dates.
    days: SharedString,
    column: Option<usize>,
}

struct SprintsForm {
    plan: WeakEntity<PlanScreen>,
    team: String,
    lines: Vec<Line>,
    /// What to call each column.
    columns: Vec<SharedString>,
    is_changed: bool,
}

impl PlanScreen {
    /// Asks which sprint of a team is in which column.
    pub(super) fn choose_sprints(
        &mut self,
        team: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let area = self.area.read(cx);
        let (Some(names), Some((_, board)), Some(plan)) =
            (area.names(), self.program_board(), &self.plan)
        else {
            return;
        };
        let its = plan.teams.iter().find(|it| it.id == team);
        let source = its.and_then(|it| it.source.as_ref());
        let of_board: Option<u64> = match source {
            Some(Source::Board(id)) => id.parse().ok(),
            _ => None,
        };
        let linked = board.sprints.get(team);
        let column_of = |sprint: u64| {
            let mut columns = linked?.iter();
            columns.position(|it| it.contains(&sprint))
        };
        let mut sprints = names.sprints();
        // A closed one takes no work any more. One that is on the board can be taken away.
        sprints.retain(|(it, is_closed)| {
            Some(it.board) == of_board && (!is_closed || column_of(it.id).is_some())
        });
        let all: Vec<_> = sprints.iter().map(|it| it.0.clone()).collect();
        let dates = jirst_core::spans::sprint_days(&all, names.zone());
        let days = board.days();
        let lines = all.into_iter().map(|sprint| {
            let its = dates.get(&sprint.id).copied();
            // Where most of it is. The last day is often the first one of the next period.
            let by_date = its.and_then(|(first, last)| {
                let middle = first + (last - first) / 2;
                let mut days = days.iter();
                days.position(|(from, to)| (*from..=*to).contains(&middle))
            });
            Line {
                sprint: sprint.id,
                name: sprint.name.clone().into(),
                days: its.map_or("".into(), |it| period(it).into()),
                column: match linked {
                    Some(_) => column_of(sprint.id),
                    None => by_date,
                },
            }
        });
        let lines: Vec<Line> = lines.collect();
        let title = format!("Sprints of {}", self.lane_name(Some(team), cx));
        let (plan, team) = (cx.weak_entity(), team.to_string());
        let columns = days.iter().map(|it| period(*it).into()).collect();
        window.defer(cx, move |window, cx| {
            let form = cx.new(|_| SprintsForm {
                plan,
                team,
                lines,
                columns,
                is_changed: false,
            });
            let is_changed = |form: &SprintsForm, _: &App| form.is_changed;
            let lose = "Discard these choices?";
            show_dialog(
                title,
                lose,
                &form,
                is_changed,
                SprintsForm::send,
                window,
                cx,
            );
        });
    }

    fn keep_sprints(&mut self, team: &str, sprints: Vec<Vec<u64>>, cx: &mut Context<Self>) {
        let changed = {
            let area = self.area.read(cx);
            let (Some((at, board)), Some(plan), Some(opened), Some(names)) =
                (self.program_board(), &self.plan, &self.opened, area.names())
            else {
                return;
            };
            (at, add_sprints(board, plan, opened, names, team, sprints))
        };
        let (at, (board, change)) = changed;
        // Both at once, so that is one step to undo.
        let act = move |plan: &mut super::Plan| {
            if let Some(it) = plan.boards.get_mut(at) {
                it.sprints = board.sprints;
            }
            put(plan, change)
        };
        if let Err(why) = self.write(act, cx) {
            self.say(why, cx);
        }
    }
}

impl SprintsForm {
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut sprints = vec![Vec::new(); self.columns.len()];
        for line in &self.lines {
            if let Some(column) = line.column.and_then(|at| sprints.get_mut(at)) {
                column.push(line.sprint);
            }
        }
        let (plan, team) = (self.plan.clone(), self.team.clone());
        window.close_dialog(cx);
        window.defer(cx, move |_, cx| {
            let _ = plan.update(cx, |plan, cx| plan.keep_sprints(&team, sprints, cx));
        });
    }
}

impl Render for SprintsForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.roles().text_muted;
        let grey = move |text: &'static str| div().text_sm().text_color(muted).child(text);
        if self.lines.is_empty() {
            let close = Button::new("close-sprints")
                .label("Close")
                .on_click(|_, window, cx| window.close_dialog(cx));
            let text =
                "The board of this team has no open sprints. Make them in its backlog first.";
            let close = h_flex().justify_end().child(close);
            return v_flex().gap_4().child(grey(text)).child(close);
        }
        let rows = self.lines.iter().enumerate().map(|(at, line)| {
            let now = line.column;
            let text = now.and_then(|at| self.columns.get(at)).cloned();
            let text = text.unwrap_or(NOWHERE.into());
            let button = Button::new(("column-of", at))
                .small()
                .dropdown_caret(true)
                .accessibility_label(format!("{}: {text}", line.name))
                .label(text);
            let (columns, this) = (self.columns.clone(), cx.weak_entity());
            let menu = button.dropdown_menu(move |menu: PopupMenu, _, _| {
                let columns = columns.iter().cloned().enumerate();
                let all = columns.map(|(column, text)| (Some(column), text));
                all.chain([(None, NOWHERE.into())])
                    .fold(menu, |menu, (column, text)| {
                        let this = this.clone();
                        let line = PopupMenuItem::new(text).checked(column == now);
                        menu.item(line.on_click(move |_, _, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.lines[at].column = column;
                                this.is_changed = true;
                                cx.notify();
                            });
                        }))
                    })
            });
            let name = v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_sm().child(cut_off("sprint", line.name.clone())))
                .child(div().text_xs().text_color(muted).child(line.days.clone()));
            h_flex().gap_3().py_1().child(name).child(menu)
        });
        let rows: Vec<_> = rows.collect();
        let send = Button::new("save-sprints")
            .label("Save")
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        v_flex()
            .gap_4()
            .child(grey(
                "Work of this team that is in a column gets its sprint, in this scenario. Epics don't.",
            ))
            .child(
                v_flex()
                    .id("sprint-lines")
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(buttons(send))
    }
}
