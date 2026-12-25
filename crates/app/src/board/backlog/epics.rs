//! What only epics have in the panel next to the backlog: a colour, an order, being done, and a
//! name that is typed in place.

use gpui_kit::{
    AnyElement, Context, Div, DragMoveEvent, Entity, Focusable, IntoElement, Render, SharedString,
    Stateful, Subscription, WeakEntity, Window,
    assets::IconName,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Escape, Input, InputEvent, InputState},
        menu::{PopupMenu, PopupMenuItem},
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{backlog::SidePanel, rank};

use super::{BoardArea, BoardEvent, groups::GroupEvent};
use crate::{
    board::End,
    theme::{ActiveRoles, left_behind, lifted_shadow},
    ui::{EPIC_COLOURS, epic_colour, epic_square},
};

/// The open field for the name of a new epic.
pub(in crate::board) struct Naming {
    /// The id of the space it will be in.
    space: String,
    input: Entity<InputState>,
    _typing: Subscription,
}

/// The value of a drag.
pub(super) struct EpicInHand;

/// An epic that goes to another place.
pub(in crate::board) struct Ranking {
    epic: u64,
    /// The one under the pointer, and whether it goes below that.
    aim: Option<(u64, bool)>,
    _keys: Subscription,
}

/// What is under the pointer.
pub(super) struct Held {
    name: SharedString,
}

impl Render for Held {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        div()
            .px_3()
            .py_1p5()
            .rounded(cx.theme().radius)
            .bg(roles.raised)
            .shadow(lifted_shadow(cx))
            .text_sm()
            .text_color(roles.text)
            .max_w(px(240.))
            .truncate()
            .child(self.name.clone())
    }
}

/// What someone can do with an epic.
pub(super) fn menu(
    menu: PopupMenu,
    area: &WeakEntity<BoardArea>,
    epic: u64,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(this) = area.upgrade() else {
        return menu;
    };
    let this = this.read(cx);
    let groups = this.groups_of(SidePanel::Epics);
    let is_this = |id: &Option<String>| id.as_deref() == Some(&*epic.to_string());
    let Some(group) = groups.iter().find(|it| is_this(&it.id)) else {
        return menu;
    };
    let space = group.space.clone().unwrap_or_default();
    let may = this.may_in(&space);
    let names = this.names.as_ref();
    let has_colours = may.edit && names.is_some_and(|it| it.colour_field().is_some());
    // In a team-managed space its status says so.
    let can_finish = may.edit && names.is_some_and(|it| !it.is_team_managed(&space));
    let (now, id) = (group.colour.clone(), group.id.clone());
    let ways = [("Move to top", End::Top), ("Move to bottom", End::Bottom)];
    let ways = ways.map(|(label, to)| (label, this.epic_place(epic, to)));
    let entry = |label: &'static str, act: fn(&mut BoardArea, u64, &mut Context<BoardArea>)| {
        let area = area.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            let _ = area.update(cx, |area, cx| act(area, epic, cx));
        })
    };
    let menu = menu.item(entry("View details", |_, epic, cx| {
        cx.emit(BoardEvent::Selected(epic));
    }));
    let menu = match has_colours {
        true => {
            let area = area.clone();
            menu.submenu("Colour", window, cx, move |menu, _, cx| {
                let now = epic_colour(now.as_deref(), cx).0;
                EPIC_COLOURS.into_iter().fold(menu, |menu, colour| {
                    let area = area.clone();
                    let name = epic_colour(Some(colour), cx).0;
                    let item = PopupMenuItem::element(move |_, cx| {
                        let square = epic_square(Some(colour), cx);
                        h_flex().gap_2().child(square).child(name)
                    });
                    let item = item.accessibility_label(name).checked(name == now);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = area.update(cx, |_, cx| {
                            cx.emit(BoardEvent::Group(GroupEvent::Colour { epic, colour }));
                        });
                    }))
                })
            })
        }
        false => menu,
    };
    let menu = menu.when(can_finish, |menu| {
        menu.item(entry("Mark as done", |_, epic, cx| {
            cx.emit(BoardEvent::Group(GroupEvent::Finish(epic)));
        }))
    });
    let ways = ways.into_iter().filter(|_| may.schedule && id.is_some());
    let ways: Vec<_> = ways
        .filter_map(|(label, place)| Some((label, place?)))
        .collect();
    let menu = menu.when(!ways.is_empty(), |menu| menu.separator());
    ways.into_iter().fold(menu, |menu, (label, place)| {
        let area = area.clone();
        menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
            let _ = area.update(cx, |_, cx| {
                cx.emit(BoardEvent::Dropped {
                    item: epic,
                    transition: None,
                    place: Some(place),
                });
            });
        }))
    })
}

impl BoardArea {
    fn epic_ids(&self) -> Vec<u64> {
        let all = self.groups_of(SidePanel::Epics).iter();
        all.filter_map(|it| it.id.as_ref()?.parse().ok()).collect()
    }

    /// Whether an epic is in the panel, or a row in the backlog.
    pub(crate) fn shows_epic(&self, id: u64) -> bool {
        self.epic_ids().contains(&id) || self.has_card(id)
    }

    /// Where an epic goes for one end of the panel. `None` when it is there already.
    fn epic_place(&self, epic: u64, to: End) -> Option<jirst_core::edits::Place> {
        let ids = self.epic_ids();
        let at = match to {
            End::Top => 0,
            End::Bottom => ids.len(),
        };
        rank::place(&ids, at, &[epic].into(), |_| true)
    }

