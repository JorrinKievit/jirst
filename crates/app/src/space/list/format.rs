//! "Format rules": the panel beside a list, with what gives its rows and cells a colour.

use std::{cmp::Ordering, rc::Rc};

use chrono::{NaiveDate, Weekday};
use gpui_kit::{
    AnyElement, App, Context, CursorStyle, DragMoveEvent, Empty, Entity, FocusHandle, Focusable,
    FontWeight, IntoElement, Pixels, Point, Role, ScrollHandle, SharedString, Subscription, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::FieldKind,
    board::CardColour,
    format::{Day, FormatRule, Misfit, When, WhenKind, can_be_empty, choices, misfit, shows},
    query::{Choice, Control, FieldFilter, FilterOn, Found, Test, basic::CURRENT_USER, possible},
    session::Session,
};
use serde_json::{Value, json};

use super::List;
use crate::{
    all_work::basic::InSpaces,
    board::EdgeScroll,
    fields::{DateStyle, FieldEditor, Help, Save, choice::Look},
    filter_bar::{Adding, FilterChanged, FilterField, Offers, add_button, carried, summary},
    theme::{ActiveRoles, left_behind, seen, unseen},
    ui::{
        Hint, card_colour, chosen, clamped, colour_button, format_square, name, problem, section,
    },
};

/// The width of the panel.
const SIDE: Pixels = px(320.);
/// With less than this beside the panel, it takes the place of the rows.
const NARROWEST: Pixels = px(320.);

/// The rules of one space, and the panel while it is open.
pub(super) struct Format {
    setting: String,
    space: String,
    /// The person who is signed in.
    me: Choice,
    pub rules: Vec<FormatRule>,
    /// What is stored can't be read, so `rules` has none of it.
    is_unread: bool,
    /// Why some of them don't do what they say, in the same order.
    misfits: Vec<Option<Misfit>>,
    panel: Option<Panel>,
}

struct Panel {
    editing: Option<Editing>,
    /// A rule in the hand: its place now, and the rules before someone took it.
    held: Option<(usize, Vec<FormatRule>)>,
    /// The last one that someone deleted, and its place.
    deleted: Option<(usize, FormatRule)>,
    scroll: ScrollHandle,
    edges: EdgeScroll,
    focus: FocusHandle,
    add: FocusHandle,
    /// The button that changes the rule at `last`.
    change: FocusHandle,
    last: usize,
    _keys: Subscription,
}

/// The one rule that someone is changing.
struct Editing {
    /// `None` for a new one.
    at: Option<usize>,
    colour: CardColour,
    whole_row: bool,
    field: Option<FilterOn>,
    kind: WhenKind,
    value: Filled,
    adding: Option<Adding>,
    field_focus: FocusHandle,
    wrong: Option<SharedString>,
}

/// What someone fills in for a condition.
enum Filled {
    Nothing,
    Choices {
        field: Entity<FilterField>,
        test: Option<Test>,
        _changing: Subscription,
    },
    Words(Entity<FieldEditor>),
    Number(Entity<FieldEditor>),
    Day(DayKind, Option<Entity<FieldEditor>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DayKind {
    Today,
    Ahead,
    Ago,
    Date,
}

impl DayKind {
    const ALL: [DayKind; 4] = [DayKind::Today, DayKind::Ahead, DayKind::Ago, DayKind::Date];

    fn name(self) -> &'static str {
        match self {
            DayKind::Today => "Today",
            DayKind::Ahead => "Days from now",
            DayKind::Ago => "Days ago",
            DayKind::Date => "A date",
        }
    }
}

fn kind_name(kind: WhenKind) -> &'static str {
    match kind {
        WhenKind::Is | WhenKind::Equals | WhenKind::On => "Is",
        WhenKind::IsNot => "Is not",
        WhenKind::Empty => "Is empty",
        WhenKind::Filled => "Is not empty",
        WhenKind::Contains => "Contains",
        WhenKind::Not => "Doesn't contain",
        WhenKind::Above => "Is above",
        WhenKind::Below => "Is below",
        WhenKind::Before => "Is before",
        WhenKind::OnOrBefore => "Is on or before",
        WhenKind::After => "Is after",
        WhenKind::OnOrAfter => "Is on or after",
    }
}

fn day_words(day: Day, dates: DateStyle) -> String {
    match day {
        Day::Fixed(date) => dates.write(date),
        Day::Today(0) => "today".into(),
        Day::Today(1) => "tomorrow".into(),
        Day::Today(-1) => "yesterday".into(),
        Day::Today(days @ 0..) => format!("{days} days from now"),
        Day::Today(days) => format!("{} days ago", days.unsigned_abs()),
    }
}

/// Such as "Kim or unassigned".
fn either(all: &[Option<Choice>], field: &str) -> String {
    let name = |it: &Option<Choice>| match it {
        Some(it) => it.name.clone(),
        None if field == "assignee" => "unassigned".into(),
        None => "empty".into(),
    };
    all.iter().map(name).collect::<Vec<_>>().join(" or ")
}

/// What has to be true, such as "Due date is before today".
fn sentence(field: &FilterOn, when: &When, dates: DateStyle) -> String {
    let value = match when {
        When::Is(all) | When::IsNot(all) => either(all, &field.id),
        When::Empty | When::Filled => String::new(),
        When::Contains(words) | When::Not(words) => format!("\"{words}\""),
        When::Equals(number) | When::Above(number) | When::Below(number) => number.to_string(),
        When::On(day)
        | When::Before(day)
        | When::OnOrBefore(day)
        | When::After(day)
        | When::OnOrAfter(day) => day_words(*day, dates),
    };
    let kind = kind_name(when.kind()).to_lowercase();
    let text = format!("{} {kind} {value}", field.name);
    text.trim_end().into()
}

