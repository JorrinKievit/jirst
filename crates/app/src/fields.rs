//! One editor per kind of field. The panel opens one in the place of a value, and a form such as
//! the create dialog shows all of them at once.

pub(crate) mod choice;
mod date;
pub(crate) mod goals;
mod help;
pub(crate) mod people;
#[cfg(test)]
mod tests;
pub mod text;
mod time;

use std::{cell::Cell, collections::HashMap, rc::Rc, sync::Arc};

use chrono::Weekday;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla,
    IntoElement, KeyBinding, Pixels, Render, Role, SharedString, Subscription, Task, Window,
    actions, anchored,
    assets::IconName,
    base::{DeferredPopover, GlobalState, POPUP_PRIORITY, TestSupportExt, layer_priority},
    component::{
        ElementExt, Icon, Sizable, ThemeStyled,
        button::{Button, ButtonVariants},
        calendar::{CalendarEvent, CalendarState, Date},
        h_flex,
        input::{Input, InputEvent, InputState},
        list::{List, ListEvent, ListState},
        popover::Popover,
        v_flex,
    },
    deferred, div, point,
    prelude::*,
    px,
};
use jirst_core::{
    adf,
    ask::{FieldKind, FormField, Questions, SprintChoice},
    board::CardColour,
    details::name_of,
    duration::WorkTime,
    edits::{Change, Person},
    facts::Named,
    goals::{Goal, HomeKind},
    model::Reference,
};
use serde_json::{Value, json};

use crate::{
    board::card::shown_key,
    edit::{
        ask,
        comment::{DISCARD, confirm},
        note,
    },
    editor::{
        About, RichText, RichTextEvent,
        popup::{from_jiff, to_jiff},
    },
    panel::rich_text::Around,
    theme::ActiveRoles,
    ui::{Priority, WorkType, month, name as cut_off, wrong, wrong_control},
};
use choice::{Look, New, Offer, Pick, Picks, Search, Source};
pub use date::DateStyle;
pub use help::{FormOf, Known, value_of};
use text::{LONGEST, number};

/// From this many characters on, the summary says how many there are.
const COUNTED: usize = 230;

actions!(
    field_editor,
    [
        /// In a form, one line leaves this to the form.
        Save,
        Next,
        Previous,
        Leave,
        OpenCalendar,
        EndLabel
    ]
);

/// The keys in an editor. Call it once, when the app starts.
pub fn init(cx: &mut App) {
    // The first ones go before those of the input itself.
    let typing = Some("FieldEditor > Input");
    let anywhere = Some("FieldEditor");
    cx.bind_keys([
        KeyBinding::new("enter", Save, typing),
        KeyBinding::new("escape", Leave, typing),
        KeyBinding::new("tab", Next, typing),
        KeyBinding::new("shift-tab", Previous, typing),
        KeyBinding::new("down", OpenCalendar, Some("FieldEditor && dates > Input")),
        KeyBinding::new("space", EndLabel, Some("FieldEditor && labels > Input")),
        KeyBinding::new("escape", Leave, anywhere),
        KeyBinding::new("tab", Next, anywhere),
        KeyBinding::new("shift-tab", Previous, anywhere),
        KeyBinding::new("tab", Next, Some("LongField")),
        KeyBinding::new("shift-tab", Previous, Some("LongField")),
    ]);
}

/// What the editors know without asking, and whom they ask. All from the local copy.
pub struct Help {
    /// `None` without sync. Then nothing can be asked.
    pub questions: Option<Arc<dyn Questions>>,
    /// The first one is the person who is signed in.
    pub people: Vec<Person>,
    pub labels: Vec<String>,
    /// These are all there are. Otherwise Jira is asked for more.
    pub has_all_labels: bool,
    /// What a field on one line or a list says while it is empty, such as what counts then.
    pub empty: Option<SharedString>,
    /// Those that some work item has, because Jira doesn't list them for us.
    pub teams: Vec<Named>,
    /// Those of the space, to know which are released or archived.
    pub versions: Vec<Reference>,
    /// The key of the work item above it, whose Atlassian project it has without one of its own.
    pub project_from: Option<String>,
    /// Work items that can be the parent, by key or words. See
    /// [`find_parents`](jirst_core::search::find_parents).
    pub parents: Search<Above>,
    /// By the id that the site gives them.
    pub priorities: HashMap<String, Priority>,
    pub work_types: HashMap<String, WorkType>,
    pub time: WorkTime,
    pub week_start: Weekday,
    /// It says what to look for, and nothing is saved.
    pub is_filter: bool,
    /// People are those who can see the work item, without the one who is signed in. Otherwise
    /// they are those who can be its assignee.
    pub is_for_others: bool,
    /// In a cell of a table, which has the ring and room for one line.
    pub is_cell: bool,
    pub dates: DateStyle,
    pub pictures: Rc<Around>,
    /// This person can't add attachments in the space.
    pub no_files: bool,
}

impl Default for Help {
    fn default() -> Help {
        Help {
            questions: None,
            people: Vec::new(),
            labels: Vec::new(),
            has_all_labels: false,
            empty: None,
            teams: Vec::new(),
            versions: Vec::new(),
            project_from: None,
            parents: Rc::new(|_, _| Vec::new()),
            priorities: HashMap::new(),
            work_types: HashMap::new(),
            time: WorkTime::default(),
            week_start: Weekday::Mon,
            is_filter: false,
            is_for_others: false,
            is_cell: false,
            dates: DateStyle::of_system(),
            pictures: Rc::default(),
            no_files: false,
        }
    }
}

/// A work item that can be the parent.
#[derive(Clone)]
pub struct Above {
    pub id: u64,
    pub key: String,
    pub summary: String,
    /// The id of its work type.
    pub work_type: String,
}

