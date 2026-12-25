//! The form that sets up what a gadget shows, with the gadget itself as an example next to it.

use std::{collections::HashMap, fmt::Display, rc::Rc};

use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, Pixels, Render, Role,
    SharedString, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        form, h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::{FieldKind, FormField},
    dashboards::{
        Asks, BubbleSize, Gadget, GadgetKind, Kind, MarkedVersions, Scale, Setup, SetupFrom,
        SetupState, SortBy, Text, WhichTime,
    },
    editor::from_html,
    facts::Named,
    model::RefKind,
    query::Control,
    reports::{Source, count::countable, over_time::Period},
    site_changes::SiteChange,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    board::BoardArea,
    dashboards::{
        gadget::GadgetFrame,
        page::{DashboardPage, PREVIEW},
    },
    fields::{FieldEditor, FieldEvent, FieldPlace, Help},
    reports::{over_time::per_name, source::SourcePicker},
    shell::{LocalCopy, Shell},
    theme::ActiveRoles,
    ui::problem,
    waiting_dialog::WaitingDialog,
};

/// The sprint that is active, whichever that is.
const ACTIVE: &str = "active";
/// The example is beside the form from this width of the window.
const BESIDE: Pixels = px(920.);
/// Around the example.
const EDGE: Pixels = px(8.);
const EXAMPLE: Pixels = px(380.);
/// Jira's own default for the versions that are due.
const LONGEST: u16 = 3650;
const MOST_ROWS: u16 = 100;

