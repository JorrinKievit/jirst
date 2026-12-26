//! The dialog that makes a program board, or changes its name and what is on it.

use std::collections::BTreeMap;

use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Role,
    SharedString, Subscription, WeakEntity, Window,
    base::TestSupportExt,
    component::{
        WindowExt,
        button::Button,
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::plan::ProgramBoard;

use super::{PlanScreen, period};
use crate::{
    edit::many::{buttons, show_dialog},
    fields::DateStyle,
    plan::new::label,
    theme::ActiveRoles,
    ui::{problem, wrong, wrong_control},
};

/// Longer than this, one column covers a whole board.
const MOST_WEEKS: u8 = 8;
const MOST_COLUMNS: u8 = 16;
const VALUE: &str = "Value";
/// These are never what someone marks work with for a quarter.
const NO_CHOICE: [&str; 6] = [
    "project",
    "issuetype",
    "status",
    "parent",
    "creator",
    "issuelinks",
];

/// An id and a name.
type Named = (String, SharedString);

struct BoardForm {
    plan: WeakEntity<PlanScreen>,
    /// The place of the board that is changed.
    of: Option<usize>,
    name: Entity<InputState>,
    start: Entity<InputState>,
    board: ProgramBoard,
    /// Each field that work of the plan has a value for, with those values.
    fields: Vec<(Named, Vec<Named>)>,
    field: Option<String>,
    /// The button for the value.
    value: FocusHandle,
    problems: [Option<SharedString>; 4],
    /// Whether someone changed a choice.
    is_changed: bool,
    _typing: [Subscription; 2],
}

impl PlanScreen {
    pub(super) fn make_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let start = self.today(cx);
        let board = ProgramBoard::new(String::new(), start);
        self.open_form(None, board, window, cx);
    }

    pub(super) fn edit_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((at, board)) = self.program_board() {
            let board = board.clone();
            self.open_form(Some(at), board, window, cx);
        }
    }

    /// What someone can choose for a board.
    fn marks_to_choose(&self) -> Vec<(Named, Vec<Named>)> {
        let Some(opened) = &self.opened else {
            return Vec::new();
        };
        let mut found: BTreeMap<String, BTreeMap<String, SharedString>> = BTreeMap::new();
        for item in opened.items.iter().filter_map(|id| opened.index.item(*id)) {
            for (field, it) in item.named() {
                if !NO_CHOICE.contains(&&**field) {
                    let values = found.entry(field.to_string()).or_default();
                    values.insert(it.id.to_string(), SharedString::from(it.name.to_string()));
                }
            }
        }
        let fields = found.into_iter().filter_map(|(id, values)| {
            let field = self.fields.iter().find(|it| it.id == id)?;
            let mut values: Vec<Named> = values.into_iter().collect();
            values.sort_by_key(|it| it.1.to_lowercase());
            let name = SharedString::from(field.name.clone());
            Some(((id, name), values))
        });
        let mut fields: Vec<_> = fields.collect();
        fields.sort_by_key(|it| it.0.1.to_lowercase());
        fields
    }

    fn open_form(
        &mut self,
        of: Option<usize>,
        board: ProgramBoard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (plan, fields) = (cx.weak_entity(), self.marks_to_choose());
        let title = match of {
            Some(_) => "Edit program board",
            None => "Create program board",
        };
        window.defer(cx, move |window, cx| {
            let form = cx.new(|cx: &mut Context<BoardForm>| {
                let start = DateStyle::of_system().write(board.start);
                let texts = [board.name.clone(), start];
                let [name, start] = texts.map(|text| {
                    let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
                    let typing = cx.subscribe(&input, |this: &mut BoardForm, _, event, cx| {
                        if matches!(event, InputEvent::Change) {
                            this.problems = [const { None }; 4];
                            this.is_changed = true;
                            cx.notify();
                        }
                    });
                    (input, typing)
                });
                BoardForm {
                    plan,
                    of,
                    name: name.0,
                    start: start.0,
                    value: cx.focus_handle(),
                    field: board.only.as_ref().map(|it| it.0.clone()),
                    board,
                    fields,
                    problems: [const { None }; 4],
                    is_changed: false,
                    _typing: [name.1, start.1],
                }
            });
            let lose = "Discard what you filled in?";
            let is_changed = |form: &BoardForm, _: &App| form.is_changed;
            show_dialog(title, lose, &form, is_changed, BoardForm::send, window, cx);
            let name = form.read(cx).name.focus_handle(cx);
            name.focus(window, cx);
        });
    }
}

