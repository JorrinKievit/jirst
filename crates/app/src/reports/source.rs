//! The choices above a report about work items: where they come from, and lists with a search for
//! what a menu is too short for.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, Focusable, IntoElement, Render,
    RenderOnce, Role, SharedString, Subscription, WeakEntity, Window,
    assets::IconName,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        h_flex,
        input::{Input, InputEvent, InputState},
        list::{List, ListEvent, ListState},
        popover::Popover,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    dashboards::jql_of,
    jql::{Names, parse},
    model::RefKind,
    reports::Source,
};
use serde_json::{Value, json};

use super::frame::{Frame, ReportView};
use crate::{
    board::BoardArea,
    fields::{
        choice::{Look, Offer, Pick, Picks, Source as From},
        sentence,
    },
    jql_editor::{self, JqlEditor, JqlEvent},
    shell::LocalCopy,
    theme::ActiveRoles,
    ui::{LONG_NAME, wrong},
};

/// A list with a search, that closes after a choice.
pub(crate) struct Choosing {
    pub(crate) list: Entity<ListState<Picks>>,
    _listening: Subscription,
}

impl Choosing {
    pub(crate) fn new<V: 'static>(
        known: Vec<Pick>,
        headings: &'static [&'static str],
        chosen: &str,
        done: impl Fn(&mut V, Option<Pick>, &mut Window, &mut Context<V>) + 'static,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Choosing {
        let chosen = known.iter().filter(|it| it.id == chosen).cloned().collect();
        let offer = Offer {
            none: None,
            look: Look::Plain,
            several: false,
            known,
            headings,
            source: From::Known,
            creates: false,
        };
        let picks = Picks::new(offer, chosen, None, cx);
        let list = cx.new(|cx| ListState::new(picks, window, cx).searchable(true));
        let listening = cx.subscribe_in(&list, window, move |view, list, event, window, cx| {
            if let ListEvent::Confirm(_) = event {
                let chosen = list.read(cx).delegate().chosen.first().cloned();
                done(view, chosen, window, cx);
            }
        });
        list.focus_handle(cx).focus(window, cx);
        Choosing {
            list,
            _listening: listening,
        }
    }
}

/// The button of a choice, as [`super::frame::picker`] has it.
fn button(
    id: impl Into<ElementId>,
    label: &str,
    text: SharedString,
    is_field: bool,
    focus: &FocusHandle,
) -> Button {
    let button = Button::new(id)
        .track_focus(focus)
        .accessibility_label(format!("{label}: {text}"))
        .when(text.len() >= LONG_NAME, |it| it.tooltip(text.clone()));
    let text = div().min_w_0().truncate().child(text);
    let sign = Icon::new(IconName::ChevronDown);
    match is_field {
        true => {
            let inside = h_flex().w_full().min_w_0().gap_2();
            let inside = inside.child(text.flex_1().text_left()).child(sign.small());
            button.w_full().px_2p5().child(inside)
        }
        false => button.max_w(px(260.)).child(text).child(sign.xsmall()),
    }
}

fn labelled(label: SharedString, control: impl IntoElement) -> AnyElement {
    h_flex()
        .gap_2()
        .text_sm()
        .child(label)
        .child(control)
        .into_any_element()
}

type Choose = dyn Fn(Source, &mut Window, &mut App);

/// Chooses which work items something is about: a space, a filter or a query.
pub struct SourcePicker {
    copy: LocalCopy,
    area: WeakEntity<BoardArea>,
    now: Source,
    open: Option<Open>,
    /// Its focus comes back when the list or the query closes.
    button: FocusHandle,
    /// In a form it is as wide as the other fields.
    pub is_field: bool,
    choose: Rc<Choose>,
}

enum Open {
    List(Choosing),
    Jql {
        editor: Entity<JqlEditor>,
        _listening: Subscription,
    },
}