type Options = Vec<(&'static str, Value)>;

fn option<T: Serialize>(name: &'static str, value: T) -> (&'static str, Value) {
    (name, json!(value))
}

/// The choices of a part that has only a few.
fn options(ask: Asks) -> Options {
    let order = |count, descending| SortBy { count, descending };
    match ask {
        Asks::Period => Period::ALL.map(|it| option(per_name(it), it)).into(),
        Asks::Versions => vec![
            option("All versions", MarkedVersions::All),
            option("Major versions", MarkedVersions::Major),
            option("None", MarkedVersions::None),
        ],
        Asks::WhichTime => vec![
            option("Time left", WhichTime::Left),
            option("Original estimate", WhichTime::Original),
            option("Time spent", WhichTime::Spent),
        ],
        Asks::BubbleSize => vec![
            option("People who commented", BubbleSize::People),
            option("Votes", BubbleSize::Votes),
        ],
        Asks::Scale => vec![
            option("Straight", Scale::Straight),
            option("Logarithmic", Scale::Logarithmic),
        ],
        Asks::Order => vec![
            option("By value, first to last", order(false, false)),
            option("By value, last to first", order(false, true)),
            option("By number, highest first", order(true, true)),
            option("By number, lowest first", order(true, false)),
        ],
        _ => Vec::new(),
    }
}

fn named(id: impl Display, name: &str) -> Named {
    Named {
        id: id.to_string().into(),
        name: name.into(),
    }
}

fn by_name(mut all: Vec<Named>) -> Vec<Named> {
    all.sort_by_cached_key(|it| it.name.to_lowercase());
    all
}

/// What someone can choose from, for the fields with a list.
struct Lists {
    boards: Vec<Named>,
    /// With the id of their board.
    sprints: Vec<(String, Named)>,
    spaces: Vec<Named>,
    statuses: Vec<Named>,
    fields: Vec<Named>,
    /// Those that work items can be counted by.
    countable: Vec<Named>,
    labels: Vec<Named>,
    dates: Vec<Named>,
}

impl Lists {
    fn new(page: &DashboardPage, cx: &App) -> Option<Lists> {
        let shell = page.shell.upgrade()?;
        let area = page.area.read(cx);
        let (names, index) = (area.names()?, area.index()?);
        let all = |kind| {
            let things = names.things(kind);
            things.filter_map(move |(id, _)| Some(named(id, names.thing(kind, id)?.0)))
        };
        let fields = names.fields();
        // Labels are the only lists of plain texts.
        let labels = fields.iter().filter(|it| {
            let schema = &it.json["schema"];
            schema["type"] == "array" && schema["items"] == "string"
        });
        let labels = labels.map(|it| named(&it.id, &it.name)).collect();
        let dates = names.filter_fields().into_iter();
        let dates = dates.filter(|it| it.control == Control::Dates);
        let dates = dates.map(|it| named(&it.id, &it.name)).collect();
        let boards = shell.read(cx).boards.iter().filter(|it| it.is_software);
        let countable = countable(names, index);
        Some(Lists {
            boards: by_name(boards.map(|it| named(&it.id, &it.name)).collect()),
            sprints: names
                .things(RefKind::Sprint)
                .filter(|(_, json)| json["state"] != "future")
                .filter_map(|(id, json)| {
                    let board = json["originBoardId"].as_u64()?.to_string();
                    Some((board, named(id, names.thing(RefKind::Sprint, id)?.0)))
                })
                .collect(),
            spaces: by_name(all(RefKind::Space).collect()),
            statuses: by_name(all(RefKind::Status).collect()),
            fields: by_name(fields.iter().map(|it| named(&it.id, &it.name)).collect()),
            countable: by_name(countable.iter().map(|it| named(&it.id, &it.name)).collect()),
            labels: by_name(labels),
            dates,
        })
    }

    fn of_board(&self, board: Option<&str>) -> Vec<Named> {
        let sprints = self.sprints.iter().rev();
        let sprints = sprints.filter(|(it, _)| Some(&**it) == board);
        let active = named(ACTIVE, "The active sprint");
        std::iter::once(active)
            .chain(sprints.map(|(_, it)| it.clone()))
            .collect()
    }
}

enum Input {
    Source(Entity<SourcePicker>, Option<Source>),
    Field(Entity<FieldEditor>),
    Check(bool),
}

struct Row {
    ask: Asks,
    label: &'static str,
    control: Input,
    /// Only of a source. A field says it itself.
    wrong: Option<&'static str>,
}

/// What a form row is called, for this kind of gadget.
fn label(ask: Asks, kind: &GadgetKind) -> &'static str {
    match ask {
        Asks::Source => "Work items from",
        Asks::Board => "Board",
        Asks::Sprint => "Sprint",
        Asks::Spaces if kind.needs.contains(&Asks::Spaces) => "Spaces",
        Asks::Spaces => "Spaces (all, when you choose none)",
        Asks::Field if kind.needs.contains(&Asks::SecondField) => "Columns by",
        Asks::Field if kind.id == "labels-gadget" => "Field with labels",
        Asks::Field => "Count by",
        Asks::SecondField => "Rows by",
        Asks::Number => "How many to show",
        Asks::Columns => "Columns",
        Asks::Period => "Period",
        Asks::Days if kind.id == "road-map-gadget" => "Days ahead",
        Asks::Days => "Days back",
        Asks::AddUp => "Each period adds to the one before",
        Asks::Trend => "Show how much work is open",
        Asks::Versions if kind.id == "issuescalendar-gadget" => "Show versions",
        Asks::Versions => "Mark versions",
        Asks::DateField => "Date",
        Asks::Statuses => "Statuses (all, when you choose none)",
        Asks::WhichTime => "Time",
        Asks::Text => "Text",
        Asks::People => "People (everyone, when you choose none)",
        Asks::Resolved => "Count resolved work items too",
        Asks::Totals => "Show totals",
        Asks::BubbleSize => "Size of a bubble",
        Asks::Scale => "Scale",
        Asks::Order => "Order",
        Asks::Counts => "Show how many work items each finds",
        Asks::Assignees => "Show who works on it",
    }
}

