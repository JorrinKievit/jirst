//! The panel with the settings of a view: its layout, filters, sorting and fields.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use chrono::NaiveDate;
use gpui_kit::{
    AnyElement, Context, Entity, IntoElement, Role, SharedString, Subscription, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        radio::{Radio, RadioGroup},
        switch::Switch,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::FieldKind,
    wiki::databases::{
        CardSize, Field, Filter, Kind, Layout, On, Rule, Sort, Tag, Test, Value, View, Wanted,
        can_sort,
    },
};
use serde_json::{Value as Json, json};

use super::{DatabaseView, LAYOUTS, Section, cell::says, entry::named, look_of};
use crate::{
    fields::{FieldEditor, FieldEvent},
    theme::ActiveRoles,
    ui,
};

/// Groups in groups, up to here. More than that no one can read.
const DEEPEST: usize = 3;
const SIZES: [(CardSize, &str); 3] = [
    (CardSize::Small, "Small"),
    (CardSize::Medium, "Medium"),
    (CardSize::Large, "Large"),
];

/// Where a rule or a group is: its place in the group around it, from the outside in.
type Path = Vec<usize>;

/// What someone gives the wanted values in. Everything else is in the view itself.
#[derive(Default)]
pub struct Rules {
    editors: HashMap<Path, (String, Entity<FieldEditor>, Subscription)>,
}

impl Rules {
    /// The rules are other ones now, or in another place.
    pub fn forget(&mut self) {
        self.editors.clear();
    }
}

/// How many rules there are.
pub fn rules_in(filter: &Filter) -> usize {
    match filter {
        Filter::All(all) | Filter::Any(all) => all.iter().map(rules_in).sum(),
        Filter::Rule(_) => 1,
    }
}

fn at<'a>(filter: &'a mut Filter, path: &[usize]) -> Option<&'a mut Filter> {
    let Some((first, rest)) = path.split_first() else {
        return Some(filter);
    };
    match filter {
        Filter::All(all) | Filter::Any(all) => at(all.get_mut(*first)?, rest),
        Filter::Rule(_) => None,
    }
}

fn parts(filter: &mut Filter) -> Option<&mut Vec<Filter>> {
    match filter {
        Filter::All(all) | Filter::Any(all) => Some(all),
        Filter::Rule(_) => None,
    }
}

fn on(field: &Field) -> On {
    On {
        id: field.id.clone(),
        name: field.name.clone(),
    }
}

/// The words of Confluence.
fn called(test: Test, kind: &Kind) -> &'static str {
    let is_day = *kind == Kind::Date;
    match test {
        Test::Is => "is",
        Test::IsNot => "is not",
        Test::Contains => "contains",
        Test::Lacks => "does not contain",
        Test::Empty => "is empty",
        Test::Filled => "is not empty",
        Test::Less if is_day => "is before",
        Test::AtMost if is_day => "is on or before",
        Test::More if is_day => "is after",
        Test::AtLeast if is_day => "is on or after",
        Test::Less => "is less than",
        Test::AtMost => "is at most",
        Test::More => "is more than",
        Test::AtLeast => "is at least",
    }
}

fn first_rule(field: &Field) -> Option<Rule> {
    let tests = Test::all(&field.kind);
    let test = match field.kind {
        // What people look for, instead of exactly this.
        Kind::Checkbox | Kind::Number | Kind::Date => Test::Is,
        _ => Test::Contains,
    };
    let test = tests.iter().find(|it| **it == test).or(tests.first())?;
    let wanted = match field.kind {
        Kind::Checkbox => Wanted::Checked(true),
        _ => Wanted::Nothing,
    };
    Some(Rule {
        on: on(field),
        test: *test,
        wanted,
    })
}

type Act = Rc<dyn Fn(&mut DatabaseView, &mut Window, &mut Context<DatabaseView>)>;

/// Something to choose in a menu: its name, whether it is the one now, and what it does.
type Choice = (SharedString, bool, Act);

