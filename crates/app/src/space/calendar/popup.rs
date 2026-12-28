//! What opens over the calendar: the list of a day, more about a sprint or version, the field for
//! a new work item, and the question for a date.

use std::sync::Arc;

use chrono::NaiveDate;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, MouseDownEvent, Pixels,
    Point, Render, Role, SharedString, Subscription, WeakEntity, Window, anchored,
    assets::IconName,
    base::{TestSupportExt, actions::Cancel},
    component::{
        Icon, Sizable, ThemeStyled, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        form, h_flex,
        input::{Escape, Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        v_flex,
    },
    deferred, div,
    prelude::*,
    px,
};
use jirst_core::{
    ask::{FieldKind, FormField},
    edits::{Change, Step},
    facts::Named,
    forms::Purpose,
    month::{Entry, sprint_counts},
    plan::{Load, Period},
    spans::Grip,
    timeline::day_in,
};
use serde_json::{Map, json};

use super::{Calendar, draw::spoken, range};
use crate::{
    board::{card::work_type_of, create::needs_more},
    create::{Start, first_status, last_type},
    fields::{FieldEditor, FieldEvent, FieldPlace, Help},
    plan::{
        capacity::{is_over, too_many, words},
        teams::unit,
    },
    releases::{progress, progress_text},
    screens::Screen,
    shell::{Shell, thousands},
    shortcuts::{CARDS, Close},
    theme::ActiveRoles,
    ui::{Titled, name, too_long, wrong},
    window_tabs::opens::*,
};

const NO_SUMMARY: &str = "Enter a summary";

pub(super) enum Popup {
    /// Everything on this day.
    Day(NaiveDate),
    About(Entry, Point<Pixels>),
    New(Adding),
}

/// A work item that someone is making.
pub(super) struct Adding {
    start: Option<NaiveDate>,
    due: NaiveDate,
    pub(super) summary: Entity<InputState>,
    types: Vec<Named>,
    /// The id.
    work_type: String,
    /// Someone tried to create it without a summary.
    is_empty: bool,
    _typing: Subscription,
}

impl Calendar {
    /// A work type of this space.
    fn here(&self, kind: &str) -> (Arc<str>, Arc<str>) {
        (self.space.as_str().into(), kind.into())
    }

    pub(super) fn can_create(&self) -> bool {
        self.creates.unwrap_or_else(|| self.may_create())
    }

    /// Whether this person may create something here, as far as we know.
    pub(super) fn may_create(&self) -> bool {
        let store = self.copy.store.borrow();
        let may = store.as_ref().and_then(|it| it.may(&self.space).ok()?);
        // A plan can have several spaces, and its dialog says which ones take something new.
        self.plan.is_some() || may.is_none_or(|may| may.create)
    }

    pub(super) fn show_popup(&mut self, popup: Popup, window: &mut Window, cx: &mut Context<Self>) {
        match &popup {
            Popup::New(adding) => adding.summary.focus_handle(cx).focus(window, cx),
            _ => self.popup_focus.focus(window, cx),
        }
        self.leave_popup();
        self.popup = Some(popup);
        cx.notify();
    }

    /// The days of the form for a new work item.
    pub(super) fn new_days(&self) -> Option<std::ops::RangeInclusive<NaiveDate>> {
        match &self.popup {
            Some(Popup::New(adding)) => Some(adding.start.unwrap_or(adding.due)..=adding.due),
            _ => None,
        }
    }

    /// Puts the keyboard on a row of the list of a day.
    pub(super) fn point_at_row(&mut self, day: NaiveDate, row: usize, cx: &mut Context<Self>) {
        self.row = row;
        self.selected = self.on_day(day).get(row).cloned();
        self.rows.scroll_to_item(row);
        cx.notify();
    }

    /// Closes what is open, and gives the keyboard back to the days.
    pub(super) fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn open_list(
        &mut self,
        day: NaiveDate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cursor = day;
        self.show_popup(Popup::Day(day), window, cx);
        self.point_at_row(day, 0, cx);
    }