/// Where a field is.
#[derive(Clone)]
pub struct FieldPlace {
    /// The id of the space.
    pub space: String,
    pub space_key: String,
    /// The key of the work item. `None` for a new one.
    pub item: Option<String>,
    pub is_subtask: bool,
    /// It opens at once, and closes when it is saved. Otherwise it's part of a form.
    pub in_panel: bool,
    /// The board that this field is the estimate of.
    pub estimate_of: Option<String>,
    pub help: Rc<Help>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// With Enter, or by choosing something. The keyboard stays at this field.
    Here,
    /// With Tab.
    Next,
    /// With Shift+Tab.
    Previous,
    /// With a click, which decides where the keyboard goes.
    Elsewhere,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldEvent {
    Changed,
    /// It's done, and [`FieldEditor::change`] is what to save. In a form this is only Ctrl+Enter in
    /// a long text, which keeps that key to itself: the form is sent.
    Save(Left),
    /// Everything stays as it was. In a form this is only Escape in a long text: the form closes.
    Cancel,
}

/// Whether Jirst has an editor for it. A sub-task has no sprint of its own.
pub fn can_edit(kind: &FieldKind, is_subtask: bool) -> bool {
    match kind {
        FieldKind::Unknown => false,
        FieldKind::Sprint => !is_subtask,
        _ => true,
    }
}

enum Control {
    List {
        list: Entity<ListState<Picks>>,
        is_open: bool,
        /// Where the keyboard is after the last choice. Enter there means that it's done.
        rest: Option<gpui_kit::component::IndexPath>,
    },
    Line {
        input: Entity<InputState>,
        start: SharedString,
    },
    Day {
        input: Entity<InputState>,
        start: SharedString,
        calendar: Entity<CalendarState>,
        is_open: bool,
    },
    Long(Entity<RichText>),
    /// The summary at the top of the panel, on as many lines as it takes.
    Title(Entity<RichText>),
    /// Jirst can't edit it.
    Nothing,
}

pub struct FieldEditor {
    field: FormField,
    place: FieldPlace,
    /// As Jira gives it, and of a sprint only the open one.
    was: Value,
    control: Control,
    /// What the list started with.
    start: Vec<String>,
    wrong: Option<SharedString>,
    button: FocusHandle,
    at: Rc<Cell<Bounds<Pixels>>>,
    popup_at: Rc<Cell<Bounds<Pixels>>>,
    /// While the calendar is open. A popover around this field then knows that a click in it isn't
    /// a click outside.
    nested: Option<DeferredPopover>,
    /// It said that it is done.
    is_done: bool,
    /// Making a goal or a project, and how someone left the field meanwhile.
    making: Option<Task<()>>,
    leaving: Option<Left>,
    _listening: Vec<Subscription>,
}

impl EventEmitter<FieldEvent> for FieldEditor {}

/// The sprint that isn't closed.
fn open_sprint(value: &Value) -> Value {
    match value {
        Value::Array(all) => {
            let mut open = all.iter().filter(|it| it["state"] != "closed");
            open.next_back().cloned().unwrap_or_default()
        }
        value => value.clone(),
    }
}

fn is_date(kind: &FieldKind) -> bool {
    matches!(kind, FieldKind::Date | FieldKind::DateTime)
}

/// Lists whose value is an array.
fn is_several(kind: &FieldKind) -> bool {
    matches!(
        kind,
        FieldKind::Choices(_)
            | FieldKind::Labels
            | FieldKind::People
            | FieldKind::Groups
            | FieldKind::Versions(_)
            | FieldKind::Components(_)
            | FieldKind::Restriction
            | FieldKind::Goals
    )
}

/// What a site calls its colours, such as `RED` or `BLUE_BOLD`.
fn level_colour(name: Option<&str>) -> CardColour {
    let name = name.unwrap_or_default().to_ascii_uppercase();
    let is = |part: &str| name.contains(part);
    match () {
        () if is("RED") => CardColour::Red,
        () if is("ORANGE") => CardColour::Orange,
        () if is("YELLOW") => CardColour::Yellow,
        () if is("GREEN") || is("LIME") => CardColour::Green,
        () if is("TEAL") => CardColour::Teal,
        () if is("BLUE") || is("NAVY") => CardColour::Blue,
        () if is("PURPLE") || is("MAGENTA") => CardColour::Purple,
        () => CardColour::Grey,
    }
}

impl FieldPlace {
    /// What a value that the field has now looks like in its list.
    fn pick(&self, kind: &FieldKind, value: &Value) -> Option<Pick> {
        if value.is_null() {
            return None;
        }
        if let Some(person) = Person::of(value) {
            return Some(people::pick(&person));
        }
        if goals::kind_of(kind).is_some() {
            return goals::pick(value);
        }
        let id = |value: &Value| match value {
            Value::String(id) => Some(id.clone()),
            Value::Number(id) => Some(id.to_string()),
            _ => None,
        };
        if *kind == FieldKind::Parent {
            let summary = value["fields"]["summary"].as_str().unwrap_or_default();
            let key = value["key"].as_str()?;
            let work_type = id(&value["fields"]["issuetype"]["id"]);
            let look = work_type.and_then(|it| self.help.work_types.get(&it));
            return Some(Pick {
                look: look.map_or(Look::Plain, |it| Look::WorkType(*it)),
                ..Pick::new(
                    id(&value["id"])?,
                    format!("{} {summary}", shown_key(key))
                        .trim_end()
                        .to_string(),
                    value.clone(),
                )
            });
        }
        let own = id(&value["groupId"])
            .or_else(|| id(&value["id"]))
            .or_else(|| id(value))?;
        let own = match id(&value["child"]["id"]) {
            Some(child) => format!("{own}/{child}"),
            None => own,
        };
        let look = self.look(kind, &own);
        let name = name_of(value).unwrap_or_else(|| own.clone());
        Some(Pick {
            look,
            ..Pick::new(own, name, value.clone())
        })
    }

    fn look(&self, kind: &FieldKind, id: &str) -> Look {
        let help = &self.help;
        match kind {
            FieldKind::WorkType(_) => help.work_types.get(id).map(|it| Look::WorkType(*it)),
            FieldKind::Choice(_) => help.priorities.get(id).map(|it| Look::Priority(*it)),
            _ => None,
        }
        .unwrap_or(Look::Plain)
    }