/// What the screen calls a source. `None` when it is gone.
pub fn name_of(source: &Source, names: &Names) -> Option<String> {
    let (kind, id) = match source {
        Source::Space(id) => (RefKind::Space, id),
        Source::Filter(id) => (RefKind::Filter, id),
        Source::Board(id) => (RefKind::Board, id),
        Source::Jql(jql) => return Some(jql.clone()),
    };
    Some(names.thing(kind, id)?.0.to_string())
}

fn id_of(source: &Source) -> String {
    json!(source).to_string()
}

impl SourcePicker {
    pub fn new(
        now: Source,
        copy: LocalCopy,
        area: WeakEntity<BoardArea>,
        choose: impl Fn(Source, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> SourcePicker {
        SourcePicker {
            copy,
            area,
            now,
            open: None,
            button: cx.focus_handle(),
            is_field: false,
            choose: Rc::new(choose),
        }
    }

    /// What is chosen now. Whoever has the choice says so, because a choice can be refused.
    pub fn set(&mut self, now: Source, cx: &mut Context<Self>) {
        if self.now != now {
            self.now = now;
            cx.notify();
        }
    }

    fn picks(&self, cx: &App) -> Vec<Pick> {
        let area = self.area.upgrade();
        let names = area.as_ref().and_then(|area| area.read(cx).names());
        let spaces = names
            .into_iter()
            .flat_map(|it| it.things(RefKind::Space).map(move |space| (it, space)));
        let spaces = spaces.map(|(names, (id, json))| {
            let source = Source::Space(id.into());
            let name = name_of(&source, names).unwrap_or_default();
            Pick {
                detail: json["key"].as_str().map(|key| key.to_string().into()),
                ..Pick::new(id_of(&source), name, json!(source))
            }
        });
        let filters = self.copy.filters().into_iter().map(|filter| {
            let source = Source::Filter(filter.id);
            Pick {
                section: 1,
                ..Pick::new(id_of(&source), filter.name, json!(source))
            }
        });
        let mut spaces: Vec<Pick> = spaces.collect();
        spaces.sort_by_cached_key(|it| it.name.to_lowercase());
        spaces.into_iter().chain(filters).collect()
    }

    fn open_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picks = self.picks(cx);
        let done =
            |this: &mut Self, pick: Option<Pick>, window: &mut Window, cx: &mut Context<Self>| {
                let source = pick.and_then(|it| serde_json::from_value(it.value).ok());
                this.chose(source, window, cx);
            };
        // The list gives every heading a place, so there is none for only spaces.
        let headings: &[&str] = match picks.iter().any(|it| it.section > 0) {
            true => &["Spaces", "Filters"],
            false => &[],
        };
        let chosen = id_of(&self.now);
        let list = Choosing::new(picks, headings, &chosen, done, window, cx);
        self.open = Some(Open::List(list));
        cx.notify();
    }

    /// Starts with the query of what is chosen now.
    fn open_jql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let area = self.area.upgrade();
        let names = area.as_ref().and_then(|area| area.read(cx).names());
        let jql = names.and_then(|names| jql_of(&self.now, names).ok().flatten());
        let knows = self.area.clone();
        let editor = cx.new(|cx| JqlEditor::new(&jql.unwrap_or_default(), knows, window, cx));
        let listening =
            cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
                JqlEvent::Run => this.run(window, cx),
                JqlEvent::Changed | JqlEvent::Left => cx.notify(),
            });
        editor.focus_handle(cx).focus(window, cx);
        self.open = Some(Open::Jql {
            editor,
            _listening: listening,
        });
        cx.notify();
    }

    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Open::Jql { editor, .. }) = &self.open else {
            return;
        };
        let editor = editor.read(cx);
        let jql = editor.text().trim().to_string();
        if parse(&jql).is_ok() && editor.wrong().is_none() {
            self.chose(Some(Source::Jql(jql)), window, cx);
        }
    }

    fn chose(&mut self, source: Option<Source>, window: &mut Window, cx: &mut Context<Self>) {
        self.open = None;
        self.button.focus(window, cx);
        if let Some(source) = source {
            self.now = source.clone();
            let choose = self.choose.clone();
            // Whoever gets it can be the one that shows this.
            window.defer(cx, move |window, cx| choose(source, window, cx));
        }
        cx.notify();
    }

    fn content(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.open {
            None => div().into_any_element(),
            Some(Open::List(choosing)) => {
                let list = List::new(&choosing.list).search_placeholder("Search");
                let own = Button::new("own-jql")
                    .ghost()
                    .icon(IconName::Pencil)
                    .label("Write JQL")
                    .on_click(cx.listener(|this, _, window, cx| this.open_jql(window, cx)));
                v_flex()
                    .w(px(320.))
                    .child(list.max_h(px(320.)).p_1())
                    .child(
                        h_flex()
                            .p_1()
                            .border_t_1()
                            .border_color(cx.roles().line)
                            .child(own),
                    )
                    .into_any_element()
            }
            Some(Open::Jql { editor, .. }) => {
                let wrong = editor.read(cx).wrong();
                let wrong = wrong.map(|text| SharedString::from(text.to_string()));
                let is_empty = editor.read(cx).text().trim().is_empty();
                let back = Button::new("to-list")
                    .ghost()
                    .label("Back to the list")
                    .on_click(cx.listener(|this, _, window, cx| this.open_list(window, cx)));
                let show = Button::new("run-jql")
                    .primary()
                    .label("Use this query")
                    .disabled(wrong.is_some() || is_empty)
                    .on_click({
                        let editor = editor.clone();
                        move |_, window, cx| editor.update(cx, |it, cx| it.run(window, cx))
                    });
                let wrong = wrong.map(|text| sentence(text, Role::Alert, cx.roles().danger));

                v_flex()
                    .w(px(480.))
                    .p_3()
                    .gap_3()
                    .child(editor.clone())
                    .children(wrong)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(back)
                            .child(jql_editor::help("report-jql-help"))
                            .child(div().flex_1())
                            .child(show),
                    )
                    .into_any_element()
            }
        }
    }
}