/// Parts that are on or off, as they are when nobody chose. `None` for the others.
fn is_on(ask: Asks, kind: &GadgetKind, setup: &Setup) -> Option<bool> {
    let is_calendar = kind.id == "issuescalendar-gadget";
    Some(match ask {
        // Adding up is what makes the space between these two lines mean something.
        Asks::AddUp => {
            let usual = kind.id == "created-vs-resolved-issues-chart-gadget";
            setup.add_up.unwrap_or(usual)
        }
        Asks::Trend => setup.trend.unwrap_or(false),
        Asks::Resolved => setup.resolved.unwrap_or(false),
        Asks::Totals => setup.totals.unwrap_or(true),
        Asks::Counts => setup.counts.unwrap_or(true),
        Asks::Assignees => setup.assignees.unwrap_or(true),
        Asks::Versions if is_calendar => setup.versions != Some(MarkedVersions::None),
        _ => return None,
    })
}

fn ids(value: &Value) -> Vec<String> {
    let all = value.as_array().into_iter().flatten();
    let id = |it: &Value| {
        it["id"]
            .as_str()
            .or(it["accountId"].as_str())
            .map(String::from)
    };
    all.filter_map(id).collect()
}

fn chosen(value: &Value) -> Option<String> {
    value["id"].as_str().map(String::from)
}

fn option_of<T: DeserializeOwned>(value: &Value) -> Option<T> {
    serde_json::from_str(value["id"].as_str()?).ok()
}

/// A number that someone typed, from 1 to `most`.
fn whole(value: &Value, most: u16) -> Result<Option<u16>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let number = value.as_f64().filter(|it| it.fract() == 0.);
    let number = number.filter(|it| (1. ..=f64::from(most)).contains(it));
    let number = number.ok_or_else(|| format!("Type a whole number from 1 to {most}"))?;
    Ok(Some(number as u16))
}

pub struct SetupForm {
    /// Busy while the form opens, so what that needs is here itself.
    page: WeakEntity<DashboardPage>,
    shell: WeakEntity<Shell>,
    copy: LocalCopy,
    area: WeakEntity<BoardArea>,
    kind: &'static GadgetKind,
    gadget: Gadget,
    url: SharedString,
    lists: Lists,
    place: FieldPlace,
    rows: Vec<Row>,
    /// What it had when the form opened.
    start: Setup,
    /// The board that the sprints are of.
    board: Option<String>,
    /// Whether everyone gets it, or only this person.
    is_shared: bool,
    is_locked: bool,
    /// The example is beside the fields, and not below them. The dialog keeps its width.
    is_beside: bool,
    example: Entity<GadgetFrame>,
}

impl SetupForm {
    fn row(&self, ask: Asks, setup: &Setup, window: &mut Window, cx: &mut Context<Self>) -> Row {
        let control = match (ask, is_on(ask, self.kind, setup)) {
            (_, Some(on)) => Input::Check(on),
            (Asks::Source, _) => self.source(setup.source.clone(), cx),
            _ => self.field(ask, setup, window, cx),
        };
        Row {
            ask,
            label: label(ask, self.kind),
            control,
            wrong: None,
        }
    }

