//! The scenarios of a plan: choosing one, making another, and what else goes with that.

use gpui_kit::{
    App, Context, IntoElement, ParentElement, Styled, Window,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
    },
    div,
};
use jirst_core::{
    board::CardColour,
    plan::{Plan, Scenario},
};

use super::{PlanScreen, changes, count_of, name, name::Ask, name_of};
use crate::{
    edit::comment::confirm,
    theme::ActiveRoles,
    ui::{card_colour, name as cut_off},
};

const COLOURS: [CardColour; 9] = [
    CardColour::Blue,
    CardColour::Green,
    CardColour::Orange,
    CardColour::Red,
    CardColour::Teal,
    CardColour::Yellow,
    CardColour::LightBlue,
    CardColour::Grey,
    // As bars are when nobody chose a colour, so its marks are hard to see on those.
    CardColour::Purple,
];

/// The first colour that no scenario has yet.
fn new_colour(plan: &Plan) -> CardColour {
    let is_free = |it: &CardColour| plan.scenarios.iter().all(|one| one.colour != *it);
    COLOURS
        .into_iter()
        .find(is_free)
        .unwrap_or(CardColour::Blue)
}

fn dot(colour: CardColour, cx: &App) -> impl IntoElement + use<> {
    let dot = div().size_2p5().flex_shrink_0().rounded_full();
    dot.bg(card_colour(colour, cx).1)
}

impl PlanScreen {
    /// The menu with the scenarios, which says how many changes each has.
    pub(super) fn scenario_button(
        &self,
        plan: &Plan,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let open = plan.open;
        let colour = plan.scenario().colour;
        let name = name_of(plan, open);
        let all = plan.scenarios.iter().enumerate();
        let all = all.map(|(at, it)| (name_of(plan, at), it.colour, changes(count_of(it))));
        let all: Vec<_> = all.collect();
        let this = cx.weak_entity();
        let button = Button::new("scenario").ghost().small().dropdown_caret(true);
        let button = button
            .accessibility_label(format!("Scenario: {name}"))
            .child(
                h_flex()
                    .gap_2()
                    .child(dot(colour, cx))
                    .child(div().max_w_40().child(cut_off("name", name))),
            );
        button.dropdown_menu(move |menu: PopupMenu, window, cx| {
            let act =
                |label: &'static str,
                 act: fn(&mut PlanScreen, &mut Window, &mut Context<PlanScreen>)| {
                    let this = this.clone();
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let this = this.clone();
                        // The menu gives the keyboard back first.
                        window.defer(cx, move |window, cx| {
                            let _ = this.update(cx, |this, cx| act(this, window, cx));
                        });
                    })
                };
            let menu = all.iter().enumerate().fold(menu, |menu, (at, line)| {
                let (this, (name, colour, count)) = (this.clone(), line.clone());
                let label = format!("{name}, {count}");
                let line = PopupMenuItem::element(move |_, cx| {
                    let muted = div().text_xs().text_color(cx.roles().text_muted);
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(dot(colour, cx))
                        .child(div().flex_1().max_w_64().truncate().child(name.clone()))
                        .child(muted.flex_shrink_0().child(count.clone()))
                });
                let line = line.accessibility_label(label).checked(at == open);
                menu.item(line.on_click(move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| this.open_scenario(at, cx));
                }))
            });
            let this = this.clone();
            menu.separator()
                .item(act("New empty scenario", |this, _, cx| {
                    this.new_scenario(false, cx)
                }))
                .item(act("Copy this scenario", |this, _, cx| {
                    this.new_scenario(true, cx)
                }))
                .separator()
                .item(act("Rename", PlanScreen::rename_scenario))
                .submenu("Colour", window, cx, move |menu, _, cx| {
                    COLOURS.into_iter().fold(menu, |menu, it| {
                        let (this, name) = (this.clone(), card_colour(it, cx).0);
                        let line = PopupMenuItem::element(move |_, cx| {
                            h_flex().gap_2().child(dot(it, cx)).child(name)
                        });
                        let line = line.accessibility_label(name).checked(it == colour);
                        menu.item(line.on_click(move |_, _, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.set(move |plan| scenario_of(plan).colour = it, cx);
                            });
                        }))
                    })
                })
                .item(act("Delete", PlanScreen::ask_delete_scenario).disabled(all.len() < 2))
        })
    }

    fn open_scenario(&mut self, at: usize, cx: &mut Context<Self>) {
        self.set(move |plan| plan.open = at, cx);
    }

    /// Adds a scenario and opens it.
    fn new_scenario(&mut self, is_copy: bool, cx: &mut Context<Self>) {
        let make = move |plan: &mut Plan| {
            let new = Scenario {
                name: match is_copy {
                    true => format!("Copy of {}", name_of(plan, plan.open)),
                    false => format!("Scenario {}", plan.scenarios.len() + 1),
                },
                colour: new_colour(plan),
                ..match is_copy {
                    true => plan.scenario().clone(),
                    false => Scenario::default(),
                }
            };
            plan.scenarios.push(new);
            plan.open = plan.scenarios.len() - 1;
        };
        self.set(make, cx);
    }

    fn rename_scenario(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = &self.plan else { return };
        let this = cx.weak_entity();
        let about = Ask {
            title: "Rename scenario".into(),
            text: "".into(),
            button: "Rename",
            now: name_of(plan, plan.open),
            must_be: None,
        };
        let send = move |name: String, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.set(move |plan| scenario_of(plan).name = name, cx);
            });
        };
        name::ask(about, send, window, cx);
    }

    fn ask_delete_scenario(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = &self.plan else { return };
        let at = plan.open;
        let title = match count_of(plan.scenario()) {
            0 => format!("Delete {}?", name_of(plan, at)),
            count => format!("Delete {} with {}?", name_of(plan, at), changes(count)),
        };
        let this = cx.weak_entity();
        let delete = move |_: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let delete = move |plan: &mut Plan| {
                    if plan.scenarios.len() > 1 && at < plan.scenarios.len() {
                        plan.scenarios.remove(at);
                        plan.open = at.min(plan.scenarios.len() - 1);
                    }
                };
                this.set(delete, cx);
            });
        };
        confirm(title, ("Delete", "Cancel"), delete, window, cx);
    }
}

/// The one that is open, to change it.
pub(super) fn scenario_of(plan: &mut Plan) -> &mut Scenario {
    let at = plan.open.min(plan.scenarios.len() - 1);
    &mut plan.scenarios[at]
}