/// The fields of the space, and what there is to choose from in them.
struct Values {
    offers: Rc<InSpaces>,
    space: String,
    me: Choice,
}

impl Offers for Values {
    fn fields(&self, cx: &App) -> Vec<FilterOn> {
        self.offers.fields(cx)
    }

    fn field(&self, id: &str, cx: &App) -> FilterOn {
        self.offers.field(id, cx)
    }

    fn options(&self, field: &str, test: Option<&Test>, cx: &App) -> Vec<Found> {
        let mut all = self.offers.options(field, test, cx);
        // Here they have their own name.
        let is_me = |it: &Choice| it.ids.iter().any(|id| id == CURRENT_USER);
        all.retain(|it| !it.choice.as_ref().is_some_and(is_me));
        // A rule can wait for something that no work item has now.
        let area = self.offers.area.upgrade();
        let area = area.as_ref().map(|it| it.read(cx));
        let known = area.and_then(|it| it.names().zip(it.index()));
        let more = match self.field(field, cx).control {
            Control::People => vec![self.me.clone()],
            _ => known.map_or(Vec::new(), |(names, index)| {
                possible(field, &self.space, names, index)
            }),
        };
        let mut sorted = Vec::new();
        for choice in more {
            let is_it = |it: &Found| it.choice.as_ref().is_some_and(|it| it.is(&choice));
            sorted.push(match all.iter().position(is_it) {
                Some(at) => all.remove(at),
                None => Found {
                    choice: Some(choice),
                    count: 0,
                },
            });
        }
        sorted.append(&mut all);
        if can_be_empty(field) && sorted.iter().all(|it| it.choice.is_some()) {
            sorted.push(Found {
                choice: None,
                count: 0,
            });
        }
        sorted
    }

    fn look(&self, field: &str, id: &str, cx: &App) -> Look {
        self.offers.look(field, id, cx)
    }

    fn nothing(&self) -> &'static str {
        "Choose"
    }

    fn words(&self, test: &Test, field: &str) -> String {
        match test {
            Test::Any(all) => format!("Is {}", either(all, field)),
            Test::NoneOf(all) => format!("Is not {}", either(all, field)),
            _ => summary(test, field, self.dates()),
        }
    }

    fn me(&self, _: &App) -> String {
        self.me.ids[0].clone()
    }

    fn week_start(&self, cx: &App) -> Weekday {
        self.offers.week_start(cx)
    }
}

/// An input with this in it.
fn input(
    label: &str,
    kind: FieldKind,
    value: Value,
    offers: &Values,
    window: &mut Window,
    cx: &mut App,
) -> Entity<FieldEditor> {
    let help = Rc::new(Help {
        week_start: offers.week_start(cx),
        is_filter: true,
        ..Help::default()
    });
    let about = ("format-value".into(), label.into());
    FieldEditor::alone(about, &kind, &value, &help, window, cx)
}