    fn source(&self, now: Option<Source>, cx: &mut Context<Self>) -> Input {
        let this = cx.weak_entity();
        let choose = move |source: Source, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                for row in &mut this.rows {
                    if let Input::Source(_, now) = &mut row.control {
                        (*now, row.wrong) = (Some(source.clone()), None);
                    }
                }
                this.changed(window, cx);
            });
        };
        let (copy, area) = (self.copy.clone(), self.area.clone());
        // A space without an id is none, so the button says "Choose…".
        let shown = now.clone().unwrap_or(Source::Space(String::new()));
        let picker = cx.new(|cx| {
            let mut picker = SourcePicker::new(shown, copy, area, choose, cx);
            picker.is_field = true;
            picker
        });
        Input::Source(picker, now)
    }

    fn field(
        &self,
        ask: Asks,
        setup: &Setup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Input {
        let one = |all: Vec<Named>, now: Option<&str>| {
            let now = now.map(|id| {
                let known = all.iter().find(|it| *it.id == *id);
                // One that is gone stays until someone chooses another.
                json!({"id": id, "name": known.map_or("Not here any more", |it| &*it.name)})
            });
            (FieldKind::Choice(all), now.unwrap_or_default())
        };
        let several = |all: &[Named], now: &[String]| {
            let now = now.iter().map(|id| {
                let known = all.iter().find(|it| *it.id == **id);
                json!({"id": id, "name": known.map_or("Not here any more", |it| &*it.name)})
            });
            let now = Value::Array(now.collect());
            (FieldKind::Choices(all.to_vec()), now)
        };
        let few = |now: Value| {
            let all = options(ask).into_iter();
            let all: Vec<_> = all.map(|(name, value)| named(value, name)).collect();
            let now = now.to_string();
            one(all, Some(&now))
        };
        let lists = &self.lists;
        let (kind, value) = match ask {
            Asks::Board => one(lists.boards.clone(), setup.board.as_deref()),
            Asks::Sprint => {
                let now = setup.sprint.map_or(ACTIVE.into(), |id| id.to_string());
                one(lists.of_board(setup.board.as_deref()), Some(&now))
            }
            Asks::Spaces => several(&lists.spaces, &setup.spaces),
            Asks::Statuses => several(&lists.statuses, &setup.statuses),
            Asks::Columns => {
                let usual = ["issuetype", "issuekey", "priority", "summary"];
                let now = setup.columns.clone();
                let now = now.unwrap_or_else(|| usual.map(String::from).into());
                several(&lists.fields, &now)
            }
            Asks::Field if self.kind.id == "labels-gadget" => {
                let now = setup.field.as_deref().unwrap_or("labels");
                one(lists.labels.clone(), Some(now))
            }
            Asks::Field => one(lists.countable.clone(), setup.field.as_deref()),
            Asks::SecondField => one(lists.countable.clone(), setup.second_field.as_deref()),
            Asks::DateField => {
                let usual = match self.kind.id {
                    "issuescalendar-gadget" => "duedate",
                    _ => "created",
                };
                let now = setup.date_field.as_deref().unwrap_or(usual);
                one(lists.dates.clone(), Some(now))
            }
            Asks::Number => {
                let usual = match self.kind.id {
                    "two-dimensional-stats-gadget" => 5,
                    _ => 10,
                };
                (FieldKind::Number, json!(setup.number.unwrap_or(usual)))
            }
            Asks::Days => (FieldKind::Number, json!(setup.days.unwrap_or(30))),
            Asks::Period => few(json!(setup.period.unwrap_or(Period::Day))),
            Asks::Versions => few(json!(setup.versions.unwrap_or_default())),
            Asks::WhichTime => few(json!(setup.which_time.unwrap_or(WhichTime::Left))),
            Asks::BubbleSize => few(json!(setup.bubble_size.unwrap_or(BubbleSize::People))),
            Asks::Scale => few(json!(setup.scale.unwrap_or(Scale::Straight))),
            Asks::Order => few(json!(setup.order.unwrap_or(SortBy {
                count: false,
                descending: false
            }))),
            Asks::People => {
                let shell = self.shell.upgrade();
                let name = |id: &str| {
                    let known = shell
                        .as_ref()
                        .and_then(|it| it.read(cx).known_person(id, cx));
                    known.unwrap_or("Someone without work items here".into())
                };
                let people = setup.people.iter();
                let people = people.map(|id| json!({"accountId": id, "displayName": &*name(id)}));
                (FieldKind::People, Value::Array(people.collect()))
            }
            Asks::Text => {
                let document = match &setup.text {
                    Some(Text::Html(html)) => from_html(html),
                    Some(Text::Document(document)) => document.clone(),
                    None => Value::Null,
                };
                (FieldKind::LongText, document)
            }
            // These aren't fields.
            _ => (FieldKind::Unknown, Value::Null),
        };
        // What has something to start with can't be left empty.
        let is_choice = matches!(kind, FieldKind::Choice(_) | FieldKind::Number);
        let field = FormField {
            id: format!("setup-{ask:?}").to_lowercase(),
            name: label(ask, self.kind).into(),
            required: is_choice || self.kind.needs.contains(&ask) || ask == Asks::Columns,
            kind,
            default: None,
            operations: Vec::new(),
        };
        let place = self.place.clone();
        let editor = cx.new(|cx| FieldEditor::new(&field, &value, place, window, cx));
        let listening = cx.subscribe_in(&editor, window, |this, _, event, window, cx| {
            if let FieldEvent::Changed = event {
                this.changed(window, cx);
            }
        });
        // It goes when the field goes.
        listening.detach();
        Input::Field(editor)
    }

    /// What someone filled in, and what is wrong with the rest.
    fn read(&self, cx: &App) -> (Setup, HashMap<usize, String>) {
        let mut setup = Setup::default();
        let mut wrong = HashMap::new();
        for (at, row) in self.rows.iter().enumerate() {
            let value = match &row.control {
                Input::Source(_, source) => {
                    setup.source = source.clone();
                    if source.is_none() && self.kind.needs.contains(&Asks::Source) {
                        wrong.insert(at, "Choose one".to_string());
                    }
                    continue;
                }
                Input::Check(on) => {
                    let part = match row.ask {
                        Asks::AddUp => &mut setup.add_up,
                        Asks::Trend => &mut setup.trend,
                        Asks::Resolved => &mut setup.resolved,
                        Asks::Totals => &mut setup.totals,
                        Asks::Counts => &mut setup.counts,
                        Asks::Assignees => &mut setup.assignees,
                        _ => {
                            setup.versions = Some(match on {
                                true => MarkedVersions::All,
                                false => MarkedVersions::None,
                            });
                            continue;
                        }
                    };
                    *part = Some(*on);
                    continue;
                }
                Input::Field(editor) => match editor.read(cx).value(cx) {
                    Ok(value) => value,
                    Err(why) => {
                        wrong.insert(at, why);
                        continue;
                    }
                },
            };
            let mut number = |most| {
                whole(&value, most).unwrap_or_else(|why| {
                    wrong.insert(at, why);
                    None
                })
            };
            match row.ask {
                Asks::Board => setup.board = chosen(&value),
                // The active one isn't a number.
                Asks::Sprint => setup.sprint = chosen(&value).and_then(|it| it.parse().ok()),
                Asks::Spaces => setup.spaces = ids(&value),
                Asks::Field => setup.field = chosen(&value),
                Asks::SecondField => setup.second_field = chosen(&value),
                Asks::DateField => setup.date_field = chosen(&value),
                Asks::Columns => setup.columns = Some(ids(&value)),
                Asks::Statuses => setup.statuses = ids(&value),
                Asks::People => setup.people = ids(&value),
                Asks::Number => setup.number = number(MOST_ROWS),
                Asks::Days => {
                    let per = setup.period;
                    let is_ahead = !self.kind.asks.contains(&Asks::Period);
                    let most = match is_ahead {
                        true => LONGEST,
                        false => per.unwrap_or(Period::Day).most_days(),
                    };
                    setup.days = number(most);
                }
                Asks::Period => setup.period = option_of(&value),
                Asks::Versions => setup.versions = option_of(&value),
                Asks::WhichTime => setup.which_time = option_of(&value),
                Asks::BubbleSize => setup.bubble_size = option_of(&value),
                Asks::Scale => setup.scale = option_of(&value),
                Asks::Order => setup.order = option_of(&value),
                Asks::Text => {
                    setup.text = (!value.is_null()).then(|| Text::Document(value));
                }
                _ => {}
            }
        }
        (setup, wrong)
    }

    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (mut setup, _) = self.read(cx);
        if self.board != setup.board {
            self.board = setup.board.clone();
            // The other board has other sprints.
            setup.sprint = None;
            if let Some(at) = self.rows.iter().position(|it| it.ask == Asks::Sprint) {
                self.rows[at] = self.row(Asks::Sprint, &setup, window, cx);
            }
        }
        self.show(setup, cx);
        cx.notify();
    }

    /// Shows what the gadget would be like.
    fn show(&self, setup: Setup, cx: &mut Context<Self>) {
        let state = match self.kind.missing(&setup).is_empty() {
            true => SetupState::Ready {
                setup,
                from: SetupFrom::Nothing,
            },
            false => SetupState::Asks { known: setup },
        };
        let gadget = Gadget {
            id: PREVIEW,
            setup: state,
            ..self.gadget.clone()
        };
        self.example.update(cx, |it, cx| it.set_gadget(gadget, cx));
        let page = self.page.clone();
        // It can be what opened this form, and then it is busy.
        cx.defer(move |cx| {
            let _ = page.update(cx, |page, cx| page.fill(Some(PREVIEW), cx));
        });
    }

    /// The whole setup, or `None` after it said what is wrong.
    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Setup> {
        let (setup, wrong) = self.read(cx);
        let mut first = None;
        for (at, row) in self.rows.iter_mut().enumerate() {
            let why = wrong.get(&at);
            match &row.control {
                Input::Source(picker, _) => {
                    row.wrong = why.map(|_| "Choose which work items");
                    if why.is_some() {
                        first.get_or_insert(picker.focus_handle(cx));
                    }
                }
                Input::Field(editor) => {
                    if let Some(why) = why {
                        editor.update(cx, |it, cx| it.refuse(why.clone(), cx));
                        first.get_or_insert(editor.focus_handle(cx));
                    }
                }
                Input::Check(_) => {}
            }
        }
        cx.notify();
        if let Some(first) = first {
            first.focus(window, cx);
            return None;
        }
        Some(setup)
    }

    fn first_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.rows.iter().find_map(|row| match &row.control {
            Input::Source(picker, _) => Some(picker.focus_handle(cx)),
            Input::Field(editor) => Some(editor.focus_handle(cx)),
            Input::Check(_) => None,
        })
    }

    fn draw(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let ask = row.ask;
        let control = match &row.control {
            Input::Check(on) => {
                let check = Checkbox::new(SharedString::from(format!("check-{ask:?}")))
                    .label(row.label)
                    .checked(*on)
                    .on_change(cx.listener(move |this, on: &bool, window, cx| {
                        for row in this.rows.iter_mut().filter(|it| it.ask == ask) {
                            row.control = Input::Check(*on);
                        }
                        this.changed(window, cx);
                    }));
                return check.into_any_element();
            }
            Input::Source(picker, _) => picker.clone().into_any_element(),
            Input::Field(editor) => editor.clone().into_any_element(),
        };
        let wrong = row.wrong.map(|text| {
            div()
                .id("wrong-source")
                .role(Role::Alert)
                .aria_label(text)
                .test_support()
                .child(problem(text, cx))
        });
        form::field()
            .label(row.label)
            .required(self.kind.needs.contains(&ask))
            .child(v_flex().gap_1().child(control).children(wrong))
            .into_any_element()
    }

    /// Who gets to see this, and who doesn't.
    fn notes(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.roles().text_muted;
        let note = |id: &'static str, icon: IconName, text: &'static str| {
            let line = div()
                .id(id)
                .role(Role::Note)
                .aria_label(text)
                .test_support()
                .flex_1()
                .min_w_0()
                .child(text);
            h_flex()
                .items_start()
                .gap_1p5()
                .child(Icon::new(icon).size_3().mt_1().flex_shrink_0())
                .child(line)
        };
        let is_query = self
            .rows
            .iter()
            .any(|row| matches!(&row.control, Input::Source(_, Some(Source::Jql(_)))));
        let query = (self.is_shared && is_query).then(|| {
            let text = "Everyone who can open this dashboard can read this query";
            note("query-is-shared", IconName::TriangleAlert, text)
        });
        let who = match self.is_shared {
            true => {
                let url = self.url.clone();
                let browse = Button::new("setup-in-browser")
                    .link()
                    .small()
                    .icon(IconName::ExternalLink)
                    .label("Open in browser")
                    .on_click(move |_, _, cx| cx.open_url(&url));
                let text = "Colleagues see this in Jirst. In the browser this gadget has its own \
                            setup.";
                v_flex()
                    .child(note("who-sees-it", IconName::Info, text))
                    .child(h_flex().child(browse))
            }
            false => {
                let text = "You can't edit this dashboard, so only you see this, on this computer.";
                v_flex().child(note("who-sees-it", IconName::Info, text))
            }
        };
        v_flex()
            .gap_1()
            .text_sm()
            .children(query)
            .child(who.text_color(muted))
            .into_any_element()
    }
}