    /// What a list has for this field. `None` for a field without a list.
    fn offer(&self, field: &FormField) -> Option<Offer> {
        let kind = &field.kind;
        let help = &self.help;
        // Jira's own fields have names, and the options of a custom one have values.
        let is_custom = field.id.starts_with("customfield_");
        let is_option = matches!(
            kind,
            FieldKind::Choice(_) | FieldKind::Choices(_) | FieldKind::Cascade(_)
        );
        let called = if is_custom && is_option {
            "value"
        } else {
            "name"
        };
        let json = |it: &Named| json!({"id": &*it.id, called: &*it.name});
        let pick = |it: &Named| {
            let look = match kind {
                FieldKind::Choice(_) if field.id != "priority" => Look::Plain,
                _ => self.look(kind, &it.id),
            };
            Pick {
                look,
                ..Pick::new(&*it.id, it.name.to_string(), json(it))
            }
        };
        let mut headings: &[&str] = &[];
        let mut source = Source::Known;
        let mut none = SharedString::from("None");
        let known: Vec<Pick> = match kind {
            FieldKind::Choice(all)
            | FieldKind::Choices(all)
            | FieldKind::Components(all)
            | FieldKind::WorkType(all)
            | FieldKind::Security(all) => all.iter().map(pick).collect(),
            FieldKind::Team => help.teams.iter().map(pick).collect(),
            FieldKind::Restriction => {
                let space = self.space.clone();
                source = Source::Once(Arc::new(move |jira, _| {
                    let pick = |it: &Named| {
                        let value = json!({"id": &*it.id, "name": &*it.name});
                        Pick::new(&*it.id, it.name.to_string(), value)
                    };
                    Ok(jira.roles(&space)?.iter().map(pick).collect())
                }));
                Vec::new()
            }
            FieldKind::Cascade(all) => {
                let with_children = |(above, below): &(Named, Vec<Named>)| {
                    let below = below.iter().map(|it| {
                        let mut value = json(above);
                        value["child"] = json(it);
                        let id = format!("{}/{}", above.id, it.id);
                        Pick::new(id, format!("{} - {}", above.name, it.name), value)
                    });
                    let mut picks = vec![pick(above)];
                    picks.extend(below);
                    picks
                };
                all.iter().flat_map(with_children).collect()
            }
            FieldKind::Versions(all) => {
                // Only a chosen one can be archived.
                headings = &["Archived", "Unreleased", "Released"];
                let of = |it: &Named, name: &str| {
                    let mut versions = help.versions.iter();
                    let version = versions.find(|version| *version.id == *it.id);
                    version.is_some_and(|version| version.json[name] == true)
                };
                let all = all.iter().filter(|it| !of(it, "archived"));
                all.map(|it| Pick {
                    section: if of(it, "released") { 2 } else { 1 },
                    ..pick(it)
                })
                .collect()
            }
            FieldKind::Labels if help.has_all_labels => {
                help.labels.iter().map(|it| Pick::label(it)).collect()
            }
            FieldKind::Labels => {
                source = Source::Typed(Arc::new(|jira, text| {
                    Ok(jira
                        .labels(text)?
                        .iter()
                        .map(|it| Pick::label(it))
                        .collect())
                }));
                help.labels.iter().map(|it| Pick::label(it)).collect()
            }
            FieldKind::Person | FieldKind::People => {
                let is_assignee = field.id == "assignee";
                none = if is_assignee { "Unassigned" } else { "Nobody" }.into();
                source = Source::Typed(people::find(self));
                // The first one is who is signed in.
                let known = help.people.iter().skip(help.is_for_others.into());
                known.map(people::pick).collect()
            }
            FieldKind::Group | FieldKind::Groups => {
                source = Source::Typed(people::find_groups());
                Vec::new()
            }
            FieldKind::Sprint => {
                let space = self.space.clone();
                source = Source::Once(Arc::new(move |jira, _| {
                    let pick = |it: &SprintChoice| Pick {
                        detail: Some(match it.active {
                            true => format!("{}, active", it.board).into(),
                            false => it.board.clone().into(),
                        }),
                        ..Pick::new(it.id.to_string(), it.name.clone(), it.json())
                    };
                    let mut all = jira.sprints(&space)?;
                    all.sort_by_key(|it| !it.active);
                    Ok(all.iter().map(pick).collect())
                }));
                Vec::new()
            }
            FieldKind::Goals => {
                source = Source::Typed(goals::find(HomeKind::Goal));
                Vec::new()
            }
            FieldKind::AtlassianProject => {
                if let Some(key) = &help.project_from {
                    none = format!("Inherited from {}", shown_key(key)).into();
                }
                source = Source::Typed(goals::find(HomeKind::Project));
                Vec::new()
            }
            FieldKind::Classification => {
                none = "Space default".into();
                source = Source::Once(Arc::new(|jira, _| {
                    let levels = jira.levels()?.into_iter().map(|it| Pick {
                        detail: it.description.map(Into::into),
                        look: Look::Colour(level_colour(it.colour.as_deref())),
                        ..Pick::new(
                            it.id.clone(),
                            it.name.clone(),
                            json!({"id": it.id, "name": it.name}),
                        )
                    });
                    Ok(levels.collect())
                }));
                Vec::new()
            }
            FieldKind::Parent => {
                let (find, types) = (help.parents.clone(), help.work_types.clone());
                source = Source::Copy(Rc::new(move |text, cx| {
                    let pick = |it: Above| {
                        let value = json!({"id": it.id.to_string(), "key": it.key,
                            "fields": {"summary": it.summary, "issuetype": {"id": it.work_type}}});
                        let look = types.get(&it.work_type);
                        Pick {
                            look: look.map_or(Look::Plain, |it| Look::WorkType(*it)),
                            ..Pick::new(
                                it.id.to_string(),
                                format!("{} {}", shown_key(&it.key), it.summary),
                                value,
                            )
                        }
                    };
                    find(text, cx).into_iter().map(pick).collect()
                }));
                Vec::new()
            }
            _ => return None,
        };
        let several = is_several(kind);
        // Jira doesn't let a sub-task lose its parent, and a work item always has a type.
        let has_one = field.required
            || matches!(kind, FieldKind::WorkType(_))
            || *kind == FieldKind::Parent && self.is_subtask;
        Some(Offer {
            none: (!several && !has_one).then_some(none),
            look: match kind {
                FieldKind::Person => Look::Person,
                _ => Look::Plain,
            },
            several,
            known,
            headings,
            source,
            creates: *kind == FieldKind::Labels,
        })
    }

    /// A value as text, for where a field isn't being edited. Empty for no value.
    pub fn text(&self, kind: &FieldKind, value: &Value) -> String {
        match kind {
            FieldKind::Date | FieldKind::DateTime => {
                self.help.dates.show(value, *kind == FieldKind::DateTime)
            }
            FieldKind::Time => time::write(value, &self.help.time),
            FieldKind::LongText => adf::plain(value),
            FieldKind::Text | FieldKind::Url | FieldKind::Number => text::write(value),
            _ => {
                let picks = self.picks(kind, value).into_iter();
                let names: Vec<_> = picks.map(|it| it.name.to_string()).collect();
                names.join(", ")
            }
        }
    }