/// The second line for a day, which today has not.
fn day_input(
    kind: DayKind,
    now: Option<Day>,
    offers: &Values,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<FieldEditor>> {
    let (label, field, value) = match (kind, now) {
        (DayKind::Today, _) => return None,
        (DayKind::Date, Some(Day::Fixed(date))) => {
            ("Date", FieldKind::Date, json!(date.to_string()))
        }
        (DayKind::Date, _) => ("Date", FieldKind::Date, Value::Null),
        (_, Some(Day::Today(days))) if days != 0 => (
            "How many days",
            FieldKind::Number,
            json!(days.unsigned_abs()),
        ),
        _ => ("How many days", FieldKind::Number, json!(7)),
    };
    Some(input(label, field, value, offers, window, cx))
}

impl Filled {
    /// The controls for a condition, with what `when` has in them if that fits.
    fn new(
        field: &FilterOn,
        kind: WhenKind,
        when: Option<&When>,
        offers: Rc<Values>,
        window: &mut Window,
        cx: &mut Context<List>,
    ) -> Filled {
        match kind {
            WhenKind::Empty | WhenKind::Filled => Filled::Nothing,
            WhenKind::Is | WhenKind::IsNot => {
                let test = match when {
                    Some(When::Is(all)) => Some(Test::Any(all.clone())),
                    Some(When::IsNot(all)) => Some(Test::NoneOf(all.clone())),
                    _ => None,
                };
                let (about, now) = (field.clone(), test.clone());
                let field = cx.new(|cx| FilterField::new(offers, about, now, true, window, cx));
                let changing = cx.subscribe(&field, |this, _, FilterChanged(filter), cx| {
                    this.choose_values(filter, cx);
                });
                Filled::Choices {
                    field,
                    test,
                    _changing: changing,
                }
            }
            WhenKind::Contains | WhenKind::Not => {
                let words = match when {
                    Some(When::Contains(words) | When::Not(words)) => json!(words),
                    _ => Value::Null,
                };
                let kind = FieldKind::Text;
                Filled::Words(input("Words", kind, words, &offers, window, cx))
            }
            WhenKind::Equals | WhenKind::Above | WhenKind::Below => {
                let number = match when {
                    Some(When::Equals(it) | When::Above(it) | When::Below(it)) => json!(it),
                    _ => Value::Null,
                };
                let kind = FieldKind::Number;
                Filled::Number(input("Number", kind, number, &offers, window, cx))
            }
            WhenKind::On
            | WhenKind::Before
            | WhenKind::OnOrBefore
            | WhenKind::After
            | WhenKind::OnOrAfter => {
                let day = match when {
                    Some(
                        When::On(day)
                        | When::Before(day)
                        | When::OnOrBefore(day)
                        | When::After(day)
                        | When::OnOrAfter(day),
                    ) => *day,
                    _ => Day::Today(0),
                };
                let kind = match day {
                    Day::Fixed(_) => DayKind::Date,
                    Day::Today(0) => DayKind::Today,
                    Day::Today(1..) => DayKind::Ahead,
                    Day::Today(_) => DayKind::Ago,
                };
                Filled::Day(kind, day_input(kind, Some(day), &offers, window, cx))
            }
        }
    }

    /// Whether another condition takes the same.
    fn fits(&self, kind: WhenKind) -> bool {
        match self {
            Filled::Nothing => matches!(kind, WhenKind::Empty | WhenKind::Filled),
            Filled::Choices { .. } => matches!(kind, WhenKind::Is | WhenKind::IsNot),
            Filled::Words(_) => matches!(kind, WhenKind::Contains | WhenKind::Not),
            Filled::Number(_) => {
                matches!(kind, WhenKind::Equals | WhenKind::Above | WhenKind::Below)
            }
            Filled::Day(..) => matches!(
                kind,
                WhenKind::On
                    | WhenKind::Before
                    | WhenKind::OnOrBefore
                    | WhenKind::After
                    | WhenKind::OnOrAfter
            ),
        }
    }

    fn editor(&self) -> Option<&Entity<FieldEditor>> {
        match self {
            Filled::Words(editor) | Filled::Number(editor) => Some(editor),
            Filled::Day(_, editor) => editor.as_ref(),
            Filled::Nothing | Filled::Choices { .. } => None,
        }
    }

    /// The whole condition, or what is still missing.
    fn when(&self, kind: WhenKind, cx: &App) -> Result<When, String> {
        let value = self.editor().map(|it| it.read(cx).value(cx)).transpose()?;
        let value = value.unwrap_or_default();
        let number = || value.as_f64().ok_or("Enter a number");
        let words = || {
            let words = value.as_str().map(str::trim).filter(|it| !it.is_empty());
            words.map(String::from).ok_or("Enter the words to look for")
        };
        let day = || {
            let Filled::Day(day, _) = self else {
                return Err("Choose a day");
            };
            let days = || {
                let days = value.as_f64().filter(|it| it.fract() == 0.);
                let days = days.filter(|it| (0. ..=99_999.).contains(it));
                let days = days.map(|it| it as i32);
                days.ok_or("Enter a whole number of days, such as 7")
            };
            Ok(match day {
                DayKind::Today => Day::Today(0),
                DayKind::Ahead => Day::Today(days()?),
                DayKind::Ago => Day::Today(-days()?),
                DayKind::Date => {
                    let date = value.as_str().and_then(|it| it.parse::<NaiveDate>().ok());
                    Day::Fixed(date.ok_or("Enter a date")?)
                }
            })
        };
        Ok(match kind {
            WhenKind::Is | WhenKind::IsNot => match self {
                Filled::Choices {
                    test: Some(Test::Any(all)),
                    ..
                } if !all.is_empty() => When::Is(all.clone()),
                Filled::Choices {
                    test: Some(Test::NoneOf(all)),
                    ..
                } if !all.is_empty() => When::IsNot(all.clone()),
                _ => return Err("Choose what it has to be".into()),
            },
            WhenKind::Empty => When::Empty,
            WhenKind::Filled => When::Filled,
            WhenKind::Contains => When::Contains(words()?),
            WhenKind::Not => When::Not(words()?),
            WhenKind::Equals => When::Equals(number()?),
            WhenKind::Above => When::Above(number()?),
            WhenKind::Below => When::Below(number()?),
            WhenKind::On => When::On(day()?),
            WhenKind::Before => When::Before(day()?),
            WhenKind::OnOrBefore => When::OnOrBefore(day()?),
            WhenKind::After => When::After(day()?),
            WhenKind::OnOrAfter => When::OnOrAfter(day()?),
        })
    }
}

/// Marks a rule in the hand.
struct InHand;

/// What moves with the pointer.
struct Carried(SharedString);

impl Render for Carried {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        carried(self.0.clone(), cx)
    }
}

impl Format {
    pub fn new(space: &str, session: &Session) -> Format {
        let me = &session.account;
        Format {
            setting: format!("app.format.{space}"),
            // Until they are read, so nothing goes over them.
            is_unread: true,
            space: space.into(),
            me: Choice {
                name: me.display_name.clone(),
                ids: vec![me.account_id.clone()],
            },
            rules: Vec::new(),
            misfits: Vec::new(),
            panel: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.panel.is_some()
    }

    fn editing(&mut self) -> Option<&mut Editing> {
        self.panel.as_mut()?.editing.as_mut()
    }
}

impl List {
    /// A timeline has colours of its own.
    fn has_formats(&self) -> bool {
        self.time.is_none()
    }

