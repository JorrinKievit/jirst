//! The button that starts a new page from a template.

use chrono::Local;
use gpui_kit::{
    AnyElement, Context, IntoElement, SharedString,
    component::{
        Sizable,
        button::{Button, ButtonVariants},
    },
    div,
    prelude::*,
};
use jirst_core::{
    adf::Macro,
    wiki::{Kind, edits::MakeAs, edits::Spot, templates::title},
};

use super::MacroView;
use crate::{shell::Shell, wiki::links::with_shell};

impl MacroView {
    pub(super) fn draw_maker(&self, one: &Macro, cx: &mut Context<Self>) -> AnyElement {
        let text = |name: &str| {
            let text = one.params.get(name).unwrap_or_default().trim();
            (!text.is_empty()).then(|| text.to_string())
        };
        let label = text("buttonLabel").unwrap_or("Create from template".into());
        // Those of Confluence itself go by another key, which only Confluence can follow.
        let template = text("templateId").filter(|it| it.bytes().all(|it| it.is_ascii_digit()));
        let (pattern, key) = (text("title").unwrap_or_default(), text("spaceKey"));
        let works = self.works.read(cx);
        let (page, shell) = (works.page, works.shell.clone());
        let Some(template) = template else {
            let name = format!("{label}: start this one in Confluence");
            return self.in_browser(&name).label(label).into_any_element();
        };
        let button = Button::new("create-from-template")
            .primary()
            .small()
            .label(SharedString::from(label))
            .on_click(move |_, window, cx| {
                let (template, pattern, key) = (template.clone(), pattern.clone(), key.clone());
                let act = move |shell: &mut Shell, _: &mut _, cx: &mut Context<Shell>| {
                    shell.create_by_button(page, template, &pattern, key.as_deref(), cx);
                };
                with_shell(&shell, act, window, cx);
            });
        div().py_1().child(button).into_any_element()
    }
}

impl Shell {
    /// `page` is the one with the button. The new one comes below it, or in the space of the
    /// button when that is another one.
    fn create_by_button(
        &mut self,
        page: u64,
        template: String,
        pattern: &str,
        key: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let read = self.wiki.copy.read(|store| {
            let Some(here) = store.content(page)? else {
                return Ok(None);
            };
            let mut spaces = store.spaces()?.into_iter();
            let space = spaces.find(|it| match key {
                Some(key) => it.key.eq_ignore_ascii_case(key),
                None => it.id == here.space,
            });
            Ok(space.map(|it| (here, it)))
        });
        let Some((here, space)) = read.ok().flatten().flatten() else {
            return self.say("Jirst doesn't have the space of this button".into(), cx);
        };
        if !space.may_make(Kind::Page) {
            return self.say(format!("You can't make a page in {}", space.name), cx);
        }
        let is_below = here.space == space.id && here.may_make_below();
        let spot = Spot {
            make: MakeAs::Page,
            space: space.id,
            parent: is_below.then_some(page),
        };
        let today = Local::now().date_naive();
        let title = title(pattern, today, &space.name, &space.key);
        self.start_draft(spot, title, Some(template), cx);
    }
}