    fn picks(&self, kind: &FieldKind, value: &Value) -> Vec<Pick> {
        let one = open_sprint(value);
        let all = match kind {
            FieldKind::Restriction => &value["issuerestrictions"]["projectrole"],
            FieldKind::Sprint => &one,
            _ => value,
        };
        let all = match all {
            Value::Array(all) => all,
            one => std::slice::from_ref(one),
        };
        all.iter().filter_map(|it| self.pick(kind, it)).collect()
    }
}

impl FieldEditor {
    /// `value` is as Jira gives it. Leave a sprint out that
    /// [`open_sprint`](jirst_core::edits::open_sprint) doesn't give: the work item can still say
    /// that a closed one is active. In the panel it opens at once and takes the keyboard.
    pub fn new(
        field: &FormField,
        value: &Value,
        place: FieldPlace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FieldEditor {
        let kind = &field.kind;
        let was = match kind {
            FieldKind::Sprint => open_sprint(value),
            _ => value.clone(),
        };
        let mut listening = Vec::new();
        let mut start = Vec::new();
        let control =
            if !can_edit(kind, place.is_subtask) {
                Control::Nothing
            } else if field.id == "summary" && place.in_panel && !place.help.is_cell {
                let about = About {
                    name: field.name.clone().into(),
                    plain: true,
                    ..About::default()
                };
                let text = cx.new(|cx| RichText::new(Some(value), about, window, cx));
                listening.push(
                    cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
                        RichTextEvent::Changed => this.changed(cx),
                        RichTextEvent::Save => this.save(Left::Here, window, cx),
                        RichTextEvent::Leave => this.cancel(cx),
                        _ => {}
                    }),
                );
                Control::Title(text)
            } else if let Some(offer) = place.offer(field) {
                let chosen = place.picks(kind, value);
                start = chosen.iter().map(|it| it.id.clone()).collect();
                let picks = Picks::new(offer, chosen, place.help.questions.clone(), cx);
                let list = cx.new(|cx| ListState::new(picks, window, cx).searchable(true));
                listening.push(
                    cx.subscribe_in(&list, window, |this, _, event, window, cx| {
                        if let ListEvent::Confirm(_) = event {
                            this.chose(window, cx);
                        }
                    }),
                );
                // The line below the list is drawn here.
                listening.push(cx.observe(&list, |_, _, cx| cx.notify()));
                Control::List {
                    list,
                    is_open: false,
                    rest: None,
                }
            } else if *kind == FieldKind::LongText {
                let about = About {
                    name: field.name.clone().into(),
                    hint: "Type / to insert something".into(),
                    plain: false,
                    people: people::mentionable(&place),
                    pictures: place.help.pictures.clone(),
                    no_files: place.help.no_files,
                    item: place.item.clone(),
                    grows: false,
                    page: false,
                    width: Default::default(),
                    template: false,
                };
                let document = Some(value).filter(|it| !it.is_null());
                let text = cx.new(|cx| RichText::new(document, about, window, cx));
                listening.push(
                    cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
                        RichTextEvent::Changed => this.changed(cx),
                        RichTextEvent::Save => this.save(Left::Here, window, cx),
                        RichTextEvent::Leave => this.ask_cancel(window, cx),
                        _ => {}
                    }),
                );
                Control::Long(text)
            } else {
                let start = SharedString::from(place.text(kind, value));
                let hint = match kind {
                    FieldKind::Time => "Such as 2h 30m".into(),
                    FieldKind::Url => "https://example.com".into(),
                    kind if is_date(kind) => place.help.dates.hint(*kind == FieldKind::DateTime),
                    _ => place.help.empty.clone().unwrap_or_default().into(),
                };
                let input = cx.new(|cx| {
                    let input = InputState::new(window, cx).placeholder(hint);
                    input.default_value(start.clone())
                });
                listening.push(cx.subscribe_in(&input, window, Self::typed));
                if is_date(kind) {
                    let calendar = cx.new(|cx| CalendarState::new(window, cx));
                    listening.push(cx.subscribe_in(&calendar, window, Self::chose_day));
                    Control::Day {
                        input,
                        start,
                        calendar,
                        is_open: place.in_panel,
                    }
                } else {
                    Control::Line { input, start }
                }
            };
        let mut editor = FieldEditor {
            field: field.clone(),
            was,
            control,
            start,
            wrong: None,
            button: cx.focus_handle(),
            at: Rc::default(),
            popup_at: Rc::default(),
            nested: None,
            is_done: false,
            making: None,
            leaving: None,
            _listening: listening,
            place,
        };
        editor.show_day(window, cx);
        if editor.place.in_panel {
            editor.open(window, cx);
        } else if let Control::Line { input, .. } = &editor.control {
            // For someone who goes on with what is there.
            input.update(cx, |input, cx| {
                let end = input.value().len();
                input.set_selected_range(end..end, cx);
            });
        }
        editor
    }

    /// One that isn't a field of a work item, such as the days of a filter. `about` is its id and
    /// its name.
    pub fn alone(
        about: (String, String),
        kind: &FieldKind,
        value: &Value,
        help: &Rc<Help>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<FieldEditor> {
        FieldEditor::in_form(about, false, kind, value, help, window, cx)
    }

    /// The same, where it can be that something has to be filled in.
    pub fn in_form(
        about: (String, String),
        required: bool,
        kind: &FieldKind,
        value: &Value,
        help: &Rc<Help>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<FieldEditor> {
        let field = FormField {
            id: about.0,
            name: about.1,
            required,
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
        cx.new(|cx| FieldEditor::new(&field, value, place, window, cx))
    }

    /// Gives it the keyboard, and opens its list.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.control {
            Control::List { .. } => self.open_list(window, cx),
            Control::Line { input, .. } | Control::Day { input, .. } => {
                input.update(cx, |input, cx| {
                    input.focus(window, cx);
                    input.select_all(window, cx);
                });
            }
            Control::Long(text) => text.focus_handle(cx).focus(window, cx),
            Control::Title(text) => text.update(cx, |text, cx| text.go_on_writing(window, cx)),
            Control::Nothing => {}
        }
    }

    fn open_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Control::List {
            list,
            is_open,
            rest,
        } = &mut self.control
        else {
            return;
        };
        *is_open = true;
        list.update(cx, |list, cx| {
            list.delegate_mut().reopen(cx);
            list.set_query("", window, cx);
            let current = list.delegate().at_rest();
            list.set_selected_index(current, window, cx);
            if let Some(at) = current {
                list.scroll_to_item(at, gpui_kit::ScrollStrategy::Center, window, cx);
            }
            list.focus(window, cx);
            cx.notify();
        });
        *rest = None;
        cx.notify();
    }

    /// Something in the list was chosen, with a click or a key.
    fn chose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Control::List { list, rest, .. } = &mut self.control else {
            return;
        };
        if let Some(new) = list.read(cx).delegate().making().cloned() {
            return self.make(new, window, cx);
        }
        if !list.read(cx).delegate().is_several() {
            return self.save(Left::Here, window, cx);
        }
        *rest = list.update(cx, |list, cx| {
            if !list.delegate().query().is_empty() {
                // The next one can be typed at once.
                list.set_query("", window, cx);
                list.set_selected_index(None, window, cx);
            }
            // A click on a row took the keyboard from the search field.
            list.focus(window, cx);
            cx.notify();
            list.selected_index()
        });
        self.changed(cx);
    }

    /// Makes a goal or an Atlassian project, and then chooses it.
    fn make(&mut self, new: New, window: &mut Window, cx: &mut Context<Self>) {
        if self.making.is_some() {
            return;
        }
        let questions = self.place.help.questions.clone();
        let making = ask(
            questions,
            move |jira| match &new.goal_type {
                Some(kind) => jira.create_goal(&new.name, kind),
                None => jira.create_project(&new.name),
            },
            cx,
        );
        self.making = Some(cx.spawn_in(window, async move |this, cx| {
            let made = making.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.making = None;
                let Control::List { list, .. } = &this.control else {
                    return;
                };
                let is_made = made.is_ok();
                let made = made.map(|it: Goal| {
                    let new = || Pick::new(&*it.id, it.name.clone(), it.json());
                    goals::pick(&it.json()).unwrap_or_else(new)
                });
                list.update(cx, |list, cx| {
                    list.delegate_mut().made(made);
                    cx.notify();
                });
                let leaving = this.leaving.take();
                if this.wrong.is_some() {
                    this.check(cx);
                }
                if is_made {
                    this.chose(window, cx);
                    if let Some(left) = leaving {
                        this.save(left, window, cx);
                    }
                }
            });
        }));
        cx.notify();
    }

    fn typed(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                self.show_day(window, cx);
                self.changed(cx);
            }
            // In the panel, leaving goes through the keys and clicks.
            InputEvent::Blur if !self.place.in_panel => {
                let is_closed = !matches!(self.control, Control::Day { is_open: true, .. });
                if is_closed && !self.is_same(cx) {
                    self.check(cx);
                }
            }
            _ => {}
        }
    }

    /// What was wrong goes away as soon as it is right.
    fn changed(&mut self, cx: &mut Context<Self>) {
        if self.wrong.is_some() {
            self.check(cx);
        }
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    /// Says what is wrong, if anything is. A form does this when it's sent.
    pub fn check(&mut self, cx: &mut Context<Self>) -> bool {
        self.wrong = match self.making {
            Some(_) => Some(STILL_MAKING.into()),
            None => self.value(cx).err().map(Into::into),
        };
        cx.notify();
        self.wrong.is_none()
    }

    /// Puts another value in a field on one line, as if it had started with that.
    pub fn start_from(&mut self, value: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let text = SharedString::from(self.place.text(&self.field.kind, value));
        if let Control::Line { input, start } = &mut self.control {
            input.update(cx, |input, cx| input.set_value(text.clone(), window, cx));
            *start = text;
            self.was = value.clone();
            self.wrong = None;
            cx.notify();
        }
    }

    /// Someone goes away without leaving the field first. Gives what is wrong with what they
    /// changed, because that can't be saved.
    pub fn end(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.making.is_some() {
            self.check(cx);
            return Err(STILL_MAKING.into());
        }
        if let Control::List { list, is_open, .. } = &self.control
            && *is_open
        {
            list.update(cx, |list, _| {
                let picks = list.delegate_mut();
                if picks.creates() {
                    let typed = picks.query().to_string();
                    picks.add_labels(&typed);
                }
            });
        }
        match self.is_same(cx) {
            true => Ok(()),
            false => self.value(cx).map(|_| ()),
        }
    }

    /// The calendar shows the day that is typed.
    fn show_day(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Control::Day {
            input, calendar, ..
        } = &self.control
        else {
            return;
        };
        let text = input.read(cx).value();
        let day = self.place.help.dates.parts(&text).0.and_then(to_jiff);
        if day.is_some() || text.trim().is_empty() {
            calendar.update(cx, |it, cx| it.set_date(Date::Single(day), window, cx));
        }
    }

    fn chose_day(
        &mut self,
        _: &Entity<CalendarState>,
        event: &CalendarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let CalendarEvent::Selected(day) = event;
        let Some(day) = day.start().and_then(from_jiff) else {
            return;
        };
        let Control::Day { input, is_open, .. } = &mut self.control else {
            return;
        };
        let has_time = self.field.kind == FieldKind::DateTime;
        let dates = self.place.help.dates;
        input.update(cx, |input, cx| {
            let text = dates.with_day(&input.value(), day, has_time);
            input.set_value(text, window, cx);
            input.focus(window, cx);
        });
        if !self.place.in_panel {
            *is_open = false;
            self.nested = None;
        }
        self.changed(cx);
        // With a time, that is what comes next.
        if self.place.in_panel && !has_time {
            self.save(Left::Here, window, cx);
        }
    }

    /// Closes what is open. In the panel that is the end of it, unless something is wrong: then
    /// the text and the keyboard stay.
    fn save(&mut self, left: Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_done {
            return;
        }
        if self.making.is_some() {
            // The new one has to come along.
            self.leaving = Some(left);
            return;
        }
        let in_panel = self.place.in_panel;
        if in_panel && !self.is_same(cx) && !self.check(cx) {
            // After a click, which would take the keyboard away.
            let this = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.focus_handle(cx).focus(window, cx);
                });
            });
            return;
        }
        if in_panel {
            self.is_done = true;
            return cx.emit(FieldEvent::Save(left));
        }
        match &mut self.control {
            Control::List { is_open, .. } if *is_open => {
                *is_open = false;
                if left != Left::Elsewhere {
                    self.button.focus(window, cx);
                }
            }
            Control::Day { is_open, input, .. } if *is_open => {
                *is_open = false;
                self.nested = None;
                if left != Left::Elsewhere {
                    input.focus_handle(cx).focus(window, cx);
                }
            }
            Control::Long(_) => return cx.emit(FieldEvent::Save(left)),
            _ => return,
        }
        match left {
            Left::Next => window.focus_next(cx),
            Left::Previous => window.focus_prev(cx),
            Left::Here | Left::Elsewhere => {}
        }
        self.changed(cx);
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.place.in_panel && !self.is_done {
            self.is_done = true;
            cx.emit(FieldEvent::Cancel);
        }
    }

    /// A long text takes work to write again.
    fn ask_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.place.in_panel {
            // The form asks for all of its fields together.
            return cx.emit(FieldEvent::Cancel);
        }
        if self.is_same(cx) {
            return self.cancel(cx);
        }
        let this = cx.weak_entity();
        let discard = move |_: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.cancel(cx));
        };
        confirm("Discard your changes?", DISCARD, discard, window, cx);
    }

    fn on_enter(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.control {
            Control::List {
                list,
                is_open: true,
                rest,
                ..
            } => {
                let picks = list.read(cx).delegate();
                let at = list.read(cx).selected_index();
                let is_done = at.is_none() || at == *rest;
                if picks.is_several() && picks.query().is_empty() && is_done {
                    return self.save(Left::Here, window, cx);
                }
                if picks.is_off() {
                    return cx.open_url(goals::HOME);
                }
                let new = picks.first_new();
                if list.update(cx, |list, _| list.delegate_mut().take()) {
                    self.chose(window, cx);
                } else if new.is_some() {
                    // Jira makes it at once, so only the next Enter does that.
                    list.update(cx, |list, cx| list.set_selected_index(new, window, cx));
                }
            }
            Control::Day { is_open: true, .. } => self.save(Left::Here, window, cx),
            _ if self.place.in_panel => self.save(Left::Here, window, cx),
            // The form does something with it.
            _ => cx.propagate(),
        }
    }

    /// Tab takes what is selected, like Enter, and a click only what was chosen before it. A label
    /// that someone typed counts for both.
    fn leave(&mut self, left: Left, window: &mut Window, cx: &mut Context<Self>) {
        if let Control::Long(text) = &self.control
            && text.read(cx).is_elsewhere(window)
        {
            return cx.propagate();
        }
        if let Control::List {
            list,
            is_open: true,
            ..
        } = &self.control
        {
            list.update(cx, |list, _| {
                let picks = list.delegate_mut();
                let typed = picks.query().to_string();
                if picks.creates() && left != Left::Elsewhere && picks.has_moved() {
                    if !typed.is_empty() {
                        picks.take_new();
                    }
                } else if picks.creates() {
                    // What someone typed counts, and not what looks like it.
                    picks.add_labels(&typed);
                } else if left != Left::Elsewhere && (!picks.is_several() || !typed.is_empty()) {
                    picks.take_new();
                }
            });
        } else if !self.place.in_panel
            && !matches!(self.control, Control::Day { is_open: true, .. })
        {
            return cx.propagate();
        }
        self.save(left, window, cx);
    }

    fn on_escape(&mut self, _: &Leave, window: &mut Window, cx: &mut Context<Self>) {
        if self.making.is_some() {
            // Jira can't take it back, so first show what came of it.
            return;
        }
        if self.place.in_panel {
            return self.cancel(cx);
        }
        let is_open = match &self.control {
            Control::List { is_open, .. } | Control::Day { is_open, .. } => *is_open,
            _ => false,
        };
        if !is_open {
            return cx.propagate();
        }
        // What was chosen stays: only the list goes, and the form still asks before it goes.
        self.save(Left::Here, window, cx);
    }

    /// A space ends a label. At the start it does nothing.
    fn on_space(&mut self, _: &EndLabel, window: &mut Window, cx: &mut Context<Self>) {
        let Control::List { list, .. } = &self.control else {
            return;
        };
        let has_text = list.update(cx, |list, _| {
            let picks = list.delegate_mut();
            let typed = picks.query().to_string();
            picks.add_labels(&typed);
            !typed.is_empty()
        });
        if has_text {
            self.chose(window, cx);
        }
    }

    fn on_down(&mut self, _: &OpenCalendar, window: &mut Window, cx: &mut Context<Self>) {
        if let Control::Day {
            calendar, is_open, ..
        } = &mut self.control
        {
            *is_open = true;
            self.nested = Some(GlobalState::register_deferred_popover(cx));
            calendar.read(cx).focus_handle.clone().focus(window, cx);
            cx.notify();
        }
    }

    /// Whether Atlassian is still making a goal for it.
    pub fn is_making(&self) -> bool {
        self.making.is_some()
    }

    /// Whether someone changed something, right or wrong.
    pub fn is_changed(&self, cx: &App) -> bool {
        !self.is_same(cx)
    }

    /// Whether nothing is typed or chosen, right or wrong.
    pub fn is_blank(&self, cx: &App) -> bool {
        match &self.control {
            Control::Line { input, .. } | Control::Day { input, .. } => {
                input.read(cx).value().trim().is_empty()
            }
            _ => self.value(cx).is_ok_and(|it| it.is_null()),
        }
    }

    /// Shows why Jira or the form didn't take the value, until someone changes it.
    pub fn refuse(&mut self, reason: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.wrong = Some(reason.into());
        cx.notify();
    }

    /// Puts another value in it, such as what someone else saved. Not for a long text.
    pub fn set(&mut self, value: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let kind = &self.field.kind;
        match &self.control {
            Control::List { list, .. } => {
                let chosen = self.place.picks(kind, value);
                list.update(cx, |list, _| list.delegate_mut().chosen = chosen);
            }
            Control::Line { input, .. } | Control::Day { input, .. } => {
                let text = self.place.text(kind, value);
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
            Control::Long(_) | Control::Title(_) | Control::Nothing => {}
        }
        if self.wrong.is_some() {
            self.check(cx);
        }
        cx.notify();
    }

    /// Whether someone changed nothing.
    fn is_same(&self, cx: &App) -> bool {
        match &self.control {
            Control::List { list, .. } => {
                let chosen = &list.read(cx).delegate().chosen;
                chosen.len() == self.start.len()
                    && chosen.iter().all(|it| self.start.contains(&it.id))
            }
            Control::Line { input, start } | Control::Day { input, start, .. } => {
                let text = input.read(cx).value();
                text.trim() == start.trim()
                    || self
                        .read_text(&text)
                        .is_ok_and(|it| self.is_equal(&it, start))
            }
            Control::Long(text) => !text.read(cx).changed(),
            Control::Title(text) => {
                let was = self.was.as_str().unwrap_or_default();
                text.read(cx).line().trim() == was.trim()
            }
            Control::Nothing => true,
        }
    }

    /// Whether a text means what the field had. "2.50" is 2.5.
    fn is_equal(&self, value: &Value, start: &str) -> bool {
        let is_empty = |it: &Value| it.is_null() || it.as_f64() == Some(0.);
        match self.field.kind {
            FieldKind::Time if is_empty(value) && is_empty(&self.was) => true,
            FieldKind::Time | FieldKind::Number => value.as_f64() == self.was.as_f64(),
            // Jira's time has seconds, which the text doesn't show.
            _ => self.read_text(start).is_ok_and(|it| it == *value),
        }
    }

    fn read_text(&self, text: &str) -> Result<Value, String> {
        let (text, help) = (text.trim(), &self.place.help);
        match &self.field.kind {
            _ if text.is_empty() => Ok(Value::Null),
            FieldKind::Date => help.dates.date_value(text),
            FieldKind::DateTime => help.dates.time_value(text),
            FieldKind::Time => time::read(text, &help.time),
            kind => text::read(kind, text),
        }
    }

    /// The value as Jira gives it, with names. `Err` says how to make it right.
    pub fn value(&self, cx: &App) -> Result<Value, String> {
        let is_empty = |value: &Value| match value {
            Value::Null => true,
            Value::Array(all) => all.is_empty(),
            value => *value == json!({"issuerestrictions": {}}),
        };
        let value = match &self.control {
            _ if self.is_same(cx) => self.was.clone(),
            Control::List { list, .. } => {
                let chosen = &list.read(cx).delegate().chosen;
                let mut chosen = chosen.iter().map(|it| it.value.clone());
                match self.field.kind {
                    FieldKind::Restriction => {
                        let roles: Vec<Value> = chosen.collect();
                        match roles.is_empty() {
                            true => json!({"issuerestrictions": {}}),
                            false => json!({"issuerestrictions": {"projectrole": roles}}),
                        }
                    }
                    _ if is_several(&self.field.kind) => Value::Array(chosen.collect()),
                    _ => chosen.next().unwrap_or_default(),
                }
            }
            Control::Line { input, .. } | Control::Day { input, .. } => {
                self.read_text(&input.read(cx).value())?
            }
            Control::Long(text) => text.read(cx).document().unwrap_or_default(),
            Control::Title(text) => self.read_text(text.read(cx).line())?,
            Control::Nothing => self.was.clone(),
        };
        if self.field.required && is_empty(&value) {
            return Err(match &self.control {
                Control::List { .. } if is_several(&self.field.kind) => "Choose at least one",
                Control::List { .. } => "Choose one",
                Control::Day { .. } => "Enter a date",
                _ => "Fill this in",
            }
            .into());
        }
        Ok(value)
    }

    /// What to save. `None` when nothing changed or something is wrong.
    pub fn change(&self, cx: &App) -> Option<Change> {
        if self.is_same(cx) {
            return None;
        }
        let to = self.value(cx).ok()?;
        let from = self.was.clone();
        if let Some(board) = self.place.estimate_of.clone() {
            return Some(Change::Estimate {
                board,
                field: self.field.id.clone(),
                from: from.as_f64(),
                to: to.as_f64(),
            });
        }
        self.place.change(&self.field, from, to)
    }
}