impl BoardForm {
    /// What is filled in, and what is wrong with it: the name, the start, the length, the value.
    fn read(&self, cx: &App) -> (ProgramBoard, [Option<SharedString>; 4]) {
        let mut board = self.board.clone();
        board.name = self.name.read(cx).value().trim().to_string();
        let mut problems = [const { None }; 4];
        if board.name.is_empty() {
            problems[0] = Some("Fill this in".into());
        }
        if self.of.is_none() {
            let style = DateStyle::of_system();
            match style.read(&self.start.read(cx).value()) {
                Some(start) => board.start = start,
                None => {
                    let hint = style.hint(false);
                    problems[1] = Some(format!("Use a date such as {hint}").into());
                }
            }
            problems[2] = board.trouble().map(Into::into);
        }
        if self.field.is_some() && board.only.is_none() {
            problems[3] = Some("Choose a value too".into());
        }
        (board, problems)
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (board, problems) = self.read(cx);
        self.problems = problems;
        cx.notify();
        if self.problems[0].is_some() {
            return self.name.focus_handle(cx).focus(window, cx);
        }
        if self.problems[1].is_some() {
            return self.start.focus_handle(cx).focus(window, cx);
        }
        if self.problems.iter().any(Option::is_some) {
            if self.problems[3].is_some() {
                self.value.focus(window, cx);
            }
            return;
        }
        let (plan, of) = (self.plan.clone(), self.of);
        window.close_dialog(cx);
        window.defer(cx, move |_, cx| {
            let _ = plan.update(cx, |plan, cx| plan.keep_board(of, board, cx));
        });
    }

    fn change(&mut self, act: impl FnOnce(&mut Self), cx: &mut Context<Self>) {
        act(self);
        self.is_changed = true;
        self.problems = [const { None }; 4];
        cx.notify();
    }

    /// A button with a menu of these.
    fn choice<T: Clone + PartialEq + 'static>(
        &self,
        name: &'static str,
        now: &T,
        all: Vec<(T, SharedString)>,
        set: fn(&mut Self, T),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = all.iter().find(|it| it.0 == *now);
        let text = text.map_or("Choose".into(), |it| it.1.clone());
        let (now, this) = (now.clone(), cx.weak_entity());
        let button = Button::new(name)
            .dropdown_caret(true)
            .accessibility_label(format!("{name}: {text}"))
            .label(text)
            .when(name == VALUE, |it| it.track_focus(&self.value));
        let menu = button.dropdown_menu(move |menu: PopupMenu, _, _| {
            all.iter().fold(
                // All 16 numbers of columns fit.
                menu.max_h(px(420.)).scrollable(true),
                |menu, (value, text)| {
                    let (this, value) = (this.clone(), value.clone());
                    let line = PopupMenuItem::new(text.clone()).checked(value == now);
                    menu.item(line.on_click(move |_, _, cx| {
                        let value = value.clone();
                        let _ = this.update(cx, |this, cx| {
                            this.change(|form| set(form, value), cx);
                        });
                    }))
                },
            )
        });
        v_flex()
            .gap_1()
            .child(label(name))
            .child(
                h_flex().child(match name == VALUE && self.problems[3].is_some() {
                    true => wrong_control(menu.into_any_element(), false, cx).into_any_element(),
                    false => menu.into_any_element(),
                }),
            )
            .into_any_element()
    }

    fn length(&self, cx: &mut Context<Self>) -> AnyElement {
        let weeks = (1..=MOST_WEEKS).map(|it| match it {
            1 => (it, "1 week".into()),
            it => (it, SharedString::from(format!("{it} weeks"))),
        });
        let columns = (1..=MOST_COLUMNS).map(|it| (it, SharedString::from(it.to_string())));
        let weeks = self.choice(
            "Each column",
            &self.board.weeks,
            weeks.collect(),
            |form, it| form.board.weeks = it,
            cx,
        );
        let columns = self.choice(
            "Columns",
            &self.board.columns,
            columns.collect(),
            |form, it| form.board.columns = it,
            cx,
        );
        h_flex()
            .gap_4()
            .items_start()
            .child(weeks)
            .child(columns)
            .into_any_element()
    }

    /// Which work is on the board.
    fn only(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut fields = vec![(None, SharedString::from("All work of the plan"))];
        let named = self.fields.iter().map(|((id, name), _)| (id, name));
        fields.extend(named.map(|(id, name)| (Some(id.clone()), name.clone())));
        if let Some(gone) = self.field.as_ref()
            && !self.fields.iter().any(|it| it.0.0 == *gone)
        {
            fields.push((Some(gone.clone()), "A field without values now".into()));
        }
        let field = self.choice(
            "Work on this board",
            &self.field,
            fields,
            |form, it| {
                form.board.only = None;
                form.field = it;
            },
            cx,
        );
        let values = self
            .fields
            .iter()
            .find(|it| Some(&it.0.0) == self.field.as_ref());
        let values = values.map(|(_, values)| values.clone());
        let value = values.map(|values| {
            let now = self.board.only.as_ref().map(|it| it.1.clone());
            let now = now.unwrap_or_default();
            self.choice(
                VALUE,
                &now,
                values,
                |form, it| form.board.only = form.field.clone().map(|field| (field, it)),
                cx,
            )
        });
        h_flex()
            .gap_4()
            .items_start()
            .child(field)
            .children(value)
            .into_any_element()
    }
}

