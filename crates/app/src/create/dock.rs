//! The bar with a new work item that isn't created yet.

use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Context, IntoElement, Pixels, Role,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
    },
    div,
    prelude::*,
    px,
};

use super::shortened;
use crate::{
    shell::Shell,
    theme::{ActiveRoles, fade, lifted_shadow},
    ui::name,
};

/// The room that the bar takes at the bottom of what is behind it.
pub(crate) const ROOM: Pixels = px(56.);
/// Above the status bar.
const BOTTOM: f32 = 40.;
/// How far it comes up.
const RISE: f32 = 8.;

impl Shell {
    pub(crate) fn has_dock(&self, cx: &App) -> bool {
        let form = self.creating.as_ref();
        form.is_some_and(|form| !form.read(cx).is_open)
    }

    /// Floats above the status bar. `None` while nothing is put away.
    pub(crate) fn dock(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.creating.as_ref()?;
        let (summary, slides) = {
            let form = form.read(cx);
            if form.is_open {
                return None;
            }
            (form.summary(cx), form.slides)
        };
        let text = match summary.is_empty() {
            true => "New work item".to_string(),
            false => summary,
        };
        // The panel is in the corner itself, with that bar beside it.
        let has_panel = self.panel.read(cx).item().is_some();
        let bottom = match self.has_several_bar(cx) && !has_panel {
            true => BOTTOM + f32::from(self.editing.several_height.get()),
            false => BOTTOM,
        };
        let open = Button::new("open-new")
            .ghost()
            .flex_1()
            .min_w_0()
            .justify_start()
            .accessibility_label(format!("Continue with {}", shortened(&text)))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(Icon::new(IconName::Plus).small().flex_shrink_0())
                    .child(div().min_w_0().child(name("new-summary", text))),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                if let Some(form) = this.creating.clone() {
                    this.open_create(&form, window, cx);
                }
            }));
        let discard = Button::new("discard-docked")
            .ghost()
            .small()
            .icon(IconName::X)
            .tooltip("Discard")
            .accessibility_label("Discard the new work item")
            .on_click(cx.listener(|this, _, window, cx| this.ask_forget(window, cx)));
        let bar = h_flex()
            .id("new-item-bar")
            .role(Role::Group)
            .aria_label("New work item")
            .test_support()
            .absolute()
            .right_4()
            .bottom(px(bottom))
            .w(px(320.))
            .p_1()
            .gap_1()
            .occlude()
            .bg(cx.roles().menu)
            .border_1()
            .border_color(cx.roles().line)
            .rounded(cx.theme().radius_lg)
            .shadow(lifted_shadow(cx))
            .child(open)
            .child(discard);
        if !slides || cx.reduce_motion() {
            return Some(bar.into_any_element());
        }
        let motion = cx.theme().motion_tokens();
        let easing = motion.easing_enter.clone();
        let motion = Animation::new(motion.duration_normal);
        let motion = motion.with_easing(move |time| easing.sample(time));
        let bar = bar.with_animation("new-item-bar-in", motion, move |bar, at| {
            fade(bar, at).bottom(px(bottom - RISE * (1. - at)))
        });
        Some(bar.into_any_element())
    }
}
