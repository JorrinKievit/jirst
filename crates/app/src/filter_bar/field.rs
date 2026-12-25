//! What one field has to be: a list, words, a period or two numbers.

use std::{rc::Rc, time::Duration};

use chrono::NaiveDate;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Role, SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        list::{List, ListEvent, ListState},
        menu::{DropdownMenu, PopupMenuItem},
        popover::Popover,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::{FieldKind, FormField},
    query::{Choice, Control, FieldFilter, FilterOn, Found, Test, basic::CURRENT_USER},
};
use serde_json::{Value, json};

use super::{FilterChanged, Offers, empty_name};
use crate::{
    fields::{
        DateStyle, FieldEditor, FieldEvent, FieldPlace, Help,
        choice::{Look, Offer, Pick, Picks, Source},
        sentence,
    },
    theme::ActiveRoles,
    ui::{chosen, name, wrong},
};

/// Jira has to look in a long text, so it waits until someone stops typing.
const REST: Duration = Duration::from_millis(500);

/// What kind of test it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Is,
    IsNot,
    Contains,
    Between,
    Last,
    Next,
    ThisWeek,
    Empty,
    Filled,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Is => "Is",
            Mode::IsNot => "Is not",
            Mode::Contains => "Contains",
            Mode::Between => "Between",
            Mode::Last => "The last",
            Mode::Next => "The next",
            Mode::ThisWeek => "This week",
            Mode::Empty => "Empty",
            Mode::Filled => "Not empty",
        }
    }

    /// The first one is for a field without a filter.
    fn of_control(control: Control) -> &'static [Mode] {
        match control {
            Control::Choices | Control::People => &[Mode::Is, Mode::IsNot],
            Control::Text | Control::LongText => &[Mode::Contains, Mode::Empty, Mode::Filled],
            Control::Dates => &[
                Mode::Between,
                Mode::Last,
                Mode::Next,
                Mode::ThisWeek,
                Mode::Empty,
                Mode::Filled,
            ],
            Control::Period => &[Mode::Between, Mode::Last, Mode::Next, Mode::ThisWeek],
            Control::Numbers => &[Mode::Between, Mode::Empty, Mode::Filled],
        }
    }

    fn of(test: Option<&Test>, control: Control) -> Mode {
        let is_list = matches!(control, Control::Choices | Control::People);
        match test {
            None => Mode::of_control(control)[0],
            Some(Test::Any(_)) if is_list => Mode::Is,
            Some(Test::NoneOf(_)) if is_list => Mode::IsNot,
            Some(Test::Any(_)) => Mode::Empty,
            Some(Test::NoneOf(_)) => Mode::Filled,
            Some(Test::Contains(_)) => Mode::Contains,
            Some(Test::Dates { .. } | Test::Numbers { .. }) => Mode::Between,
            Some(Test::Last { .. }) => Mode::Last,
            Some(Test::Next { .. }) => Mode::Next,
            Some(Test::ThisWeek) => Mode::ThisWeek,
        }
    }
}

/// The units of JQL.
const UNITS: [(char, &str, &str); 6] = [
    ('m', "minute", "minutes"),
    ('h', "hour", "hours"),
    ('d', "day", "days"),
    ('w', "week", "weeks"),
    ('M', "month", "months"),
    ('y', "year", "years"),
];

fn unit_name(unit: char, amount: u32) -> &'static str {
    let found = UNITS.iter().find(|(it, ..)| *it == unit);
    found.map_or("", |(_, one, many)| if amount == 1 { one } else { many })
}