impl PlanScreen {
    /// Saves a new board and opens it, or changes one.
    fn keep_board(&mut self, of: Option<usize>, board: ProgramBoard, cx: &mut Context<Self>) {
        let count = self.plan.as_ref().map_or(0, |it| it.boards.len());
        self.set(
            move |plan| match of {
                // Its sprints can have changed since.
                Some(at) => {
                    if let Some(it) = plan.boards.get_mut(at) {
                        (it.name, it.only) = (board.name, board.only);
                    }
                }
                None => plan.boards.push(board),
            },
            cx,
        );
        self.change_program(|view| view.board = of.unwrap_or(count), cx);
    }
}

fn trouble(at: usize, text: SharedString, cx: &App) -> impl IntoElement + use<> {
    let line = problem(text.clone(), cx)
        .id(("problem", at))
        .role(Role::Alert);
    line.aria_label(text).test_support()
}

impl Render for BoardForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let inputs = [(&self.name, "Name", 0), (&self.start, "Start", 1)];
        let [name, start] = inputs.map(|(state, text, at)| {
            let is_focused = state.focus_handle(cx).is_focused(window);
            let input = Input::new(state).id(text).aria_label(text);
            let input = match self.problems[at] {
                Some(_) => wrong(input, is_focused, cx).into_any_element(),
                None => input.into_any_element(),
            };
            let why = self.problems[at].clone().map(|it| trouble(at, it, cx));
            let field = v_flex().gap_1().child(label(text)).child(input);
            field.children(why)
        });
        let muted = || div().text_sm().text_color(cx.roles().text_muted);
        let (board, wrong) = self.read(cx);
        let days = board.days();
        let ends = days.first().zip(days.last());
        let ends = ends.filter(|_| wrong[1].is_none() && wrong[2].is_none());
        let ends = ends.map(|(first, last)| {
            let weeks = u16::from(board.weeks) * u16::from(board.columns);
            let text = format!("It covers {}", period((first.0, last.1)));
            let text = SharedString::from(match self.of {
                Some(_) => format!("{text}. The period can't change."),
                None => format!("{text}: {weeks} weeks, and 7 to 16 are allowed."),
            });
            let line = muted().id("covers").role(Role::Status);
            line.aria_label(text.clone()).test_support().child(text)
        });
        // Someone sees at once that a length can't be.
        let length_problem = self.problems[2].clone().or(wrong[2].clone());
        let choices = self.of.is_none().then(|| self.length(cx));
        let line = v_flex().gap_1().children(choices).children(ends);
        let length = line.children(length_problem.map(|it| trouble(2, it, cx)));
        let text = match self.of {
            Some(_) => "Save",
            None => "Create",
        };
        let send = Button::new("save-program-board")
            .label(text)
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let only = v_flex().gap_1().child(self.only(cx));
        let only = only.children(self.problems[3].clone().map(|it| trouble(3, it, cx)));
        v_flex()
            .gap_4()
            .child(name)
            .when(self.of.is_none(), |it| it.child(start))
            .child(length)
            .child(only)
            .child(buttons(send))
    }
}