    /// Another list of this space can have changed them.
    pub(super) fn read_formats(&mut self) {
        let store = self.copy.store.borrow();
        let saved = store.as_ref().map(|it| it.setting(&self.format.setting));
        // Those that are here stay when it can't read them.
        let Some(Ok(saved)) = saved else {
            self.format.is_unread = true;
            return;
        };
        let saved = saved.map_or(Ok(Vec::new()), |it| serde_json::from_str(&it));
        self.format.is_unread = saved.is_err();
        let saved: Vec<FormatRule> = saved.unwrap_or_default();
        if saved != self.format.rules {
            self.format.rules = saved;
            // Those of the panel are about the place of a rule in the old ones.
            if let Some(panel) = &mut self.format.panel {
                (panel.editing, panel.held, panel.deleted) = (None, None, None);
            }
        }
    }

    /// Colours the table by the rules that still fit.
    pub(super) fn show_formats(&mut self, cx: &mut Context<Self>) {
        if !self.has_formats() {
            return;
        }
        let area = self.area.read(cx);
        let (Some(index), Some(names)) = (area.index(), area.names()) else {
            return;
        };
        let rules = &self.format.rules;
        let misfits: Vec<_> = rules.iter().map(|it| misfit(it, names, index)).collect();
        let works = |(_, misfit): &(&FormatRule, &Option<Misfit>)| {
            !misfit.as_ref().is_some_and(Misfit::stops)
        };
        let working = rules.iter().zip(&misfits).filter(works);
        let working: Vec<FormatRule> = working.map(|(rule, _)| rule.clone()).collect();
        self.format.misfits = misfits;
        self.table
            .update(cx, |table, cx| table.set_formats(working.into(), cx));
        cx.notify();
    }

    pub(super) fn save_formats(&mut self, cx: &mut Context<Self>) {
        if self.format.is_unread {
            // Saving would replace them.
            self.say(
                "This Jirst can't read the format rules of this space, so they can't change here",
                cx,
            );
            self.read_formats();
            return self.show_formats(cx);
        }
        let mut failed = None;
        if let Ok(rules) = serde_json::to_string(&self.format.rules)
            && let Some(store) = self.copy.store.borrow_mut().as_mut()
        {
            let saved = store.set_setting(&self.format.setting, &rules);
            failed = saved.err();
        }
        if let Some(error) = failed {
            self.say(format!("Jirst couldn't save the format rules: {error}"), cx);
        }
        self.show_formats(cx);
    }