    /// Has this row take part in dragging epics to another place.
    pub(super) fn can_be_ranked(
        &self,
        row: Stateful<Div>,
        epic: u64,
        name: SharedString,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let area = cx.entity();
        let ranking = self.groups.ranking.as_ref();
        // Not where it would change nothing.
        let aim = ranking.filter(|it| self.aimed_place(it).is_some());
        let aim = aim.and_then(|it| it.aim).filter(|it| it.0 == epic);
        let line = aim.map(|(_, is_below)| {
            let line = div().id("epic-line").absolute().left_1().right_1();
            let line = match is_below {
                true => line.bottom(px(-2.)),
                false => line.top(px(-2.)),
            };
            line.h(px(2.)).rounded_full().bg(cx.roles().accent_text)
        });
        row.on_drag(EpicInHand, move |_, _, _, cx| {
            area.update(cx, |this, cx| this.lift_epic(epic, cx));
            let name = name.clone();
            cx.new(|_| Held { name })
        })
        .on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<EpicInHand>, _, cx| {
                let at = event.event.position;
                let Some(ranking) = &mut this.groups.ranking else {
                    return;
                };
                let aim = event
                    .bounds
                    .contains(&at)
                    .then(|| (epic, at.y > event.bounds.center().y));
                // Every row hears of it, so one only takes back its own.
                if aim.is_some() || ranking.aim.is_some_and(|it| it.0 == epic) {
                    ranking.aim = aim;
                }
                cx.notify();
            }),
        )
        .on_drop(cx.listener(|this, _: &EpicInHand, _, cx| this.drop_epic(cx)))
        .when(ranking.is_some_and(|it| it.epic == epic), left_behind)
        .children(line)
    }

    fn lift_epic(&mut self, epic: u64, cx: &mut Context<Self>) {
        let area = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key == "escape" && cx.has_active_drag() {
                cx.stop_propagation();
                cx.stop_active_drag(window);
                let _ = area.update(cx, |this, cx| {
                    this.groups.ranking = None;
                    cx.notify();
                });
            }
        });
        self.groups.ranking = Some(Ranking {
            epic,
            aim: None,
            _keys: keys,
        });
        cx.notify();
    }

    /// Where dropping it now brings it. `None` when that changes nothing.
    fn aimed_place(&self, ranking: &Ranking) -> Option<jirst_core::edits::Place> {
        let ((target, is_below), ids) = (ranking.aim?, self.epic_ids());
        let at = ids.iter().position(|id| *id == target)?;
        let at = at + usize::from(is_below);
        rank::place(&ids, at, &[ranking.epic].into(), |_| true)
    }

    fn drop_epic(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(ranking) = self.groups.ranking.take() else {
            return;
        };
        let Some(place) = self.aimed_place(&ranking) else {
            return;
        };
        let epic = ranking.epic;
        let groups = self.groups_of(SidePanel::Epics).iter();
        let mut groups = groups.filter(|it| it.id == Some(epic.to_string()));
        let space = groups.next().and_then(|it| it.space.as_deref());
        if !space.is_none_or(|space| self.may_in(space).schedule) {
            let why = "This epic stays where it is: you can't change the order here";
            return cx.emit(BoardEvent::Say(why.into()));
        }
        cx.emit(BoardEvent::Dropped {
            item: epic,
            transition: None,
            place: Some(place),
        });
    }

    /// Opens the field for the name.
    fn name_epic(&mut self, space: String, window: &mut Window, cx: &mut Context<Self>) {
        let hint = "What is this epic about?";
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let typing = cx.subscribe(&input, |this, _, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.send_epic(cx);
            }
        });
        input.focus_handle(cx).focus(window, cx);
        self.groups.naming = Some(Naming {
            space,
            input,
            _typing: typing,
        });
        cx.notify();
    }

    fn send_epic(&mut self, cx: &mut Context<Self>) {
        let Some(naming) = &self.groups.naming else {
            return;
        };
        let name = naming.input.read(cx).value().trim().to_string();
        if !name.is_empty() {
            let space = naming.space.clone();
            cx.emit(BoardEvent::Group(GroupEvent::CreateEpic { space, name }));
        }
    }

    /// Makes room for the next one, or closes the field when a dialog goes on with this one.
    pub(crate) fn epic_is_made(
        &mut self,
        in_dialog: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match &self.groups.naming {
            Some(naming) if !in_dialog => {
                let input = naming.input.clone();
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }
            _ => self.groups.naming = None,
        }
        cx.notify();
    }

    /// "Create epic" at the bottom of the panel, or the field that it opens.
    pub(super) fn new_epic(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let spaces = self.creating.spaces.clone();
        let Some(naming) = &self.groups.naming else {
            return self.create_button("Create epic", spaces, None, Self::name_epic, cx);
        };
        let input = Input::new(&naming.input)
            .id("epic-name")
            .w_full()
            .aria_label("Name of the epic");
        let button = |id: &'static str, icon: IconName, label: &'static str| {
            Button::new(id)
                .ghost()
                .small()
                .icon(Icon::new(icon))
                .tooltip(label)
                .accessibility_label(label)
        };
        let add = button("add-epic", IconName::Check, "Create");
        let close = button("close-epic", IconName::X, "Close");
        let line = h_flex()
            .gap_1()
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.close_naming(window, cx);
            }))
            .child(div().flex_1().min_w_0().child(input))
            .child(add.on_click(cx.listener(|this, _, _, cx| this.send_epic(cx))))
            .child(
                close.on_click(cx.listener(|this, _, window, cx| this.close_naming(window, cx))),
            );
        Some(line.into_any_element())
    }

    fn close_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.groups.naming = None;
        self.groups.opener.focus(window, cx);
        cx.notify();
    }
}
