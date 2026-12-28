//! People and labels that a macro lists.

use gpui_kit::{
    AnyElement, Context, KeyDownEvent, Role, SharedString, Window,
    base::TestSupportExt,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{Block, Inline, Marks},
    wiki::macros::{LabelList, People, Someone},
};

use super::MacroView;
use crate::{
    panel::date_text,
    screens::Screen,
    shell::{Shell, thousands},
    shortcuts::LIST,
    theme::ActiveRoles,
    ui::{LONG_NAME, person},
    wiki::{
        links::with_shell,
        profile::{Tab, named},
        screens::WikiScreen,
    },
};

/// What stands behind a name: "3, last on 3 Dec 2026".
fn about(it: &Someone) -> Option<String> {
    let at = it.at.map(|at| format!("last on {}", date_text(at)));
    let count = it.count.map(|it| thousands(it as u64).to_string());
    let parts: Vec<String> = count.into_iter().chain(at).collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

impl MacroView {
    pub(super) fn draw_people(&self, it: &People, cx: &Context<Self>) -> AnyElement {
        let muted = cx.roles().text_muted;
        let all = it.people.iter().enumerate().map(|(at, one)| {
            let icon =
                person(one.who.name.clone().map(Into::into), cx).of(Some(one.who.id.clone()));
            let about = about(one);
            let said = match &about {
                Some(about) => format!("{}, {about}", one.who.words()),
                None => one.who.words().to_string(),
            };
            h_flex()
                .id(("macro-person", at))
                .role(Role::ListItem)
                .aria_label(said)
                .test_support()
                .min_w_0()
                .max_w_full()
                .gap_1p5()
                .child(named(
                    ("macro-person-name", at),
                    Some(&one.who.id),
                    one.who.words(),
                    Tab::Not,
                    h_flex().min_w_0().gap_1p5().child(icon.tiny()).child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(one.who.words().to_string()),
                    ),
                    cx,
                ))
                .children(
                    about.map(|it| div().flex_shrink_0().text_xs().text_color(muted).child(it)),
                )
        });
        let all: Vec<_> = all.collect();
        let list = match it.in_line {
            true => h_flex().flex_wrap().gap_x_4(),
            false => v_flex().items_start(),
        };
        let of = it.of.iter().enumerate().map(|(at, (title, address))| {
            let marks = Marks {
                link: (!address.is_empty()).then(|| address.clone()),
                ..Marks::default()
            };
            let text = title.clone();
            let title = Block::paragraph(vec![Inline::Text { text, marks }]);
            self.text(("people-of", at), [title].into())
        });
        v_flex()
            .id("macro-people")
            .role(Role::List)
            .aria_label(it.name.clone())
            .test_support()
            .w_full()
            .gap_1()
            .child(list.w_full().gap_y_1().children(all))
            .children(of.collect::<Vec<_>>())
            .into_any_element()
    }

    pub(super) fn draw_labels(&mut self, it: &LabelList, cx: &mut Context<Self>) -> AnyElement {
        let gaps = it.gaps.map(|it| self.note("gaps", it, cx));
        if it.labels.is_empty() {
            return v_flex()
                .gap_1()
                .child(self.note("nothing", it.empty, cx))
                .children(gaps)
                .into_any_element();
        }
        let keys = it.labels.iter().map(|it| it.name.clone().into());
        self.labels.fit(keys, cx);
        let counts = it.labels.iter().filter_map(|it| it.count);
        // One label that everything has would make the others equally small.
        let most = (counts.max().unwrap_or(1) as f32).ln().max(1.);
        let space = it.space.map(|it| it.to_string());
        let all = it.labels.iter().enumerate().map(|(at, label)| {
            let count = label.count.unwrap_or_default();
            let share = (count.max(1) as f32).ln() / most;
            let word = div().min_w_0().truncate().child(label.name.clone());
            let word = match share {
                _ if !it.by_size => word.text_sm(),
                0.8.. => word.text_2xl(),
                0.6.. => word.text_xl(),
                0.4.. => word.text_lg(),
                0.2.. => word.text_base(),
                _ => word.text_sm(),
            };
            let shell = self.works.read(cx).shell.clone();
            let to = WikiScreen::Labels {
                space: space.clone(),
                label: Some(label.name.clone()),
            };
            let used = match label.count {
                Some(1) => "used once".to_string(),
                _ => format!("used {} times", thousands(count as u64)),
            };
            let hint = match label.name.len() >= LONG_NAME {
                true => format!("{}, {used}", label.name),
                false => used.clone(),
            };
            let button = Button::new(("macro-label", at))
                .ghost()
                .small()
                .h_auto()
                .max_w(px(320.))
                .accessibility_label(format!("{}, {used}", label.name))
                .tooltip(SharedString::from(hint))
                .child(word)
                .on_click(move |_, window, cx| {
                    let to = to.clone();
                    let act =
                        move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                            shell.go(Screen::Wiki(to), window, cx);
                        };
                    with_shell(&shell, act, window, cx);
                });
            self.labels.button(at, button)
        });
        let all: Vec<_> = all.collect();
        let count = it.labels.len();
        let items = if count == 1 { "label" } else { "labels" };
        v_flex()
            .id("macro-labels")
            .key_context(LIST)
            .role(Role::Group)
            .aria_label(format!("{}, {count} {items}", it.name))
            .test_support()
            .w_full()
            .gap_1()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let mut event = event.clone();
                // They stand beside each other.
                let key = &mut event.keystroke.key;
                match &**key {
                    "left" => *key = "up".into(),
                    "right" => *key = "down".into(),
                    _ => {}
                }
                if this.labels.press(&event, window, cx) {
                    cx.notify();
                }
            }))
            // Without the room in the first button, so that its word is below the text.
            .child(h_flex().ml(px(-8.)).flex_wrap().gap_1().children(all))
            .children(gaps)
            .into_any_element()
    }
}
