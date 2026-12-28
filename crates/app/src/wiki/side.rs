//! Jira and Confluence, the two sides of the window. Each remembers where someone was.

use gpui_kit::{
    AnyElement, App, Context, Div, FocusHandle, IntoElement, Pixels, Point, WeakFocusHandle,
    Window, actions,
    base::{self, TestSupportExt},
    component::{ActiveTheme, kbd::Kbd, tooltip::Tooltip},
    div,
    prelude::*,
    px,
};
use jirst_core::store::{Store, StoreError};
use serde::{Deserialize, Serialize};

use crate::{
    message::Notification,
    palette::Command,
    panel::Kept,
    screens::{LAST, Screen, Spot},
    shell::Shell,
    shortcuts::{self, Group, Place, Shortcut},
    theme::{ActiveRoles, ring},
    wiki::{keys::Keys, screens::WikiScreen},
};

actions!(jirst, [SwitchSide]);

/// The setting with the [`Spot`] on the side that isn't open.
const OTHER: &str = "app.screen.other";
pub const NOT_HERE: &str = "You can't open Confluence on this site";

pub const KEYS: Keys = Keys {
    group: Group {
        name: "Jira and Confluence",
        shortcuts: &[Shortcut {
            name: "Switch between Jira and Confluence",
            side: None,
            // Not only `Main`, or someone who types couldn't go and look something up.
            place: Place::AlsoWhileTyping,
            keys: &["secondary-alt-j"],
            action: || Box::new(SwitchSide),
        }],
    },
    act: |root, cx| {
        root.on_action(cx.listener(|shell, _: &SwitchSide, window, cx| {
            shell.switch_side(shell.screens.side().other(), window, cx);
        }))
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    #[default]
    Jira,
    Confluence,
}

impl Side {
    pub const ALL: [Side; 2] = [Side::Jira, Side::Confluence];

    /// On the screen. It is also the key context of the window.
    pub fn name(self) -> &'static str {
        match self {
            Side::Jira => "Jira",
            Side::Confluence => "Confluence",
        }
    }

    pub fn other(self) -> Side {
        match self {
            Side::Jira => Side::Confluence,
            Side::Confluence => Side::Jira,
        }
    }
}

/// The place that someone left on a side.
pub struct Left {
    spot: Spot,
    /// The work item that was open beside it.
    panel: Option<Kept>,
    /// What had the keyboard, when that was in the screen or the panel.
    focus: Option<WeakFocusHandle>,
    /// How far the sidebar was scrolled.
    sidebar: Point<Pixels>,
}

impl Left {
    pub fn screen(&self) -> &Screen {
        &self.spot.screen
    }

    pub fn screen_mut(&mut self) -> &mut Screen {
        &mut self.spot.screen
    }
}

/// On the way to the other side.
pub struct Crossing {
    /// What was left there, when that is where someone goes.
    back: Option<Left>,
    /// The keyboard goes along, unless it is in what both sides have, such as the switch.
    moves_focus: bool,
}

pub fn commands(shell: &Shell, _: &App) -> Vec<Command> {
    let name = match shell.screens.side() {
        Side::Jira => "Switch to Confluence",
        Side::Confluence => "Switch to Jira",
    };
    vec![Command {
        name: name.into(),
        icon: gpui_kit::assets::IconName::Repeat,
        keys: shortcuts::keys_of(&SwitchSide, shell.has_shortcuts),
        run: |shell, window, cx| shell.switch_side(shell.screens.side().other(), window, cx),
    }]
}

impl Shell {
    /// Whose shortcuts work now. A work item has those of Jira wherever it is open.
    pub(crate) fn side_of_keys(&self, window: &Window, cx: &App) -> Side {
        let in_panel = self.panel.read(cx).focus.contains_focused(window, cx);
        // In the docs of a space in Jira, someone reads and writes as in Confluence.
        let tree = self.wiki.tree.as_ref().filter(|_| !in_panel);
        let tree = tree.filter(|_| self.open_docs().is_some());
        let in_docs = tree.is_some_and(|it| {
            let in_page = self.view_focus.contains_focused(window, cx);
            in_page || it.read(cx).has_keyboard(window, cx)
        });
        match (in_panel, in_docs) {
            (true, _) => Side::Jira,
            (_, true) => Side::Confluence,
            _ => self.screens.side_of_keys(),
        }
    }