impl Render for SetupForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<_> = self.rows.iter().map(|row| self.draw(row, cx)).collect();
        // Nothing changes until Jira answers.
        let cover = self.is_locked.then(|| div().absolute().inset_0().occlude());
        let form = v_flex()
            .id("setup-form")
            .test_support()
            .relative()
            .flex_1()
            .min_w_0()
            .gap_4()
            .children(rows)
            .child(self.notes(cx))
            .children(cover);
        self.example
            .update(cx, |it, cx| it.fits(EXAMPLE - EDGE * 2., cx));
        let example = div()
            .id("example")
            .role(Role::Group)
            .aria_label("Example")
            .test_support()
            .flex_shrink_0()
            .w(EXAMPLE)
            .max_w_full()
            .h(px(360.))
            .rounded(cx.theme().radius_lg)
            .bg(cx.roles().page)
            .p(EDGE)
            .relative()
            // It only shows. What it leads to would open behind this dialog.
            .capture_key_down(|event, _, cx| {
                if ["enter", "space"].contains(&event.keystroke.key.as_str()) {
                    cx.stop_propagation();
                }
            })
            .child(self.example.clone())
            .child(div().absolute().inset_0().block_mouse_except_scroll());
        match self.is_beside {
            true => h_flex().items_start(),
            false => v_flex(),
        }
        .gap_6()
        .child(form)
        .child(example)
    }
}

