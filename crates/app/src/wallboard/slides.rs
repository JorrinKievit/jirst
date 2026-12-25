//! Choosing the dashboards of a slide show.

use gpui_kit::{
    Context, Entity, IntoElement, Render, Role, SharedString, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        dialog::DialogEntrance,
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        switch::Switch,
        v_flex,
    },
    div,
    prelude::*,
    px,
};

use super::Choices;
use crate::{shell::Shell, theme::ActiveRoles, ui::name};

/// How long a dashboard can stay.
const TIMES: [(u64, &str); 11] = [
    (5, "5 seconds"),
    (10, "10 seconds"),
    (15, "15 seconds"),
    (30, "30 seconds"),
    (60, "1 minute"),
    (2 * 60, "2 minutes"),
    (5 * 60, "5 minutes"),
    (10 * 60, "10 minutes"),
    (15 * 60, "15 minutes"),
    (30 * 60, "30 minutes"),
    (60 * 60, "1 hour"),
];

struct Slide {
    id: String,
    name: SharedString,
    is_on: bool,
}

struct SlideShow {
    shell: WeakEntity<Shell>,
    choices: Choices,
    /// Every dashboard, in the order of the show. One that isn't in it keeps its place too, so
    /// nothing moves when someone ticks it.
    slides: Vec<Slide>,
}

impl SlideShow {
    fn move_by(&mut self, at: usize, down: bool, cx: &mut Context<Self>) {
        let to = if down { at + 1 } else { at.wrapping_sub(1) };
        if to < self.slides.len() {
            self.slides.swap(at, to);
            cx.notify();
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.slides.iter().filter(|it| it.is_on);
        self.choices.dashboards = on.map(|it| it.id.clone()).collect();
        window.close_dialog(cx);
        let (shell, choices) = (self.shell.clone(), self.choices.clone());
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| {
                shell.save_wallboard(&choices, cx);
                shell.start_wallboard(choices.dashboards, window, cx);
            });
        });
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let it = &self.slides[at];
        let id = it.id.clone();
        let step = |down: bool, icon, label: &str, is_off: bool| {
            let way = if down { "down" } else { "up" };
            Button::new(SharedString::from(format!("{way}-{id}")))
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(label.to_string())
                .accessibility_label(format!("{label}: {}", it.name))
                .disabled(is_off)
                .on_click(cx.listener(move |this, _, _, cx| this.move_by(at, down, cx)))
        };
        let up = step(false, IconName::ArrowUp, "Move up", at == 0);
        let is_last = at + 1 == self.slides.len();
        let down = step(true, IconName::ArrowDown, "Move down", is_last);
        let tick = Checkbox::new(SharedString::from(format!("slide-{}", it.id)))
            .checked(it.is_on)
            .accessibility_label(it.name.clone())
            .on_change(cx.listener(move |this, is_on: &bool, _, cx| {
                this.slides[at].is_on = *is_on;
                cx.notify();
            }))
            .child(div().min_w_0().child(name("name", it.name.clone())));
        h_flex()
            .id(SharedString::from(format!("show-row-{}", it.id)))
            .role(Role::ListItem)
            .aria_label(it.name.clone())
            .test_support()
            .h_8()
            .gap_1()
            .child(h_flex().flex_1().min_w_0().child(tick))
            .child(up)
            .child(down)
    }
}

impl Render for SlideShow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = (0..self.slides.len()).map(|at| self.row(at, cx).into_any_element());
        let rows: Vec<_> = rows.collect();
        let seconds = self.choices.seconds;
        let time = TIMES.iter().find(|(it, _)| *it == seconds);
        let time = time.map_or_else(|| format!("{seconds} seconds"), |it| it.1.to_string());
        let this = cx.weak_entity();
        let time = Button::new("time")
            .small()
            .label(time.clone())
            .dropdown_caret(true)
            .accessibility_label(format!("Each dashboard stays: {time}"))
            .dropdown_menu(move |menu, _, _| {
                TIMES.iter().fold(menu, |menu, (time, label)| {
                    let this = this.clone();
                    let item = PopupMenuItem::new(*label).checked(*time == seconds);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.choices.seconds = *time;
                            cx.notify();
                        });
                    }))
                })
            });
        let shuffle = Switch::new("shuffle")
            .label("Shuffle")
            .checked(self.choices.shuffle)
            .on_change(cx.listener(|this, is_on: &bool, _, cx| {
                this.choices.shuffle = *is_on;
                cx.notify();
            }));
        let start = Button::new("start-slides")
            .primary()
            .label("Start")
            .disabled(!self.slides.iter().any(|it| it.is_on))
            .on_click(cx.listener(|this, _, window, cx| this.start(window, cx)));
        v_flex()
            .pt_2()
            .gap_4()
            .text_sm()
            .child(
                div()
                    .text_color(cx.roles().text_muted)
                    .child("Shows these dashboards full screen, one after the other."),
            )
            .child(
                v_flex()
                    .id("slides")
                    .role(Role::List)
                    .aria_label("Dashboards")
                    .max_h(px(320.))
                    .overflow_y_scrollbar()
                    .children(rows),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child("Each stays")
                    .child(time)
                    .child(div().flex_1())
                    .child(shuffle),
            )
            .child(h_flex().justify_end().child(start))
    }
}

impl Shell {
    pub(crate) fn ask_slide_show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choices = Choices::load(&self.copy);
        let store = self.copy.store.borrow();
        let all = store.as_ref().and_then(|it| it.dashboards().ok());
        drop(store);
        let place = |id: &String| choices.dashboards.iter().position(|it| it == id);
        let slides = all.into_iter().flatten().map(|it| Slide {
            is_on: place(&it.id).is_some(),
            name: it.name.into(),
            id: it.id,
        });
        let mut slides: Vec<_> = slides.collect();
        // The others stay in the order of Jira.
        slides.sort_by_key(|it| place(&it.id).unwrap_or(usize::MAX));
        let shell = cx.weak_entity();
        let show: Entity<SlideShow> = cx.new(|_| SlideShow {
            shell,
            choices,
            slides,
        });
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog
                .bg(cx.roles().menu)
                .title("Slide show")
                .entrance(DialogEntrance::None)
                .w(px(440.))
                .child(show.clone())
        });
    }
}