    /// Opens what is on the day of the keyboard: the only entry, a list of them, or the field for
    /// a new one.
    pub(crate) fn open_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.unscheduled.focus.is_focused(window) {
            return self.open_unscheduled(window, cx);
        }
        if let Some(Popup::Day(day)) = self.popup {
            if let Some(entry) = self.on_day(day).get(self.row) {
                self.open_entry(entry, self.below(day), window, cx);
            }
            return;
        }
        let day = self.cursor;
        match &self.on_day(day)[..] {
            [] if self.can_create() => self.start_new(None, day, window, cx),
            [] => {}
            [entry] => self.open_entry(entry, self.below(day), window, cx),
            _ => self.open_list(day, window, cx),
        }
    }

    /// Opens the field for a new work item with these dates. What is typed already goes along.
    pub(super) fn start_new(
        &mut self,
        start: Option<NaiveDate>,
        due: NaiveDate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cursor = due;
        let found = {
            let store = self.copy.store.borrow();
            let store = store.as_ref();
            let types = store.and_then(|it| it.create_types(&self.space).ok()?);
            let last = store.and_then(|it| it.setting(&last_type(&self.space)).ok()?);
            types.map(|types| (types, last))
        };
        let names = self.area.read(cx).names();
        let Some((mut types, last)) = found else {
            // The dialog asks Jira, and in a plan for the space.
            return self.open_dialog(String::new(), String::new(), (start, due), window, cx);
        };
        // A sub-task needs a parent.
        types.retain(|it| {
            let kind = names.and_then(|names| names.work_type(&it.id));
            !kind.is_some_and(|kind| kind.is_subtask)
        });
        let last = last.filter(|last| types.iter().any(|it| *it.id == **last));
        let Some(work_type) = last.or_else(|| Some(types.first()?.id.to_string())) else {
            // It can be the shell that asks for this.
            let shell = self.shell.clone();
            window.defer(cx, move |_, cx| {
                let why = "There is nothing that you can create here";
                let _ = shell.update(cx, |shell, cx| shell.say(why.into(), cx));
            });
            return;
        };
        self.leave_popup();
        let (summary, work_type) = match self.draft.take() {
            Some(adding) => (adding.summary, adding.work_type),
            _ => {
                let hint = "What needs to be done?";
                let summary = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
                (summary, work_type)
            }
        };
        let typing = cx.subscribe_in(&summary, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.send_new(window, cx),
            InputEvent::Change => {
                if let Some(Popup::New(adding)) = &mut this.popup {
                    adding.is_empty = false;
                    cx.notify();
                }
            }
            _ => {}
        });
        let adding = Adding {
            start,
            due,
            summary,
            types,
            work_type,
            is_empty: false,
            _typing: typing,
        };
        self.show_popup(Popup::New(adding), window, cx);
    }

    fn open_dialog(
        &mut self,
        summary: String,
        work_type: String,
        (start, due): (Option<NaiveDate>, NaiveDate),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(names) = self.area.read(cx).names() else {
            return;
        };
        let mut fields = Map::new();
        let field = self.due_field();
        fields.insert(field.into(), day_in(field, due, names));
        let field = self.known.as_ref();
        let field = field.and_then(|it| it.contents.start_field.clone());
        if let Some((field, start)) = field.zip(start) {
            let start = day_in(&field, start, names);
            fields.insert(field, start);
        }
        let has_text = !summary.is_empty();
        if has_text {
            fields.insert("summary".into(), summary.into());
        }
        let start = Start {
            space: self.plan.is_none().then(|| self.space.clone()),
            work_type: (!work_type.is_empty()).then_some(work_type),
            fields,
            ..Start::default()
        };
        self.leave_popup();
        cx.notify();
        let (shell, this) = (self.shell.clone(), cx.weak_entity());
        window.defer(cx, move |window, cx| {
            let made = shell.update(cx, |shell, cx| {
                let made = shell.create(start, window, cx);
                if !made {
                    shell.say("Finish or discard this new work item first".into(), cx);
                }
                made
            });
            // The dialog has what someone typed.
            if has_text && made.is_ok_and(|made| made) {
                let _ = this.update(cx, |this, _| this.draft = None);
            }
        });
    }

    fn send_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Popup::New(adding)) = &self.popup else {
            return;
        };
        let summary = adding.summary.read(cx).value().trim().to_string();
        let kind = adding.types.iter().find(|it| *it.id == *adding.work_type);
        let Some(kind) = kind.cloned() else { return };
        if summary.is_empty() {
            if let Some(Popup::New(adding)) = &mut self.popup {
                adding.is_empty = true;
                adding.summary.focus_handle(cx).focus(window, cx);
                cx.notify();
            }
            return;
        }
        let (start, due) = (adding.start, adding.due);
        let start_field = self.known.as_ref();
        let start_field = start_field.and_then(|it| it.contents.start_field.clone());
        let form = {
            let store = self.copy.store.borrow();
            let form = store.as_ref();
            form.and_then(|it| it.form(&self.space, &kind.id, Purpose::Create).ok()?)
        };
        let mut fields = Map::new();
        fields.insert("summary".into(), json!(summary));
        let rights = self.rights_of(&self.here(&kind.id), Purpose::Edit);
        if rights.due.is_ok() {
            fields.insert(self.due_field().into(), json!(due));
        }
        let can_start = rights.start.is_ok();
        if let Some((field, start)) = start_field.zip(start).filter(|_| can_start) {
            fields.insert(field, json!(start));
        }
        let form = form.filter(|it| !it.statuses.is_empty() && !needs_more(&it.fields, &fields));
        let Some((form, status)) = form.and_then(|form| {
            let status = first_status(&form.statuses)?.clone();
            Some((form, status))
        }) else {
            return self.open_dialog(summary, kind.id.to_string(), (start, due), window, cx);
        };
        let names = self.area.read(cx).names();
        let name = |id: &str| names.map_or(id, |names| names.field_name(id)).to_string();
        // Jira takes a date that isn't on the form for new ones only afterwards.
        let on_form = |id: &str| form.fields.iter().any(|it| it.id == id);
        let later = fields.iter().filter(|(id, _)| !on_form(id));
        let then: Vec<Step> = later
            .filter(|(id, _)| *id != "summary")
            .map(|(id, value)| Step {
                item: 0,
                change: Change::Field {
                    field: id.clone(),
                    name: name(id),
                    from: json!(null),
                    to: value.clone(),
                },
                after: Vec::new(),
            })
            .collect();
        fields.retain(|id, _| on_form(id) || id == "summary");
        let space = self.space.clone();
        let made = self.shell.update(cx, |shell, cx| {
            shell.make_new(&space, &kind, fields, (status, false), then, cx)
        });
        let Ok(Some(id)) = made else { return };
        self.selected = Some(Entry::Item(id));
        self.close_popup(window, cx);
        let area = self.area.read(cx);
        let shows = area.index().zip(area.names()).and_then(|(index, names)| {
            let store = self.copy.store.borrow();
            let filter = &self.view.filter;
            let passes = filter.passes(index, store.as_ref(), names, chrono::Utc::now());
            index.item(id).map(passes)
        });
        if shows == Some(false) {
            let why = Some("Your filters on this calendar hide it".to_string());
            let _ = self
                .shell
                .update(cx, |shell, cx| shell.say_created(id, why, cx));
        }
    }

    pub(super) fn popup(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, label, content) = match self.popup.as_ref()? {
            Popup::Day(day) => {
                let day = *day;
                (self.below(day), spoken(day), self.day_list(day, cx))
            }
            Popup::About(entry, at) => {
                let (entry, at) = (entry.clone(), *at);
                let shown = self.shown(&entry, cx)?;
                (at, shown.title.to_string(), self.about(&entry, cx)?)
            }
            Popup::New(adding) => {
                let label = format!("New work item, {}", dates_text(adding));
                (
                    self.below(adding.due),
                    label,
                    self.new_form(adding, window, cx),
                )
            }
        };
        let is_new = matches!(self.popup, Some(Popup::New(_)));
        let popup = v_flex()
            .id("calendar-popup")
            .role(Role::Dialog)
            .aria_label(label)
            .test_support()
            // The arrows go through the list of a day, as they do on the days.
            .map(|it| match self.popup {
                Some(Popup::Day(_)) => it,
                _ => it
                    .key_context("PopoverContent")
                    .track_focus(&self.popup_focus),
            })
            .tab_group()
            .on_action(cx.listener(|this, _: &Close, window, cx| {
                this.close_popup(window, cx);
            }))
            .occlude()
            .w(px(300.))
            .p_2()
            .gap_1p5()
            .text_sm()
            .popover_style(cx)
            .on_action(cx.listener(|this, _: &Cancel, window, cx| {
                cx.stop_propagation();
                this.close_popup(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.close_popup(window, cx);
            }))
            // What someone types stays until they close it or choose another day.
            .when(is_new, |it| {
                // The field keeps the keyboard, also after the second press of a double click.
                it.on_mouse_down(gpui_kit::MouseButton::Left, |_, window, _| {
                    window.prevent_default();
                })
            })
            .when(!is_new, |it| {
                // The keyboard goes to the days, unless that press puts it somewhere else.
                it.on_mouse_down_out(cx.listener(|this, press: &MouseDownEvent, window, cx| {
                    let is_click = press.button == gpui_kit::MouseButton::Left;
                    this.closed_at = is_click.then_some(press.position);
                    this.close_popup(window, cx);
                }))
            })
            .child(content);
        let place = anchored()
            .position(at)
            .snap_to_window_with_margin(px(8.))
            .child(popup);
        Some(deferred(place).with_priority(1).into_any_element())
    }

    fn day_list(&mut self, day: NaiveDate, cx: &mut Context<Self>) -> AnyElement {
        let entries = self.on_day(day).into_iter().enumerate();
        let rows: Vec<_> = entries
            .filter_map(|(at, entry)| {
                let shown = self.shown(&entry, cx)?;
                let rights = self.can_move(&entry, cx);
                let id = SharedString::from(format!("on-day-{at}"));
                let row = self.bar(id, &entry, shown, rights, cx);
                Some(row.h_6().flex_shrink_0().test_support())
            })
            .collect();
        let new = self.can_create().then(|| {
            Button::new("new-on-day")
                .ghost()
                .small()
                .icon(IconName::Plus)
                .label("Create")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.start_new(None, day, window, cx);
                }))
        });
        v_flex()
            .gap_1()
            .child(
                div()
                    .px_1()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(spoken(day)),
            )
            .child(
                div()
                    .relative()
                    .child(
                        v_flex()
                            .id("on-day")
                            .role(Role::List)
                            .aria_label(spoken(day))
                            .track_focus(&self.popup_focus)
                            .tab_stop(true)
                            .key_context(CARDS)
                            .gap_1()
                            .max_h(px(320.))
                            .overflow_y_scroll()
                            .track_scroll(&self.rows)
                            .children(rows),
                    )
                    .vertical_scrollbar(&self.rows),
            )
            .child(h_flex().children(new))
            .into_any_element()
    }

    /// Status, dates, progress and space of a sprint or version.
    fn about(&mut self, entry: &Entry, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.shown(entry, cx)?;
        let muted = cx.roles().text_muted;
        let (counts, space) = {
            let area = self.area.read(cx);
            let (index, names) = (self.index(cx)?, area.names()?);
            match entry {
                Entry::Sprint(id) => {
                    let board = self.reference(entry)?.json["originBoardId"].as_u64();
                    let space = match &self.plan {
                        Some(_) => board.and_then(|board| names.space_of_board(board)),
                        None => Some(self.space.clone()),
                    };
                    let counts = sprint_counts(*id, index, names);
                    (counts, space.unwrap_or_default())
                }
                Entry::Version(id) => {
                    let mut counts = [0; 3];
                    for item in jirst_core::releases::items_in(index, id) {
                        counts[jirst_core::releases::part(item, names)] += 1;
                    }
                    let version = self.reference(entry)?;
                    (counts, super::id_of(&version.json["projectId"]))
                }
                Entry::Item(_) => return None,
            }
        };
        let loads = match entry {
            Entry::Sprint(id) => self.loads(*id, cx),
            _ => None,
        };
        let loads = loads.filter(|it| !it.is_empty());
        let loads = loads.map(|it| self.capacity(&it, cx));
        let can = self.can_move(entry, cx).due;
        let to_move = entry.clone();
        // Its capacity also counts work that is there by its dates, so this has to say what it means.
        let progress_words = match (entry, &self.plan) {
            (Entry::Sprint(_), Some(_)) if counts == [0; 3] => {
                "No work items in this sprint".into()
            }
            _ => progress_text(counts),
        };
        let change = Button::new("move-to-a-date")
            .small()
            .label("Move to a date")
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_popup(window, cx);
                this.ask_date(to_move.clone(), window, cx);
            }));
        let open = match entry {
            Entry::Version(id) => {
                let to = Screen::Releases {
                    space: space.clone(),
                    board: self.board.clone().filter(|_| space == self.space),
                    version: Some(id.clone()),
                };
                let open = Button::new("open-release").small().label("Open version");
                Some(open.on_open(cx.listener(move |this, _, window, cx| {
                    this.popup = None;
                    let (shell, to) = (this.shell.clone(), to.clone());
                    window.defer(cx, move |window, cx| {
                        let _ = shell.update(cx, |shell, cx| shell.go(to, window, cx));
                    });
                })))
            }
            _ => None,
        };
        let line = |text: String| div().text_color(muted).child(text);
        let content = v_flex()
            .gap_2()
            .p_1()
            .child(
                h_flex()
                    .gap_1p5()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(shown.icon.size_3p5().flex_shrink_0())
                    .child(div().min_w_0().child(shown.title)),
            )
            .child(
                v_flex()
                    .children(shown.about.into_iter().map(line))
                    .child(line(self.space_name(&space, cx))),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(progress("entry-progress", counts, cx))
                    .child(line(progress_words).text_xs()),
            )
            .children(loads)
            .children(can.err().map(|why| line(why.into()).text_xs()))
            .child(
                h_flex()
                    .gap_1()
                    .when(can.is_ok(), |it| it.child(change))
                    .children(open),
            );
        Some(content.into_any_element())
    }

    /// How much each team planned in a sprint, of what fits.
    fn capacity(&self, loads: &[(SharedString, Period, Load)], cx: &App) -> AnyElement {
        let roles = cx.roles();
        let unit = self.plan.as_ref().map_or("", |it| unit(it.estimate));
        let rows = loads.iter().enumerate().map(|(at, (team, period, load))| {
            let team = match team.is_empty() {
                true => "A team without a name".into(),
                false => team.clone(),
            };
            let words = words(period, load);
            let is_too_much = too_many(period, load).is_some();
            h_flex()
                .id(("sprint-capacity", at))
                .role(Role::Note)
                .aria_label(format!("Capacity of {team} in {unit}: {words}"))
                .test_support()
                .gap_2()
                .child(div().flex_1().min_w_0().child(name("team", team)))
                .when(is_too_much, |it| {
                    let icon = Icon::new(IconName::TriangleAlert).xsmall();
                    it.child(icon.flex_shrink_0().text_color(roles.warning))
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(if is_too_much {
                            roles.warning
                        } else {
                            roles.text_muted
                        })
                        .child(words),
                )
        });
        let title = div().text_color(roles.text_muted);
        // What was planned doesn't show any more once a sprint is over.
        let is_done = loads.iter().all(|it| is_over(&it.1));
        let heading = match is_done {
            true => format!("Done, in {unit}"),
            false => format!("Capacity in {unit}"),
        };
        // Those are open, so they aren't in what is done.
        let by_dates = match loads.iter().map(|it| it.2.no_sprint.len()).sum::<usize>() {
            0 => None,
            _ if is_done => None,
            1 => Some("Also counts 1 work item because of its dates".to_string()),
            count => {
                let count = thousands(count as u64);
                Some(format!(
                    "Also counts {count} work items because of their dates"
                ))
            }
        };
        v_flex()
            .gap_1()
            .text_xs()
            .child(title.child(heading))
            .children(rows)
            .children(by_dates.map(|text| div().text_color(roles.text_muted).child(text)))
            .into_any_element()
    }

    fn new_form(&self, adding: &Adding, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.roles().text_muted;
        let names = self.area.read(cx).names();
        let types: Vec<(Named, Option<Icon>)> = adding
            .types
            .iter()
            .map(|it| {
                let icon = names.map(|names| work_type_of(&it.id, names).icon(cx));
                (it.clone(), icon)
            })
            .collect();
        let now = adding.work_type.clone();
        let chosen = types.iter().find(|(it, _)| *it.id == *now);
        let name = chosen.map_or(String::new(), |(it, _)| it.name.to_string());
        let icon = chosen.and_then(|(_, icon)| icon.clone());
        let this = cx.weak_entity();
        let kind = Button::new("new-type")
            .ghost()
            .small()
            .min_w_0()
            .flex_shrink(1.)
            .dropdown_caret(true)
            .accessibility_label(format!("Work type: {name}"))
            .children(icon)
            .child(div().min_w_0().truncate().child(name))
            .dropdown_menu(move |menu, _, _| {
                types.iter().fold(menu, |menu, (it, _)| {
                    let (this, id) = (this.clone(), it.id.to_string());
                    let item = PopupMenuItem::new(it.name.to_string()).checked(id == now);
                    menu.item(item.on_click(move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            if let Some(Popup::New(adding)) = &mut this.popup {
                                adding.work_type = id.clone();
                                adding.summary.focus_handle(cx).focus(window, cx);
                                cx.notify();
                            }
                        });
                    }))
                })
            });
        let rights = self.rights_of(&self.here(&adding.work_type), Purpose::Edit);
        let no_start = rights.start.err().filter(|_| adding.start.is_some());
        let why = match rights.due {
            Err(why) => Some(format!("{why}, so it won't show on the calendar.")),
            Ok(()) => no_start.map(|why| format!("{why}, so only the due date is set.")),
        };
        let summary = Input::new(&adding.summary)
            .id("new-summary")
            .w_full()
            .aria_label("Summary");
        let is_focused = adding.summary.focus_handle(cx).is_focused(window);
        let too_long = too_long(&adding.summary.read(cx).value(), cx);
        let summary = match adding.is_empty {
            _ if too_long.is_some() => v_flex()
                .gap_1()
                .child(wrong(summary, is_focused, cx))
                .children(too_long)
                .into_any_element(),
            true => v_flex()
                .gap_1()
                .child(wrong(summary, is_focused, cx))
                .child(
                    div()
                        .id("no-summary")
                        .role(Role::Alert)
                        .aria_label(NO_SUMMARY)
                        .test_support()
                        .text_xs()
                        .text_color(cx.roles().danger)
                        .child(NO_SUMMARY),
                )
                .into_any_element(),
            false => summary.into_any_element(),
        };
        v_flex()
            .gap_1p5()
            .child(
                div()
                    .id("new-dates")
                    .role(Role::Note)
                    .aria_label(dates_text(adding))
                    .test_support()
                    .text_xs()
                    .text_color(muted)
                    .child(dates_text(adding)),
            )
            .child(summary)
            .children(why.map(|why| div().text_xs().text_color(muted).child(why)))
            .child(
                h_flex()
                    .gap_1()
                    .child(kind)
                    .child(div().flex_1())
                    .child(
                        Button::new("close-new")
                            .ghost()
                            .small()
                            .icon(IconName::Close)
                            .tooltip("Close")
                            .accessibility_label("Close")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_popup(window, cx);
                            })),
                    )
                    .child(
                        Button::new("add-new")
                            .small()
                            .primary()
                            .label("Create")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.send_new(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    /// Asks for the day that something goes to. Its length stays, as when it is dragged.
    pub(super) fn ask_date(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.dates(&entry).map(|(_, end)| end);
        let (label, name) = match &entry {
            Entry::Item(id) => {
                let key = self.item(*id, cx).map(|it| it.key.clone());
                let key = crate::board::card::shown_key(&key.unwrap_or_default());
                ("Due date", key.to_string())
            }
            Entry::Sprint(_) => ("Last day", self.name_of(&entry)),
            Entry::Version(_) => ("Release date", self.name_of(&entry)),
        };
        let first_day = self.known.as_ref().map(|it| it.first_day);
        let place = FieldPlace {
            space: self.space.clone(),
            space_key: String::new(),
            item: None,
            is_subtask: false,
            in_panel: false,
            estimate_of: None,
            help: std::rc::Rc::new(Help {
                week_start: first_day.unwrap_or(chrono::Weekday::Mon),
                ..Help::default()
            }),
        };
        let field = FormField {
            id: "move-to".into(),
            name: label.into(),
            required: true,
            kind: FieldKind::Date,
            default: None,
            operations: Vec::new(),
        };
        let calendar = cx.weak_entity();
        let view = cx.new(|cx| {
            let day = cx.new(|cx| FieldEditor::new(&field, &json!(now), place, window, cx));
            let saving = cx.subscribe_in(
                &day,
                window,
                |this: &mut MoveTo, _, event, window, cx| match event {
                    FieldEvent::Save(_) => this.send(window, cx),
                    FieldEvent::Cancel => window.dispatch_action(Box::new(Cancel), cx),
                    FieldEvent::Changed => {}
                },
            );
            MoveTo {
                calendar,
                entry,
                label,
                day,
                _saving: saving,
            }
        });
        let title = SharedString::from(format!("Move {name} to a date"));
        let first: FocusHandle = view.read(cx).day.focus_handle(cx);
        window.open_dialog(cx, move |dialog, window, cx| {
            let form = view.clone();
            dialog
                .bg(cx.roles().menu)
                .titled(&title, px(360.), window, cx)
                .entrance(DialogEntrance::None)
                .on_ok(move |_, window, cx| {
                    form.update(cx, |form, cx| form.send(window, cx));
                    // It closes itself when the date is right.
                    false
                })
                .child(view.clone())
        });
        window.defer(cx, move |window, cx| first.focus(window, cx));
    }

    fn name_of(&self, entry: &Entry) -> String {
        self.reference(entry)
            .map_or(String::new(), |it| it.name.clone())
    }

    /// Does what dragging to this day does.
    pub(super) fn move_to(&mut self, entry: &Entry, day: NaiveDate, cx: &mut Context<Self>) {
        // A new one can have its own id since the dialog opened.
        let entry = &match (entry, self.shell.upgrade()) {
            (Entry::Item(id), Some(shell)) => Entry::Item(shell.read(cx).id_now(*id)),
            _ => entry.clone(),
        };
        if let Err(why) = self.can_move(entry, cx).due {
            let _ = self.shell.update(cx, |shell, cx| shell.say(why.into(), cx));
            return;
        }
        match (self.dates(entry), entry) {
            (Some((_, end)), _) => {
                self.move_by(entry, Grip::Whole, (day - end).num_days(), cx);
            }
            (None, Entry::Item(id)) => {
                let due = self.due_field().to_string();
                self.set_date(*id, &due, None, Some(day), cx);
            }
            _ => {}
        }
        self.point_at(day, cx);
        self.selected = Some(entry.clone());
    }
}

/// Such as "Due 14 Jan 2027" and "12 – 14 Jan 2027".
fn dates_text(adding: &Adding) -> String {
    match adding.start {
        None => format!("Due {}", range(None, adding.due, true)),
        start => range(start, adding.due, true),
    }
}

/// The dialog that asks for a day.
struct MoveTo {
    calendar: WeakEntity<Calendar>,
    entry: Entry,
    label: &'static str,
    day: Entity<FieldEditor>,
    _saving: Subscription,
}

impl MoveTo {
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.day.update(cx, |day, cx| day.check(cx)) {
            return self.day.focus_handle(cx).focus(window, cx);
        }
        let day = self.day.read(cx).value(cx).ok();
        let Some(day) = day.and_then(|day| day.as_str()?.parse().ok()) else {
            return;
        };
        window.close_dialog(cx);
        let entry = self.entry.clone();
        let _ = self
            .calendar
            .update(cx, |it, cx| it.move_to(&entry, day, cx));
    }
}

impl Render for MoveTo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("move-to-form")
            .role(Role::Form)
            .test_support()
            .gap_4()
            .child(form::field().label(self.label).child(self.day.clone()))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-move")
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("move-now")
                            .primary()
                            .label("Move")
                            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
                    ),
            )
    }
}

impl Shell {
    /// Opens what the keyboard is on in the calendar. `false` when that isn't open.
    pub(crate) fn open_on_calendar(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let calendar = self.calendar(cx);
        if let Some(calendar) = &calendar {
            calendar.update(cx, |it, cx| it.open_cursor(window, cx));
        }
        calendar.is_some()
    }
}