/// A button that says what is chosen, with a menu of the others.
fn pick(
    id: impl Into<SharedString>,
    about: &str,
    now: impl Into<SharedString>,
    all: Vec<Choice>,
    cx: &Context<DatabaseView>,
) -> AnyElement {
    let (this, now) = (cx.weak_entity(), now.into());
    Button::new(id.into())
        .outline()
        .small()
        .min_w_0()
        .max_w_full()
        .accessibility_label(format!("{about}: {now}"))
        .child(ui::name("picked", now))
        .dropdown_caret(true)
        .dropdown_menu(move |menu, _, _| {
            let menu = menu.scrollable(true).max_h(px(320.));
            all.iter().fold(menu, |menu, (label, is_now, act)| {
                let (this, act) = (this.clone(), act.clone());
                let item = PopupMenuItem::new(label.clone()).checked(*is_now);
                menu.item(item.on_click(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| act(this, window, cx));
                }))
            })
        })
        .into_any_element()
}

impl DatabaseView {
    fn field(&self, on: &On) -> Option<&Field> {
        let mut fields = self.database.fields.iter();
        fields.find(|it| it.id == on.id).map(|it| &**it)
    }

    fn change_filter(
        &mut self,
        path: &[usize],
        act: impl FnOnce(&mut Filter),
        cx: &mut Context<Self>,
    ) {
        self.change_view(
            |view| {
                if let Some(it) = at(&mut view.filters, path) {
                    act(it);
                }
            },
            cx,
        );
    }

    pub(super) fn add_rule(&mut self, field: &Field, window: &mut Window, cx: &mut Context<Self>) {
        self.add_to(&[], field, window, cx);
    }