/// What a filter says in a few words, such as "Not Done" or "The last 7 days".
pub fn summary(test: &Test, field: &str, dates: DateStyle) -> String {
    let names = |all: &[Option<Choice>], last: &str| {
        let name = |it: &Option<Choice>| match it {
            Some(it) => it.name.clone(),
            None => empty_name(field).to_string(),
        };
        let mut names: Vec<_> = all.iter().map(name).collect();
        let end = names.pop().unwrap_or_default();
        match names.is_empty() {
            true => end,
            false => format!("{}{last}{end}", names.join(", ")),
        }
    };
    let between = |from: Option<String>, to: Option<String>, least, most| match (from, to) {
        (Some(from), Some(to)) if from == to => from,
        (Some(from), Some(to)) => format!("{from} to {to}"),
        (Some(from), None) => format!("{least} {from}"),
        (None, Some(to)) => format!("{most} {to}"),
        (None, None) => String::new(),
    };
    match test {
        Test::Any(all) => names(all, ", "),
        Test::NoneOf(all) if **all == [None] => "Not empty".into(),
        Test::NoneOf(all) => format!("Not {}", names(all, " or ")),
        Test::Contains(words) => format!("\"{}\"", words.trim()),
        Test::Dates { from, to } => {
            let day = |day: &Option<NaiveDate>| day.map(|day| dates.write(day));
            between(day(from), day(to), "From", "Until")
        }
        Test::Last { amount, unit } => format!("The last {amount} {}", unit_name(*unit, *amount)),
        Test::Next { amount, unit } => format!("The next {amount} {}", unit_name(*unit, *amount)),
        Test::ThisWeek => "This week".into(),
        Test::Numbers { least, most } => {
            let number = |number: &Option<f64>| number.map(|it| it.to_string());
            between(number(least), number(most), "At least", "At most")
        }
    }
}

/// The controls of the mode it is in, apart from a list.
enum Inputs {
    None,
    Words(Entity<InputState>),
    Between(Entity<FieldEditor>, Entity<FieldEditor>),
    Period(Entity<InputState>),
}

/// The filter on one field. It says what someone changes with [`FilterChanged`].
pub struct FilterField {
    offers: Rc<dyn Offers>,
    about: FilterOn,
    /// What it told or was given last.
    test: Option<Test>,
    mode: Mode,
    unit: char,
    inputs: Inputs,
    /// Whether a list is behind a button. Otherwise it is there at once.
    folds: bool,
    list: Option<Entity<ListState<Picks>>>,
    button: FocusHandle,
    waiting: Option<Task<()>>,
    /// Someone went away from an amount that isn't one.
    is_wrong: bool,
    _typing: Vec<Subscription>,
    _choosing: Option<Subscription>,
}

impl EventEmitter<FilterChanged> for FilterField {}

fn choice_of(pick: &Pick) -> Option<Choice> {
    serde_json::from_value(pick.value.clone()).ok()
}