    pub fn toggle_formats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.format.is_open() {
            self.format.panel = None;
            self.table.focus_handle(cx).focus(window, cx);
            return cx.notify();
        }
        let list = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let is_held = |list: &List| {
                let panel = list.format.panel.as_ref();
                panel.is_some_and(|it| it.held.is_some())
            };
            if event.keystroke.key == "escape"
                && cx.has_active_drag()
                && list.upgrade().is_some_and(|it| is_held(it.read(cx)))
            {
                cx.stop_propagation();
                cx.stop_active_drag(window);
                let _ = list.update(cx, |list, cx| list.let_go(false, cx));
            }
        });
        let panel = Panel {
            editing: None,
            held: None,
            deleted: None,
            scroll: ScrollHandle::new(),
            edges: EdgeScroll::default(),
            focus: cx.focus_handle(),
            add: cx.focus_handle(),
            change: cx.focus_handle(),
            last: 0,
            _keys: keys,
        };
        // After the menu, which gives the keyboard back.
        let add = panel.add.clone();
        cx.defer_in(window, move |_, window, cx| add.focus(window, cx));
        self.format.panel = Some(panel);
        cx.notify();
    }

    /// Closes the rule that someone changes, or else the panel. `false` when it wasn't open.
    pub fn close_formats(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(panel) = &self.format.panel else {
            return false;
        };
        match panel.editing.is_some() {
            true => self.leave_rule(window, cx),
            false => self.toggle_formats(window, cx),
        }
        true
    }

    fn values(&self) -> Rc<Values> {
        Rc::new(Values {
            offers: self.offers.clone(),
            space: self.format.space.clone(),
            me: self.format.me.clone(),
        })
    }

    /// Opens a rule to change, or a new one.
    fn change_rule(&mut self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let offers = self.values();
        let rule = at.and_then(|at| self.format.rules.get(at));
        let field = rule.map(|it| offers.field(&it.field, cx));
        // One that is gone can't be chosen again.
        let field = field.filter(|field| {
            let kind = rule.map(|it| it.when.kind());
            let is_here = offers.fields(cx).iter().any(|it| it.id == field.id);
            is_here && kind.is_some_and(|kind| choices(field).contains(&kind))
        });
        let when = rule.filter(|_| field.is_some()).map(|it| it.when.clone());
        let used = self.format.rules.len();
        let colour = rule.map_or(CardColour::ALL[used % CardColour::ALL.len()], |it| {
            it.colour
        });
        let whole_row = rule.is_none_or(|it| it.whole_row);
        let kind = when.as_ref().map_or(WhenKind::Empty, When::kind);
        let value = match &field {
            Some(field) => Filled::new(field, kind, when.as_ref(), offers, window, cx),
            None => Filled::Nothing,
        };
        let field_focus = cx.focus_handle();
        field_focus.focus(window, cx);
        if let Some(panel) = &mut self.format.panel {
            panel.deleted = None;
            panel.editing = Some(Editing {
                at,
                colour,
                whole_row,
                field,
                kind,
                value,
                adding: None,
                field_focus,
                wrong: None,
            });
        }
        self.show_form();
        cx.notify();
    }

    /// Scrolls to the whole rule that someone changes. It grows with each choice.
    fn show_form(&self) {
        if let Some(panel) = &self.format.panel
            && let Some(editing) = &panel.editing
        {
            let at = editing.at.unwrap_or(self.format.rules.len());
            panel.scroll.scroll_to_item(at);
        }
    }

    /// Goes back to the rules without changing this one.
    fn leave_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.format.rules.len();
        if let Some(panel) = &mut self.format.panel
            && let Some(editing) = panel.editing.take()
        {
            panel.last = editing.at.unwrap_or(count);
            match panel.last < count {
                true => panel.change.focus(window, cx),
                false => panel.add.focus(window, cx),
            }
        }
        cx.notify();
    }

    fn open_fields(&mut self, is_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let offers = self.values();
        let adding = is_open.then(|| Adding::new(&*offers, &[], Self::choose_field, window, cx));
        if let Some(editing) = self.format.editing() {
            editing.adding = adding;
        }
        cx.notify();
    }

    /// As in Jira, another field starts with the usual condition for it.
    fn choose_field(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let offers = self.values();
        let field = offers.field(&id, cx);
        let kind = choices(&field)[0];
        let value = Filled::new(&field, kind, None, offers, window, cx);
        if let Some(editing) = self.format.editing() {
            (editing.adding, editing.wrong) = (None, None);
            editing.field_focus.focus(window, cx);
            (editing.field, editing.kind, editing.value) = (Some(field), kind, value);
        }
        self.show_form();
        cx.notify();
    }

    fn choose_kind(&mut self, kind: WhenKind, window: &mut Window, cx: &mut Context<Self>) {
        let offers = self.values();
        let Some(editing) = self.format.editing() else {
            return;
        };
        (editing.kind, editing.wrong) = (kind, None);
        let field = editing.field.clone().filter(|_| !editing.value.fits(kind));
        if let Some(field) = field {
            let value = Filled::new(&field, kind, None, offers, window, cx);
            if let Some(editing) = self.format.editing() {
                editing.value = value;
            }
        }
        self.show_form();
        cx.notify();
    }

    fn choose_values(&mut self, filter: &FieldFilter, cx: &mut Context<Self>) {
        if let Some(editing) = self.format.editing()
            && let Filled::Choices { test, .. } = &mut editing.value
        {
            *test = Some(filter.test.clone());
            editing.wrong = None;
        }
        cx.notify();
    }

    fn choose_day(&mut self, kind: DayKind, window: &mut Window, cx: &mut Context<Self>) {
        let offers = self.values();
        let input = day_input(kind, None, &offers, window, cx);
        if let Some(editing) = self.format.editing() {
            (editing.value, editing.wrong) = (Filled::Day(kind, input), None);
        }
        self.show_form();
        cx.notify();
    }

    fn save_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.format.editing() else {
            return;
        };
        let when = match &editing.field {
            None => Err("Choose a field".into()),
            Some(field) => editing.value.when(editing.kind, cx).map(|it| (field, it)),
        };
        let (field, when) = match when {
            Ok((field, when)) => (field.id.clone(), when),
            Err(why) => {
                match editing.value.editor().filter(|_| editing.field.is_some()) {
                    Some(editor) => editor.update(cx, |editor, cx| {
                        editor.refuse(why, cx);
                        editor.open(window, cx);
                    }),
                    None => editing.wrong = Some(why.into()),
                }
                self.show_form();
                return cx.notify();
            }
        };
        let rule = FormatRule {
            colour: editing.colour,
            whole_row: editing.whole_row,
            field,
            when,
        };
        let rules = editing.at;
        match rules.and_then(|at| self.format.rules.get_mut(at)) {
            Some(old) => *old = rule,
            None => self.format.rules.push(rule),
        }
        self.leave_rule(window, cx);
        self.save_formats(cx);
    }

    fn move_rule(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let rules = &mut self.format.rules;
        if from.max(to) >= rules.len() {
            return;
        }
        let rule = rules.remove(from);
        rules.insert(to, rule);
        self.save_formats(cx);
    }

    fn delete_rule(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if at >= self.format.rules.len() {
            return;
        }
        let rule = self.format.rules.remove(at);
        if let Some(panel) = &mut self.format.panel {
            panel.deleted = Some((at, rule));
            // Its buttons had the keyboard. After the menu, which gives it back.
            let add = panel.add.clone();
            cx.defer_in(window, move |_, window, cx| add.focus(window, cx));
        }
        self.save_formats(cx);
    }

    fn undo_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.format.panel
            && let Some((at, rule)) = panel.deleted.take()
        {
            let at = at.min(self.format.rules.len());
            panel.last = at;
            panel.change.focus(window, cx);
            self.format.rules.insert(at, rule);
            self.save_formats(cx);
        }
    }

    fn hold(&mut self, at: usize, cx: &mut Context<Self>) {
        let rules = self.format.rules.clone();
        if let Some(panel) = &mut self.format.panel {
            panel.held = Some((at, rules));
        }
        cx.notify();
    }

    /// The rule in the hand takes the place of the one under the pointer, also when the panel
    /// scrolls below it. The rows get their new colours at once.
    fn hold_over(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let count = self.format.rules.len();
        let Some(panel) = &mut self.format.panel else {
            return;
        };
        let area = panel.scroll.bounds();
        let Some((held, _)) = &mut panel.held else {
            return;
        };
        if at.x < area.left() || at.x > area.right() {
            return;
        }
        let undo = panel.deleted.as_ref().map(|(at, _)| *at);
        let (scroll, scrolled) = (&panel.scroll, panel.scroll.offset().y);
        let place = |rule: usize| {
            // "Undo" stands between them.
            let line = rule + usize::from(undo.is_some_and(|undo| undo <= rule));
            let bounds = scroll.bounds_for_item(line)?;
            Some((bounds.top() + scrolled, bounds.bottom() + scrolled))
        };
        // Below the last rule, it becomes the last.
        let is_over = |&rule: &usize| {
            let is_last = rule + 1 == count;
            place(rule).is_some_and(|(top, end)| at.y >= top && (is_last || at.y < end))
        };
        let Some(over) = (0..count).find(is_over) else {
            return;
        };
        // Before its middle it only comes next to it. Otherwise the two would keep changing places
        // when one is higher.
        let middle = place(over).map_or(at.y, |(top, end)| (top + end) / 2.);
        let to = match (*held).cmp(&over) {
            Ordering::Less if at.y <= middle => over - 1,
            Ordering::Greater if at.y >= middle => over + 1,
            _ => over,
        };
        if to != *held {
            let rule = self.format.rules.remove(*held);
            self.format.rules.insert(to, rule);
            *held = to;
            self.show_formats(cx);
        }
    }

    /// Someone let go of a rule, or wants it back where it was.
    fn let_go(&mut self, keep: bool, cx: &mut Context<Self>) {
        let held = self.format.panel.as_mut().and_then(|it| it.held.take());
        let Some((_, before)) = held else { return };
        match keep {
            true => self.save_formats(cx),
            false => {
                self.format.rules = before;
                self.show_formats(cx);
            }
        }
    }

    /// Whether the panel takes the place of the rows, because there is no room for both.
    pub(super) fn is_covered(&self) -> bool {
        let room = self.room.get();
        self.format.is_open() && room > px(0.) && room < SIDE + NARROWEST
    }

    pub(super) fn format_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panel = self.format.panel.as_ref()?;
        if panel.held.is_some() {
            if !cx.has_active_drag() {
                cx.defer_in(window, |this, _, cx| this.let_go(true, cx));
            } else {
                if cx.active_drag_cursor_style() != Some(CursorStyle::ClosedHand) {
                    cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
                }
                panel.edges.follow(&panel.scroll, window, cx.entity_id());
                // Once this is drawn, so it knows where the rules are.
                cx.defer_in(window, |this, window, cx| {
                    this.hold_over(window.mouse_position(), cx);
                });
            }
        }
        let roles = cx.roles();
        let close = Button::new("close-formats")
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip("Close")
            .accessibility_label("Close format rules")
            .on_click(cx.listener(|this, _, window, cx| this.toggle_formats(window, cx)));
        let title = h_flex()
            .justify_between()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Format rules"),
            )
            .child(close);
        let mine = "Only you see these rules";
        let mine = div()
            .id("only-mine")
            .role(Role::Note)
            .aria_label(mine)
            .text_sm()
            .text_color(roles.text_muted)
            .child(mine)
            .test_support();
        let count = self.format.rules.len();
        let is_changing = panel.editing.is_some();
        let is_new = panel.editing.as_ref().is_some_and(|it| it.at.is_none());
        let about = match count {
            0 if is_changing => None,
            0 => Some(
                "Give rows or cells a colour while something is true, such as a due date before today.",
            ),
            1 => None,
            _ => Some("The first rule that fits gives the colour."),
        };
        let about = about.map(|text| {
            div()
                .id("about-rules")
                .role(Role::Note)
                .aria_label(text)
                .test_support()
                .text_sm()
                .text_color(roles.text_muted)
                .child(text)
        });
        let top = v_flex().flex_shrink_0().px_4().pt_4().pb_2().gap_1();
        let top = top.child(title).child(mine).children(about);
        let undo = panel.deleted.as_ref().map(|(at, _)| {
            let undo = Button::new("undo-rule").link().small().label("Undo");
            let line = h_flex()
                .id("deleted-rule")
                .role(Role::Status)
                .aria_label("Rule deleted")
                .test_support()
                .px_4()
                .py_1()
                .gap_2()
                .text_sm()
                .child("Rule deleted")
                .child(undo.on_click(cx.listener(|this, _, window, cx| {
                    this.undo_delete(window, cx);
                })));
            (*at, line.into_any_element())
        });
        let add = Button::new("add-rule")
            .ghost()
            .small()
            .icon(IconName::Plus)
            .label("Add a rule")
            .track_focus(&panel.add)
            .on_click(cx.listener(|this, _, window, cx| this.change_rule(None, window, cx)));
        // As in Jira, one at a time.
        let add = (!is_changing).then(|| h_flex().px_2().py_1().child(add));
        let (focus, scroll) = (panel.focus.clone(), panel.scroll.clone());
        let changed = panel.editing.as_ref().and_then(|it| it.at);
        let mut rules: Vec<AnyElement> = (0..count)
            .map(|at| match changed == Some(at) {
                true => self.rule_form(cx),
                false => self.rule_line(at, is_changing, cx),
            })
            .collect();
        // Where the rule was.
        if let Some((at, undo)) = undo {
            rules.insert(at.min(count), undo);
        }
        let new = is_new.then(|| self.rule_form(cx));
        let is_alone = self.is_covered();
        let panel = v_flex()
            .id("format-panel")
            .role(Role::Group)
            .aria_label("Format rules")
            .test_support()
            .track_focus(&focus)
            // Escape closes it from a field too.
            .key_context("ViewSettings")
            .map(|panel| match is_alone {
                true => panel.flex_1().min_w_0(),
                false => panel.w(SIDE).flex_shrink_0(),
            })
            .h_full()
            .bg(roles.raised)
            .border_l_1()
            .border_t_1()
            .border_color(roles.line)
            .child(top)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("format-rules")
                            .size_full()
                            .pb_4()
                            .overflow_y_scroll()
                            .track_scroll(&scroll)
                            // It scrolls when it is drawn, also when no rule changes place.
                            .on_drag_move(
                                cx.listener(|_, _: &DragMoveEvent<InHand>, _, cx| cx.notify()),
                            )
                            .children(rules)
                            .children(new)
                            .children(add),
                    )
                    .vertical_scrollbar(&scroll),
            );
        Some(panel.into_any_element())
    }

    /// Why a rule colours less than it says.
    fn trouble_with(&self, at: usize, cx: &App) -> Option<AnyElement> {
        let line = |text: &str| {
            let line = div().id("trouble").role(Role::Note);
            line.aria_label(text.to_string()).test_support()
        };
        let muted = |text: String| {
            let line = line(&text).text_xs().text_color(cx.roles().text_muted);
            line.child(text).into_any_element()
        };
        let wrong = |text: String| line(&text).child(problem(text, cx)).into_any_element();
        let rule = self.format.rules.get(at)?;
        match self.format.misfits.get(at).and_then(|it| it.as_ref()) {
            Some(Misfit::Field) => Some(wrong("This field is gone or has changed".into())),
            Some(Misfit::Choice(name)) => Some(wrong(format!("\"{name}\" is gone"))),
            Some(Misfit::Unused(name)) => Some(muted(format!("No work item has \"{name}\" now"))),
            None => {
                let mut columns = self.view.columns.iter();
                let is_shown = rule.whole_row || columns.any(|it| shows(&it.field, &rule.field));
                (!is_shown).then(|| muted("The list doesn't have this column now".into()))
            }
        }
    }

    fn rule_line(&self, at: usize, is_off: bool, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let (Some(rule), Some(panel)) = (self.format.rules.get(at), &self.format.panel) else {
            return Empty.into_any_element();
        };
        let misfit = self.format.misfits.get(at).and_then(|it| it.as_ref());
        let mut field = self.offers.field(&rule.field, cx);
        // Then all it knows is a number that says nothing.
        if misfit == Some(&Misfit::Field) && field.name == field.id {
            field.name = "A field".into();
        }
        let text = sentence(&field, &rule.when, DateStyle::of_system());
        let part = match rule.whole_row {
            true => "Row",
            false => "Cell",
        };
        let colour = card_colour(rule.colour, cx).0;
        let label = SharedString::from(format!("{colour} {}: {text}", part.to_lowercase()));
        let is_held = panel.held.as_ref().is_some_and(|it| it.0 == at) && cx.has_active_drag();
        let count = self.format.rules.len();
        let grip = (count > 1 && !is_off).then(|| {
            let (this, carried) = (cx.weak_entity(), SharedString::from(text.clone()));
            div()
                .id(("rule-grip", at))
                .test_support()
                .absolute()
                .left(px(3.))
                .top_2()
                .h_5()
                .w(px(12.))
                .flex()
                .items_center()
                .cursor_grab()
                .map(unseen)
                .group_hover("rule", seen)
                .child(
                    Icon::new(IconName::GripVertical)
                        .xsmall()
                        .text_color(roles.text_muted),
                )
                .on_drag(InHand, move |_, _, _, cx| {
                    let _ = this.update(cx, |this, cx| this.hold(at, cx));
                    cx.new(|_| Carried(carried.clone()))
                })
        });
        let change = Button::new(("change-rule", at))
            .ghost()
            .xsmall()
            .icon(IconName::Pencil)
            .disabled(is_off)
            .tooltip("Change")
            .accessibility_label(format!("Change rule: {label}"))
            .when(panel.last == at, |it| it.track_focus(&panel.change))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.change_rule(Some(at), window, cx);
            }));
        let this = cx.weak_entity();
        let more = Button::new(("more-rule", at))
            .ghost()
            .xsmall()
            .icon(IconName::Ellipsis)
            .disabled(is_off)
            .accessibility_label(format!("More actions for rule: {label}"))
            .hint("More actions")
            .dropdown_menu(move |menu, _, _| {
                type Act = fn(&mut List, usize, &mut Window, &mut Context<List>);
                let item = |label: &'static str, can: bool, act: Act| {
                    let this = this.clone();
                    let item = PopupMenuItem::new(label).disabled(!can);
                    item.on_click(move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| act(this, at, window, cx));
                    })
                };
                menu.item(item("Move up", at > 0, |this, at, _, cx| {
                    this.move_rule(at, at - 1, cx);
                }))
                .item(item("Move down", at + 1 < count, |this, at, _, cx| {
                    this.move_rule(at, at + 1, cx);
                }))
                .separator()
                .item(item("Delete", true, List::delete_rule))
            });
        let words = v_flex()
            .id("rule-words")
            .when(!is_off, |it| {
                let change = cx.listener(move |this, _, window, cx| {
                    this.change_rule(Some(at), window, cx);
                });
                it.cursor_pointer().on_click(change)
            })
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(clamped("rule-text", text, 2))
            .child(div().text_xs().text_color(roles.text_muted).child(part))
            .children(self.trouble_with(at, cx));
        h_flex()
            .id(("rule", at))
            .role(Role::ListItem)
            .aria_label(label)
            .test_support()
            .group("rule")
            .relative()
            .items_start()
            .px_4()
            .py_2()
            .gap_2()
            .text_sm()
            .when(is_held, left_behind)
            .children(grip)
            .child(div().pt_1().child(format_square(rule.colour, cx)))
            .child(words)
            .child(h_flex().flex_shrink_0().child(change).child(more))
            .into_any_element()
    }

    fn rule_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let editing = self
            .format
            .panel
            .as_ref()
            .and_then(|it| it.editing.as_ref());
        let Some(editing) = editing else {
            return Empty.into_any_element();
        };
        let roles = cx.roles();
        let this = cx.weak_entity();
        let colour = colour_button(
            "rule-colour".into(),
            "this rule",
            Some(card_colour(editing.colour, cx).0.into()),
            editing.colour,
            format_square,
            move |colour, cx| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(editing) = this.format.editing() {
                        editing.colour = colour;
                    }
                    cx.notify();
                });
            },
            cx,
        );
        let part = |id: &'static str, label: &'static str, row: bool, cx: &mut Context<Self>| {
            let is_on = editing.whole_row == row;
            let button = Button::new(id).ghost().small().label(label).toggled(is_on);
            chosen(button, is_on, cx).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(editing) = this.format.editing() {
                    editing.whole_row = row;
                }
                cx.notify();
            }))
        };
        let parts = h_flex()
            .id("rule-part")
            .role(Role::Group)
            .aria_label("What gets the colour")
            .gap_0p5()
            .child(part("whole-row", "Row", true, cx))
            .child(part("one-cell", "Cell", false, cx));
        let look = h_flex()
            .justify_between()
            .child(div().ml_neg_2().child(colour))
            .child(parts);
        let wide = |button: Button, label: &str, text: SharedString, is_empty: bool| {
            button
                .w_full()
                .px_2p5()
                .accessibility_label(format!("{label}: {text}"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_left()
                        .when(is_empty, |it| it.text_color(roles.text_muted))
                        .child(name("value", text)),
                )
                .child(
                    Icon::new(IconName::ChevronDown)
                        .small()
                        .text_color(roles.text_muted),
                )
        };
        let chosen_field = editing.field.as_ref();
        let field_name = chosen_field.map_or("Choose a field".into(), |it| it.name.clone().into());
        let button = Button::new("rule-field").track_focus(&editing.field_focus);
        let button = wide(button, "Field", field_name, chosen_field.is_none());
        let field = add_button(button, editing.adding.as_ref(), Self::open_fields, cx);
        let labelled = |label: &'static str, control: AnyElement| {
            v_flex().gap_1().child(section(label, cx)).child(control)
        };
        let condition = chosen_field.map(|field| {
            if let Filled::Choices { field, .. } = &editing.value {
                return field.clone().into_any_element();
            }
            let (this, now, all) = (cx.weak_entity(), editing.kind, choices(field));
            let button = Button::new("rule-condition");
            let button = wide(button, "Condition", kind_name(now).into(), false);
            let menu = button.dropdown_menu(move |menu, _, _| {
                all.iter().fold(menu, |menu, &kind| {
                    let this = this.clone();
                    let item = PopupMenuItem::new(kind_name(kind)).checked(kind == now);
                    menu.item(item.on_click(move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| this.choose_kind(kind, window, cx));
                    }))
                })
            });
            menu.into_any_element()
        });
        let day = match &editing.value {
            Filled::Day(now, _) => {
                let (this, now) = (cx.weak_entity(), *now);
                let button = wide(Button::new("rule-day"), "Day", now.name().into(), false);
                let menu = button.dropdown_menu(move |menu, _, _| {
                    DayKind::ALL.into_iter().fold(menu, |menu, kind| {
                        let this = this.clone();
                        let item = PopupMenuItem::new(kind.name()).checked(kind == now);
                        menu.item(item.on_click(move |_, window, cx| {
                            let _ = this.update(cx, |this, cx| this.choose_day(kind, window, cx));
                        }))
                    })
                });
                Some(menu.into_any_element())
            }
            _ => None,
        };
        let value = editing
            .value
            .editor()
            .map(|it| it.clone().into_any_element());
        let wrong = editing.wrong.clone().map(|text| {
            div()
                .id("rule-wrong")
                .role(Role::Alert)
                .aria_label(text.clone())
                .child(problem(text, cx))
                .test_support()
        });
        let save = Button::new("save-rule")
            .primary()
            .small()
            .label("Save rule")
            .on_click(cx.listener(|this, _, window, cx| this.save_rule(window, cx)));
        let cancel = Button::new("cancel-rule")
            .ghost()
            .small()
            .label("Cancel")
            .on_click(cx.listener(|this, _, window, cx| this.leave_rule(window, cx)));
        v_flex()
            .id("rule-form")
            .role(Role::Form)
            .aria_label(match editing.at {
                Some(_) => "Change rule",
                None => "New rule",
            })
            .test_support()
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save_rule(window, cx)))
            .px_4()
            .py_3()
            .gap_3()
            .text_sm()
            // Between the other rules it has to be clear what belongs to it.
            .border_t_1()
            .border_b_1()
            .border_color(roles.line)
            .child(look)
            .child(labelled("Field", field))
            .children(condition.map(|it| labelled("Condition", it).children(day).children(value)))
            .children(wrong)
            .child(h_flex().gap_2().child(save).child(cancel))
            .into_any_element()
    }
}