    /// Adds a rule to a group, ready to say what it looks for.
    fn add_to(
        &mut self,
        path: &[usize],
        field: &Field,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rule) = first_rule(field) else {
            return self.say("Confluence doesn't give what is in this field", cx);
        };
        let mut place = path.to_vec();
        self.change_filter(
            path,
            |group| {
                if let Some(all) = parts(group) {
                    place.push(all.len());
                    all.push(Filter::Rule(rule.clone()));
                }
            },
            cx,
        );
        if let Some(editor) = self.wanted_editor(&place, &rule, window, cx) {
            window.defer(cx, move |window, cx| {
                editor.update(cx, |it, cx| it.open(window, cx));
            });
        }
    }

    fn remove(&mut self, path: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let Some((last, around)) = path.split_last() else {
            return;
        };
        self.change_filter(
            around,
            |group| {
                if let Some(all) = parts(group).filter(|it| *last < it.len()) {
                    all.remove(*last);
                }
            },
            cx,
        );
        self.rules.forget();
        // The button is gone.
        self.panel_focus.focus(window, cx);
    }

    /// The tags to choose from: those of the field, or everything that it has in an entry.
    fn choices(&self, field: &Field) -> Vec<Tag> {
        if field.kind == Kind::Tags {
            return field.options.clone();
        }
        let mut seen = HashSet::new();
        let mut all = Vec::new();
        for entry in &self.database.entries {
            let Value::Refs(refs) = entry.value(&field.id) else {
                continue;
            };
            for it in refs {
                let id = it.id();
                if !seen.contains(&*id) {
                    seen.insert(id.to_string());
                    let one = Value::Refs(vec![it.clone()]);
                    let label = self.database.text(field, &one, self.data.zone);
                    all.push(Tag {
                        id: id.to_string(),
                        label: label.to_string(),
                    });
                }
            }
        }
        all.sort_by_cached_key(|it| it.label.to_lowercase());
        all
    }

    /// What someone types or chooses the wanted value in. `None` when the test needs none.
    fn wanted_editor(
        &mut self,
        path: &[usize],
        rule: &Rule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<FieldEditor>> {
        let field = self.field(&rule.on)?.clone();
        if matches!(rule.test, Test::Empty | Test::Filled) {
            return None;
        }
        if let Some((of, editor, _)) = self.rules.editors.get(path)
            && *of == field.id
        {
            return Some(editor.clone());
        }
        let kind = match field.kind {
            Kind::Text | Kind::Summary | Kind::Links => FieldKind::Text,
            Kind::Number => FieldKind::Number,
            Kind::Date => FieldKind::Date,
            Kind::Tags | Kind::People | Kind::WorkItems | Kind::Pages | Kind::Entries => {
                let mut all = self.choices(&field);
                // Something that isn't there any more is still what the rule says.
                if let Wanted::Some(wanted) = &rule.wanted {
                    let gone = wanted
                        .iter()
                        .filter(|it| all.iter().all(|has| has.id != it.id));
                    let gone: Vec<_> = gone.cloned().collect();
                    all.extend(gone);
                }
                FieldKind::Choices(all.iter().map(named).collect())
            }
            _ => return None,
        };
        let json = match &rule.wanted {
            Wanted::Text(text) => json!(text),
            Wanted::Number(number) => json!(field.shown_number(*number)),
            Wanted::Day(day) => json!(day.to_string()),
            Wanted::Some(all) => all
                .iter()
                .map(|it| json!({"id": it.id, "name": it.label}))
                .collect(),
            Wanted::Nothing | Wanted::Checked(_) => Json::Null,
        };
        let place: Vec<_> = path.iter().map(usize::to_string).collect();
        let about = (
            format!("wanted-{}", place.join("-")),
            format!("Value for {}", field.name),
        );
        let editor = FieldEditor::alone(about, &kind, &json, &self.help, window, cx);
        let (at, of) = (path.to_vec(), field.clone());
        let listening = cx.subscribe(&editor, move |this, editor, event, cx| {
            if matches!(event, FieldEvent::Changed) {
                // What isn't right yet changes nothing.
                if let Ok(value) = editor.read(cx).value(cx) {
                    let wanted = wanted(&of, &value);
                    this.change_filter(
                        &at,
                        |it| {
                            if let Filter::Rule(rule) = it {
                                rule.wanted = wanted;
                            }
                        },
                        cx,
                    );
                }
            }
        });
        let new = (field.id.clone(), editor.clone(), listening);
        self.rules.editors.insert(path.to_vec(), new);
        Some(editor)
    }

    // How it looks.

    /// The panel with one part of the settings.
    pub(super) fn settings(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = match section {
            Section::Layout => "Layout",
            Section::Filters => "Filter",
            Section::Sorts => "Sort",
            Section::Fields => "Fields",
        };
        let top = self.panel_top("settings-title", title.into(), None, cx);
        let body = match section {
            Section::Layout => self.layout_settings(cx),
            Section::Filters => {
                let filters = self.view.filters.clone();
                self.group(Vec::new(), &filters, window, cx)
            }
            Section::Sorts => self.sort_settings(cx),
            Section::Fields => self.field_settings(cx),
        };
        v_flex()
            .size_full()
            .min_h_0()
            .child(top)
            .child(
                v_flex()
                    .id("view-settings")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_4()
                    .pb_6()
                    .gap_3()
                    .child(body),
            )
            .into_any_element()
    }

    /// The menu to choose a field of these kinds, or none.
    fn pick_field(
        &self,
        about: &'static str,
        kind: &Kind,
        now: Option<&On>,
        none: Option<&'static str>,
        set: fn(&mut View, Option<On>),
        cx: &Context<Self>,
    ) -> AnyElement {
        let fields = self.database.fields.iter().filter(|it| it.kind == *kind);
        let mut all: Vec<Choice> = fields
            .map(|it| {
                let to = on(it);
                let is_now = now.is_some_and(|now| now.id == it.id);
                let act: Act = Rc::new(move |this, _, cx| {
                    this.change_view(|view| set(view, Some(to.clone())), cx);
                });
                (it.name.clone().into(), is_now, act)
            })
            .collect();
        if let Some(none) = none {
            let act: Act = Rc::new(move |this, _, cx| this.change_view(|view| set(view, None), cx));
            all.insert(0, (none.into(), now.is_none(), act));
        }
        let label = match now {
            Some(now) => self.field(now).map_or(&now.name, |it| &it.name).clone(),
            None => none.unwrap_or("Choose a field").into(),
        };
        let picked = pick(about, about, label, all, cx);
        v_flex()
            .gap_1()
            .items_start()
            .child(ui::section(about, cx))
            .child(picked)
            .into_any_element()
    }

    fn layout_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let now = self.view.layout;
        let layouts = RadioGroup::vertical("layouts")
            .children(LAYOUTS.map(|it| {
                let (_, label) = look_of(it);
                Radio::new(label).label(label)
            }))
            .selected_index(LAYOUTS.iter().position(|it| *it == now))
            .on_change(cx.listener(|this, at: &usize, _, cx| {
                if let Some(layout) = LAYOUTS.get(*at) {
                    this.change_view(|view| view.layout = *layout, cx);
                }
            }));
        let size = || {
            let sizes = RadioGroup::horizontal("card-size")
                .children(SIZES.map(|(_, label)| Radio::new(label).label(label)))
                .selected_index(SIZES.iter().position(|it| it.0 == self.view.size))
                .on_change(cx.listener(|this, at: &usize, _, cx| {
                    if let Some((size, _)) = SIZES.get(*at) {
                        this.change_view(|view| view.size = *size, cx);
                    }
                }));
            v_flex()
                .gap_1()
                .child(ui::section("Card width", cx))
                .child(sizes)
                .into_any_element()
        };
        let cover = || {
            self.pick_field(
                "Cover image",
                &Kind::Files,
                self.view.cover.as_ref(),
                Some("None"),
                |view, to| view.cover = to,
                cx,
            )
        };
        let group = |about: &'static str, kind: Kind| {
            let used = self.group_field(&kind).map(|it| on(&it));
            self.pick_field(
                about,
                &kind,
                used.as_ref(),
                None,
                |view, to| view.group = to,
                cx,
            )
        };
        let more = match now {
            Layout::Table => {
                let numbers = Switch::new("number-entries")
                    .small()
                    .checked(!self.view.without_numbers)
                    .label("Number entries")
                    .on_click(cx.listener(|this, is_on: &bool, _, cx| {
                        this.change_view(|view| view.without_numbers = !is_on, cx);
                    }));
                vec![numbers.into_any_element()]
            }
            Layout::Cards => vec![size(), cover()],
            Layout::Board => vec![group("Group by", Kind::Tags), size(), cover()],
            Layout::Calendar | Layout::Timeline => vec![group("Date", Kind::Date)],
        };
        v_flex()
            .gap_4()
            .child(layouts)
            .children(more)
            .into_any_element()
    }

    /// The fields that a filter or a sort can be about.
    fn pick_from(
        &self,
        can: impl Fn(&Field) -> bool,
        now: Option<&str>,
        act: impl Fn(&mut Self, &Field, &mut Window, &mut Context<Self>) + 'static,
    ) -> Vec<Choice> {
        let act = Rc::new(act);
        let fields = self.database.fields.iter().filter(|it| can(it));
        let all = fields.map(|it| {
            let (field, act) = (it.clone(), act.clone());
            let run: Act = Rc::new(move |this, window, cx| act(this, &field, window, cx));
            (it.name.clone().into(), now == Some(&it.id), run)
        });
        all.collect()
    }

    fn group(
        &mut self,
        path: Path,
        filter: &Filter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (all, is_any) = match filter {
            Filter::All(all) => (all, false),
            Filter::Any(all) => (all, true),
            Filter::Rule(rule) => return self.rule(path, rule, window, cx),
        };
        let place: Vec<_> = path.iter().map(usize::to_string).collect();
        let key = place.join("-");
        let is_inner = !path.is_empty();
        let which = (all.len() > 1 || is_inner).then(|| {
            let choice = |label: &'static str, any: bool| {
                let path = path.clone();
                let act: Act = Rc::new(move |this, _, cx| {
                    let turn = |it: &mut Filter| {
                        let all = parts(it).map(std::mem::take).unwrap_or_default();
                        *it = match any {
                            true => Filter::Any(all),
                            false => Filter::All(all),
                        };
                    };
                    this.change_filter(&path, turn, cx);
                });
                (label.into(), any == is_any, act)
            };
            let all = vec![choice("All of these", false), choice("Any of these", true)];
            let now = if is_any {
                "Any of these"
            } else {
                "All of these"
            };
            pick(format!("match-{key}"), "Match", now, all, cx)
        });
        let remove = is_inner.then(|| self.remove_button(&key, &path, "Remove this group", cx));
        let head = (which.is_some() || remove.is_some())
            .then(|| h_flex().justify_between().children(which).children(remove));
        let mut rows = Vec::new();
        for (at, it) in all.iter().enumerate() {
            let mut place = path.clone();
            place.push(at);
            rows.push(self.group(place, it, window, cx));
        }
        let add = {
            let path = path.clone();
            let fields = self.pick_from(
                |it| !Test::all(&it.kind).is_empty(),
                None,
                move |this, field, window, cx| this.add_to(&path, field, window, cx),
            );
            pick(
                format!("add-filter-{key}"),
                "Add filter",
                "Add filter",
                fields,
                cx,
            )
        };
        let add_group = (path.len() < DEEPEST - 1).then(|| {
            let path = path.clone();
            Button::new(SharedString::from(format!("add-group-{key}")))
                .ghost()
                .small()
                .label("Add group")
                .on_click(cx.listener(move |this, _, _, cx| {
                    let add = |it: &mut Filter| {
                        if let Some(all) = parts(it) {
                            all.push(Filter::Any(Vec::new()));
                        }
                    };
                    this.change_filter(&path, add, cx);
                }))
        });
        let nothing = (all.is_empty() && !is_inner)
            .then(|| says("no-filters", "Without filters, every entry shows.", cx));
        v_flex()
            .id(SharedString::from(format!("filter-group-{key}")))
            .role(Role::Group)
            .aria_label(if is_inner {
                "Group of filters"
            } else {
                "Filters"
            })
            .test_support()
            .gap_3()
            .when(is_inner, |it| {
                it.pl_3().border_l_2().border_color(cx.roles().line)
            })
            .children(head)
            .children(nothing)
            .children(rows)
            .child(h_flex().flex_wrap().gap_1().child(add).children(add_group))
            .into_any_element()
    }

    fn remove_button(
        &self,
        key: &str,
        path: &[usize],
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Button {
        let path = path.to_vec();
        Button::new(SharedString::from(format!("remove-{key}")))
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip(label)
            .accessibility_label(label)
            .on_click(cx.listener(move |this, _, window, cx| this.remove(&path, window, cx)))
    }

    fn rule(
        &mut self,
        path: Path,
        rule: &Rule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let place: Vec<_> = path.iter().map(usize::to_string).collect();
        let key = place.join("-");
        let field = self.field(&rule.on).cloned();
        let of = {
            let path = path.clone();
            let fields = self.pick_from(
                |it| !Test::all(&it.kind).is_empty(),
                Some(&rule.on.id),
                move |this, field, _, cx| {
                    let Some(new) = first_rule(field) else { return };
                    this.rules.forget();
                    this.change_filter(&path, |it| *it = Filter::Rule(new), cx);
                },
            );
            let name = field.as_ref().map_or(&rule.on.name, |it| &it.name);
            pick(
                format!("filter-field-{key}"),
                "Field",
                name.clone(),
                fields,
                cx,
            )
        };
        let test = field.as_ref().map(|field| {
            let tests = Test::all(&field.kind).iter().map(|test| {
                let (path, test) = (path.clone(), *test);
                let act: Act = Rc::new(move |this, _, cx| {
                    let set = |it: &mut Filter| {
                        if let Filter::Rule(rule) = it {
                            rule.test = test;
                        }
                    };
                    this.change_filter(&path, set, cx);
                });
                (called(test, &field.kind).into(), test == rule.test, act)
            });
            let now = called(rule.test, &field.kind);
            pick(
                format!("filter-test-{key}"),
                "Condition",
                now,
                tests.collect(),
                cx,
            )
        });
        let remove = {
            let button = self.remove_button(&key, &path, "Remove this filter", cx);
            button.accessibility_label(format!("Remove the filter on {}", rule.on.name))
        };
        let wanted = match (&rule.wanted, &field) {
            (Wanted::Checked(now), Some(_)) => {
                let choice = |label: &'static str, to: bool| {
                    let path = path.clone();
                    let act: Act = Rc::new(move |this, _, cx| {
                        let set = |it: &mut Filter| {
                            if let Filter::Rule(rule) = it {
                                rule.wanted = Wanted::Checked(to);
                            }
                        };
                        this.change_filter(&path, set, cx);
                    });
                    (label.into(), to == *now, act)
                };
                let all = vec![choice("Checked", true), choice("Not checked", false)];
                let label = if *now { "Checked" } else { "Not checked" };
                Some(pick(
                    format!("filter-wanted-{key}"),
                    "Value",
                    label,
                    all,
                    cx,
                ))
            }
            _ => self
                .wanted_editor(&path, rule, window, cx)
                .map(|it| it.into_any_element()),
        };
        let gone = field.is_none().then(|| {
            let text = "This field is gone, so the filter does nothing.";
            says("filter-gone", text, cx)
        });
        v_flex()
            .id(SharedString::from(format!("filter-{key}")))
            .role(Role::Group)
            .aria_label(format!("Filter on {}", rule.on.name))
            .test_support()
            .gap_1p5()
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .flex_wrap()
                            .gap_1()
                            .child(of)
                            .children(test),
                    )
                    .child(remove),
            )
            .children(wanted)
            .children(gone)
            .into_any_element()
    }

    /// A button that puts something one place up or down.
    fn step(
        &self,
        id: String,
        is_down: bool,
        name: &str,
        can: bool,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Button {
        let (icon, way) = match is_down {
            true => (IconName::ArrowDown, "down"),
            false => (IconName::ArrowUp, "up"),
        };
        Button::new(SharedString::from(format!("{id}-{way}")))
            .ghost()
            .xsmall()
            .icon(icon)
            .disabled(!can)
            .accessibility_label(format!("Move {name} {way}"))
            .on_click(cx.listener(move |this, _, _, cx| act(this, cx)))
    }

    fn sort_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let sorts = &self.view.sorts;
        let last = sorts.len().saturating_sub(1);
        let mut rows = Vec::new();
        for (at, sort) in sorts.iter().enumerate() {
            let field = self.field(&sort.on);
            let title = field.map_or(&sort.on.name, |it| &it.name).clone();
            let used = |id: &str| self.view.sorts.iter().any(|it| it.on.id == id);
            let fields = self.pick_from(
                |it| can_sort(&it.kind) && (it.id == sort.on.id || !used(&it.id)),
                Some(&sort.on.id),
                move |this, field, _, cx| {
                    let to = on(field);
                    this.change_view(
                        |view| {
                            if let Some(it) = view.sorts.get_mut(at) {
                                it.on = to;
                            }
                        },
                        cx,
                    );
                },
            );
            let way = |label: &'static str, is_down: bool| {
                let act: Act = Rc::new(move |this, _, cx| {
                    this.change_view(
                        |view| {
                            if let Some(it) = view.sorts.get_mut(at) {
                                it.is_down = is_down;
                            }
                        },
                        cx,
                    );
                });
                (label.into(), sort.is_down == is_down, act)
            };
            let ways = vec![way("Up", false), way("Down", true)];
            let now = if sort.is_down { "Down" } else { "Up" };
            let swap = |a: usize, b: usize| {
                move |this: &mut Self, cx: &mut Context<Self>| {
                    let swap = |view: &mut View| {
                        if a.max(b) < view.sorts.len() {
                            view.sorts.swap(a, b);
                        }
                    };
                    this.change_view(swap, cx);
                }
            };
            let id = format!("sort-{at}");
            let up = self.step(
                id.clone(),
                false,
                &title,
                at > 0,
                swap(at, at.saturating_sub(1)),
                cx,
            );
            let down = self.step(id, true, &title, at < last, swap(at, at + 1), cx);
            let remove = Button::new(("remove-sort", at))
                .ghost()
                .xsmall()
                .icon(IconName::X)
                .accessibility_label(format!("Don't sort by {title}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change_view(
                        |view| {
                            if at < view.sorts.len() {
                                view.sorts.remove(at);
                            }
                        },
                        cx,
                    );
                    this.panel_focus.focus(window, cx);
                }));
            let gone = field.is_none().then(|| {
                let text = "This field is gone, so this does nothing.";
                says("sort-gone", text, cx)
            });
            let row = h_flex()
                .gap_1()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(pick(
                            format!("sort-field-{at}"),
                            "Sort by",
                            title,
                            fields,
                            cx,
                        ))
                        .child(pick(format!("sort-way-{at}"), "Direction", now, ways, cx)),
                )
                .child(up)
                .child(down)
                .child(remove);
            rows.push(v_flex().gap_1().child(row).children(gone));
        }
        let add = self.pick_from(
            |it| can_sort(&it.kind) && sorts.iter().all(|sort| sort.on.id != it.id),
            None,
            |this, field, _, cx| {
                let sort = Sort {
                    on: on(field),
                    is_down: false,
                };
                this.change_view(|view| view.sorts.push(sort), cx);
            },
        );
        let nothing = sorts.is_empty().then(|| {
            let text = "Without sorting, entries are in the order of Confluence.";
            says("no-sorts", text, cx)
        });
        let add = (!add.is_empty()).then(|| pick("add-sort", "Add sort", "Add sort", add, cx));
        v_flex()
            .gap_3()
            .items_stretch()
            .children(nothing)
            .children(rows)
            .children(add.map(|it| h_flex().child(it)))
            .into_any_element()
    }

    /// All fields in the order of this view, the hidden ones too.
    fn fields_in_order(&self) -> Vec<std::sync::Arc<Field>> {
        let mut fields = self.database.fields.clone();
        let place = |id: &str| self.view.order.iter().position(|it| it == id);
        fields.sort_by_cached_key(|it| place(&it.id).unwrap_or(usize::MAX));
        fields
    }

    fn field_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let fields = self.fields_in_order();
        let is_hidden = |it: &Field| self.view.hidden.contains(&it.id);
        let shown = fields.iter().filter(|it| !is_hidden(it)).count();
        let last = fields.len().saturating_sub(1);
        let mut rows = Vec::new();
        for (at, field) in fields.iter().enumerate() {
            let hidden = is_hidden(field);
            let id = field.id.clone();
            let shows = Checkbox::new(SharedString::from(format!("shows-{id}")))
                .checked(!hidden)
                // A view without any field has nothing to look at.
                .disabled(!hidden && shown == 1)
                .label(super::cell::on_one_line(&field.name))
                .on_change(cx.listener(move |this, shows: &bool, _, cx| {
                    let id = id.clone();
                    this.change_view(
                        |view| match shows {
                            true => _ = view.hidden.remove(&id),
                            false => _ = view.hidden.insert(id),
                        },
                        cx,
                    );
                }));
            let swap = |to: usize| {
                move |this: &mut Self, cx: &mut Context<Self>| {
                    let fields = this.fields_in_order();
                    let mut order: Vec<_> = fields.iter().map(|it| it.id.clone()).collect();
                    if at.max(to) < order.len() {
                        order.swap(at, to);
                        this.change_view(|view| view.order = order, cx);
                    }
                }
            };
            let id = format!("place-{}", field.id);
            let up = self.step(
                id.clone(),
                false,
                &field.name,
                at > 0,
                swap(at.saturating_sub(1)),
                cx,
            );
            let down = self.step(id, true, &field.name, at < last, swap(at + 1), cx);
            rows.push(
                h_flex()
                    .min_h_7()
                    .gap_1()
                    .child(div().flex_1().min_w_0().overflow_hidden().child(shows))
                    .child(up)
                    .child(down),
            );
        }
        let show_all = (shown < fields.len()).then(|| {
            let button = Button::new("show-all-fields").ghost().small();
            let button = button.label("Show all fields");
            button.on_click(cx.listener(|this, _, window, cx| {
                this.change_view(|view| view.hidden.clear(), cx);
                this.panel_focus.focus(window, cx);
            }))
        });
        v_flex()
            .gap_0p5()
            .children(rows)
            .children(show_all.map(|it| h_flex().pt_2().child(it)))
            .into_any_element()
    }
}