impl Focusable for SourcePicker {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.button.clone()
    }
}

impl Render for SourcePicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let area = self.area.upgrade();
        let names = area.as_ref().and_then(|area| area.read(cx).names());
        let name = names.and_then(|names| name_of(&self.now, names));
        let name = name.unwrap_or("Choose…".into());
        let focus = match &self.open {
            None => None,
            Some(Open::List(choosing)) => Some(choosing.list.focus_handle(cx)),
            Some(Open::Jql { editor, .. }) => Some(editor.focus_handle(cx)),
        };
        let popover = Popover::new("choose-source")
            .p_0()
            .open(focus.is_some())
            // The suggestions of the editor are outside this popover, and a click there would
            // close it. Escape and the button still do.
            .overlay_closable(!matches!(self.open, Some(Open::Jql { .. })))
            .on_open_change(cx.listener(|this, open: &bool, window, cx| match open {
                true => this.open_list(window, cx),
                false => this.chose(None, window, cx),
            }))
            .trigger(button(
                "source",
                "Work items from",
                name.into(),
                self.is_field,
                &self.button,
            ));
        let Some(focus) = focus else {
            return popover;
        };
        let this = cx.weak_entity();
        popover.track_focus(&focus).content(move |_, _, cx| {
            let content = this.update(cx, |this, cx| this.content(cx)).ok();
            div().children(content)
        })
    }
}

/// The picker as a choice of a report.
#[derive(IntoElement)]
pub struct SourceField<R: ReportView> {
    now: Source,
    set: fn(&mut R::Options, Source),
    frame: WeakEntity<Frame<R>>,
}

impl<R: ReportView> SourceField<R> {
    pub fn new(
        now: Source,
        set: fn(&mut R::Options, Source),
        frame: &WeakEntity<Frame<R>>,
    ) -> SourceField<R> {
        let frame = frame.clone();
        SourceField { now, set, frame }
    }
}