/// Why a field with a goal that Atlassian is making can't be left.
const STILL_MAKING: &str = "What you're creating isn't ready yet";

/// How several work items get a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Set,
    Add,
    Remove,
    Clear,
}

/// Lists in which people add and remove, next to replacing all of it.
pub fn takes_more(kind: &FieldKind) -> bool {
    matches!(
        kind,
        FieldKind::Labels
            | FieldKind::Choices(_)
            | FieldKind::Versions(_)
            | FieldKind::Components(_)
            | FieldKind::Goals
    )
}

impl FieldPlace {
    /// The change that gives a field another value. Both are as Jira gives them.
    fn change(&self, field: &FormField, from: Value, to: Value) -> Option<Change> {
        let (id, name, kind) = (field.id.clone(), field.name.clone(), &field.kind);
        // So it takes the place of an assignment that was made in another way.
        if id == "assignee" {
            let (from, to) = (Person::of(&from), Person::of(&to));
            return Some(Change::Assignee { from, to });
        }
        let can = |act: &str| field.operations.iter().any(|it| it == act);
        // Jira says that it only replaces all goals, but they come and go one by one.
        let one_by_one = can("add") && can("remove") || *kind == FieldKind::Goals;
        if takes_more(kind) && one_by_one {
            let (old, new) = (self.picks(kind, &from), self.picks(kind, &to));
            let add = without(&new, &old);
            let remove = without(&old, &new);
            return Some(Change::Items {
                field: id,
                name,
                add,
                remove,
            });
        }
        Some(Change::Field {
            field: id,
            name,
            from,
            to,
        })
    }