    pub(crate) fn has_confluence(&self) -> bool {
        self.confluence == Some(true)
    }

    pub(crate) fn read_has_confluence(&mut self, store: &Store) -> Result<(), StoreError> {
        // After a failure the last answer stays.
        self.confluence = Some(store.has_confluence()?);
        Ok(())
    }

    /// Goes to where someone was on this side.
    pub(crate) fn switch_side(&mut self, to: Side, window: &mut Window, cx: &mut Context<Self>) {
        if self.screens.side() != to {
            self.go_back_to_spot(self.place_on(to), window, cx);
        }
    }

    fn place_on(&self, side: Side) -> Spot {
        let left = self.screens.left.as_ref().map(|it| it.spot.clone());
        let left = left.or_else(|| match side {
            Side::Jira => self.last_spot(OTHER),
            Side::Confluence => self.stored_spot(OTHER),
        });
        let left = left.filter(|it| it.side == side && self.is_there(it));
        left.unwrap_or(Spot {
            screen: match side {
                Side::Jira => Screen::AllWork,
                Side::Confluence => Screen::Wiki(WikiScreen::Home),
            },
            board: None,
            side,
            item: None,
        })
    }

    /// Where the app starts. When that was in a Confluence that is gone, it is the side of Jira, and
    /// `true` with it.
    pub(crate) fn first_spot(&self) -> (Option<Spot>, bool) {
        let last = self.stored_spot(LAST);
        let is_gone = last.is_some_and(|it| it.side == Side::Confluence);
        let is_gone = is_gone && self.confluence == Some(false);
        match is_gone {
            true => (Some(self.place_on(Side::Jira)), true),
            false => (self.last_spot(LAST), false),
        }
    }