impl<R: ReportView> RenderOnce for SourceField<R> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let SourceField { now, set, frame } = self;
        let Some(place) = frame.upgrade().map(|frame| frame.read(cx).place(cx)) else {
            return div().into_any_element();
        };
        let first = now.clone();
        let picker = window.use_keyed_state("source-picker", cx, |_, cx| {
            let (copy, area) = place;
            let choose = move |source: Source, _: &mut Window, cx: &mut App| {
                let _ = frame.update(cx, |frame, cx| {
                    frame.change(|options| set(options, source.clone()), cx);
                });
            };
            SourcePicker::new(first, copy, area.downgrade(), choose, cx)
        });
        picker.update(cx, |picker, cx| picker.set(now, cx));
        labelled("Work items from".into(), picker)
    }
}

/// A choice from a list that can be long, such as every field or person.
#[derive(IntoElement)]
pub struct Choice<R: ReportView> {
    id: &'static str,
    label: &'static str,
    picks: Vec<Pick>,
    now: String,
    /// What the button says when that isn't in the list any more.
    otherwise: SharedString,
    set: fn(&mut R::Options, String),
    frame: WeakEntity<Frame<R>>,
}

struct IsOpen {
    open: Option<Choosing>,
    button: FocusHandle,
}

impl<R: ReportView> Choice<R> {
    pub fn new(
        (id, label): (&'static str, &'static str),
        picks: Vec<Pick>,
        now: String,
        otherwise: impl Into<SharedString>,
        set: fn(&mut R::Options, String),
        frame: &WeakEntity<Frame<R>>,
    ) -> Choice<R> {
        Choice {
            id,
            label,
            picks,
            now,
            otherwise: otherwise.into(),
            set,
            frame: frame.clone(),
        }
    }
}

impl<R: ReportView> RenderOnce for Choice<R> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Choice {
            id,
            label,
            picks,
            now,
            otherwise,
            set,
            frame,
        } = self;
        let state =
            window.use_keyed_state(SharedString::from(format!("{id}-open")), cx, |_, cx| {
                IsOpen {
                    open: None,
                    button: cx.focus_handle(),
                }
            });
        let focus = state.read(cx).button.clone();
        let text = picks.iter().find(|it| it.id == now);
        let text = text.map_or(otherwise, |it| it.name.clone());
        let list = state.read(cx).open.as_ref().map(|it| it.list.clone());
        let is_open = list.is_some();
        let popover = Popover::new(SharedString::from(format!("{id}-popover")))
            .p_0()
            .open(is_open)
            .on_open_change(move |open: &bool, window, cx| {
                state.update(cx, |state, cx| {
                    let frame = frame.clone();
                    let done = move |state: &mut IsOpen,
                                     pick: Option<Pick>,
                                     window: &mut Window,
                                     cx: &mut Context<IsOpen>| {
                        state.open = None;
                        state.button.focus(window, cx);
                        cx.notify();
                        if let Some(pick) = pick {
                            let _ = frame.update(cx, |frame, cx| {
                                frame.change(|options| set(options, pick.id.clone()), cx);
                            });
                        }
                    };
                    state.open =
                        open.then(|| Choosing::new(picks.clone(), &[], &now, done, window, cx));
                    if !open {
                        state.button.focus(window, cx);
                    }
                    cx.notify();
                });
            })
            .trigger(button(id, label, text, false, &focus));
        let popover = match list {
            None => popover,
            Some(list) => popover
                .track_focus(&list.focus_handle(cx))
                .content(move |_, _, _| {
                    let list = List::new(&list).search_placeholder("Search");
                    list.w(px(280.)).max_h(px(320.)).p_1()
                }),
        };
        labelled(label.into(), popover)
    }
}

type SetDays = dyn Fn(u16, &mut App);

/// "Last 30 days, at most 300".
pub struct DaysInput {
    input: Entity<InputState>,
    now: u16,
    most: u16,
    is_wrong: bool,
    set: Rc<SetDays>,
    _listening: Subscription,
}