    /// The change that a work item with the value `from` gets, when several get `value` in one
    /// go. `None` when it is like that already.
    pub fn change_how(
        &self,
        field: &FormField,
        how: How,
        from: Value,
        value: &Value,
    ) -> Option<Change> {
        let (old, given) = (
            self.picks(&field.kind, &from),
            self.picks(&field.kind, value),
        );
        let to = match how {
            How::Set => value.clone(),
            How::Add => {
                let mut all: Vec<Value> = old.iter().map(|it| it.value.clone()).collect();
                all.extend(without(&given, &old));
                Value::Array(all)
            }
            How::Remove => Value::Array(without(&old, &given)),
            How::Clear if field.kind == FieldKind::Restriction => json!({"issuerestrictions": {}}),
            How::Clear if is_several(&field.kind) => json!([]),
            How::Clear => Value::Null,
        };
        let change = self.change(field, from, to)?;
        match &change {
            Change::Items { add, remove, .. } if add.is_empty() && remove.is_empty() => None,
            Change::Field { from, to, .. } if from == to => None,
            Change::Assignee { from, to } => {
                let id = |it: &Option<Person>| it.as_ref().map(|it| it.id.clone());
                (id(from) != id(to)).then_some(change)
            }
            _ => Some(change),
        }
    }
}