/// Opens the form for a gadget. Someone who may not edit the dashboard chooses for themselves.
pub fn open(
    page: &mut DashboardPage,
    id: u64,
    window: &mut Window,
    cx: &mut Context<DashboardPage>,
) {
    let Some(gadget) = page.gadget(id, cx) else {
        return;
    };
    let Kind::Known(kind) = gadget.kind else {
        return;
    };
    let (Some(lists), Some(shell)) = (Lists::new(page, cx), page.shell.upgrade()) else {
        return;
    };
    let is_shared = page.may_edit();
    let is_beside = window.viewport_size().width >= BESIDE;
    let title = match &gadget.title {
        Some(title) => title.clone(),
        None => kind.name.into(),
    };
    let start = match &gadget.setup {
        SetupState::Ready { setup, .. } | SetupState::Asks { known: setup } => setup.clone(),
    };
    let help = Help {
        questions: shell.read(cx).editing.questions.clone(),
        people: vec![shell.read(cx).me()],
        no_files: true,
        ..Help::default()
    };
    let place = FieldPlace {
        // Everyone on the site can be chosen, so it isn't in a space.
        space: String::new(),
        space_key: String::new(),
        item: None,
        is_subtask: false,
        in_panel: false,
        estimate_of: None,
        help: Rc::new(help),
    };
    let url = SharedString::from(page.about.as_ref().map_or("", |it| &*it.url).to_string());
    let (weak, dashboard) = (cx.weak_entity(), page.id.clone());
    let example = Gadget {
        id: PREVIEW,
        ..gadget.clone()
    };
    let (to_shell, to_url) = (page.shell.clone(), url.clone());
    let example = cx.new(|cx| GadgetFrame::example(to_shell, example, to_url, window, cx));
    page.example = Some(example.downgrade());
    let form = cx.new(|cx| {
        let mut form = SetupForm {
            page: weak.clone(),
            shell: page.shell.clone(),
            copy: page.copy.clone(),
            area: page.area.downgrade(),
            kind,
            gadget,
            url,
            lists,
            place,
            rows: Vec::new(),
            board: start.board.clone(),
            start: Setup::default(),
            is_shared,
            is_locked: false,
            is_beside,
            example,
        };
        for ask in kind.asks {
            let row = form.row(*ask, &start, window, cx);
            form.rows.push(row);
        }
        // With what it has when nobody chose, so only what someone does counts as a change.
        (form.start, _) = form.read(cx);
        form.show(form.start.clone(), cx);
        form
    });
    let (drawn, pressed, asked) = (form.clone(), form.clone(), form.clone());
    let content = move |dialog: &WaitingDialog, _: &Window, cx: &mut Context<WaitingDialog>| {
        drawn.update(cx, |form, _| form.is_locked = dialog.is_locked());
        drawn.clone().into_any_element()
    };
    let press =
        move |dialog: &mut WaitingDialog, window: &mut Window, cx: &mut Context<WaitingDialog>| {
            let setup = pressed.update(cx, |form, cx| form.finish(window, cx));
            let Some(setup) = setup else { return };
            if is_shared {
                let change = SiteChange::SetUpGadget {
                    dashboard: dashboard.clone(),
                    gadget: id,
                    setup,
                };
                return dialog.send(change, |_, _, _, _| {}, window, cx);
            }
            let _ = weak.update(cx, |page, cx| {
                page.keep_mine(id, Some(&setup), window, cx);
            });
            dialog.close(window, cx);
        };
    let button = match is_shared {
        true => "Save",
        false => "Choose for yourself",
    };
    let to_shell = page.shell.clone();
    let wide = match is_beside {
        true => px(860.),
        false => px(480.),
    };
    let first = form.read(cx).first_focus(cx);
    let area = page.area.clone();
    let dialog = cx.new(|cx| {
        // The connection can come and go while it is open.
        cx.observe(&area, |_, _, cx| cx.notify()).detach();
        let dialog = WaitingDialog::new(
            to_shell,
            format!("Set up {title}"),
            button,
            content,
            press,
            cx,
        );
        let dialog = dialog.wide(wide).changed_when(move |cx| {
            let form = asked.read(cx);
            let (setup, wrong) = form.read(cx);
            setup != form.start || wrong.len() > form.kind.missing(&form.start).len()
        });
        let dialog = match is_shared {
            true => dialog
                .off_when(move |cx| area.read(cx).is_offline().then_some("Needs a connection")),
            false => dialog,
        };
        match first {
            Some(first) => dialog.field("setup", first),
            None => dialog,
        }
    });
    WaitingDialog::open(&dialog, window, cx);
}

#[cfg(test)]
mod tests {
    use jirst_core::dashboards::KINDS;

    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(whole(&json!(7), 10), Ok(Some(7)));
        assert_eq!(whole(&Value::Null, 10), Ok(None));
        for wrong in [json!(0), json!(11), json!(2.5), json!(-1)] {
            assert!(whole(&wrong, 10).is_err(), "{wrong}");
        }
    }

    #[test]
    fn few_choices_come_back() {
        for ask in [Asks::Period, Asks::Order, Asks::Scale] {
            assert!(!options(ask).is_empty());
        }
        let (_, value) = options(Asks::Order).remove(2);
        let picked = json!({"id": value.to_string()});
        let order: Option<SortBy> = option_of(&picked);
        assert!(order.is_some_and(|it| it.count && it.descending));
        // The number of days depends on the period, so that has to be read first.
        for kind in &KINDS {
            let at = |ask| kind.asks.iter().position(|it| *it == ask);
            if let Some(period) = at(Asks::Period) {
                assert!(
                    at(Asks::Days).is_none_or(|days| period < days),
                    "{}",
                    kind.id
                );
            }
        }
    }
}