impl FilterField {
    pub fn new(
        offers: Rc<dyn Offers>,
        about: FilterOn,
        test: Option<Test>,
        folds: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FilterField {
        let mut field = FilterField {
            mode: Mode::of(test.as_ref(), about.control),
            offers,
            about,
            test,
            unit: 'd',
            inputs: Inputs::None,
            folds,
            list: None,
            button: cx.focus_handle(),
            waiting: None,
            is_wrong: false,
            _typing: Vec::new(),
            _choosing: None,
        };
        field.fill(window, cx);
        if !folds && field.is_list() {
            field.open_list(window, cx);
        }
        field
    }

    pub fn id(&self) -> &str {
        &self.about.id
    }

    pub fn name(&self) -> &str {
        &self.about.name
    }

    fn is_list(&self) -> bool {
        matches!(self.about.control, Control::Choices | Control::People)
    }

    /// Follows a filter that changed somewhere else. What someone is typing stays, and so does
    /// "Is not" after they took away the last choice themselves.
    pub fn set_test(&mut self, test: Option<Test>, window: &mut Window, cx: &mut Context<Self>) {
        if self.test == test {
            return;
        }
        self.waiting = None;
        self.mode = Mode::of(test.as_ref(), self.about.control);
        self.test = test;
        self.fill(window, cx);
        if let Some(list) = &self.list {
            let chosen = self.chosen(&self.picks(cx));
            list.update(cx, |list, cx| {
                list.delegate_mut().chosen = chosen;
                cx.notify();
            });
        }
        cx.notify();
    }

    /// Makes the controls of this mode, with what the filter has in them.
    fn fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut typing = Vec::new();
        let mut input = |text: String, hint: &'static str, cx: &mut Context<Self>| {
            let input = cx.new(|cx| {
                let input = InputState::new(window, cx).placeholder(hint);
                input.default_value(text)
            });
            typing.push(cx.subscribe(&input, |this, _, event, cx| match event {
                InputEvent::Change => this.typed(false, cx),
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.typed(true, cx),
                _ => {}
            }));
            input
        };
        self.inputs = match (self.mode, &self.test) {
            (Mode::Contains, test) => {
                let words = match test {
                    Some(Test::Contains(words)) => words.clone(),
                    _ => String::new(),
                };
                Inputs::Words(input(words, "Words", cx))
            }
            (Mode::Last | Mode::Next, test) => {
                let amount = match test {
                    Some(Test::Last { amount, unit } | Test::Next { amount, unit }) => {
                        self.unit = *unit;
                        *amount
                    }
                    _ => 7,
                };
                Inputs::Period(input(amount.to_string(), "", cx))
            }
            (Mode::Between, test) => {
                let day =
                    |day: &Option<NaiveDate>| day.map_or(Value::Null, |it| json!(it.to_string()));
                let (from, to) = match test {
                    Some(Test::Dates { from, to }) => (day(from), day(to)),
                    Some(Test::Numbers { least, most }) => (json!(least), json!(most)),
                    _ => (Value::Null, Value::Null),
                };
                let (kind, names) = match self.about.control {
                    Control::Numbers => (FieldKind::Number, ["at least", "at most"]),
                    _ => (FieldKind::Date, ["from", "until"]),
                };
                let help = Rc::new(Help {
                    dates: self.offers.dates(),
                    week_start: self.offers.week_start(cx),
                    is_filter: true,
                    ..Help::default()
                });
                let mut editor = |name: &str, value: Value| {
                    let field = FormField {
                        id: format!("{} {name}", self.about.id),
                        name: format!("{} {name}", self.about.name),
                        required: false,
                        kind: kind.clone(),
                        default: None,
                        operations: Vec::new(),
                    };
                    let place = FieldPlace {
                        space: String::new(),
                        space_key: String::new(),
                        item: None,
                        is_subtask: false,
                        in_panel: false,
                        estimate_of: None,
                        help: help.clone(),
                    };
                    let editor = cx.new(|cx| FieldEditor::new(&field, &value, place, window, cx));
                    typing.push(cx.subscribe(&editor, |this, _, event, cx| {
                        if matches!(event, FieldEvent::Changed) {
                            this.typed(false, cx);
                        }
                    }));
                    editor
                };
                Inputs::Between(editor(names[0], from), editor(names[1], to))
            }
            _ => Inputs::None,
        };
        self._typing = typing;
        self.is_wrong = false;
    }

    /// What the controls say. `None` while something in them is wrong or half typed.
    fn typed_test(&self, cx: &App) -> Option<Test> {
        Some(match (&self.inputs, self.mode) {
            (Inputs::Words(input), _) => Test::Contains(input.read(cx).value().to_string()),
            (Inputs::Period(input), mode) => {
                let amount = input.read(cx).value().trim().parse().ok()?;
                let unit = self.unit;
                match mode {
                    // JQL takes at most nine digits.
                    _ if amount > 999_999_999 => return None,
                    Mode::Last => Test::Last { amount, unit },
                    _ => Test::Next { amount, unit },
                }
            }
            (Inputs::Between(from, to), _) => {
                let value = |it: &Entity<FieldEditor>| it.read(cx).value(cx).ok();
                let (from, to) = (value(from)?, value(to)?);
                match self.about.control {
                    Control::Numbers => Test::Numbers {
                        least: from.as_f64(),
                        most: to.as_f64(),
                    },
                    _ => {
                        let day = |it: &Value| it.as_str().and_then(|it| it.parse().ok());
                        Test::Dates {
                            from: day(&from),
                            to: day(&to),
                        }
                    }
                }
            }
            (_, Mode::ThisWeek) => Test::ThisWeek,
            (_, Mode::Filled) => Test::NoneOf(vec![None]),
            _ => Test::Any(vec![None]),
        })
    }

    fn typed(&mut self, is_done: bool, cx: &mut Context<Self>) {
        let test = self.typed_test(cx);
        // Not while someone is still typing it.
        self.is_wrong = test.is_none() && (is_done || self.is_wrong);
        cx.notify();
        let Some(test) = test else {
            return;
        };
        if self.about.control == Control::LongText && !is_done {
            self.waiting = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(REST).await;
                let _ = this.update(cx, |this, cx| this.tell(test, cx));
            }));
            return;
        }
        self.tell(test, cx);
    }

    /// Someone goes away. Gives what still waited until they stopped typing.
    pub fn end(&mut self, cx: &App) -> Option<FieldFilter> {
        drop(self.waiting.take()?);
        let test = self.typed_test(cx)?;
        let field = self.about.id.clone();
        Some(FieldFilter { field, test })
    }

    fn tell(&mut self, test: Test, cx: &mut Context<Self>) {
        self.waiting = None;
        let now = Some(test.clone()).filter(|it| !it.is_empty());
        if self.test != now {
            self.test = now;
            let field = self.about.id.clone();
            cx.emit(FilterChanged(FieldFilter { field, test }));
        }
        cx.notify();
    }

    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = mode;
        if self.is_list() {
            let choices = match self.test.take() {
                Some(Test::Any(all) | Test::NoneOf(all)) => all,
                _ => Vec::new(),
            };
            if !choices.is_empty() {
                self.tell(choice_test(mode, choices), cx);
            }
            if let Some(list) = &self.list {
                list.update(cx, |list, cx| list.focus(window, cx));
            }
            return cx.notify();
        }
        self.fill(window, cx);
        self.focus_first(window, cx);
        // Without words or days it is no filter yet, and the old one doesn't fit what it says.
        if let Some(test) = self.typed_test(cx) {
            self.tell(test, cx);
        }
    }

    /// Everything to choose from. The person who is signed in is first, and then nobody.
    fn picks(&self, cx: &App) -> Vec<Pick> {
        let (field, me) = (&self.about.id, self.offers.me(cx));
        let mut all = self.offers.options(field, self.test.as_ref(), cx);
        if self.about.control == Control::People {
            let is_me = |it: &Found| {
                let ids = it.choice.as_ref().map(|it| &it.ids);
                ids.is_some_and(|ids| ids.iter().any(|id| *id == me || id == CURRENT_USER))
            };
            all.sort_by_key(|it| (!is_me(it), it.choice.is_some()));
        }
        let picks = all.into_iter().map(|Found { choice, count }| {
            let id = choice
                .as_ref()
                .map_or("", |it| it.ids.first().unwrap_or(&it.name));
            let name = choice.as_ref().map_or(empty_name(field), |it| &it.name);
            let look = match self.about.control {
                Control::People => Look::Person,
                _ => self.offers.look(field, id, cx),
            };
            Pick {
                look,
                count: Some(count),
                ..Pick::new(id, name.to_string(), json!(choice))
            }
        });
        picks.collect()
    }

    /// Those of them that the filter has.
    fn chosen(&self, all: &[Pick]) -> Vec<Pick> {
        let Some(Test::Any(chosen) | Test::NoneOf(chosen)) = &self.test else {
            return Vec::new();
        };
        let is_chosen = |pick: &&Pick| {
            let choice = choice_of(pick);
            chosen.iter().any(|it| match (it, &choice) {
                (Some(it), Some(choice)) => choice.is(it),
                (it, choice) => it.is_none() && choice.is_none(),
            })
        };
        all.iter().filter(is_chosen).cloned().collect()
    }

    fn open_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let known = self.picks(cx);
        let chosen = self.chosen(&known);
        let offer = Offer {
            none: None,
            look: Look::Plain,
            several: true,
            known,
            headings: &[],
            source: Source::Known,
            creates: false,
        };
        let picks = Picks::new(offer, chosen, None, cx);
        let list = cx.new(|cx| ListState::new(picks, window, cx).searchable(true));
        self._choosing = Some(cx.subscribe(&list, |this, list, event, cx| {
            if let ListEvent::Confirm(_) = event {
                let chosen = &list.read(cx).delegate().chosen;
                let choices = chosen.iter().map(choice_of).collect();
                this.tell(choice_test(this.mode, choices), cx);
            }
        }));
        self.list = Some(list);
        cx.notify();
    }

    /// Opens a list that folds, or closes it.
    fn unfold(&mut self, is_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.list = None;
        if is_open {
            // "Is not" without a choice was for the last time.
            self.mode = Mode::of(self.test.as_ref(), self.about.control);
            self.open_list(window, cx);
            self.focus_first(window, cx);
        }
        cx.notify();
    }

    /// Gives the keyboard to the first control.
    pub fn focus_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle(cx).focus(window, cx);
        // An amount to type over.
        if let Inputs::Period(input) = &self.inputs {
            input.update(cx, |input, cx| input.select_all(window, cx));
        }
    }

    /// The buttons "Is" and "Is not".
    fn is_or_not(&self, cx: &mut Context<Self>) -> AnyElement {
        let modes = Mode::of_control(self.about.control).iter().map(|&mode| {
            let is_on = self.mode == mode;
            chosen(Button::new(mode.name()), is_on, cx)
                .ghost()
                .small()
                .toggled(is_on)
                .label(mode.name())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.mode != mode {
                        this.set_mode(mode, window, cx);
                    }
                }))
        });
        let modes: Vec<_> = modes.collect();
        h_flex()
            .px_2()
            .pt_2()
            .gap_1()
            .children(modes)
            .into_any_element()
    }

    fn mode_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let (now, control) = (self.mode, self.about.control);
        let this = cx.weak_entity();
        let button = Button::new("mode")
            .accessibility_label(format!("{}: {}", self.about.name, now.name()))
            .label(now.name())
            .dropdown_caret(true);
        let menu = button.dropdown_menu(move |menu, _, _| {
            Mode::of_control(control).iter().fold(menu, |menu, mode| {
                let this = this.clone();
                let item = PopupMenuItem::new(mode.name()).checked(*mode == now);
                menu.item(item.on_click(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.set_mode(*mode, window, cx));
                }))
            })
        });
        menu.into_any_element()
    }

    fn unit_menu(&self, amount: u32, cx: &mut Context<Self>) -> AnyElement {
        let (now, this) = (self.unit, cx.weak_entity());
        let label = unit_name(now, amount);
        let button = Button::new("unit")
            .accessibility_label(format!("{} unit: {label}", self.about.name))
            .label(label)
            .dropdown_caret(true);
        let menu = button.dropdown_menu(move |menu, _, _| {
            UNITS.iter().fold(menu, |menu, (unit, _, many)| {
                let this = this.clone();
                let item = PopupMenuItem::new(*many).checked(*unit == now);
                menu.item(item.on_click(move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.unit = *unit;
                        this.typed(true, cx);
                        cx.notify();
                    });
                }))
            })
        });
        menu.into_any_element()
    }

    /// Everything but a list.
    fn controls(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let menu = self.mode_menu(cx);
        let about = &self.about.name;
        let line = h_flex().gap_2().child(menu);
        match &self.inputs {
            Inputs::None => line.into_any_element(),
            Inputs::Words(input) => {
                let input = Input::new(input)
                    .id("words")
                    .aria_label(format!("{about} contains"))
                    .cleanable(true);
                line.child(div().flex_1().min_w_0().child(input))
                    .into_any_element()
            }
            Inputs::Period(input) => {
                let amount = input.read(cx).value().trim().parse().unwrap_or(0);
                let focused = input.focus_handle(cx).is_focused(window);
                let input = Input::new(input)
                    .id("amount")
                    .aria_label(format!("{about}, how many"));
                let input = match self.is_wrong {
                    true => wrong(input, focused, cx).into_any_element(),
                    false => input.into_any_element(),
                };
                let line = line
                    .child(div().w(px(56.)).child(input))
                    .child(self.unit_menu(amount, cx));
                let below = self
                    .is_wrong
                    .then(|| problem("Type a whole number, such as 7", cx));
                v_flex()
                    .gap_1()
                    .child(line)
                    .children(below)
                    .into_any_element()
            }
            Inputs::Between(from, to) => {
                let words = match self.about.control {
                    Control::Numbers => ["At least", "At most"],
                    _ => ["From", "Until"],
                };
                let muted = cx.roles().text_muted;
                let part = |word: &'static str, editor: &Entity<FieldEditor>| {
                    let word = div().text_xs().text_color(muted).child(word);
                    let part = v_flex().flex_1().min_w_0().gap_1().child(word);
                    part.child(editor.clone())
                };
                let parts = h_flex()
                    .items_start()
                    .gap_2()
                    .child(part(words[0], from))
                    .child(part(words[1], to));
                let below = match self.typed_test(cx) {
                    Some(Test::Dates {
                        from: Some(from),
                        to: Some(to),
                    }) if from > to => Some("Until is before From"),
                    Some(Test::Numbers {
                        least: Some(least),
                        most: Some(most),
                    }) if least > most => Some("At most is less than At least"),
                    _ => None,
                };
                v_flex()
                    .gap_2()
                    .child(line)
                    .child(parts)
                    .children(below.map(|text| problem(text, cx)))
                    .into_any_element()
            }
        }
    }

    /// A button with what is chosen, that opens the list.
    fn folded(&self, cx: &mut Context<Self>) -> AnyElement {
        let text = match &self.test {
            Some(test) => summary(test, &self.about.id, self.offers.dates()),
            None => "Any".into(),
        };
        let muted = cx.roles().text_muted;
        let button = Button::new("open")
            .track_focus(&self.button)
            .w_full()
            .px_2p5()
            .accessibility_label(format!("{}: {text}", self.about.name))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_left()
                    .when(self.test.is_none(), |it| it.text_color(muted))
                    .child(name("value", text)),
            )
            .child(Icon::new(IconName::ChevronDown).small().text_color(muted));
        let popover = Popover::new("choose")
            .p_0()
            .open(self.list.is_some())
            .on_open_change(cx.listener(|this, is_open: &bool, window, cx| {
                this.unfold(*is_open, window, cx);
            }))
            .trigger(button);
        let Some(list) = &self.list else {
            return popover.into_any_element();
        };
        let this: WeakEntity<Self> = cx.weak_entity();
        popover
            .track_focus(&list.focus_handle(cx))
            .content(move |_, _, cx| {
                let content = this.update(cx, |this, cx| this.unfolded(cx)).ok();
                div().w(px(288.)).children(content)
            })
            .into_any_element()
    }

    fn unfolded(&self, cx: &mut Context<Self>) -> AnyElement {
        let list = self.list.as_ref().map(|list| {
            let list = List::new(list).search_placeholder("Search");
            list.max_h(px(320.)).p_1()
        });
        v_flex()
            .child(self.is_or_not(cx))
            .children(list)
            .into_any_element()
    }
}

/// What is wrong, below the control.
fn problem(text: &'static str, cx: &App) -> AnyElement {
    sentence(text.into(), Role::Alert, cx.roles().danger)
}

fn choice_test(mode: Mode, choices: Vec<Option<Choice>>) -> Test {
    match mode {
        Mode::IsNot => Test::NoneOf(choices),
        _ => Test::Any(choices),
    }
}

impl Focusable for FilterField {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match (&self.list, &self.inputs) {
            (Some(list), _) => list.focus_handle(cx),
            (_, Inputs::Words(input) | Inputs::Period(input)) => input.focus_handle(cx),
            (_, Inputs::Between(from, _)) => from.focus_handle(cx),
            _ => self.button.clone(),
        }
    }
}

impl Render for FilterField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match (self.is_list(), self.folds) {
            (true, true) => self.folded(cx),
            (true, false) => self.unfolded(cx),
            (false, true) => self.controls(window, cx),
            (false, false) => {
                let controls = self.controls(window, cx);
                div().p_3().child(controls).into_any_element()
            }
        };
        let id = SharedString::from(format!("filter-{}", self.about.id));
        div().id(id).w_full().child(content).test_support()
    }
}