/// The values of these that aren't among the others.
fn without(all: &[Pick], others: &[Pick]) -> Vec<Value> {
    let is_new = |it: &&Pick| !others.iter().any(|other| other.id == it.id);
    let all = all.iter().filter(is_new);
    all.map(|it| it.value.clone()).collect()
}

pub(crate) fn sentence(text: SharedString, role: Role, colour: Hsla) -> AnyElement {
    div()
        .id("below")
        .role(role)
        .aria_label(text.clone())
        .text_sm()
        .text_color(colour)
        .child(text)
        .test_support()
        .into_any_element()
}

impl Focusable for FieldEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.control {
            Control::List {
                list,
                is_open: true,
                ..
            } => list.focus_handle(cx),
            Control::Line { input, .. } | Control::Day { input, .. } => input.focus_handle(cx),
            Control::Long(text) | Control::Title(text) => text.focus_handle(cx),
            _ => self.button.clone(),
        }
    }
}

impl FieldEditor {
    /// The name for a screen reader, which doesn't get the line below the field.
    fn label(&self) -> SharedString {
        let mut label = self.field.name.clone();
        if self.field.required {
            label += ", required";
        }
        if let Some(wrong) = &self.wrong {
            label += &format!(". {wrong}");
        }
        label.into()
    }

    fn draw_list(
        &self,
        list: &Entity<ListState<Picks>>,
        is_open: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let picks = list.read(cx).delegate();
        let names: Vec<_> = picks.chosen.iter().map(|it| it.name.to_string()).collect();
        let is_empty = names.is_empty();
        let look = match &*picks.chosen {
            [one] => one.look.draw(Some(&one.name), Some(&one.id), cx),
            [] if self.field.kind == FieldKind::Person => Look::Person.draw(None, None, cx),
            _ => None,
        };
        let text = match is_empty {
            // Whom something goes to has no "nobody".
            true if self.place.help.is_for_others => "Choose people".into(),
            true => self.place.help.empty.clone().unwrap_or(picks.empty()),
            false => names.join(", ").into(),
        };
        let muted = cx.roles().text_muted;
        let button = Button::new("open")
            .track_focus(&self.button)
            .w_full()
            .px_2p5()
            .accessibility_label(format!("{}: {text}", self.label()))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .min_w_0()
                    .children(look)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_left()
                            .when(is_empty, |it| it.text_color(muted))
                            .child(cut_off("value", text)),
                    )
                    .child(Icon::new(IconName::ChevronDown).small().text_color(muted)),
            );
        let popover = Popover::new("choose")
            .p_0()
            .open(is_open)
            .on_open_change(cx.listener(|this, open: &bool, window, cx| match open {
                true => this.open_list(window, cx),
                false => this.leave(Left::Elsewhere, window, cx),
            }))
            .trigger(button);
        let about = picks.below();
        let wrong_here = self.wrong.clone();
        let hint = match self.field.kind {
            FieldKind::Parent => "Search by key or words",
            FieldKind::Labels => "Search or type a label",
            FieldKind::Goals | FieldKind::AtlassianProject => "Search or paste a link",
            _ => "Search",
        };
        let own = self.at.get().size.width;
        let wide = if self.place.in_panel {
            own.max(px(280.))
        } else {
            own
        };
        let content = list.clone();
        let is_off = picks.is_off();
        let popover = match is_open {
            false => popover,
            true => popover
                .track_focus(&list.focus_handle(cx))
                .content(move |_, _, cx| {
                    let list = List::new(&content).search_placeholder(hint);
                    let about = about.clone().map(|text| note(text, cx));
                    let wrong = wrong_here.clone().map(|text| {
                        let line = sentence(text, Role::Alert, cx.roles().danger);
                        div().px_3().py_2().child(line)
                    });
                    v_flex()
                        .w(wide)
                        .child(list.max_h(px(320.)).p_1())
                        .children(wrong)
                        .children(about)
                        .when(is_off, |it| {
                            let open = Button::new("open-goals")
                                .small()
                                .label("Open in browser")
                                .on_click(|_, _, cx| cx.open_url(goals::HOME));
                            it.child(h_flex().px_3().pb_3().child(open))
                        })
                }),
        };
        match self.wrong {
            Some(_) => {
                let focused = self.button.is_focused(window);
                wrong_control(popover.into_any_element(), focused, cx).into_any_element()
            }
            None => popover.into_any_element(),
        }
    }

    fn draw_line(
        &self,
        input: &Entity<InputState>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_day = matches!(self.control, Control::Day { .. });
        let toggle = (is_day && !self.place.in_panel).then(|| {
            Button::new("calendar")
                .ghost()
                .xsmall()
                .icon(IconName::Calendar)
                .tooltip("Open the calendar")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.on_down(&OpenCalendar, window, cx);
                }))
        });
        let line = Input::new(input)
            .id("line")
            .aria_label(self.label())
            .when(self.place.help.is_cell, |it| it.appearance(false).px_1p5())
            .when_some(toggle, |it, toggle| it.suffix(toggle));
        match self.wrong {
            Some(_) => {
                let focused = input.focus_handle(cx).is_focused(window);
                wrong(line, focused, cx).into_any_element()
            }
            None => line.into_any_element(),
        }
    }

    /// With how long it is, when it gets too long. That is over what is below it, so nothing moves.
    fn draw_title(
        &self,
        text: &Entity<RichText>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let length = text.read(cx).line().trim().chars().count();
        let count = (length >= COUNTED).then(|| {
            let color = match length > LONGEST {
                true => cx.roles().danger,
                false => cx.roles().text_muted,
            };
            div()
                .id("summary-count")
                .role(Role::Note)
                .aria_label(format!("{length} of {LONGEST} characters"))
                .test_support()
                .absolute()
                .top_full()
                .right_2()
                .mt_1()
                .text_xs()
                .text_color(color)
                .child(format!("{length}/{LONGEST}"))
        });
        let line = match self.wrong {
            Some(_) => {
                let focused = text.focus_handle(cx).is_focused(window);
                wrong_control(text.clone().into_any_element(), focused, cx).into_any_element()
            }
            None => text.clone().into_any_element(),
        };
        let line = div().relative().child(line).children(count);
        line.into_any_element()
    }

    /// Whether there is a sentence below the field.
    pub fn says_something(&self, cx: &App) -> bool {
        self.below(cx).is_some()
    }

    /// The sentence below the field: what is wrong, or what was understood.
    fn below(&self, cx: &App) -> Option<AnyElement> {
        let (text, colour, role): (SharedString, _, _) = match (&self.wrong, &self.control) {
            // The list says it itself, because this would lie on top of it.
            (_, Control::List { is_open: true, .. }) => return None,
            (Some(wrong), _) => (wrong.clone(), cx.roles().danger, Role::Alert),
            (None, Control::Line { input, .. }) if self.field.kind == FieldKind::Time => {
                let text = input.read(cx).value();
                let meaning = time::meaning(&text, &self.place.help.time)?;
                let meaning = format!("Saves as {meaning}");
                (meaning.into(), cx.roles().text_muted, Role::Note)
            }
            // "1.000" is a thousand to some people.
            (None, Control::Line { input, .. }) if self.field.kind == FieldKind::Number => {
                let text = input.read(cx).value();
                let meaning = number(&text)?.to_string();
                if meaning == text.trim() {
                    return None;
                }
                let says = match self.place.help.is_filter {
                    true => "Means",
                    false => "Saves as",
                };
                let meaning = format!("{says} {meaning}");
                (meaning.into(), cx.roles().text_muted, Role::Note)
            }
            _ => return None,
        };
        Some(sentence(text, role, colour))
    }

    fn draw_calendar(&self, cx: &App) -> Option<AnyElement> {
        let Control::Day {
            calendar,
            is_open: true,
            ..
        } = &self.control
        else {
            return None;
        };
        // The first day of 2024 was a Monday.
        let first = self.place.help.week_start.num_days_from_monday();
        let first = chrono::NaiveDate::from_ymd_opt(2024, 1, 1 + first).and_then(to_jiff);
        let first = first.map_or(jiff::civil::Weekday::Monday, |it| it.weekday());
        Some(month(calendar, first, cx).into_any_element())
    }

    /// Floats under the field, so nothing around it moves.
    fn float(&self, content: Vec<AnyElement>, cx: &App) -> Option<impl IntoElement + use<>> {
        let at = self.at.get();
        if content.is_empty() || at.size.width == px(0.) {
            return None;
        }
        let popup_at = self.popup_at.clone();
        let popup = v_flex()
            .id("field-popup")
            .when(matches!(self.control, Control::Day { .. }), |it| {
                it.role(Role::Dialog).aria_label(self.field.name.clone())
            })
            // Without it, a dialog around it would take Enter in the calendar.
            .key_context("PopoverContent")
            .occlude()
            .popover_style(cx)
            .children(content)
            .on_prepaint(move |bounds, _, _| popup_at.set(bounds));
        let popup = anchored()
            .attach(at, Anchor::BottomLeft)
            .offset(point(px(0.), px(8.)))
            .child(popup);
        // Also above the dialog that the field is in.
        Some(deferred(popup).with_priority(layer_priority(POPUP_PRIORITY)))
    }
}