/// What an editor says, as a filter wants it.
fn wanted(field: &Field, json: &Json) -> Wanted {
    match json {
        Json::String(text) if field.kind == Kind::Date => match text.parse::<NaiveDate>() {
            Ok(day) => Wanted::Day(day),
            Err(_) => Wanted::Nothing,
        },
        Json::String(text) => Wanted::Text(text.clone()),
        Json::Number(number) => match number.as_f64().map(|it| field.typed_number(it)) {
            Some(Value::Number { value, .. }) => Wanted::Number(value),
            _ => Wanted::Nothing,
        },
        Json::Array(all) => {
            let all = all.iter().filter_map(|it| {
                Some(Tag {
                    id: it["id"].as_str()?.into(),
                    label: it["name"].as_str()?.into(),
                })
            });
            Wanted::Some(all.collect())
        }
        _ => Wanted::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_in_the_groups() {
        let rule = |name: &str| {
            Filter::Rule(Rule {
                on: On {
                    id: name.into(),
                    name: name.into(),
                },
                test: Test::Filled,
                wanted: Wanted::Nothing,
            })
        };
        let mut all = Filter::All(vec![rule("a"), Filter::Any(vec![rule("b"), rule("c")])]);
        assert_eq!(rules_in(&all), 3);
        assert_eq!(at(&mut all, &[1, 1]), Some(&mut rule("c")));
        assert_eq!(at(&mut all, &[1, 2]), None);
        // Not inside a rule.
        assert_eq!(at(&mut all, &[0, 0]), None);
        let whole = all.clone();
        assert_eq!(at(&mut all, &[]), Some(&mut whole.clone()));
    }
}