    /// The Confluence went while someone was in it.
    pub(crate) fn leave_confluence(&mut self, cx: &mut Context<Self>) {
        let spot = self.place_on(Side::Jira);
        let back = self.screens.left.take().filter(|it| it.spot == spot);
        // One work item with the whole width stays.
        let item = self.screens.here.as_ref().and_then(|it| it.item);
        self.screens.here = Some(Spot { item, ..spot });
        self.forget_confluence(cx);
        let (shell, window) = (cx.weak_entity(), self.window);
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    // Nobody asked for this, so what someone types in stays, and so does the
                    // keyboard: the rest of the sentence would be shortcuts of the board.
                    let panel = shell.panel.read(cx);
                    let has_panel = panel.item().is_some();
                    let in_panel = panel.focus.contains_focused(window, cx);
                    let crossing = Crossing {
                        back: back.map(|it| Left {
                            panel: it.panel.filter(|_| !has_panel),
                            ..it
                        }),
                        moves_focus: !in_panel && shell.is_on_the_screen(window, cx),
                    };
                    shell.show_screen(window, cx);
                    shell.arrive(crossing, window, cx);
                })
            });
        });
    }

    /// Whether the keyboard is in the screen that goes, or nowhere. A dialog, the palette and the
    /// sidebar stay, and keep it.
    fn is_on_the_screen(&self, window: &Window, cx: &App) -> bool {
        self.view_focus.contains_focused(window, cx)
            || window.focused(cx).is_none_or(|it| it == self.focus)
    }

    /// Says why this is Jira, once.
    pub(crate) fn forget_confluence(&mut self, cx: &mut Context<Self>) {
        self.screens.left = None;
        if let Some(Ok(spot)) = self.screens.here.as_ref().map(serde_json::to_string) {
            self.set(LAST, &spot, cx);
        }
        let text = format!("{NOT_HERE} any more, so this is Jira.");
        self.notify(Notification::warning(text).autohide(false), cx);
    }

    /// Puts away what belongs to the side that someone leaves.
    pub(crate) fn leave_side(
        &mut self,
        to: &Spot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Crossing {
        let panel = self.panel.read(cx).focus.clone();
        let in_panel = panel.contains_focused(window, cx);
        let in_view = self.view_focus.contains_focused(window, cx);
        let moves_focus = in_panel || self.is_on_the_screen(window, cx);
        let focus = match in_panel {
            true => Some(panel),
            false => window.focused(cx).filter(|_| in_view),
        };
        let back = self.screens.left.take().filter(|it| it.spot == *to);
        if let Some(spot) = self.screens.here.clone() {
            // Without it, only the next start is different.
            if let Ok(spot) = serde_json::to_string(&spot) {
                self.set(OTHER, &spot, cx);
            }
            self.screens.left = Some(Left {
                spot,
                panel: self.panel.update(cx, |panel, cx| panel.put_away(cx)),
                focus: focus.map(|it| it.downgrade()),
                sidebar: self.sidebar_offset(),
            });
        }
        if in_panel {
            // It is gone, and the keyboard with it.
            self.focus_of(&to.screen, cx).focus(window, cx);
        }
        Crossing { back, moves_focus }
    }

    /// Brings back what was left on this side.
    pub(crate) fn arrive(
        &mut self,
        crossing: Crossing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = crossing.back.as_ref().map(|it| it.sidebar);
        self.show_other_sidebar(offset.unwrap_or_default());
        if let Some(page) = self.side_page() {
            // It heard no news meanwhile.
            page.update(cx, |page, cx| page.show(cx));
        }
        let Some(back) = crossing.back else { return };
        if let Some(kept) = back.panel {
            let panel = self.panel.clone();
            let id_now = |item| self.item(item).map(|_| self.id_now(item));
            panel.update(cx, |panel, cx| panel.take_back(kept, id_now, cx));
            // Over a plan, what someone changes in it goes to Jira.
            self.follow_plan(cx);
            self.tell_spaces(cx);
        }
        if !crossing.moves_focus {
            return;
        }
        let panel = self.panel.read(cx);
        let focus = back.focus.and_then(|it| it.upgrade());
        // The work item can be gone by now.
        let focus = focus.filter(|it| *it != panel.focus || panel.item().is_some());
        let focus: Option<FocusHandle> = match self.panel_covers(window, cx) {
            true => Some(panel.focus.clone()),
            false => focus,
        };
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
    }

    /// The switch at the top of the sidebar. Without a Confluence there is nothing to switch.
    pub(crate) fn side_switch(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.has_confluence() {
            return None;
        }
        let roles = cx.roles();
        let now = self.screens.side();
        let keys = shortcuts::keys_of(&SwitchSide, self.has_shortcuts);
        let tabs = Side::ALL.into_iter().enumerate().map(|(at, side)| {
            let is_on = side == now;
            let name = side.name();
            base::Tab::new(match side {
                Side::Jira => "side-jira",
                Side::Confluence => "side-confluence",
            })
            .accessibility_label(name)
            .selected(is_on)
            .set_position(at + 1, Side::ALL.len())
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.switch_side(side, window, cx);
            }))
            .when_some(keys.filter(|_| !is_on), |tab, keys| {
                tab.tooltip(move |window, cx| {
                    let keys = Kbd::label(shortcuts::spoken(keys));
                    let tooltip = Tooltip::new(format!("Switch to {name}"));
                    tooltip.key_binding(Some(keys)).build(window, cx)
                })
            })
            // The longer name gets more, so both fit in the narrowest sidebar.
            .flex_auto()
            .flex()
            .items_center()
            .justify_center()
            .h_6()
            .px_1()
            .text_sm()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(roles.sunken)
            .map(|tab| match is_on {
                true => tab
                    .bg(roles.raised)
                    .border_color(roles.line_input)
                    .text_color(roles.accent_text),
                false => tab
                    .text_color(roles.text_muted)
                    .hover(|tab| tab.bg(roles.hover).text_color(roles.text)),
            })
            .focus_visible(|tab| {
                tab.bg(roles.raised)
                    .shadow(vec![ring(roles.accent_text, 2.)])
            })
            .child(name)
        });
        let row = base::Tabs::new("sides")
            .aria_label("Jira or Confluence")
            .flex()
            .w_full()
            .gap_0p5()
            .p_0p5()
            .rounded(cx.theme().radius + px(2.))
            .bg(roles.sunken)
            .border_1()
            .border_color(roles.line)
            .children(tabs);
        let row: Div = div()
            .flex_shrink_0()
            .px_2()
            .pt_2()
            .key_context(shortcuts::TABS)
            // A press would take the keyboard, and then nobody knows where it was on this side.
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .child(row);
        Some(row.id("side-switch").test_support().into_any_element())
    }
}