impl Render for FieldEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let in_panel = self.place.in_panel;
        let control = match &self.control {
            Control::List { list, is_open, .. } => {
                self.draw_list(&list.clone(), *is_open, window, cx)
            }
            Control::Line { input, .. } | Control::Day { input, .. } => {
                self.draw_line(&input.clone(), window, cx)
            }
            Control::Long(text) => div().h(px(240.)).child(text.clone()).into_any_element(),
            Control::Title(text) => self.draw_title(&text.clone(), window, cx),
            Control::Nothing => {
                let text = self.place.text(&self.field.kind, &self.was);
                let text = if text.is_empty() { "None".into() } else { text };
                let line = div().py_1().text_sm().text_color(cx.roles().text_muted);
                line.child(text).into_any_element()
            }
        };
        let buttons = (in_panel && matches!(self.control, Control::Long(_))).then(|| {
            let save = Button::new("save").primary().label("Save");
            let cancel = Button::new("cancel").ghost().label("Cancel");
            h_flex()
                .gap_2()
                .child(save.on_click(cx.listener(|this, _, window, cx| {
                    this.save(Left::Here, window, cx);
                })))
                .child(cancel.on_click(cx.listener(|this, _, _, cx| this.cancel(cx))))
        });
        let below = self.below(cx);
        let (inline, floating) = if in_panel && buttons.is_none() {
            let below = below.map(|it| div().px_3().py_2().child(it).into_any_element());
            (None, below)
        } else {
            (below, None)
        };
        // Below the calendar, so the days stay where they are.
        let floating: Vec<_> = self.draw_calendar(cx).into_iter().chain(floating).collect();
        let context = match (&self.control, &self.field.kind) {
            // Its popups have inputs of their own.
            (Control::Long(_) | Control::Title(_), _) => "LongField",
            (Control::Day { .. }, _) => "FieldEditor dates",
            (_, FieldKind::Labels) => "FieldEditor labels",
            _ => "FieldEditor",
        };
        let (at, popup_at, this) = (self.at.clone(), self.popup_at.clone(), cx.weak_entity());
        let is_list = matches!(self.control, Control::List { .. });
        let has_popup = !floating.is_empty();
        v_flex()
            .id(SharedString::from(format!("edit-{}", self.field.id)))
            .key_context(context)
            .relative()
            .w_full()
            .min_w_0()
            .gap_1()
            .on_action(cx.listener(Self::on_enter))
            .on_action(cx.listener(Self::on_escape))
            .on_action(cx.listener(Self::on_space))
            .on_action(cx.listener(Self::on_down))
            .on_action(cx.listener(|this, _: &Next, window, cx| {
                this.leave(Left::Next, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Previous, window, cx| {
                this.leave(Left::Previous, window, cx);
            }))
            // A list knows this itself.
            .when(!is_list && (in_panel || has_popup), |it| {
                it.on_mouse_down_out(cx.listener(
                    move |this, press: &gpui_kit::MouseDownEvent, window, cx| {
                        // A menu of the long text can be outside of it.
                        let in_menu = matches!(&this.control, Control::Long(text)
                            if text.read(cx).is_elsewhere(window));
                        let in_popup = has_popup && popup_at.get().contains(&press.position);
                        if !in_menu && !in_popup {
                            this.save(Left::Elsewhere, window, cx);
                        }
                    },
                ))
            })
            .child(
                div()
                    .w_full()
                    .child(control)
                    .on_prepaint(move |bounds, _, cx| {
                        // What floats goes along, one frame later.
                        if at.replace(bounds) != bounds {
                            let this = this.clone();
                            cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                        }
                    }),
            )
            .children(inline)
            .children(buttons)
            .children(self.float(floating, cx))
            .test_support()
    }
}
