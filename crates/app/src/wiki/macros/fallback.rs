//! What Jirst can't work out: Confluence's own result, or why there is none.

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Context, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        live_region::LiveRegion,
        spinner::Spinner,
        v_flex,
    },
    div,
    prelude::*,
};

use super::{Asking, MacroView};
use crate::{
    panel::{
        rich_text::{Open, macro_name},
        when,
    },
    theme::ActiveRoles,
    ui,
};

pub fn again_button(_: &App) -> Button {
    Button::new("macro-again").xsmall().label("Try again")
}

impl MacroView {
    pub(super) fn in_browser(&self, name: &str) -> Button {
        let open = self.around.open.clone();
        Button::new("macro-in-browser")
            .link()
            .xsmall()
            .label("Open in browser")
            .track_focus(&self.browser)
            .accessibility_label(format!("Open in browser: {name}"))
            .on_click(move |_, window, cx| open(&Open::Browser(None), window, cx))
    }

    pub(super) fn draw_fallback(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let one = self.effective();
        let name = SharedString::from(macro_name(one).unwrap_or_else(|| "Macro".into()));
        let works = self.works.read(cx);
        let state = works.get(one);
        let asking = state.map_or(Asking::Waits, |it| it.asking.clone());
        let result = state.and_then(|it| it.result.clone());
        let is_unknown = result.as_ref().is_some_and(|it| it.kept.is_unknown);
        let is_busy = matches!(asking, Asking::Waits | Asking::Busy);
        let failed = match &asking {
            Asking::Failed(why, _) => Some(why.clone()),
            _ => None,
        };
        let says: Option<SharedString> = match (&result, &failed) {
            (Some(_), _) if is_unknown => {
                Some("The app that this is from isn't on this site any more.".into())
            }
            // Confluence gives nothing for a list without anything in it, for example.
            (Some(it), None) if it.blocks.is_empty() && !is_busy => {
                Some("Confluence shows nothing here.".into())
            }
            (Some(it), Some(why)) => {
                let at = when(it.kept.at, Utc::now());
                Some(format!("From {at}. {why}").into())
            }
            (Some(_), None) => None,
            (None, Some(why)) => Some(why.clone()),
            (None, None) => Some("Confluence works this out".into()),
        };
        let roles = cx.roles();
        // It stays while it is busy, so the keyboard does too.
        let has_again = failed.is_some() || is_busy && state.is_some_and(|it| it.has_failed);
        if !has_again && self.again.is_focused(window) {
            let next = self.browser.clone();
            cx.defer_in(window, move |_, window, cx| next.focus(window, cx));
        }
        let again = has_again.then(|| {
            again_button(cx)
                .track_focus(&self.again)
                .disabled(is_busy)
                .accessibility_label(format!("Try again: {name}"))
                .on_click(cx.listener(|this, _, _, cx| this.try_again(cx)))
        });
        let head = h_flex()
            .flex_wrap()
            .gap_x_3()
            .text_xs()
            .text_color(roles.text_muted)
            .child(
                h_flex()
                    .min_w_0()
                    .gap_1()
                    .child(Icon::new(IconName::Puzzle).size_3().flex_shrink_0())
                    .child(ui::name("macro-name", name.clone())),
            )
            // A screen reader says it when it changes.
            .children(
                says.clone()
                    .map(|it| div().min_w_0().child(LiveRegion::new("macro-says", it))),
            )
            .when(is_busy && result.is_none(), |it| {
                it.child(Spinner::new().xsmall())
            })
            .child(div().flex_1())
            .children(again)
            .child(self.in_browser(&name));
        let blocks = result.map(|it| it.blocks.clone());
        let blocks = blocks.filter(|it| !it.is_empty());
        v_flex()
            .id("macro-from-confluence")
            .role(Role::Group)
            .aria_label(match says {
                Some(says) => SharedString::from(format!("{name}, {says}")),
                None => name,
            })
            .test_support()
            .gap_1()
            .px_3()
            .py_2()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(roles.line)
            .child(head)
            .children(blocks.map(|it| self.text("macro-result", it)))
            .into_any_element()
    }
}