impl DaysInput {
    fn new(
        now: u16,
        set: impl Fn(u16, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DaysInput {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(now.to_string()));
        let listening = cx.subscribe(&input, |this, _, event, cx| match event {
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.take(cx),
            // A mistake goes as soon as it is right again.
            InputEvent::Change if this.is_wrong => {
                this.is_wrong = this.typed(cx).is_none();
                cx.notify();
            }
            _ => {}
        });
        DaysInput {
            input,
            now,
            most: u16::MAX,
            is_wrong: false,
            set: Rc::new(set),
            _listening: listening,
        }
    }

    fn typed(&self, cx: &App) -> Option<u16> {
        let days = self.input.read(cx).value().trim().parse().ok()?;
        (1..=self.most).contains(&days).then_some(days)
    }

    fn take(&mut self, cx: &mut Context<Self>) {
        let typed = self.typed(cx);
        self.is_wrong = typed.is_none();
        if let Some(days) = typed.filter(|days| *days != self.now) {
            self.now = days;
            let set = self.set.clone();
            cx.defer(move |cx| set(days, cx));
        }
        cx.notify();
    }

    fn follow(&mut self, now: u16, most: u16, window: &mut Window, cx: &mut Context<Self>) {
        if (self.now, self.most) == (now, most) {
            return;
        }
        let is_other = self.now != now || self.is_wrong;
        (self.now, self.most, self.is_wrong) = (now, most, false);
        if is_other {
            self.input.update(cx, |input, cx| {
                input.set_value(now.to_string(), window, cx);
            });
        }
        cx.notify();
    }
}

impl Render for DaysInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.input.focus_handle(cx).is_focused(window);
        let input = Input::new(&self.input)
            .id("days")
            .aria_label("How many days back");
        let input = match self.is_wrong {
            true => wrong(input, focused, cx).into_any_element(),
            false => input.into_any_element(),
        };
        let most = crate::shell::thousands(self.most.into());
        let after = match self.is_wrong {
            true => {
                let text = format!("days: type 1 to {most}");
                sentence(text.into(), Role::Alert, cx.roles().danger)
            }
            false => div()
                .text_color(cx.roles().text_muted)
                .child(format!("days, at most {most}"))
                .into_any_element(),
        };
        h_flex()
            .gap_2()
            .text_sm()
            .child("Last")
            .child(div().w(px(72.)).child(input))
            .child(after)
    }
}

#[derive(IntoElement)]
pub struct DaysField<R: ReportView> {
    pub now: u16,
    pub most: u16,
    pub set: fn(&mut R::Options, u16),
    pub frame: WeakEntity<Frame<R>>,
}

impl<R: ReportView> RenderOnce for DaysField<R> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let DaysField {
            now,
            most,
            set,
            frame,
        } = self;
        let state = window.use_keyed_state("days-input", cx, |window, cx| {
            let set = move |days, cx: &mut App| {
                let _ = frame.update(cx, |frame, cx| {
                    frame.change(|options| set(options, days), cx);
                });
            };
            DaysInput::new(now, set, window, cx)
        });
        state.update(cx, |state, cx| state.follow(now, most, window, cx));
        state
    }
}

/// Something that is on or off.
pub fn switch<R: ReportView>(
    id: &'static str,
    label: &'static str,
    is_on: bool,
    set: fn(&mut R::Options, bool),
    frame: &WeakEntity<Frame<R>>,
) -> AnyElement {
    let frame = frame.clone();
    Checkbox::new(id)
        .label(label)
        .checked(is_on)
        .on_change(move |on: &bool, _, cx| {
            let on = *on;
            let _ = frame.update(cx, |frame, cx| {
                frame.change(|options| set(options, on), cx);
            });
        })
        .into_any_element()
}

/// Something to choose with only an id and a name.
pub fn pick(id: impl Into<String>, name: impl Into<SharedString>) -> Pick {
    Pick::new(id, name, Value::Null)
}
